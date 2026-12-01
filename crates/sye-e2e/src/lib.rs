pub mod desktop;
pub mod process;

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

pub const MAX_UDS_PATH_BYTES: usize = 103;

pub const VALID_STATES: &[&str] = &[
    "start", "waiting", "prebreak", "break", "stopped", "quit", "resting",
];

pub const REQUIRED_STATUS_KEYS: &[&str] = &[
    "state",
    "enabled",
    "next_break_type",
    "next_break_name",
    "seconds_until_next_break",
    "consecutive_skips",
];

static SOCK_SEQ: AtomicU64 = AtomicU64::new(0);
static DEFAULT_CONFIG_CACHE: OnceLock<Mutex<HashMap<PathBuf, toml::Table>>> = OnceLock::new();

#[must_use]
pub fn repo_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(Path::parent)
        .unwrap_or_else(|| panic!("invalid CARGO_MANIFEST_DIR: {}", manifest.display()))
        .to_path_buf()
}

#[must_use]
pub fn e2e_tmp_base() -> PathBuf {
    repo_root().join(".tmp").join("e2e")
}

#[must_use]
pub fn resolve_binary() -> PathBuf {
    let candidate = match std::env::var_os("SYE_E2E_BIN") {
        Some(raw) if !raw.is_empty() => {
            let p = PathBuf::from(raw);
            if p.is_file() { p } else { repo_root().join(p) }
        }
        _ => {
            let name = if cfg!(windows) {
                "safe-your-eyes.exe"
            } else {
                "safe-your-eyes"
            };
            repo_root().join("target").join("debug").join(name)
        }
    };
    let resolved = fs::canonicalize(&candidate).unwrap_or(candidate);
    assert!(
        resolved.is_file(),
        "safe-your-eyes binary not found: {} (build it or set SYE_E2E_BIN)",
        resolved.display()
    );
    resolved
}

#[must_use]
pub fn normalize_state(state: &str) -> String {
    state.trim().to_ascii_lowercase().replace(['_', '-'], "")
}

pub fn parse_toml(text: &str) -> Result<toml::Table, String> {
    toml::from_str::<toml::Table>(text).map_err(|err| format!("Invalid TOML: {err}"))
}

pub fn deep_merge_toml(base: &mut toml::Table, overrides: &toml::Table) {
    for (key, val) in overrides {
        if let Some(override_tbl) = val.as_table()
            && let Some(base_tbl) = base.get_mut(key).and_then(toml::Value::as_table_mut)
        {
            deep_merge_toml(base_tbl, override_tbl);
        } else {
            base.insert(key.clone(), val.clone());
        }
    }
}

pub fn wait_until<T>(
    timeout: Duration,
    interval: Duration,
    desc: &str,
    mut predicate: impl FnMut() -> Result<Option<T>, String>,
) -> T {
    let start = Instant::now();
    let deadline = start + timeout;
    loop {
        let last_err = match predicate() {
            Ok(Some(val)) => return val,
            Ok(None) => None,
            Err(err) => Some(err),
        };
        if Instant::now() >= deadline {
            let elapsed = start.elapsed().as_secs_f64();
            let detail = last_err.unwrap_or_else(|| "condition returned None".to_owned());
            panic!("Timed out after {elapsed:.2}s waiting for {desc} ({detail})");
        }
        thread::sleep(interval);
    }
}

// Parallel tests share `run_dir`, and a finishing test removes it once it is empty,
// so a parent can vanish while another test creates its own directory.
fn create_dir_all_retry(dir: &Path) {
    let mut last_err = None;
    for _ in 0..5 {
        match fs::create_dir_all(dir) {
            Ok(()) => return,
            Err(err) => last_err = Some(err),
        }
    }
    if let Some(err) = last_err {
        panic!("failed to create {}: {err}", dir.display());
    }
}

fn check_uds_path_len(candidate: &Path) {
    let encoded_len = candidate.as_os_str().as_encoded_bytes().len();
    assert!(
        encoded_len <= MAX_UDS_PATH_BYTES,
        "UDS socket path exceeds {MAX_UDS_PATH_BYTES} bytes ({encoded_len}): {}",
        candidate.display()
    );
}

fn unlink_socket(sock: &Path) {
    if cfg!(unix) {
        let _ = fs::remove_file(sock);
    }
}

#[must_use]
pub fn alloc_flat_socket() -> PathBuf {
    let base = e2e_tmp_base();
    fs::create_dir_all(&base).unwrap_or_else(|err| {
        panic!("failed to create {}: {err}", base.display());
    });
    let pid = std::process::id() % 65_536;
    if cfg!(windows) {
        let seq = SOCK_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        return PathBuf::from(format!("sye_e2e_{pid:04x}{:03x}", seq % 4096));
    }

    for _ in 0..64 {
        let seq = SOCK_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        let candidate = base.join(format!("s_{pid:04x}{:03x}.sock", seq % 4096));
        if fs::symlink_metadata(&candidate).is_err() {
            check_uds_path_len(&candidate);
            return candidate;
        }
    }
    let seq = SOCK_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let fallback = base.join(format!("s_{pid:04x}{seq:06x}.sock"));
    check_uds_path_len(&fallback);
    fallback
}

#[derive(Debug, Clone)]
pub struct CommandResult {
    pub args: Vec<String>,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub duration: Duration,
}

impl CommandResult {
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        self.code.unwrap_or(-1)
    }
}

#[derive(Default, Clone, Copy)]
pub struct DaemonOptions<'a> {
    pub config: Option<&'a Path>,
    pub socket: Option<&'a Path>,
    pub headless: bool,
    pub extra_args: &'a [&'a str],
    pub ready_timeout: Option<Duration>,
    pub wait_ready: bool,
    pub inherit_env: bool,
    pub env_overrides: Option<&'a [(&'a str, &'a str)]>,
}

impl<'a> DaemonOptions<'a> {
    #[must_use]
    pub fn headless(config: &'a Path) -> Self {
        Self {
            config: Some(config),
            socket: None,
            headless: true,
            extra_args: &[],
            ready_timeout: None,
            wait_ready: true,
            inherit_env: false,
            env_overrides: None,
        }
    }
}

pub struct DaemonInner {
    binary: PathBuf,
    env_vars: Option<Vec<(String, String)>>,
    child: Child,
    pub socket_path: PathBuf,
    pub stdout_path: PathBuf,
    pub stderr_path: PathBuf,
    stopped: bool,
}

impl DaemonInner {
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn poll(&mut self) -> Option<ExitStatus> {
        let status = self.child.try_wait().ok().flatten();
        if status.is_some() {
            self.stopped = true;
        }
        status
    }

    #[must_use]
    pub fn read_stdout(&self) -> String {
        fs::read_to_string(&self.stdout_path).unwrap_or_default()
    }

    #[must_use]
    pub fn read_stderr(&self) -> String {
        fs::read_to_string(&self.stderr_path).unwrap_or_default()
    }

    pub fn wait(&mut self, timeout: Duration) -> ExitStatus {
        let status = process::wait_timeout(&mut self.child, timeout).unwrap_or_else(|| {
            panic!(
                "Daemon pid {} did not exit within {:.1}s",
                self.pid(),
                timeout.as_secs_f64()
            )
        });
        self.stopped = true;
        status
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }

    pub fn send_sigterm(&mut self) {
        process::send_sigterm(&mut self.child);
    }

    pub fn stop(&mut self, graceful_timeout: Duration) -> i32 {
        if let Some(status) = self.poll() {
            return status.code().unwrap_or(-1);
        }

        let _ = try_run_cli_raw(
            &self.binary,
            self.env_vars.as_deref(),
            &["--quit"],
            Some(&self.socket_path),
            None,
            Duration::from_secs(2),
        );
        if let Some(status) = process::wait_timeout(&mut self.child, graceful_timeout) {
            self.stopped = true;
            return status.code().unwrap_or(-1);
        }

        process::signal_group_term(self.pid());
        if let Some(status) = process::wait_timeout(&mut self.child, Duration::from_secs(2)) {
            self.stopped = true;
            return status.code().unwrap_or(-1);
        }

        process::signal_group_kill(self.pid());
        let _ = self.child.kill();
        if let Some(status) = process::wait_timeout(&mut self.child, Duration::from_millis(1500)) {
            self.stopped = true;
            return status.code().unwrap_or(-1);
        }
        self.stopped = true;
        -9
    }
}

impl Drop for DaemonInner {
    fn drop(&mut self) {
        if !self.stopped {
            self.stop(Duration::from_secs(2));
        }
    }
}

#[derive(Clone)]
pub struct DaemonHandle {
    inner: Arc<Mutex<DaemonInner>>,
}

impl DaemonHandle {
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pid()
    }

    #[must_use]
    pub fn poll(&self) -> Option<ExitStatus> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .poll()
    }

    #[must_use]
    pub fn read_stdout(&self) -> String {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .read_stdout()
    }

    #[must_use]
    pub fn read_stderr(&self) -> String {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .read_stderr()
    }

    #[must_use]
    pub fn wait(&self, timeout: Duration) -> ExitStatus {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .wait(timeout)
    }

    pub fn kill(&self) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .kill();
    }

    pub fn send_sigterm(&self) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send_sigterm();
    }

    pub fn stop(&self, graceful_timeout: Duration) -> i32 {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stop(graceful_timeout)
    }
}

pub struct SyeTestEnv {
    pub binary: PathBuf,
    pub run_dir: PathBuf,
    pub test_id: String,
    pub keep_tmp: bool,
    pub root: PathBuf,
    pub home_dir: PathBuf,
    pub tmp_dir: PathBuf,
    pub xdg_config: PathBuf,
    pub xdg_data: PathBuf,
    pub xdg_state: PathBuf,
    pub xdg_cache: PathBuf,
    pub xdg_runtime: PathBuf,
    pub default_socket: PathBuf,
    daemons: Mutex<Vec<DaemonHandle>>,
    sockets: Mutex<Vec<PathBuf>>,
    daemon_counter: AtomicU64,
    last_commands: Mutex<Vec<CommandResult>>,
}

impl SyeTestEnv {
    #[must_use]
    pub fn new(test_id: &str) -> Self {
        let binary = resolve_binary();
        let keep_tmp = std::env::var("SYE_E2E_KEEP_TMP").is_ok_and(|v| v == "1" || v == "true");
        let run_dir = e2e_tmp_base().join(format!("run_{}", std::process::id()));
        let root = run_dir.join(test_id);
        let home_dir = root.join("home");
        let tmp_dir = root.join("tmp");
        let xdg_config = root.join("xdg_config");
        let xdg_data = root.join("xdg_data");
        let xdg_state = root.join("xdg_state");
        let xdg_cache = root.join("xdg_cache");
        let xdg_runtime = root.join("xdg_runtime");

        for dir in [
            &root,
            &home_dir,
            &tmp_dir,
            &xdg_config,
            &xdg_data,
            &xdg_state,
            &xdg_cache,
            &xdg_runtime,
        ] {
            create_dir_all_retry(dir);
        }
        #[cfg(unix)]
        {
            let _ = fs::set_permissions(&xdg_runtime, fs::Permissions::from_mode(0o700));
        }

        let default_socket = alloc_flat_socket();
        Self {
            binary,
            run_dir,
            test_id: test_id.to_owned(),
            keep_tmp,
            root,
            home_dir,
            tmp_dir,
            xdg_config,
            xdg_data,
            xdg_state,
            xdg_cache,
            xdg_runtime,
            default_socket: default_socket.clone(),
            daemons: Mutex::new(Vec::new()),
            sockets: Mutex::new(vec![default_socket]),
            daemon_counter: AtomicU64::new(0),
            last_commands: Mutex::new(Vec::new()),
        }
    }

    #[must_use]
    pub fn alloc_socket(&self) -> PathBuf {
        let sock = alloc_flat_socket();
        self.sockets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(sock.clone());
        sock
    }

    #[must_use]
    pub fn build_env(&self, overrides: Option<&[(&str, &str)]>) -> Vec<(String, String)> {
        let mut map: HashMap<String, String> = HashMap::new();
        for key in ["PATH", "LANG", "LC_ALL", "LC_CTYPE", "TZ", "RUST_BACKTRACE"] {
            if let Ok(val) = std::env::var(key) {
                map.insert(key.to_owned(), val);
            }
        }
        for (k, path) in [
            ("HOME", &self.home_dir),
            ("TMPDIR", &self.tmp_dir),
            ("TEMP", &self.tmp_dir),
            ("TMP", &self.tmp_dir),
            ("XDG_CONFIG_HOME", &self.xdg_config),
            ("XDG_DATA_HOME", &self.xdg_data),
            ("XDG_STATE_HOME", &self.xdg_state),
            ("XDG_CACHE_HOME", &self.xdg_cache),
            ("XDG_RUNTIME_DIR", &self.xdg_runtime),
        ] {
            map.insert(k.to_owned(), path.to_string_lossy().into_owned());
        }
        if let Some(extra) = overrides {
            for (k, v) in extra {
                map.insert((*k).to_owned(), (*v).to_owned());
            }
        }
        map.into_iter().collect()
    }

    #[must_use]
    pub fn config_path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    #[must_use]
    pub fn write_config(&self, name: &str, content: &str) -> PathBuf {
        let path = self.config_path(name);
        fs::write(&path, content)
            .unwrap_or_else(|err| panic!("failed to write {}: {err}", path.display()));
        path
    }

    #[must_use]
    pub fn default_config_table(&self) -> toml::Table {
        let cache = DEFAULT_CONFIG_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(cached) = cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&self.binary)
            .cloned()
        {
            return cached;
        }
        let res = self.run_cli(&["--print-default-config"], None, None);
        assert_eq!(
            res.exit_code(),
            0,
            "--print-default-config failed (rc={:?}): {}",
            res.code,
            res.stderr
        );
        let parsed = parse_toml(&res.stdout)
            .unwrap_or_else(|err| panic!("failed to parse --print-default-config: {err}"));
        cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(self.binary.clone(), parsed.clone());
        parsed
    }

    #[must_use]
    pub fn write_profile_config(&self, overrides_toml: &str) -> PathBuf {
        self.write_profile_config_named(overrides_toml, "config.toml", true)
    }

    #[must_use]
    pub fn write_profile_config_named(
        &self,
        overrides_toml: &str,
        name: &str,
        disable_policies: bool,
    ) -> PathBuf {
        let overrides = parse_toml(overrides_toml).unwrap_or_else(|err| {
            panic!("invalid overrides TOML for {name}: {err}\n{overrides_toml}")
        });
        self.write_profile_table(&overrides, name, disable_policies)
    }

    #[must_use]
    pub fn write_profile_table(
        &self,
        overrides: &toml::Table,
        name: &str,
        disable_policies: bool,
    ) -> PathBuf {
        let mut base = self.default_config_table();
        if disable_policies {
            let policy_off = parse_toml(
                "[smart_pause]\nenabled = false\n\
                 [do_not_disturb]\nenabled = false\n\
                 [audible_alert]\npre_break = false\npost_break = false\nvolume = 0\n\
                 [limit_consecutive_skips]\nenabled = false\n",
            )
            .unwrap_or_else(|err| panic!("policy_off TOML invalid: {err}"));
            deep_merge_toml(&mut base, &policy_off);
        }
        deep_merge_toml(&mut base, overrides);
        let serialized = toml::to_string_pretty(&base)
            .unwrap_or_else(|err| panic!("failed to serialize TOML for {name}: {err}"));
        self.write_config(name, &serialized)
    }

    pub fn run_cli(
        &self,
        args: &[&str],
        socket: Option<&Path>,
        config: Option<&Path>,
    ) -> CommandResult {
        self.run_cli_timeout(args, socket, config, Duration::from_secs(10))
    }

    pub fn run_cli_timeout(
        &self,
        args: &[&str],
        socket: Option<&Path>,
        config: Option<&Path>,
        timeout: Duration,
    ) -> CommandResult {
        let env_vars = self.build_env(None);
        let result = run_cli_raw(&self.binary, Some(&env_vars), args, socket, config, timeout);
        let mut recent = self
            .last_commands
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        recent.push(result.clone());
        if recent.len() > 12 {
            let excess = recent.len() - 12;
            recent.drain(..excess);
        }
        result
    }

    pub fn start_daemon(&self, opts: DaemonOptions<'_>) -> DaemonHandle {
        let sock = opts.socket.unwrap_or(&self.default_socket).to_path_buf();
        let mut cmd = Command::new(&self.binary);
        if let Some(cfg) = opts.config {
            cmd.arg("--config").arg(cfg);
        }
        cmd.arg("--socket").arg(&sock);
        if opts.headless {
            cmd.arg("--headless");
        }
        cmd.args(opts.extra_args);
        let env_vars = if opts.inherit_env {
            if let Some(extra) = opts.env_overrides {
                cmd.envs(extra.iter().copied());
            }
            None
        } else {
            let vars = self.build_env(opts.env_overrides);
            cmd.env_clear();
            cmd.envs(vars.iter().map(|(k, v)| (k, v)));
            Some(vars)
        };
        process::configure_daemon_command(&mut cmd);

        let seq = self.daemon_counter.fetch_add(1, Ordering::Relaxed) + 1;
        let stdout_path = self.root.join(format!("daemon_{seq}.stdout.log"));
        let stderr_path = self.root.join(format!("daemon_{seq}.stderr.log"));
        let stdout_fh = File::create(&stdout_path)
            .unwrap_or_else(|err| panic!("failed to create {}: {err}", stdout_path.display()));
        let stderr_fh = File::create(&stderr_path)
            .unwrap_or_else(|err| panic!("failed to create {}: {err}", stderr_path.display()));
        cmd.stdout(Stdio::from(stdout_fh))
            .stderr(Stdio::from(stderr_fh));

        let child = cmd.spawn().unwrap_or_else(|err| {
            panic!("failed to spawn {}: {err}", self.binary.display());
        });
        let handle = DaemonHandle {
            inner: Arc::new(Mutex::new(DaemonInner {
                binary: self.binary.clone(),
                env_vars,
                child,
                socket_path: sock.clone(),
                stdout_path,
                stderr_path,
                stopped: false,
            })),
        };
        self.daemons
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(handle.clone());
        if opts.wait_ready {
            self.wait_daemon_ready(
                &handle,
                &sock,
                opts.ready_timeout.unwrap_or(Duration::from_secs(6)),
            );
        }
        handle
    }

    fn wait_daemon_ready(&self, handle: &DaemonHandle, sock: &Path, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = handle.poll() {
                panic!(
                    "Daemon exited prematurely with {status} on {}\n--- daemon stdout ---\n{}\n--- daemon stderr ---\n{}",
                    sock.display(),
                    handle.read_stdout(),
                    handle.read_stderr()
                );
            }
            let res = self.run_cli_timeout(
                &["--status", "--json"],
                Some(sock),
                None,
                Duration::from_secs(2),
            );
            let last_err = if res.code == Some(0) {
                match serde_json::from_str::<serde_json::Value>(&res.stdout) {
                    Ok(val) if val.is_object() => return,
                    Ok(_) => format!("Expected JSON object, got {:?}", res.stdout),
                    Err(err) => format!("Invalid JSON: {err}; stdout={:?}", res.stdout),
                }
            } else {
                format!("rc={:?}; stderr={:?}", res.code, res.stderr.trim())
            };
            if Instant::now() >= deadline {
                let stdout = handle.read_stdout();
                let stderr = handle.read_stderr();
                handle.stop(Duration::from_millis(1500));
                panic!(
                    "Daemon did not become ready within {:.1}s on {} ({last_err})\n--- daemon stdout ---\n{stdout}\n--- daemon stderr ---\n{stderr}",
                    timeout.as_secs_f64(),
                    sock.display()
                );
            }
            thread::sleep(Duration::from_millis(60));
        }
    }

    fn try_status_json(&self, socket: Option<&Path>) -> Result<serde_json::Value, String> {
        let sock = socket.unwrap_or(&self.default_socket);
        let res = self.run_cli_timeout(
            &["--status", "--json"],
            Some(sock),
            None,
            Duration::from_secs(3),
        );
        if res.code != Some(0) {
            return Err(format!("rc={:?}; stderr={:?}", res.code, res.stderr.trim()));
        }
        serde_json::from_str::<serde_json::Value>(&res.stdout)
            .ok()
            .filter(serde_json::Value::is_object)
            .ok_or_else(|| format!("Expected JSON object, got {:?}", res.stdout))
    }

    #[must_use]
    pub fn status_json(&self, socket: Option<&Path>) -> serde_json::Value {
        self.try_status_json(socket).unwrap_or_else(|err| {
            panic!(
                "--status --json failed: {err}\n{}",
                self.format_diagnostics()
            )
        })
    }

    pub fn assert_status_schema(
        &self,
        data: &serde_json::Value,
        expect_enabled: Option<bool>,
    ) -> String {
        let obj = data
            .as_object()
            .unwrap_or_else(|| panic!("Status must be JSON object: {data}"));
        let missing: Vec<&str> = REQUIRED_STATUS_KEYS
            .iter()
            .copied()
            .filter(|k| !obj.contains_key(*k))
            .collect();
        assert!(
            missing.is_empty(),
            "Missing keys in --status --json: {missing:?}; got {data}"
        );
        let raw_state = obj["state"]
            .as_str()
            .unwrap_or_else(|| panic!("state must be string: {data}"));
        let norm = normalize_state(raw_state);
        assert!(
            VALID_STATES.contains(&norm.as_str()),
            "Unknown state {raw_state:?} (norm={norm:?})"
        );
        let enabled = obj["enabled"]
            .as_bool()
            .unwrap_or_else(|| panic!("enabled must be bool: {data}"));
        if let Some(expected) = expect_enabled {
            assert_eq!(enabled, expected, "Expected enabled={expected}, got {data}");
        }
        let nbt = &obj["next_break_type"];
        assert!(
            nbt.is_null() || matches!(nbt.as_str(), Some("short" | "long")),
            "Invalid next_break_type: {nbt}"
        );
        let nbn = &obj["next_break_name"];
        assert!(
            nbn.is_null() || nbn.is_string(),
            "Invalid next_break_name: {nbn}"
        );
        let secs = &obj["seconds_until_next_break"];
        assert!(
            secs.is_null() || secs.as_u64().is_some(),
            "Invalid seconds_until_next_break: {secs}"
        );
        let skips = &obj["consecutive_skips"];
        assert!(
            skips.as_u64().is_some(),
            "Invalid consecutive_skips: {skips}"
        );
        norm
    }

    pub fn wait_for_state(
        &self,
        targets: &[&str],
        socket: Option<&Path>,
        timeout: Duration,
        interval: Duration,
    ) -> serde_json::Value {
        let normalized_targets: BTreeSet<String> =
            targets.iter().map(|s| normalize_state(s)).collect();
        let desc = format!("state in {normalized_targets:?}");
        // The daemon may drop one IPC connection while it changes state, so a failed
        // poll is retried until the deadline instead of failing the test.
        wait_until(timeout, interval, &desc, || {
            let st = self.try_status_json(socket)?;
            let norm = st["state"]
                .as_str()
                .map(normalize_state)
                .unwrap_or_default();
            if normalized_targets.contains(&norm) {
                Ok(Some(st))
            } else {
                Ok(None)
            }
        })
    }

    #[must_use]
    pub fn format_diagnostics(&self) -> String {
        let mut parts = Vec::new();
        let recent = self
            .last_commands
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if !recent.is_empty() {
            parts.push("Recent CLI commands:".to_owned());
            for r in recent.iter().rev().take(5).rev() {
                parts.push(format!(
                    "  cmd={:?} rc={:?} stdout={:?} stderr={:?}",
                    r.args,
                    r.code,
                    r.stdout.trim(),
                    r.stderr.trim()
                ));
            }
        }
        let daemons = self
            .daemons
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for (idx, d) in daemons.iter().enumerate() {
            parts.push(format!(
                "Daemon #{} (pid={}, poll={:?}):",
                idx + 1,
                d.pid(),
                d.poll()
            ));
            let out = d.read_stdout();
            let err = d.read_stderr();
            if !out.trim().is_empty() {
                let tail: String = out
                    .chars()
                    .rev()
                    .take(800)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                parts.push(format!("  stdout: {tail}"));
            }
            if !err.trim().is_empty() {
                let tail: String = err
                    .chars()
                    .rev()
                    .take(800)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                parts.push(format!("  stderr: {tail}"));
            }
        }
        parts.join("\n")
    }
}

impl Drop for SyeTestEnv {
    fn drop(&mut self) {
        let daemons = {
            let mut guard = self.daemons.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *guard)
        };
        for handle in daemons.into_iter().rev() {
            handle.stop(Duration::from_secs(2));
        }

        if !self.keep_tmp {
            let sockets = {
                let mut guard = self.sockets.lock().unwrap_or_else(PoisonError::into_inner);
                std::mem::take(&mut *guard)
            };
            for sock in sockets {
                unlink_socket(&sock);
            }
            let _ = fs::remove_dir_all(&self.root);
            let _ = fs::remove_dir(&self.run_dir);
            let _ = fs::remove_dir(e2e_tmp_base());
        }
    }
}

fn run_cli_raw(
    binary: &Path,
    env_vars: Option<&[(String, String)]>,
    args: &[&str],
    socket: Option<&Path>,
    config: Option<&Path>,
    timeout: Duration,
) -> CommandResult {
    try_run_cli_raw(binary, env_vars, args, socket, config, timeout).unwrap_or_else(|rendered| {
        panic!(
            "CLI command timed out after {:.1}s: {rendered:?}",
            timeout.as_secs_f64()
        )
    })
}

// Teardown runs inside `Drop`, where a panic during unwinding aborts the test binary,
// so the timeout is returned instead of panicking.
fn try_run_cli_raw(
    binary: &Path,
    env_vars: Option<&[(String, String)]>,
    args: &[&str],
    socket: Option<&Path>,
    config: Option<&Path>,
    timeout: Duration,
) -> Result<CommandResult, Vec<String>> {
    let mut cmd = Command::new(binary);
    let mut rendered_args = vec![binary.to_string_lossy().into_owned()];
    if let Some(cfg) = config {
        cmd.arg("--config").arg(cfg);
        rendered_args.push("--config".to_owned());
        rendered_args.push(cfg.to_string_lossy().into_owned());
    }
    if let Some(sock) = socket {
        cmd.arg("--socket").arg(sock);
        rendered_args.push("--socket".to_owned());
        rendered_args.push(sock.to_string_lossy().into_owned());
    }
    for arg in args {
        cmd.arg(arg);
        rendered_args.push((*arg).to_owned());
    }
    if let Some(vars) = env_vars {
        cmd.env_clear();
        cmd.envs(vars.iter().map(|(k, v)| (k, v)));
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let start = Instant::now();
    let Ok(mut child) = cmd.spawn() else {
        return Err(rendered_args);
    };
    let (Some(mut stdout_pipe), Some(mut stderr_pipe)) = (child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(rendered_args);
    };

    let out_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });
    let err_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    let Some(status) = process::wait_timeout(&mut child, timeout) else {
        let _ = child.kill();
        let _ = child.wait();
        let _ = out_thread.join();
        let _ = err_thread.join();
        return Err(rendered_args);
    };
    let duration = start.elapsed();
    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();

    Ok(CommandResult {
        args: rendered_args,
        code: status.code(),
        stdout,
        stderr,
        duration,
    })
}

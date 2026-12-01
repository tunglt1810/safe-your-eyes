use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use sye_e2e::{DaemonOptions, SyeTestEnv, desktop, process};

#[cfg(any(target_os = "linux", windows))]
const SETTINGS_TITLE: &str = "Safe Your Eyes — Settings";

struct ChildGuard {
    child: Child,
}

impl ChildGuard {
    fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn read_log(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

#[test]
fn test_gui_smoke_01_settings_window() {
    let env = SyeTestEnv::new("test_gui_smoke_01_settings_window");
    let cfg = env.config_path("config.toml");
    let sock = env.default_socket.clone();
    let log_path = env.root.join("settings.stderr.log");
    let log_fh = File::create(&log_path)
        .unwrap_or_else(|err| panic!("failed to create {}: {err}", log_path.display()));

    let mut cmd = Command::new(&env.binary);
    cmd.arg("--internal-settings")
        .arg("--config")
        .arg(&cfg)
        .arg("--socket")
        .arg(&sock)
        .stdout(Stdio::null())
        .stderr(Stdio::from(log_fh));
    let mut guard = ChildGuard {
        child: cmd
            .spawn()
            .unwrap_or_else(|err| panic!("failed to spawn settings: {err}")),
    };

    let wins = desktop::wait_for_windows(guard.pid(), 1, 400, 300, Duration::from_secs(20));
    eprintln!("PASS settings window visible: {wins:?}");

    if cfg!(any(target_os = "linux", windows)) {
        desktop::close_window(wins[0].handle);
        let status = process::wait_timeout(&mut guard.child, Duration::from_secs(10))
            .unwrap_or_else(|| {
                panic!("Settings did not exit after close: {}", read_log(&log_path))
            });
        assert_eq!(
            status.code(),
            Some(0),
            "Settings exited with {status}: {}",
            read_log(&log_path)
        );
    } else {
        process::send_sigterm(&mut guard.child);
        let _ = process::wait_timeout(&mut guard.child, Duration::from_secs(10));
    }
}

#[test]
fn test_gui_smoke_02_overlay_windows() {
    let env = SyeTestEnv::new("test_gui_smoke_02_overlay_windows");
    let expected_displays = desktop::active_display_count();
    let payload = serde_json::json!({
        "break_type": "short",
        "title": "GUI Smoke Overlay Check",
        "duration_secs": 8,
        "strict_break": false,
        "allow_postpone": true,
        "postpone_duration_secs": 60,
        "shortcut_disable_secs": 0,
        "fade_in_ms": 0,
        "status_note": null
    })
    .to_string();

    let log_path = env.root.join("overlay.stderr.log");
    let log_fh = File::create(&log_path)
        .unwrap_or_else(|err| panic!("failed to create {}: {err}", log_path.display()));

    let mut cmd = Command::new(&env.binary);
    cmd.args(["--internal-overlay", &payload])
        .stdout(Stdio::piped())
        .stderr(Stdio::from(log_fh));
    let mut guard = ChildGuard {
        child: cmd
            .spawn()
            .unwrap_or_else(|err| panic!("failed to spawn overlay: {err}")),
    };
    let stdout = guard
        .child
        .stdout
        .take()
        .unwrap_or_else(|| panic!("missing overlay stdout"));

    let events: Arc<Mutex<Vec<serde_json::Value>>> = Arc::default();
    let raw_lines: Arc<Mutex<Vec<String>>> = Arc::default();

    // The reader is detached, not scoped: a scope would join it on panic and wait for the
    // overlay to close stdout, while `ChildGuard` can only kill the overlay after the scope.
    let reader = {
        let events = Arc::clone(&events);
        let raw_lines = Arc::clone(&raw_lines);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let text = line.trim().to_owned();
                if text.is_empty() {
                    continue;
                }
                raw_lines
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(text.clone());
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
                    && val.is_object()
                {
                    events
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(val);
                }
            }
        })
    };

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut saw_shown = false;
    while Instant::now() < deadline {
        if events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|e| e["kind"].as_str() == Some("shown"))
        {
            saw_shown = true;
            break;
        }
        if let Ok(Some(status)) = guard.child.try_wait() {
            let _ = reader.join();
            panic!(
                "Overlay exited early ({status}) before shown event; stdout={:?} stderr={}",
                raw_lines.lock().unwrap_or_else(PoisonError::into_inner),
                read_log(&log_path)
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        saw_shown,
        "Overlay never emitted shown event; stdout={:?}",
        raw_lines.lock().unwrap_or_else(PoisonError::into_inner)
    );

    let wins = desktop::wait_for_windows(
        guard.pid(),
        expected_displays,
        400,
        300,
        Duration::from_secs(10),
    );
    eprintln!(
        "PASS overlay windows visible ({}/{expected_displays} display(s)): {wins:?}",
        wins.len()
    );

    let status = process::wait_timeout(&mut guard.child, Duration::from_secs(15))
        .unwrap_or_else(|| panic!("Overlay did not exit within 15s: {}", read_log(&log_path)));
    let _ = reader.join();
    assert_eq!(
        status.code(),
        Some(0),
        "Overlay exited with {status}: {}",
        read_log(&log_path)
    );
    let all_events = events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert!(
        all_events
            .iter()
            .any(|e| e["kind"].as_str() == Some("completed")),
        "Expected completed overlay outcome, got stdout={:?}",
        raw_lines.lock().unwrap_or_else(PoisonError::into_inner)
    );
    eprintln!("PASS overlay completed cleanly: {all_events:?}");
}

#[cfg(target_os = "macos")]
#[test]
fn test_gui_smoke_03_macos_daemon_terminate() {
    let env = SyeTestEnv::new("test_gui_smoke_03_macos_daemon_terminate");
    let cfg = env.write_config(
        "config.toml",
        "autostart = false\n\
         check_for_updates = false\n\
         persist_state = true\n\n\
         [smart_pause]\n\
         enabled = false\n",
    );
    let session = env.root.join("session.toml");
    let sock = env.default_socket.clone();
    let daemon = env.start_daemon(DaemonOptions {
        config: Some(&cfg),
        socket: Some(&sock),
        headless: false,
        extra_args: &["--background"],
        ready_timeout: Some(Duration::from_secs(15)),
        wait_ready: true,
        inherit_env: true,
        env_overrides: None,
    });

    let _ = fs::remove_file(&session);
    desktop::macos_request_quit(daemon.pid());

    let status = daemon.wait(Duration::from_secs(5));
    assert_eq!(
        status.code(),
        Some(0),
        "Daemon exited with {status} on macOS terminate request: {}",
        daemon.read_stderr()
    );
    assert!(
        session.is_file(),
        "Daemon did not persist session state on macOS terminate: {}",
        daemon.read_stderr()
    );
    assert!(
        fs::symlink_metadata(&sock).is_err(),
        "Daemon left stale IPC socket behind on macOS terminate: {}",
        sock.display()
    );
    eprintln!("PASS macOS NSRunningApplication.terminate exits daemon cleanly");
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn test_gui_smoke_03_daemon_survives_settings_close() {
    let env = SyeTestEnv::new("test_gui_smoke_03_daemon_survives_settings_close");
    let cfg = env.write_config(
        "config.toml",
        "autostart = false\n\n[smart_pause]\nenabled = false\n",
    );
    let daemon = env.start_daemon(DaemonOptions {
        config: Some(&cfg),
        socket: Some(&env.default_socket),
        headless: false,
        extra_args: &[],
        ready_timeout: Some(Duration::from_secs(20)),
        wait_ready: true,
        inherit_env: true,
        env_overrides: None,
    });

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut wins = Vec::new();
    while Instant::now() < deadline && wins.is_empty() {
        assert!(
            daemon.poll().is_none(),
            "Daemon exited early: {}",
            daemon.read_stderr()
        );
        wins = desktop::windows_titled(SETTINGS_TITLE);
        if wins.is_empty() {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    assert!(
        !wins.is_empty(),
        "Daemon never opened the startup Settings window"
    );

    // Wait until countdown drops <= 895s so a restart on close cannot be masked by the 1s wait.
    let mut before = serde_json::Value::Null;
    let tick_deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < tick_deadline {
        before = env.status_json(None);
        if before["state"].as_str() == Some("waiting")
            && before["seconds_until_next_break"]
                .as_u64()
                .is_some_and(|s| s <= 895)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let before_secs = before["seconds_until_next_break"].as_u64().unwrap_or(999);
    assert!(
        before["state"].as_str() == Some("waiting") && before_secs <= 895,
        "Expected waiting countdown <= 895s before closing Settings, got {before}"
    );

    desktop::close_window(wins[0].handle);
    let close_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < close_deadline && !desktop::windows_titled(SETTINGS_TITLE).is_empty() {
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(
        desktop::windows_titled(SETTINGS_TITLE).is_empty(),
        "Settings window did not close"
    );
    std::thread::sleep(Duration::from_secs(1));

    assert!(
        daemon.poll().is_none(),
        "Closing Settings stopped the daemon: {}",
        daemon.read_stderr()
    );
    let after = env.status_json(None);
    let after_secs = after["seconds_until_next_break"].as_u64().unwrap_or(999);
    assert!(
        after["state"].as_str() == Some("waiting") && after_secs < before_secs,
        "Closing Settings changed the countdown: before={before} after={after}"
    );
    eprintln!("PASS daemon survives Settings close, countdown kept: {before} -> {after}");
}

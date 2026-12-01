use std::fs;
use std::time::Duration;

use sye_e2e::{DaemonOptions, SyeTestEnv, normalize_state};

const CONFLICT_ERR: &str = "Cannot combine -b/--short-break with -l/--long-break";
const NOT_RUNNING_ERR: &str = "Safe Your Eyes is not running";

// ---------------------------------------------------------------------------
// Area 2A: CLI Argument & Flag Boundary Cases (6 tests)
// ---------------------------------------------------------------------------

#[test]
fn test_t2_cli_01_conflicting_short_and_long_break_flags() {
    let env = SyeTestEnv::new("test_t2_cli_01_conflicting_short_and_long_break_flags");
    let res = env.run_cli(&["-b", "-l"], Some(&env.default_socket), None);
    assert_eq!(
        res.exit_code(),
        1,
        "Expected rc=1 without daemon, got {:?}",
        res.code
    );
    assert!(
        res.stderr.contains(CONFLICT_ERR),
        "Missing conflict msg in stderr: {:?}",
        res.stderr
    );

    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    let res2 = env.run_cli(&["-b", "-l"], Some(&env.default_socket), None);
    assert_eq!(
        res2.exit_code(),
        1,
        "Expected rc=1 with daemon, got {:?}",
        res2.code
    );
    assert!(
        res2.stderr.contains(CONFLICT_ERR),
        "Missing conflict msg in stderr: {:?}",
        res2.stderr
    );
}

#[test]
fn test_t2_cli_02_conflicting_long_and_mixed_break_flags() {
    let env = SyeTestEnv::new("test_t2_cli_02_conflicting_long_and_mixed_break_flags");
    for flags in [
        ["--short-break", "--long-break"],
        ["-b", "--long-break"],
        ["--short-break", "-l"],
    ] {
        let res = env.run_cli(&flags, Some(&env.default_socket), None);
        assert_eq!(
            res.exit_code(),
            1,
            "{flags:?} expected rc=1, got {:?}",
            res.code
        );
        assert!(
            res.stderr.contains(CONFLICT_ERR),
            "{flags:?} stderr={:?}",
            res.stderr
        );
    }
}

#[test]
fn test_t2_cli_03_unknown_cli_flag() {
    let env = SyeTestEnv::new("test_t2_cli_03_unknown_cli_flag");
    let res = env.run_cli(&["--definitely-invalid-flag"], None, None);
    assert_ne!(
        res.exit_code(),
        0,
        "Expected non-zero exit for unknown flag"
    );
    assert!(
        !res.stderr.trim().is_empty(),
        "Expected error message on stderr"
    );
}

#[test]
fn test_t2_cli_04_invalid_disable_argument() {
    let env = SyeTestEnv::new("test_t2_cli_04_invalid_disable_argument");
    for bad_arg in ["notanumber", "-5"] {
        let res = env.run_cli(&["--disable", bad_arg], Some(&env.default_socket), None);
        assert_ne!(
            res.exit_code(),
            0,
            "--disable {bad_arg} should exit non-zero"
        );
        assert!(
            !res.stderr.trim().is_empty(),
            "--disable {bad_arg} should write stderr"
        );
    }
}

#[test]
fn test_t2_cli_05_validate_config_missing_file() {
    let env = SyeTestEnv::new("test_t2_cli_05_validate_config_missing_file");
    let missing = env.config_path("does_not_exist.toml");
    let res = env.run_cli(&["--validate-config"], None, Some(&missing));
    assert_eq!(
        res.exit_code(),
        1,
        "Expected rc=1 for missing file, got {:?}",
        res.code
    );
    assert!(
        !res.stderr.trim().is_empty(),
        "Expected error message on stderr"
    );
}

#[test]
fn test_t2_cli_06_validate_config_malformed_toml() {
    let env = SyeTestEnv::new("test_t2_cli_06_validate_config_malformed_toml");
    let bad = env.write_config("bad.toml", "short_break_interval_secs = [broken\n");
    let res = env.run_cli(&["--validate-config"], None, Some(&bad));
    assert_eq!(
        res.exit_code(),
        1,
        "Expected rc=1 for malformed TOML, got {:?}",
        res.code
    );
    assert!(
        !res.stderr.trim().is_empty(),
        "Expected error message on stderr"
    );
}

// ---------------------------------------------------------------------------
// Area 2B: Config Validation & Fallback Corner Cases (6 tests)
// ---------------------------------------------------------------------------

#[test]
fn test_t2_cfg_01_zero_interval_rejected() {
    let env = SyeTestEnv::new("test_t2_cfg_01_zero_interval_rejected");
    for field in ["short_break_interval_secs", "long_break_interval_secs"] {
        let cfg = env.write_profile_config_named(
            &format!("{field} = 0\n"),
            &format!("zero_{field}.toml"),
            true,
        );
        let res = env.run_cli(&["--validate-config"], None, Some(&cfg));
        assert_eq!(
            res.exit_code(),
            1,
            "{field}=0 should exit 1, got {:?}",
            res.code
        );
        assert!(
            !res.stderr.trim().is_empty(),
            "{field}=0 should write stderr"
        );
    }
}

#[test]
fn test_t2_cfg_02_zero_duration_rejected() {
    let env = SyeTestEnv::new("test_t2_cfg_02_zero_duration_rejected");
    for field in ["short_break_duration_secs", "long_break_duration_secs"] {
        let cfg = env.write_profile_config_named(
            &format!("{field} = 0\n"),
            &format!("zero_{field}.toml"),
            true,
        );
        let res = env.run_cli(&["--validate-config"], None, Some(&cfg));
        assert_eq!(
            res.exit_code(),
            1,
            "{field}=0 should exit 1, got {:?}",
            res.code
        );
        assert!(
            !res.stderr.trim().is_empty(),
            "{field}=0 should write stderr"
        );
    }
}

#[test]
fn test_t2_cfg_03_negative_intervals_rejected() {
    let env = SyeTestEnv::new("test_t2_cfg_03_negative_intervals_rejected");
    for (field, bad_val) in [
        ("short_break_interval_secs", -10),
        ("long_break_interval_secs", -5),
    ] {
        let neg_cfg = env.write_profile_config_named(
            &format!("{field} = {bad_val}\n"),
            &format!("neg_{field}.toml"),
            true,
        );
        let res_neg = env.run_cli(&["--validate-config"], None, Some(&neg_cfg));
        assert_eq!(
            res_neg.exit_code(),
            1,
            "{field}={bad_val} rc={:?}",
            res_neg.code
        );
        assert!(
            !res_neg.stderr.trim().is_empty(),
            "{field}={bad_val} should write stderr"
        );
    }
}

#[test]
fn test_t2_cfg_04_pre_break_warning_ge_short_interval_rejected() {
    let env = SyeTestEnv::new("test_t2_cfg_04_pre_break_warning_ge_short_interval_rejected");
    let cfg = env.write_profile_config_named(
        "short_break_interval_secs = 5\npre_break_warning_secs = 10\n",
        "bad_prebreak.toml",
        true,
    );
    let res = env.run_cli(&["--validate-config"], None, Some(&cfg));
    assert_eq!(
        res.exit_code(),
        1,
        "pre_break >= short_interval should exit 1, got {:?}",
        res.code
    );
    assert!(!res.stderr.trim().is_empty());
}

#[test]
fn test_t2_cfg_05_corrupted_toml_fallback_on_daemon_startup() {
    let env = SyeTestEnv::new("test_t2_cfg_05_corrupted_toml_fallback_on_daemon_startup");
    let bad = env.write_config("corrupt.toml", "short_break_interval_secs = [[[corrupt\n");
    let daemon = env.start_daemon(DaemonOptions::headless(&bad));
    assert!(daemon.poll().is_none(), "Daemon exited on corrupted config");
    assert!(!daemon.read_stderr().contains("panicked at"));
    let st = env.status_json(None);
    env.assert_status_schema(&st, Some(true));
}

#[test]
fn test_t2_cfg_06_missing_config_fallback_on_daemon_startup() {
    let env = SyeTestEnv::new("test_t2_cfg_06_missing_config_fallback_on_daemon_startup");
    let missing = env.config_path("missing_startup.toml");
    let daemon = env.start_daemon(DaemonOptions::headless(&missing));
    assert!(daemon.poll().is_none());
    let st = env.status_json(None);
    env.assert_status_schema(&st, Some(true));
}

// ---------------------------------------------------------------------------
// Area 2C: Daemon-Not-Running & Stale Socket Recovery (6 tests)
// ---------------------------------------------------------------------------

#[test]
fn test_t2_ipc_01_status_when_not_running() {
    let env = SyeTestEnv::new("test_t2_ipc_01_status_when_not_running");
    let unused = env.alloc_socket();
    for args in [&["--status"][..], &["--status", "--json"][..]] {
        let res = env.run_cli(args, Some(&unused), None);
        assert_eq!(
            res.exit_code(),
            1,
            "{args:?} expected rc=1, got {:?}",
            res.code
        );
        assert!(
            res.stderr.contains(NOT_RUNNING_ERR),
            "{args:?} stderr={:?}",
            res.stderr
        );
    }
}

#[test]
fn test_t2_ipc_02_enable_disable_when_not_running() {
    let env = SyeTestEnv::new("test_t2_ipc_02_enable_disable_when_not_running");
    let unused = env.alloc_socket();
    for args in [&["-e"][..], &["-d"][..], &["-d", "5"][..]] {
        let res = env.run_cli(args, Some(&unused), None);
        assert_eq!(
            res.exit_code(),
            1,
            "{args:?} expected rc=1, got {:?}",
            res.code
        );
        assert!(
            !res.stderr.trim().is_empty(),
            "{args:?} expected non-empty stderr, got {:?}",
            res.stderr
        );
    }
}

#[test]
fn test_t2_ipc_03_manual_break_flags_when_not_running() {
    let env = SyeTestEnv::new("test_t2_ipc_03_manual_break_flags_when_not_running");
    let unused = env.alloc_socket();
    for args in [["-t"], ["-b"], ["-l"]] {
        let res = env.run_cli(&args, Some(&unused), None);
        assert_eq!(
            res.exit_code(),
            1,
            "{args:?} expected rc=1, got {:?}",
            res.code
        );
        assert!(
            !res.stderr.trim().is_empty(),
            "{args:?} expected non-empty stderr, got {:?}",
            res.stderr
        );
    }
}

#[test]
fn test_t2_ipc_04_quit_when_not_running() {
    let env = SyeTestEnv::new("test_t2_ipc_04_quit_when_not_running");
    let unused = env.alloc_socket();
    for args in [["-q"], ["--quit"]] {
        let res = env.run_cli(&args, Some(&unused), None);
        assert_eq!(
            res.exit_code(),
            1,
            "{args:?} expected rc=1, got {:?}",
            res.code
        );
        assert!(
            !res.stderr.trim().is_empty(),
            "{args:?} expected non-empty stderr, got {:?}",
            res.stderr
        );
    }
}

#[test]
fn test_t2_ipc_05_stale_socket_recovery_after_sigkill() {
    let env = SyeTestEnv::new("test_t2_ipc_05_stale_socket_recovery_after_sigkill");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let d1 = env.start_daemon(DaemonOptions::headless(&cfg));
    d1.kill();
    let _ = d1.wait(Duration::from_secs(5));

    let d2 = env.start_daemon(DaemonOptions {
        socket: Some(&env.default_socket),
        ..DaemonOptions::headless(&cfg)
    });
    assert!(d2.poll().is_none());
    let st = env.status_json(None);
    env.assert_status_schema(&st, Some(true));
}

#[test]
fn test_t2_ipc_06_preexisting_dead_uds_file_recovery() {
    if cfg!(windows) {
        return;
    }
    let env = SyeTestEnv::new("test_t2_ipc_06_preexisting_dead_uds_file_recovery");
    let sock_path = env.alloc_socket();
    #[cfg(unix)]
    {
        let listener = std::os::unix::net::UnixListener::bind(&sock_path)
            .unwrap_or_else(|err| panic!("failed to bind dead UDS {}: {err}", sock_path.display()));
        drop(listener);
    }
    assert!(
        fs::symlink_metadata(&sock_path).is_ok(),
        "Pre-existing dead socket file was not created"
    );

    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let daemon = env.start_daemon(DaemonOptions {
        socket: Some(&sock_path),
        ..DaemonOptions::headless(&cfg)
    });
    assert!(daemon.poll().is_none());
    let st = env.status_json(Some(&sock_path));
    env.assert_status_schema(&st, Some(true));
}

// ---------------------------------------------------------------------------
// Area 2D: Scheduler & Empty/Extreme Break Config Edge Cases (6 tests)
// ---------------------------------------------------------------------------

#[test]
fn test_t2_sch_01_empty_breaks_lists_no_panic() {
    let env = SyeTestEnv::new("test_t2_sch_01_empty_breaks_lists_no_panic");
    let cfg = env.write_profile_config(
        "short_breaks = []\n\
         long_breaks = []\n\
         short_break_interval_secs = 5\n\
         pre_break_warning_secs = 0\n",
    );
    let daemon = env.start_daemon(DaemonOptions {
        wait_ready: false,
        ..DaemonOptions::headless(&cfg)
    });
    std::thread::sleep(Duration::from_millis(500));
    let status = daemon.poll();
    let stderr = daemon.read_stderr();
    assert!(
        !stderr.contains("panicked at"),
        "Daemon panicked on empty breaks: {stderr:?}"
    );
    if let Some(exit) = status {
        assert!(
            exit.code().is_some(),
            "Daemon crashed with signal ({exit}): {stderr:?}"
        );
    } else {
        let st = env.status_json(None);
        let norm = env.assert_status_schema(&st, None);
        assert!(
            st["next_break_type"].is_null() || norm == "stopped",
            "Unexpected active schedule with empty breaks: {st}"
        );
    }
}

#[test]
fn test_t2_sch_02_short_breaks_only() {
    let env = SyeTestEnv::new("test_t2_sch_02_short_breaks_only");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 2\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 10\n\
         long_break_duration_secs = 1\n\
         pre_break_warning_secs = 0\n\
         random_order = false\n\
         long_breaks = []\n\
         [[short_breaks]]\nname = \"OnlyShort1\"\n\
         [[short_breaks]]\nname = \"OnlyShort2\"\n",
    );
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    let st = env.status_json(None);
    assert_eq!(st["next_break_type"].as_str(), Some("short"));
    env.wait_for_state(
        &["break"],
        None,
        Duration::from_secs(5),
        Duration::from_millis(80),
    );
    let st_after = env.wait_for_state(
        &["waiting"],
        None,
        Duration::from_secs(5),
        Duration::from_millis(80),
    );
    assert_eq!(st_after["next_break_type"].as_str(), Some("short"));
    assert!(!daemon.read_stderr().contains("panicked at"));
}

#[test]
fn test_t2_sch_03_long_breaks_only() {
    let env = SyeTestEnv::new("test_t2_sch_03_long_breaks_only");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 2\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 4\n\
         long_break_duration_secs = 1\n\
         pre_break_warning_secs = 0\n\
         random_order = false\n\
         short_breaks = []\n\
         [[long_breaks]]\nname = \"OnlyLong1\"\n\
         [[long_breaks]]\nname = \"OnlyLong2\"\n",
    );
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    let st = env.status_json(None);
    assert_eq!(st["next_break_type"].as_str(), Some("long"));
    env.wait_for_state(
        &["break"],
        None,
        Duration::from_secs(7),
        Duration::from_millis(80),
    );
    let st_after = env.wait_for_state(
        &["waiting"],
        None,
        Duration::from_secs(5),
        Duration::from_millis(80),
    );
    assert_eq!(st_after["next_break_type"].as_str(), Some("long"));
    assert!(!daemon.read_stderr().contains("panicked at"));
}

#[test]
fn test_t2_sch_04_minimum_valid_intervals_rapid_cycles() {
    let env = SyeTestEnv::new("test_t2_sch_04_minimum_valid_intervals_rapid_cycles");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 2\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 60\n\
         long_break_duration_secs = 1\n\
         pre_break_warning_secs = 0\n\
         random_order = false\n\
         [[short_breaks]]\nname = \"Fast1\"\n\
         [[short_breaks]]\nname = \"Fast2\"\n",
    );
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    for _ in 0..2 {
        env.wait_for_state(
            &["break"],
            None,
            Duration::from_secs(5),
            Duration::from_millis(80),
        );
        env.wait_for_state(
            &["waiting"],
            None,
            Duration::from_secs(5),
            Duration::from_millis(80),
        );
    }
    assert!(daemon.poll().is_none());
}

#[test]
fn test_t2_sch_05_extreme_large_intervals() {
    let env = SyeTestEnv::new("test_t2_sch_05_extreme_large_intervals");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 86400\n\
         short_break_duration_secs = 15\n\
         long_break_interval_secs = 604800\n\
         long_break_duration_secs = 60\n\
         pre_break_warning_secs = 10\n",
    );
    assert_eq!(
        env.run_cli(&["--validate-config"], None, Some(&cfg))
            .exit_code(),
        0
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    let st = env.status_json(None);
    env.assert_status_schema(&st, Some(true));
    let secs = st["seconds_until_next_break"]
        .as_u64()
        .unwrap_or_else(|| panic!("Missing seconds_until_next_break: {st}"));
    assert!(
        (85_000..=86_400).contains(&secs),
        "Unexpected countdown: {secs}"
    );
}

#[test]
fn test_t2_sch_06_per_break_override_config() {
    let env = SyeTestEnv::new("test_t2_sch_06_per_break_override_config");
    let base = env.default_config_table();
    let sample_break = base
        .get("short_breaks")
        .and_then(toml::Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(toml::Value::as_table)
        .cloned()
        .unwrap_or_else(|| {
            let mut tbl = toml::Table::new();
            tbl.insert(
                "name".to_owned(),
                toml::Value::String("OverrideEx".to_owned()),
            );
            tbl
        });
    let mut custom_break = sample_break.clone();
    let name_key = if sample_break.contains_key("title") && !sample_break.contains_key("name") {
        "title"
    } else {
        "name"
    };
    custom_break.insert(
        name_key.to_owned(),
        toml::Value::String("Override Short".to_owned()),
    );
    let override_key =
        if sample_break.contains_key("duration") && !sample_break.contains_key("duration_secs") {
            "duration"
        } else {
            "duration_secs"
        };
    custom_break.insert(override_key.to_owned(), toml::Value::Integer(2));

    let mut overrides = toml::Table::new();
    overrides.insert(
        "short_break_interval_secs".to_owned(),
        toml::Value::Integer(30),
    );
    overrides.insert(
        "short_break_duration_secs".to_owned(),
        toml::Value::Integer(5),
    );
    overrides.insert(
        "short_breaks".to_owned(),
        toml::Value::Array(vec![toml::Value::Table(custom_break)]),
    );

    let cfg = env.write_profile_table(&overrides, "config.toml", true);
    let val = env.run_cli(&["--validate-config"], None, Some(&cfg));
    assert_eq!(
        val.exit_code(),
        0,
        "Per-break override rejected: stderr={:?}",
        val.stderr
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    let st = env.status_json(None);
    assert_eq!(st["next_break_name"].as_str(), Some("Override Short"));
}

// ---------------------------------------------------------------------------
// Area 2E: State Transitions & Rapid IPC Concurrency Edge Cases (6 tests)
// ---------------------------------------------------------------------------

#[test]
fn test_t2_con_01_rapid_sequential_ipc_toggle_storm() {
    let env = SyeTestEnv::new("test_t2_con_01_rapid_sequential_ipc_toggle_storm");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    for _ in 0..5 {
        assert_eq!(
            env.run_cli(&["--disable"], Some(&env.default_socket), None)
                .exit_code(),
            0
        );
        assert_eq!(
            env.run_cli(&["--enable"], Some(&env.default_socket), None)
                .exit_code(),
            0
        );
    }
    let st = env.status_json(None);
    let norm = env.assert_status_schema(&st, Some(true));
    assert_eq!(norm, "waiting");
}

#[test]
fn test_t2_con_02_idempotent_enable_and_disable() {
    let env = SyeTestEnv::new("test_t2_con_02_idempotent_enable_and_disable");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    for _ in 0..2 {
        assert_eq!(
            env.run_cli(&["--enable"], Some(&env.default_socket), None)
                .exit_code(),
            0
        );
        assert_eq!(env.status_json(None)["enabled"].as_bool(), Some(true));
    }

    for _ in 0..2 {
        assert_eq!(
            env.run_cli(&["--disable"], Some(&env.default_socket), None)
                .exit_code(),
            0
        );
        assert_eq!(env.status_json(None)["enabled"].as_bool(), Some(false));
    }
}

#[test]
fn test_t2_con_03_manual_break_while_disabled() {
    let env = SyeTestEnv::new("test_t2_con_03_manual_break_while_disabled");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    assert_eq!(
        env.run_cli(&["--disable"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );

    let _ = env.run_cli(&["--take-break"], Some(&env.default_socket), None);
    let _ = env.run_cli(&["-b"], Some(&env.default_socket), None);
    assert!(daemon.poll().is_none());
    assert!(!daemon.read_stderr().contains("panicked at"));

    assert_eq!(
        env.run_cli(&["--enable"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(env.status_json(None)["enabled"].as_bool(), Some(true));
}

#[test]
fn test_t2_con_04_manual_break_while_already_in_break() {
    let env = SyeTestEnv::new("test_t2_con_04_manual_break_while_already_in_break");
    let cfg =
        env.write_profile_config("short_break_interval_secs = 30\nshort_break_duration_secs = 2\n");
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    assert_eq!(
        env.run_cli(&["-b"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    env.wait_for_state(
        &["break"],
        None,
        Duration::from_secs(3),
        Duration::from_millis(80),
    );

    let _ = env.run_cli(&["-t"], Some(&env.default_socket), None);
    assert!(daemon.poll().is_none());
    env.wait_for_state(
        &["waiting"],
        None,
        Duration::from_secs(6),
        Duration::from_millis(100),
    );
    assert!(!daemon.read_stderr().contains("panicked at"));
}

#[test]
fn test_t2_con_05_concurrent_status_json_clients() {
    let env = SyeTestEnv::new("test_t2_con_05_concurrent_status_json_clients");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    let results: Vec<(i32, Option<serde_json::Value>)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..5)
            .map(|_| {
                s.spawn(|| {
                    let res = env.run_cli(&["--status", "--json"], Some(&env.default_socket), None);
                    let parsed = if res.exit_code() == 0 {
                        serde_json::from_str(&res.stdout).ok()
                    } else {
                        None
                    };
                    (res.exit_code(), parsed)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or((-1, None)))
            .collect()
    });

    for (rc, data) in results {
        assert_eq!(rc, 0, "Concurrent --status --json failed: rc={rc}");
        let val = data.unwrap_or_else(|| panic!("Expected JSON object"));
        env.assert_status_schema(&val, Some(true));
    }
}

#[test]
fn test_t2_con_06_override_timed_disable_with_indefinite_disable() {
    let env = SyeTestEnv::new("test_t2_con_06_override_timed_disable_with_indefinite_disable");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    assert_eq!(
        env.run_cli(&["--disable", "10"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(env.status_json(None)["enabled"].as_bool(), Some(false));

    assert_eq!(
        env.run_cli(&["--disable", "0"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(env.status_json(None)["enabled"].as_bool(), Some(false));

    assert_eq!(
        env.run_cli(&["--enable"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    let st = env.status_json(None);
    assert_eq!(st["enabled"].as_bool(), Some(true));
    assert_eq!(
        st["state"].as_str().map(normalize_state).as_deref(),
        Some("waiting")
    );
}

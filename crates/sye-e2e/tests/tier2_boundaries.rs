use std::time::Duration;

use sye_e2e::{DaemonOptions, SyeTestEnv};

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

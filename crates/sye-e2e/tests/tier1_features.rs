use std::time::{Duration, Instant};

use sye_e2e::{DaemonOptions, SyeTestEnv, parse_toml};

fn matches_version_contract(trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix("safe-your-eyes") else {
        return false;
    };
    let Some(first_ws) = rest.chars().next() else {
        return false;
    };
    if !first_ws.is_whitespace() {
        return false;
    }
    let ver = rest.trim_start();
    let mut parts = ver.split('.');
    let Some(major) = parts.next() else {
        return false;
    };
    let Some(minor) = parts.next() else {
        return false;
    };
    let Some(patch_rest) = parts.next() else {
        return false;
    };
    let patch_digits: String = patch_rest
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    !major.is_empty()
        && major.chars().all(|c| c.is_ascii_digit())
        && !minor.is_empty()
        && minor.chars().all(|c| c.is_ascii_digit())
        && !patch_digits.is_empty()
}

#[test]
fn test_t1_cli_01_version_flag() {
    let env = SyeTestEnv::new("test_t1_cli_01_version_flag");
    for flag in ["--version", "-V"] {
        let res = env.run_cli(&[flag], None, None);
        assert_eq!(
            res.exit_code(),
            0,
            "{flag} failed: rc={:?}, stderr={:?}",
            res.code,
            res.stderr
        );
        assert!(
            matches_version_contract(res.stdout.trim()),
            "{flag} stdout did not match version contract: {:?}",
            res.stdout
        );
        assert_eq!(
            res.stderr.trim(),
            "",
            "{flag} emitted unexpected stderr: {:?}",
            res.stderr
        );
    }
}

#[test]
fn test_t1_cli_03_validate_default_config() {
    let env = SyeTestEnv::new("test_t1_cli_03_validate_default_config");
    let printed = env.run_cli(&["--print-default-config"], None, None);
    assert_eq!(printed.exit_code(), 0);
    let cfg_path = env.write_config("default.toml", &printed.stdout);
    let res = env.run_cli(&["--validate-config"], None, Some(&cfg_path));
    assert_eq!(
        res.exit_code(),
        0,
        "Default config rejected: stderr={:?}",
        res.stderr
    );
}

#[test]
fn test_t1_dmn_05_multi_instance_isolation_via_socket() {
    let env = SyeTestEnv::new("test_t1_dmn_05_multi_instance_isolation_via_socket");
    let cfg_a = env.write_profile_config_named(
        "short_break_interval_secs = 30\n[[short_breaks]]\nname = \"Instance A\"\n",
        "a.toml",
        true,
    );
    let cfg_b = env.write_profile_config_named(
        "short_break_interval_secs = 30\n[[short_breaks]]\nname = \"Instance B\"\n",
        "b.toml",
        true,
    );
    let sock_a = env.alloc_socket();
    let sock_b = env.alloc_socket();
    let _da = env.start_daemon(DaemonOptions {
        socket: Some(&sock_a),
        ..DaemonOptions::headless(&cfg_a)
    });
    let _db = env.start_daemon(DaemonOptions {
        socket: Some(&sock_b),
        ..DaemonOptions::headless(&cfg_b)
    });

    let res = env.run_cli(&["--disable"], Some(&sock_a), None);
    assert_eq!(res.exit_code(), 0);

    let st_a = env.status_json(Some(&sock_a));
    let st_b = env.status_json(Some(&sock_b));
    assert_eq!(
        st_a["enabled"].as_bool(),
        Some(false),
        "Daemon A should be disabled: {st_a}"
    );
    assert_eq!(
        st_b["enabled"].as_bool(),
        Some(true),
        "Daemon B should remain enabled: {st_b}"
    );
    assert_eq!(st_b["next_break_name"].as_str(), Some("Instance B"));
}

#[test]
fn test_t1_insights_persists_across_restart_and_reports_in_status() {
    let env = SyeTestEnv::new("test_t1_insights_persists_across_restart_and_reports_in_status");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 30\n\
         short_break_duration_secs = 1\n",
    );
    let d1 = env.start_daemon(DaemonOptions::headless(&cfg));

    let st_init = env.status_json(None);
    env.assert_status_schema(&st_init, Some(true));
    assert_eq!(
        st_init["insights"]["today_completed"].as_u64(),
        Some(0),
        "Expected initial today_completed == 0, got {st_init}"
    );
    assert_eq!(
        st_init["insights"]["total_completed"].as_u64(),
        Some(0),
        "Expected initial total_completed == 0, got {st_init}"
    );

    let text_init = env.run_cli(&["--status"], Some(&env.default_socket), None);
    assert_eq!(
        text_init.exit_code(),
        0,
        "Initial --status failed: stderr={:?}",
        text_init.stderr
    );
    assert!(
        text_init
            .stdout
            .contains("| Today: 0 breaks (0s) | Total rest: 0m"),
        "Unexpected initial --status output: {:?}",
        text_init.stdout
    );

    let sb_res = env.run_cli(&["--short-break"], Some(&env.default_socket), None);
    assert_eq!(
        sb_res.exit_code(),
        0,
        "--short-break failed: stderr={:?}",
        sb_res.stderr
    );
    env.wait_for_state(
        &["break"],
        None,
        Duration::from_secs(3),
        Duration::from_millis(80),
    );
    env.wait_for_state(
        &["waiting"],
        None,
        Duration::from_secs(5),
        Duration::from_millis(80),
    );

    let st_after = env.status_json(None);
    env.assert_status_schema(&st_after, Some(true));
    assert_eq!(
        st_after["insights"]["today_completed"].as_u64(),
        Some(1),
        "Expected today_completed == 1, got {st_after}"
    );
    assert_eq!(
        st_after["insights"]["today_short_completed"].as_u64(),
        Some(1),
        "Expected today_short_completed == 1, got {st_after}"
    );
    assert!(
        st_after["insights"]["today_rest_secs"]
            .as_u64()
            .is_some_and(|secs| secs >= 1),
        "Expected today_rest_secs >= 1, got {st_after}"
    );
    assert_eq!(
        st_after["insights"]["total_completed"].as_u64(),
        Some(1),
        "Expected total_completed == 1, got {st_after}"
    );
    assert!(
        st_after["insights"]["total_rest_secs"]
            .as_u64()
            .is_some_and(|secs| secs >= 1),
        "Expected total_rest_secs >= 1, got {st_after}"
    );

    let text_after = env.run_cli(&["--status"], Some(&env.default_socket), None);
    assert_eq!(
        text_after.exit_code(),
        0,
        "Post-break --status failed: stderr={:?}",
        text_after.stderr
    );
    assert!(
        text_after.stdout.contains("| Today: 1 break ("),
        "Expected singular break summary in --status output: {:?}",
        text_after.stdout
    );
    assert!(
        text_after.stdout.contains("| Total rest: "),
        "Expected total rest summary in --status output: {:?}",
        text_after.stdout
    );

    let insights_path = cfg.with_file_name("insights.toml");
    assert!(
        insights_path.is_file(),
        "Expected insights.toml at {}",
        insights_path.display()
    );
    let raw_insights = std::fs::read_to_string(&insights_path);
    assert!(
        raw_insights.is_ok(),
        "Failed to read {}: {:?}",
        insights_path.display(),
        raw_insights.err()
    );
    if let Ok(text) = raw_insights {
        let parsed = parse_toml(&text);
        assert!(parsed.is_ok(), "Invalid insights.toml: {:?}", parsed.err());
        if let Ok(tbl) = parsed {
            assert_eq!(
                tbl.get("schema_version").and_then(toml::Value::as_integer),
                Some(1),
                "Expected insights.toml schema_version == 1, got {tbl:?}"
            );
        }
    }

    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(d1.wait(Duration::from_secs(5)).code(), Some(0));

    let d2 = env.start_daemon(DaemonOptions::headless(&cfg));
    assert!(d2.poll().is_none(), "Restarted daemon exited unexpectedly");
    let st_restarted = env.status_json(None);
    env.assert_status_schema(&st_restarted, Some(true));
    assert_eq!(
        st_restarted["insights"]["today_completed"].as_u64(),
        Some(1),
        "Expected persisted today_completed == 1 after restart, got {st_restarted}"
    );
    assert_eq!(
        st_restarted["insights"]["total_completed"].as_u64(),
        Some(1),
        "Expected persisted total_completed == 1 after restart, got {st_restarted}"
    );
}

#[test]
fn test_t1_man_01_manual_take_break_bypasses_prebreak() {
    let env = SyeTestEnv::new("test_t1_man_01_manual_take_break_bypasses_prebreak");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 600\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 3000\n\
         pre_break_warning_secs = 30\n",
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    let t0 = Instant::now();
    let res = env.run_cli(&["--take-break"], Some(&env.default_socket), None);
    assert_eq!(
        res.exit_code(),
        0,
        "--take-break failed: stderr={:?}",
        res.stderr
    );
    env.wait_for_state(
        &["break"],
        None,
        Duration::from_secs(2),
        Duration::from_millis(80),
    );
    assert!(
        t0.elapsed() < Duration::from_millis(2500),
        "Manual break did not bypass pre-break wait"
    );
    env.wait_for_state(
        &["waiting"],
        None,
        Duration::from_secs(5),
        Duration::from_millis(80),
    );
}

#[test]
fn test_t1_man_03_manual_long_break() {
    let env = SyeTestEnv::new("test_t1_man_03_manual_long_break");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 600\n\
         short_break_duration_secs = 10\n\
         long_break_interval_secs = 3000\n\
         long_break_duration_secs = 1\n\
         [[short_breaks]]\nname = \"ShortManual\"\n\
         [[long_breaks]]\nname = \"LongManual\"\n",
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    assert_eq!(
        env.status_json(None)["next_break_type"].as_str(),
        Some("short")
    );
    assert_eq!(
        env.run_cli(&["-l"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    env.wait_for_state(
        &["break"],
        None,
        Duration::from_millis(2500),
        Duration::from_millis(80),
    );
    let t_break = Instant::now();
    env.wait_for_state(
        &["waiting"],
        None,
        Duration::from_secs(5),
        Duration::from_millis(80),
    );
    let elapsed = t_break.elapsed().as_secs_f64();
    assert!(
        elapsed < 5.0,
        "Long break took {elapsed:.2}s (expected < 5.0s)"
    );
}

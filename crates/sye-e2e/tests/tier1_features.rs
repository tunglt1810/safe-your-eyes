use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use sye_e2e::{DaemonOptions, SyeTestEnv, normalize_state, parse_toml, wait_until};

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
fn test_t1_cli_02_print_default_config() {
    let env = SyeTestEnv::new("test_t1_cli_02_print_default_config");
    let res = env.run_cli(&["--print-default-config"], None, None);
    assert_eq!(
        res.exit_code(),
        0,
        "rc={:?}, stderr={:?}",
        res.code,
        res.stderr
    );
    let cfg = parse_toml(&res.stdout).unwrap_or_else(|e| panic!("{e}"));

    let expected_ints = [
        ("short_break_interval_secs", 900_i64),
        ("short_break_duration_secs", 15),
        ("long_break_interval_secs", 4500),
        ("long_break_duration_secs", 60),
        ("pre_break_warning_secs", 10),
        ("postpone_duration_secs", 300),
        ("shortcut_disable_secs", 2),
        ("fade_in_ms", 1500),
    ];
    for (key, expected) in expected_ints {
        let val = cfg
            .get(key)
            .and_then(toml::Value::as_integer)
            .unwrap_or_else(|| panic!("Missing or non-int default config key: {key}"));
        assert_eq!(val, expected, "Key {key}: expected {expected}, got {val}");
    }

    let expected_bools = [
        ("strict_break", false),
        ("allow_postpone", true),
        ("random_order", true),
        ("persist_state", false),
        ("autostart", true),
    ];
    for (key, expected) in expected_bools {
        let val = cfg
            .get(key)
            .and_then(toml::Value::as_bool)
            .unwrap_or_else(|| panic!("Missing or non-bool default config key: {key}"));
        assert_eq!(val, expected, "Key {key}: expected {expected}, got {val}");
    }

    for table in [
        "smart_pause",
        "do_not_disturb",
        "audible_alert",
        "limit_consecutive_skips",
    ] {
        assert!(
            cfg.get(table).and_then(toml::Value::as_table).is_some(),
            "Missing or invalid table [{table}]"
        );
    }

    let while_gaming = cfg
        .get("do_not_disturb")
        .and_then(toml::Value::as_table)
        .and_then(|t| t.get("while_gaming"))
        .and_then(toml::Value::as_bool);
    assert_eq!(
        while_gaming,
        Some(true),
        "Expected do_not_disturb.while_gaming=true, got {while_gaming:?}"
    );

    let while_in_meeting = cfg
        .get("do_not_disturb")
        .and_then(toml::Value::as_table)
        .and_then(|t| t.get("while_in_meeting"))
        .and_then(toml::Value::as_bool);
    assert_eq!(
        while_in_meeting,
        Some(true),
        "Expected do_not_disturb.while_in_meeting=true, got {while_in_meeting:?}"
    );

    let short_breaks = cfg
        .get("short_breaks")
        .and_then(toml::Value::as_array)
        .unwrap_or_else(|| panic!("Missing short_breaks array"));
    assert_eq!(
        short_breaks.len(),
        13,
        "Expected 13 default short_breaks, got {}",
        short_breaks.len()
    );
    let long_breaks = cfg
        .get("long_breaks")
        .and_then(toml::Value::as_array)
        .unwrap_or_else(|| panic!("Missing long_breaks array"));
    assert_eq!(
        long_breaks.len(),
        6,
        "Expected 6 default long_breaks, got {}",
        long_breaks.len()
    );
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
fn test_t1_cli_04_validate_custom_valid_config() {
    let env = SyeTestEnv::new("test_t1_cli_04_validate_custom_valid_config");
    let cfg_path = env.write_profile_config_named(
        "short_break_interval_secs = 5\n\
         short_break_duration_secs = 2\n\
         long_break_interval_secs = 20\n\
         long_break_duration_secs = 4\n\
         pre_break_warning_secs = 1\n\
         strict_break = true\n\
         allow_postpone = true\n\
         random_order = false\n\
         [[short_breaks]]\nname = \"Custom Short\"\n\
         [[long_breaks]]\nname = \"Custom Long\"\n",
        "custom.toml",
        true,
    );
    let res = env.run_cli(&["--validate-config"], None, Some(&cfg_path));
    assert_eq!(
        res.exit_code(),
        0,
        "Custom valid config rejected: stderr={:?}",
        res.stderr
    );
}

#[test]
fn test_t1_cli_05_help_output() {
    let env = SyeTestEnv::new("test_t1_cli_05_help_output");
    let res = env.run_cli(&["--help"], None, None);
    assert_eq!(
        res.exit_code(),
        0,
        "--help failed: rc={:?}, stderr={:?}",
        res.code,
        res.stderr
    );
    for flag in [
        "--config",
        "--socket",
        "--headless",
        "--status",
        "--enable",
        "--disable",
        "--take-break",
        "--quit",
    ] {
        assert!(
            res.stdout.contains(flag),
            "Expected {flag} in --help output"
        );
    }
}

#[test]
fn test_t1_cli_06_config_override_respected_by_daemon() {
    let env = SyeTestEnv::new("test_t1_cli_06_config_override_respected_by_daemon");
    let cfg_path = env.write_profile_config(
        "short_break_interval_secs = 42\n\
         short_break_duration_secs = 2\n\
         long_break_interval_secs = 200\n\
         long_break_duration_secs = 4\n\
         pre_break_warning_secs = 2\n\
         random_order = false\n\
         [[short_breaks]]\nname = \"Custom Eye Exercise\"\n\
         [[long_breaks]]\nname = \"Custom Long Exercise\"\n",
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg_path));
    let st = env.status_json(None);
    env.assert_status_schema(&st, Some(true));
    assert_eq!(
        st["next_break_name"].as_str(),
        Some("Custom Eye Exercise"),
        "Unexpected break name: {st}"
    );
    assert_eq!(
        st["next_break_type"].as_str(),
        Some("short"),
        "Unexpected break type: {st}"
    );
    let secs = st["seconds_until_next_break"]
        .as_u64()
        .unwrap_or_else(|| panic!("Missing seconds_until_next_break: {st}"));
    assert!(secs <= 42, "Unexpected countdown: {secs}");
}

#[test]
fn test_t1_dmn_01_headless_daemon_startup_and_readiness() {
    let env = SyeTestEnv::new("test_t1_dmn_01_headless_daemon_startup_and_readiness");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    assert!(daemon.poll().is_none(), "Daemon exited unexpectedly");
    let st = env.status_json(None);
    let norm = env.assert_status_schema(&st, Some(true));
    assert_eq!(
        norm, "waiting",
        "Expected waiting state on startup, got {st}"
    );
}

#[test]
fn test_t1_dmn_02_single_instance_duplicate_launch() {
    let env = SyeTestEnv::new("test_t1_dmn_02_single_instance_duplicate_launch");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    let dup = env.run_cli_timeout(
        &["--headless"],
        Some(&env.default_socket),
        Some(&cfg),
        Duration::from_secs(5),
    );
    assert_eq!(
        dup.exit_code(),
        0,
        "Duplicate launch rc={:?}, stderr={:?}",
        dup.code,
        dup.stderr
    );
    assert!(
        dup.stdout.contains("Safe Your Eyes is already running"),
        "Expected already-running message on stdout, got: {:?}",
        dup.stdout
    );
    assert!(
        daemon.poll().is_none(),
        "First daemon died after duplicate launch"
    );
    let st = env.status_json(None);
    env.assert_status_schema(&st, Some(true));
}

#[test]
fn test_t1_dmn_03_graceful_stop_via_quit_and_q() {
    let env = SyeTestEnv::new("test_t1_dmn_03_graceful_stop_via_quit_and_q");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    for flag in ["--quit", "-q"] {
        let sock = env.alloc_socket();
        let daemon = env.start_daemon(DaemonOptions {
            socket: Some(&sock),
            ..DaemonOptions::headless(&cfg)
        });
        let res = env.run_cli(&[flag], Some(&sock), None);
        assert_eq!(
            res.exit_code(),
            0,
            "{flag} failed: rc={:?}, stderr={:?}",
            res.code,
            res.stderr
        );
        let status = daemon.wait(Duration::from_secs(5));
        assert_eq!(
            status.code(),
            Some(0),
            "Daemon exited with non-zero code {status} after {flag}"
        );

        let after = env.run_cli(&["--status"], Some(&sock), None);
        assert_eq!(
            after.exit_code(),
            1,
            "Expected rc=1 after {flag}, got {:?}",
            after.code
        );
        assert!(
            after.stderr.contains("Safe Your Eyes is not running"),
            "Expected not-running error, got stderr={:?}",
            after.stderr
        );
    }
}

#[test]
fn test_t1_dmn_04_graceful_shutdown_via_sigterm() {
    let env = SyeTestEnv::new("test_t1_dmn_04_graceful_shutdown_via_sigterm");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    daemon.send_sigterm();
    let _ = daemon.wait(Duration::from_secs(5));

    let restarted = env.start_daemon(DaemonOptions {
        socket: Some(&env.default_socket),
        ..DaemonOptions::headless(&cfg)
    });
    assert!(restarted.poll().is_none());
    let st = env.status_json(None);
    env.assert_status_schema(&st, Some(true));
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
fn test_t1_ipc_01_human_readable_status() {
    let env = SyeTestEnv::new("test_t1_ipc_01_human_readable_status");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    let res = env.run_cli(&["--status"], Some(&env.default_socket), None);
    assert_eq!(
        res.exit_code(),
        0,
        "rc={:?}, stderr={:?}",
        res.code,
        res.stderr
    );
    let out = res.stdout.trim();
    assert!(!out.is_empty(), "--status produced empty stdout");
    assert!(
        !out.starts_with('{'),
        "Human-readable --status looks like raw JSON: {out:?}"
    );
}

#[test]
fn test_t1_ipc_02_status_json_schema() {
    let env = SyeTestEnv::new("test_t1_ipc_02_status_json_schema");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    let st = env.status_json(None);
    let norm = env.assert_status_schema(&st, Some(true));
    assert_eq!(norm, "waiting");
    assert!(matches!(
        st["next_break_type"].as_str(),
        Some("short" | "long")
    ));
    assert!(
        st["next_break_name"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert!(st["seconds_until_next_break"].as_u64().is_some());
    assert_eq!(st["consecutive_skips"].as_u64(), Some(0));
}

#[test]
fn test_t1_ipc_03_countdown_progression() {
    let env = SyeTestEnv::new("test_t1_ipc_03_countdown_progression");
    let cfg =
        env.write_profile_config("short_break_interval_secs = 30\npre_break_warning_secs = 2\n");
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    let t0 = env.status_json(None)["seconds_until_next_break"]
        .as_u64()
        .unwrap_or_else(|| panic!("missing initial countdown"));
    assert!(t0 > 2);

    wait_until(
        Duration::from_secs(4),
        Duration::from_millis(200),
        "countdown to decrease",
        || {
            let t1 = env.status_json(None)["seconds_until_next_break"].as_u64();
            Ok(t1.filter(|&v| v < t0))
        },
    );
}

#[test]
fn test_t1_ipc_04_disable_daemon() {
    let env = SyeTestEnv::new("test_t1_ipc_04_disable_daemon");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    let res = env.run_cli(&["--disable"], Some(&env.default_socket), None);
    assert_eq!(
        res.exit_code(),
        0,
        "--disable failed: stderr={:?}",
        res.stderr
    );
    let st = env.status_json(None);
    let norm = env.assert_status_schema(&st, Some(false));
    assert_eq!(norm, "stopped", "Expected stopped state, got {st}");
}

#[test]
fn test_t1_ipc_05_reenable_daemon() {
    let env = SyeTestEnv::new("test_t1_ipc_05_reenable_daemon");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    assert_eq!(
        env.run_cli(&["--disable"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(env.status_json(None)["enabled"].as_bool(), Some(false));

    let res = env.run_cli(&["--enable"], Some(&env.default_socket), None);
    assert_eq!(
        res.exit_code(),
        0,
        "--enable failed: stderr={:?}",
        res.stderr
    );
    let st = env.status_json(None);
    let norm = env.assert_status_schema(&st, Some(true));
    assert_eq!(
        norm, "waiting",
        "Expected waiting state after --enable, got {st}"
    );
}

#[test]
fn test_t1_ipc_06_short_flag_aliases() {
    let env = SyeTestEnv::new("test_t1_ipc_06_short_flag_aliases");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    assert_eq!(
        env.run_cli(&["-d"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    let st = env.status_json(None);
    assert_eq!(st["enabled"].as_bool(), Some(false));
    assert_eq!(
        st["state"].as_str().map(normalize_state).as_deref(),
        Some("stopped")
    );

    assert_eq!(
        env.run_cli(&["-e"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    let st = env.status_json(None);
    assert_eq!(st["enabled"].as_bool(), Some(true));
    assert_eq!(
        st["state"].as_str().map(normalize_state).as_deref(),
        Some("waiting")
    );

    assert_eq!(
        env.run_cli(&["-q"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(daemon.wait(Duration::from_secs(5)).code(), Some(0));
}

#[test]
fn test_t1_sch_01_full_headless_short_break_cycle() {
    let env = SyeTestEnv::new("test_t1_sch_01_full_headless_short_break_cycle");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 3\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 60\n\
         long_break_duration_secs = 2\n\
         pre_break_warning_secs = 1\n\
         random_order = false\n\
         [[short_breaks]]\nname = \"Cycle Ex 1\"\n\
         [[short_breaks]]\nname = \"Cycle Ex 2\"\n\
         [[long_breaks]]\nname = \"Cycle Long 1\"\n",
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    let mut observed: Vec<String> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let norm = normalize_state(env.status_json(None)["state"].as_str().unwrap_or_default());
        if observed.last() != Some(&norm) {
            observed.push(norm);
        }
        if observed.iter().any(|s| s == "break") && observed.last().is_some_and(|s| s == "waiting")
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    assert!(
        observed.iter().any(|s| s == "waiting"),
        "Never saw waiting: {observed:?}"
    );
    assert!(
        observed.iter().any(|s| s == "break"),
        "Never saw break: {observed:?}"
    );
    assert_eq!(
        observed.last().map(String::as_str),
        Some("waiting"),
        "Did not return to waiting after break: {observed:?}"
    );
}

#[test]
fn test_t1_sch_02_sequential_break_order() {
    let env = SyeTestEnv::new("test_t1_sch_02_sequential_break_order");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 30\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 300\n\
         long_break_duration_secs = 2\n\
         pre_break_warning_secs = 0\n\
         random_order = false\n\
         [[short_breaks]]\nname = \"Ex1\"\n\
         [[short_breaks]]\nname = \"Ex2\"\n\
         [[short_breaks]]\nname = \"Ex3\"\n\
         [[long_breaks]]\nname = \"LongEx\"\n",
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    assert_eq!(
        env.status_json(None)["next_break_name"].as_str(),
        Some("Ex1")
    );

    for expected_next in ["Ex2", "Ex3", "Ex1"] {
        let res = env.run_cli(&["-b"], Some(&env.default_socket), None);
        assert_eq!(res.exit_code(), 0);
        env.wait_for_state(
            &["break"],
            None,
            Duration::from_secs(3),
            Duration::from_millis(80),
        );
        let st = env.wait_for_state(
            &["waiting"],
            None,
            Duration::from_secs(5),
            Duration::from_millis(80),
        );
        assert_eq!(
            st["next_break_name"].as_str(),
            Some(expected_next),
            "Expected {expected_next:?}, got {:?}",
            st["next_break_name"]
        );
    }
}

#[test]
fn test_t1_sch_03_dual_tier_short_long_ratio() {
    let env = SyeTestEnv::new("test_t1_sch_03_dual_tier_short_long_ratio");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 2\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 4\n\
         long_break_duration_secs = 1\n\
         pre_break_warning_secs = 0\n\
         random_order = false\n\
         [[short_breaks]]\nname = \"ShortA\"\n\
         [[short_breaks]]\nname = \"ShortB\"\n\
         [[long_breaks]]\nname = \"LongA\"\n",
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    let mut seen_types: Vec<String> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(14);
    while Instant::now() < deadline {
        let st = env.status_json(None);
        if let Some(btype) = st["next_break_type"].as_str()
            && matches!(btype, "short" | "long")
            && seen_types.last().map(String::as_str) != Some(btype)
        {
            seen_types.push(btype.to_owned());
        }
        if seen_types.len() >= 3 && seen_types[..3] == ["short", "long", "short"] {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    assert!(
        seen_types.len() >= 3 && seen_types[..3] == ["short", "long", "short"],
        "Expected ['short', 'long', 'short'] progression, observed {seen_types:?}"
    );
}

#[test]
fn test_t1_sch_04_custom_exercise_names_surface() {
    let env = SyeTestEnv::new("test_t1_sch_04_custom_exercise_names_surface");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 2\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 4\n\
         long_break_duration_secs = 1\n\
         pre_break_warning_secs = 0\n\
         random_order = false\n\
         [[short_breaks]]\nname = \"ShortAlpha\"\n\
         [[long_breaks]]\nname = \"LongOmega\"\n",
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    let mut seen_pairs: BTreeSet<(String, String)> = BTreeSet::new();
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        let st = env.status_json(None);
        let norm = normalize_state(st["state"].as_str().unwrap_or_default());
        if (norm == "waiting" || norm == "prebreak")
            && let (Some(btype), Some(bname)) = (
                st["next_break_type"].as_str(),
                st["next_break_name"].as_str(),
            )
        {
            seen_pairs.insert((btype.to_owned(), bname.to_owned()));
            if seen_pairs.contains(&("short".to_owned(), "ShortAlpha".to_owned()))
                && seen_pairs.contains(&("long".to_owned(), "LongOmega".to_owned()))
            {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    assert!(
        seen_pairs.contains(&("short".to_owned(), "ShortAlpha".to_owned()))
            && seen_pairs.contains(&("long".to_owned(), "LongOmega".to_owned())),
        "Expected both ('short', 'ShortAlpha') and ('long', 'LongOmega') in Waiting/PreBreak, observed {seen_pairs:?}"
    );
}

#[test]
fn test_t1_sch_05_pre_break_warning_window() {
    let env = SyeTestEnv::new("test_t1_sch_05_pre_break_warning_window");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 3\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 60\n\
         long_break_duration_secs = 2\n\
         pre_break_warning_secs = 1\n\
         random_order = false\n",
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    env.wait_for_state(
        &["prebreak"],
        None,
        Duration::from_secs(5),
        Duration::from_millis(80),
    );
    env.wait_for_state(
        &["break"],
        None,
        Duration::from_secs(4),
        Duration::from_millis(80),
    );
}

#[test]
fn test_t1_sch_06_persist_state_clean_restart() {
    let env = SyeTestEnv::new("test_t1_sch_06_persist_state_clean_restart");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 30\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 120\n\
         persist_state = true\n\
         random_order = false\n\
         [[short_breaks]]\nname = \"P1\"\n\
         [[short_breaks]]\nname = \"P2\"\n\
         [[long_breaks]]\nname = \"PL1\"\n",
    );
    let d1 = env.start_daemon(DaemonOptions::headless(&cfg));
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
    env.wait_for_state(
        &["waiting"],
        None,
        Duration::from_secs(5),
        Duration::from_millis(80),
    );
    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(d1.wait(Duration::from_secs(5)).code(), Some(0));

    let d2 = env.start_daemon(DaemonOptions::headless(&cfg));
    assert!(d2.poll().is_none());
    let st = env.status_json(None);
    env.assert_status_schema(&st, Some(true));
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
fn test_t1_man_02_manual_short_break() {
    let env = SyeTestEnv::new("test_t1_man_02_manual_short_break");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 600\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 3000\n\
         long_break_duration_secs = 10\n\
         [[short_breaks]]\nname = \"ShortManual\"\n\
         [[long_breaks]]\nname = \"LongManual\"\n",
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    assert_eq!(
        env.run_cli(&["-b"], Some(&env.default_socket), None)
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
        "Short break took {elapsed:.2}s (expected < 5.0s)"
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

#[test]
fn test_t1_man_04_timed_disable_and_early_resume() {
    let env = SyeTestEnv::new("test_t1_man_04_timed_disable_and_early_resume");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    let res = env.run_cli(&["--disable", "5"], Some(&env.default_socket), None);
    assert_eq!(
        res.exit_code(),
        0,
        "--disable 5 failed: stderr={:?}",
        res.stderr
    );
    let st = env.status_json(None);
    assert_eq!(st["enabled"].as_bool(), Some(false));
    assert_eq!(
        st["state"].as_str().map(normalize_state).as_deref(),
        Some("stopped")
    );

    let res = env.run_cli(&["--enable"], Some(&env.default_socket), None);
    assert_eq!(res.exit_code(), 0);
    let st = env.status_json(None);
    assert_eq!(st["enabled"].as_bool(), Some(true));
    assert_eq!(
        st["state"].as_str().map(normalize_state).as_deref(),
        Some("waiting")
    );
}

#[test]
fn test_t1_man_05_indefinite_disable_zero_and_omitted() {
    let env = SyeTestEnv::new("test_t1_man_05_indefinite_disable_zero_and_omitted");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    for cmd in [&["--disable", "0"][..], &["--disable"][..]] {
        let res = env.run_cli(cmd, Some(&env.default_socket), None);
        assert_eq!(
            res.exit_code(),
            0,
            "{cmd:?} failed: stderr={:?}",
            res.stderr
        );
        let st = env.status_json(None);
        assert_eq!(st["enabled"].as_bool(), Some(false));
        assert_eq!(
            st["state"].as_str().map(normalize_state).as_deref(),
            Some("stopped")
        );
        assert_eq!(
            env.run_cli(&["--enable"], Some(&env.default_socket), None)
                .exit_code(),
            0
        );
        assert_eq!(env.status_json(None)["enabled"].as_bool(), Some(true));
    }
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

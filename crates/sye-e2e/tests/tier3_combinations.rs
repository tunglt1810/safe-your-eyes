use std::time::{Duration, Instant};

use sye_e2e::{DaemonOptions, SyeTestEnv, normalize_state};

const FAST_MANUAL_TOML: &str = "\
short_break_interval_secs = 30
short_break_duration_secs = 1
long_break_interval_secs = 90
long_break_duration_secs = 2
pre_break_warning_secs = 2
strict_break = false
allow_postpone = false
random_order = false
persist_state = false
[[short_breaks]]
name = \"Manual Short 1\"
[[short_breaks]]
name = \"Manual Short 2\"
[[short_breaks]]
name = \"Manual Short 3\"
[[long_breaks]]
name = \"Manual Long 1\"
[[long_breaks]]
name = \"Manual Long 2\"
";

#[test]
fn test_t3_01_config_overrides_status_timed_and_indefinite_disable_enable() {
    let env =
        SyeTestEnv::new("test_t3_01_config_overrides_status_timed_and_indefinite_disable_enable");
    let cfg = env.write_profile_config(FAST_MANUAL_TOML);
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    let st = env.status_json(None);
    assert_eq!(env.assert_status_schema(&st, Some(true)), "waiting");
    assert_eq!(st["next_break_type"].as_str(), Some("short"));
    assert_eq!(st["next_break_name"].as_str(), Some("Manual Short 1"));
    assert!(
        st["seconds_until_next_break"]
            .as_u64()
            .is_some_and(|s| s <= 30)
    );

    assert_eq!(
        env.run_cli(&["--disable", "5"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    let st = env.status_json(None);
    assert_eq!(env.assert_status_schema(&st, Some(false)), "stopped");

    assert_eq!(
        env.run_cli(&["--enable"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    let st = env.status_json(None);
    assert_eq!(env.assert_status_schema(&st, Some(true)), "waiting");

    assert_eq!(
        env.run_cli(&["--disable"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    let st = env.status_json(None);
    assert_eq!(env.assert_status_schema(&st, Some(false)), "stopped");

    assert_eq!(
        env.run_cli(&["--enable"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    let st = env.status_json(None);
    assert_eq!(env.assert_status_schema(&st, Some(true)), "waiting");

    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
}

#[test]
fn test_t3_02_strict_break_with_manual_take_break() {
    let env = SyeTestEnv::new("test_t3_02_strict_break_with_manual_take_break");
    let overrides = format!("{FAST_MANUAL_TOML}\nstrict_break = true\n");
    let cfg = env.write_profile_config(&overrides);
    assert_eq!(
        env.run_cli(&["--validate-config"], None, Some(&cfg))
            .exit_code(),
        0
    );

    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    let st0 = env.status_json(None);
    assert_eq!(env.assert_status_schema(&st0, Some(true)), "waiting");
    assert_eq!(st0["consecutive_skips"].as_u64(), Some(0));

    assert_eq!(
        env.run_cli(&["-t"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    env.wait_for_state(
        &["break"],
        None,
        Duration::from_millis(2500),
        Duration::from_millis(80),
    );
    let st1 = env.wait_for_state(
        &["waiting"],
        None,
        Duration::from_secs(5),
        Duration::from_millis(80),
    );
    assert_eq!(
        st1["next_break_name"].as_str(),
        Some("Manual Short 2"),
        "Queue did not advance: {st1}"
    );
    assert_eq!(st1["consecutive_skips"].as_u64(), Some(0));
    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
}

#[test]
fn test_t3_03_short_long_cycle_and_state_transitions() {
    let env = SyeTestEnv::new("test_t3_03_short_long_cycle_and_state_transitions");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 3\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 9\n\
         long_break_duration_secs = 1\n\
         pre_break_warning_secs = 1\n\
         random_order = false\n\
         persist_state = false\n\
         [[short_breaks]]\nname = \"Short Exercise 1\"\n\
         [[short_breaks]]\nname = \"Short Exercise 2\"\n\
         [[short_breaks]]\nname = \"Short Exercise 3\"\n\
         [[long_breaks]]\nname = \"Long Exercise 1\"\n\
         [[long_breaks]]\nname = \"Long Exercise 2\"\n",
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    let expected_breaks = [
        ("short".to_owned(), "Short Exercise 1".to_owned()),
        ("short".to_owned(), "Short Exercise 2".to_owned()),
        ("long".to_owned(), "Long Exercise 1".to_owned()),
        ("short".to_owned(), "Short Exercise 3".to_owned()),
    ];
    let mut states_seen: Vec<String> = Vec::new();
    let mut breaks_seen: Vec<(String, String)> = Vec::new();

    let deadline = Instant::now() + Duration::from_secs(26);
    while Instant::now() < deadline {
        let st = env.status_json(None);
        let norm = normalize_state(st["state"].as_str().unwrap_or_default());
        if states_seen.last() != Some(&norm) {
            states_seen.push(norm.clone());
        }
        if (norm == "waiting" || norm == "prebreak")
            && let (Some(bt), Some(bn)) = (
                st["next_break_type"].as_str(),
                st["next_break_name"].as_str(),
            )
        {
            let pair = (bt.to_owned(), bn.to_owned());
            if breaks_seen.last() != Some(&pair) {
                breaks_seen.push(pair);
            }
        }
        if breaks_seen.len() >= expected_breaks.len() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    let subseq = ["waiting", "prebreak", "break", "waiting"];
    let mut idx = 0;
    for s in &states_seen {
        if s == subseq[idx] {
            idx += 1;
            if idx == subseq.len() {
                break;
            }
        }
    }
    assert_eq!(
        idx,
        subseq.len(),
        "Missing state transition cycle {subseq:?} in {states_seen:?}"
    );
    assert!(
        breaks_seen.len() >= expected_breaks.len()
            && breaks_seen[..expected_breaks.len()] == expected_breaks,
        "Expected break sequence {expected_breaks:?}, observed {breaks_seen:?}"
    );
    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
}

#[test]
fn test_t3_04_concurrent_clients_and_duplicate_launch_guard() {
    let env = SyeTestEnv::new("test_t3_04_concurrent_clients_and_duplicate_launch_guard");
    let cfg = env.write_profile_config(FAST_MANUAL_TOML);
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    let env_ref = &env;
    let cfg_ref = &cfg;
    let results: Vec<(&str, i32, String)> = std::thread::scope(|s| {
        let mut handles = Vec::new();
        for _ in 0..12 {
            handles.push(s.spawn(move || {
                let res =
                    env_ref.run_cli(&["--status", "--json"], Some(&env_ref.default_socket), None);
                ("status", res.exit_code(), res.stdout)
            }));
        }
        for _ in 0..2 {
            handles.push(s.spawn(move || {
                let res = env_ref.run_cli(
                    &["--headless"],
                    Some(&env_ref.default_socket),
                    Some(cfg_ref),
                );
                ("dup", res.exit_code(), res.stdout)
            }));
        }
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or(("panic", -1, String::new())))
            .collect()
    });

    for (kind, rc, out) in results {
        assert_eq!(rc, 0, "{kind} task failed with rc={rc}, stdout={out:?}");
        if kind == "status" {
            let parsed: serde_json::Value = serde_json::from_str(&out)
                .unwrap_or_else(|e| panic!("Invalid status JSON: {e}; {out:?}"));
            env.assert_status_schema(&parsed, Some(true));
        } else {
            assert!(
                out.contains("Safe Your Eyes is already running"),
                "Duplicate launch missing expected message: {out:?}"
            );
        }
    }

    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
}

#[test]
fn test_t3_05_persist_state_true_vs_false_across_restart() {
    let env = SyeTestEnv::new("test_t3_05_persist_state_true_vs_false_across_restart");

    // Part A: persist_state = true
    let cfg_persist = env.write_profile_config_named(
        "short_break_interval_secs = 30\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 300\n\
         long_break_duration_secs = 1\n\
         pre_break_warning_secs = 0\n\
         random_order = false\n\
         persist_state = true\n\
         [[short_breaks]]\nname = \"Persist Short 1\"\n\
         [[short_breaks]]\nname = \"Persist Short 2\"\n\
         [[short_breaks]]\nname = \"Persist Short 3\"\n\
         [[long_breaks]]\nname = \"Persist Long 1\"\n",
        "persist.toml",
        true,
    );
    let sock_a = env.alloc_socket();
    let d1 = env.start_daemon(DaemonOptions {
        socket: Some(&sock_a),
        ..DaemonOptions::headless(&cfg_persist)
    });
    assert_eq!(
        env.status_json(Some(&sock_a))["next_break_name"].as_str(),
        Some("Persist Short 1")
    );
    assert_eq!(env.run_cli(&["-b"], Some(&sock_a), None).exit_code(), 0);
    env.wait_for_state(
        &["break"],
        Some(&sock_a),
        Duration::from_secs(3),
        Duration::from_millis(80),
    );
    let st_after = env.wait_for_state(
        &["waiting"],
        Some(&sock_a),
        Duration::from_secs(5),
        Duration::from_millis(80),
    );
    assert_eq!(
        st_after["next_break_name"].as_str(),
        Some("Persist Short 2")
    );
    assert_eq!(env.run_cli(&["--quit"], Some(&sock_a), None).exit_code(), 0);
    assert_eq!(d1.wait(Duration::from_secs(5)).code(), Some(0));

    let d2 = env.start_daemon(DaemonOptions {
        socket: Some(&sock_a),
        ..DaemonOptions::headless(&cfg_persist)
    });
    let st_restarted = env.status_json(Some(&sock_a));
    assert_eq!(
        st_restarted["next_break_name"].as_str(),
        Some("Persist Short 2"),
        "Expected persisted queue position 'Persist Short 2', got {st_restarted}"
    );
    assert_eq!(env.run_cli(&["--quit"], Some(&sock_a), None).exit_code(), 0);
    assert_eq!(d2.wait(Duration::from_secs(5)).code(), Some(0));

    // Part B: persist_state = false
    let cfg_nopersist = env.write_profile_config_named(FAST_MANUAL_TOML, "nopersist.toml", true);
    let sock_b = env.alloc_socket();
    let d3 = env.start_daemon(DaemonOptions {
        socket: Some(&sock_b),
        ..DaemonOptions::headless(&cfg_nopersist)
    });
    assert_eq!(
        env.status_json(Some(&sock_b))["next_break_name"].as_str(),
        Some("Manual Short 1")
    );
    assert_eq!(env.run_cli(&["-b"], Some(&sock_b), None).exit_code(), 0);
    env.wait_for_state(
        &["break"],
        Some(&sock_b),
        Duration::from_secs(3),
        Duration::from_millis(80),
    );
    env.wait_for_state(
        &["waiting"],
        Some(&sock_b),
        Duration::from_secs(5),
        Duration::from_millis(80),
    );
    assert_eq!(env.run_cli(&["--quit"], Some(&sock_b), None).exit_code(), 0);
    assert_eq!(d3.wait(Duration::from_secs(5)).code(), Some(0));

    let d4 = env.start_daemon(DaemonOptions {
        socket: Some(&sock_b),
        ..DaemonOptions::headless(&cfg_nopersist)
    });
    let st_reset = env.status_json(Some(&sock_b));
    assert_eq!(
        st_reset["next_break_name"].as_str(),
        Some("Manual Short 1"),
        "Expected reset to 'Manual Short 1' with persist_state=false, got {st_reset}"
    );
    assert_eq!(env.run_cli(&["--quit"], Some(&sock_b), None).exit_code(), 0);
    assert_eq!(d4.wait(Duration::from_secs(5)).code(), Some(0));
}

#[test]
fn test_t3_06_policy_bundle_all_enabled_headless() {
    let env = SyeTestEnv::new("test_t3_06_policy_bundle_all_enabled_headless");
    let overrides = format!(
        "{FAST_MANUAL_TOML}\n\
         [smart_pause]\n\
         enabled = true\n\
         idle_threshold_secs = 300\n\
         postpone_if_active = true\n\
         [do_not_disturb]\n\
         enabled = true\n\
         skip_break_windows = [\"mpv\", \"vlc\"]\n\
         take_break_windows = [\"code\"]\n\
         while_on_battery = false\n\
         [audible_alert]\n\
         pre_break = true\n\
         post_break = true\n\
         volume = 50\n\
         [limit_consecutive_skips]\n\
         enabled = true\n\
         max_skips = 2\n"
    );
    let cfg = env.write_profile_config_named(&overrides, "config.toml", false);
    let val = env.run_cli(&["--validate-config"], None, Some(&cfg));
    assert_eq!(
        val.exit_code(),
        0,
        "Policy bundle config rejected: {:?}",
        val.stderr
    );

    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    let st = env.status_json(None);
    assert_eq!(env.assert_status_schema(&st, Some(true)), "waiting");
    assert_eq!(st["consecutive_skips"].as_u64(), Some(0));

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
    assert!(daemon.poll().is_none());
    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
}

#[test]
fn test_t3_07_deterministic_sequential_wrap_around() {
    let env = SyeTestEnv::new("test_t3_07_deterministic_sequential_wrap_around");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 30\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 300\n\
         long_break_duration_secs = 2\n\
         pre_break_warning_secs = 1\n\
         random_order = false\n\
         [[short_breaks]]\nname = \"Seq-1\"\n\
         [[short_breaks]]\nname = \"Seq-2\"\n\
         [[short_breaks]]\nname = \"Seq-3\"\n\
         [[long_breaks]]\nname = \"Seq-Long-1\"\n",
    );
    let _daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    assert_eq!(
        env.status_json(None)["next_break_name"].as_str(),
        Some("Seq-1")
    );

    for expected in ["Seq-2", "Seq-3", "Seq-1"] {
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
        let st = env.wait_for_state(
            &["waiting"],
            None,
            Duration::from_secs(5),
            Duration::from_millis(80),
        );
        assert_eq!(
            st["next_break_name"].as_str(),
            Some(expected),
            "Expected {expected:?}, got {:?}",
            st["next_break_name"]
        );
    }
    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
}

#[test]
fn test_t3_08_disabled_daemon_manual_break_and_reenable_recovery() {
    let env = SyeTestEnv::new("test_t3_08_disabled_daemon_manual_break_and_reenable_recovery");
    let cfg = env.write_profile_config(FAST_MANUAL_TOML);
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    assert_eq!(
        env.run_cli(&["--disable"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    let st = env.status_json(None);
    assert_eq!(env.assert_status_schema(&st, Some(false)), "stopped");

    let _ = env.run_cli(&["-t"], Some(&env.default_socket), None);
    assert!(
        daemon.poll().is_none(),
        "Daemon exited after -t while Stopped"
    );
    assert!(!daemon.read_stderr().contains("panicked at"));
    env.assert_status_schema(&env.status_json(None), None);

    assert_eq!(
        env.run_cli(&["--enable"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    let st_en = env.wait_for_state(
        &["waiting"],
        None,
        Duration::from_secs(5),
        Duration::from_millis(80),
    );
    assert_eq!(env.assert_status_schema(&st_en, Some(true)), "waiting");

    assert_eq!(
        env.run_cli(&["-t"], Some(&env.default_socket), None)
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
}

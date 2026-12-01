use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sye_e2e::{DaemonOptions, SyeTestEnv, normalize_state, parse_toml};

#[test]
fn test_t4_01_full_workday_short_short_long_cycle() {
    let env = SyeTestEnv::new("test_t4_01_full_workday_short_short_long_cycle");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 3\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 9\n\
         long_break_duration_secs = 1\n\
         pre_break_warning_secs = 1\n\
         random_order = false\n\
         persist_state = false\n\
         [[short_breaks]]\nname = \"Workday Short 1\"\n\
         [[short_breaks]]\nname = \"Workday Short 2\"\n\
         [[short_breaks]]\nname = \"Workday Short 3\"\n\
         [[long_breaks]]\nname = \"Workday Long 1\"\n\
         [[long_breaks]]\nname = \"Workday Long 2\"\n",
    );
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    let expected = [
        ("short".to_owned(), "Workday Short 1".to_owned()),
        ("short".to_owned(), "Workday Short 2".to_owned()),
        ("long".to_owned(), "Workday Long 1".to_owned()),
        ("short".to_owned(), "Workday Short 3".to_owned()),
    ];
    let mut seen_states: BTreeSet<String> = BTreeSet::new();
    let mut seen_breaks: Vec<(String, String)> = Vec::new();

    let deadline = Instant::now() + Duration::from_secs(26);
    while Instant::now() < deadline {
        let st = env.status_json(None);
        let norm = normalize_state(st["state"].as_str().unwrap_or_default());
        seen_states.insert(norm.clone());
        if (norm == "waiting" || norm == "prebreak")
            && let (Some(bt), Some(bn)) = (
                st["next_break_type"].as_str(),
                st["next_break_name"].as_str(),
            )
        {
            let pair = (bt.to_owned(), bn.to_owned());
            if seen_breaks.last() != Some(&pair) {
                seen_breaks.push(pair);
            }
        }
        if seen_breaks.len() >= expected.len() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    for required in ["waiting", "prebreak", "break"] {
        assert!(
            seen_states.contains(required),
            "Expected waiting, prebreak, break in workday cycle; got {seen_states:?}"
        );
    }
    assert!(
        seen_breaks.len() >= expected.len() && seen_breaks[..expected.len()] == expected,
        "Expected workday progression {expected:?}, got {seen_breaks:?}"
    );
    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(daemon.wait(Duration::from_secs(5)).code(), Some(0));
}

#[test]
fn test_t4_02_meeting_pause_and_resume_workflow() {
    let env = SyeTestEnv::new("test_t4_02_meeting_pause_and_resume_workflow");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 30\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 120\n\
         long_break_duration_secs = 2\n\
         pre_break_warning_secs = 2\n\
         random_order = false\n",
    );
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    assert_eq!(
        env.assert_status_schema(&env.status_json(None), Some(true)),
        "waiting"
    );

    assert_eq!(
        env.run_cli(&["--disable", "30"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(
        env.assert_status_schema(&env.status_json(None), Some(false)),
        "stopped"
    );

    let human = env.run_cli(&["--status"], Some(&env.default_socket), None);
    assert_eq!(human.exit_code(), 0);
    assert!(!human.stdout.trim().is_empty());

    std::thread::sleep(Duration::from_millis(1200));
    let st_mid = env.status_json(None);
    assert_eq!(st_mid["enabled"].as_bool(), Some(false));
    assert_eq!(
        st_mid["state"].as_str().map(normalize_state).as_deref(),
        Some("stopped")
    );

    assert_eq!(
        env.run_cli(&["--enable"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(
        env.assert_status_schema(&env.status_json(None), Some(true)),
        "waiting"
    );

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
    assert_eq!(daemon.wait(Duration::from_secs(5)).code(), Some(0));
}

#[test]
fn test_t4_03_adhoc_manual_breaks_conflict_guard_and_clean_quit() {
    let env = SyeTestEnv::new("test_t4_03_adhoc_manual_breaks_conflict_guard_and_clean_quit");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 30\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 90\n\
         long_break_duration_secs = 1\n\
         pre_break_warning_secs = 2\n\
         random_order = false\n\
         [[short_breaks]]\nname = \"Adhoc Short 1\"\n\
         [[short_breaks]]\nname = \"Adhoc Short 2\"\n\
         [[long_breaks]]\nname = \"Adhoc Long 1\"\n",
    );
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));
    assert_eq!(
        env.status_json(None)["state"]
            .as_str()
            .map(normalize_state)
            .as_deref(),
        Some("waiting")
    );

    for flag in ["-b", "-l", "-t"] {
        let res = env.run_cli(&[flag], Some(&env.default_socket), None);
        assert_eq!(res.exit_code(), 0, "{flag} failed: stderr={:?}", res.stderr);
        env.wait_for_state(
            &["break"],
            None,
            Duration::from_millis(2500),
            Duration::from_millis(80),
        );
        env.wait_for_state(
            &["waiting"],
            None,
            Duration::from_secs(5),
            Duration::from_millis(80),
        );
    }

    let conflict = env.run_cli(&["-b", "-l"], Some(&env.default_socket), None);
    assert_eq!(conflict.exit_code(), 1);
    assert!(
        conflict
            .stderr
            .contains("Cannot combine -b/--short-break with -l/--long-break")
    );
    assert_eq!(env.status_json(None)["enabled"].as_bool(), Some(true));

    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(daemon.wait(Duration::from_secs(5)).code(), Some(0));

    let after = env.run_cli(&["--status"], Some(&env.default_socket), None);
    assert_eq!(after.exit_code(), 1);
    assert!(after.stderr.contains("Safe Your Eyes is not running"));
}

#[test]
fn test_t4_04_config_customization_validation_bad_edit_and_recovery() {
    let env = SyeTestEnv::new("test_t4_04_config_customization_validation_bad_edit_and_recovery");
    let printed = env.run_cli(&["--print-default-config"], None, None);
    assert_eq!(printed.exit_code(), 0);
    let default_cfg = parse_toml(&printed.stdout).unwrap_or_else(|e| panic!("{e}"));
    assert!(default_cfg.contains_key("short_break_interval_secs"));

    let cfg_path = env.write_profile_config(
        "short_break_interval_secs = 25\n\
         short_break_duration_secs = 1\n\
         random_order = false\n\
         [[short_breaks]]\nname = \"Custom Stretch A\"\n\
         [[long_breaks]]\nname = \"Custom Long A\"\n",
    );
    assert_eq!(
        env.run_cli(&["--validate-config"], None, Some(&cfg_path))
            .exit_code(),
        0
    );

    let d1 = env.start_daemon(DaemonOptions::headless(&cfg_path));
    let st1 = env.status_json(None);
    assert_eq!(st1["next_break_name"].as_str(), Some("Custom Stretch A"));
    assert!(
        st1["seconds_until_next_break"]
            .as_u64()
            .is_some_and(|s| s <= 25)
    );
    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(d1.wait(Duration::from_secs(5)).code(), Some(0));

    let bad_syntax = env.write_config(
        "bad_syntax.toml",
        "short_break_interval_secs = \"not_a_number\"\n",
    );
    let res_syn = env.run_cli(&["--validate-config"], None, Some(&bad_syntax));
    assert_eq!(res_syn.exit_code(), 1);
    assert!(!res_syn.stderr.trim().is_empty());

    let bad_val =
        env.write_profile_config_named("short_break_interval_secs = 0\n", "bad_val.toml", true);
    let res_val = env.run_cli(&["--validate-config"], None, Some(&bad_val));
    assert_eq!(res_val.exit_code(), 1);
    assert!(!res_val.stderr.trim().is_empty());

    let recovered_path = env.write_profile_config(
        "short_break_interval_secs = 25\n\
         short_break_duration_secs = 1\n\
         random_order = false\n\
         [[short_breaks]]\nname = \"Recovered Exercise B\"\n\
         [[long_breaks]]\nname = \"Custom Long A\"\n",
    );
    assert_eq!(
        env.run_cli(&["--validate-config"], None, Some(&recovered_path))
            .exit_code(),
        0
    );

    let d2 = env.start_daemon(DaemonOptions::headless(&recovered_path));
    assert_eq!(
        env.status_json(None)["next_break_name"].as_str(),
        Some("Recovered Exercise B")
    );
    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(d2.wait(Duration::from_secs(5)).code(), Some(0));
}

#[test]
fn test_t4_05_crash_sigkill_and_stale_socket_recovery() {
    let env = SyeTestEnv::new("test_t4_05_crash_sigkill_and_stale_socket_recovery");
    let cfg = env.write_profile_config("short_break_interval_secs = 30\n");
    let sock = env.default_socket.clone();
    let d1 = env.start_daemon(DaemonOptions {
        socket: Some(&sock),
        ..DaemonOptions::headless(&cfg)
    });
    assert_eq!(
        env.status_json(Some(&sock))["enabled"].as_bool(),
        Some(true)
    );

    d1.kill();
    let _ = d1.wait(Duration::from_secs(5));

    #[cfg(unix)]
    if std::fs::symlink_metadata(&sock).is_err() {
        let listener = std::os::unix::net::UnixListener::bind(&sock)
            .unwrap_or_else(|err| panic!("failed to bind stale socket {}: {err}", sock.display()));
        drop(listener);
    }

    let dead_status = env.run_cli(&["--status"], Some(&sock), None);
    assert_eq!(dead_status.exit_code(), 1);
    assert!(dead_status.stderr.contains("Safe Your Eyes is not running"));

    let d2 = env.start_daemon(DaemonOptions {
        socket: Some(&sock),
        ..DaemonOptions::headless(&cfg)
    });
    assert!(d2.poll().is_none());
    let st2 = env.status_json(Some(&sock));
    assert_eq!(env.assert_status_schema(&st2, Some(true)), "waiting");

    assert_eq!(env.run_cli(&["--quit"], Some(&sock), None).exit_code(), 0);
    assert_eq!(d2.wait(Duration::from_secs(5)).code(), Some(0));
}

// `thread::scope` joins the pollers before it rethrows a panic, so the stop flag must
// be set on unwind too, or a failed assertion hangs the test.
struct StopOnDrop<'a>(&'a AtomicBool);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[test]
fn test_t4_06_multi_client_status_bar_polling_and_control_commands() {
    let env = SyeTestEnv::new("test_t4_06_multi_client_status_bar_polling_and_control_commands");
    let cfg = env.write_profile_config(
        "short_break_interval_secs = 30\n\
         short_break_duration_secs = 1\n\
         long_break_interval_secs = 120\n\
         long_break_duration_secs = 2\n\
         pre_break_warning_secs = 2\n",
    );
    let daemon = env.start_daemon(DaemonOptions::headless(&cfg));

    let stop_evt = AtomicBool::new(false);
    let errors: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let observed_states: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

    std::thread::scope(|s| {
        let _stop_pollers = StopOnDrop(&stop_evt);
        for _ in 0..2 {
            s.spawn(|| {
                while !stop_evt.load(Ordering::Acquire) {
                    let res = env.run_cli(&["--status", "--json"], Some(&env.default_socket), None);
                    if res.exit_code() != 0 {
                        if let Ok(mut errs) = errors.lock() {
                            errs.push(format!("rc={:?} stderr={:?}", res.code, res.stderr));
                        }
                    } else {
                        match serde_json::from_str::<serde_json::Value>(&res.stdout) {
                            Ok(data) => {
                                if let Some(st) = data["state"].as_str()
                                    && let Ok(mut states) = observed_states.lock()
                                {
                                    states.insert(normalize_state(st));
                                }
                            }
                            Err(err) => {
                                if let Ok(mut errs) = errors.lock() {
                                    errs.push(format!(
                                        "parse error: {err}; stdout={:?}",
                                        res.stdout
                                    ));
                                }
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            });
        }

        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(
            env.run_cli(&["--disable", "10"], Some(&env.default_socket), None)
                .exit_code(),
            0
        );
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(
            env.run_cli(&["--enable"], Some(&env.default_socket), None)
                .exit_code(),
            0
        );
        std::thread::sleep(Duration::from_millis(400));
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
        std::thread::sleep(Duration::from_millis(400));
        env.wait_for_state(
            &["waiting"],
            None,
            Duration::from_secs(5),
            Duration::from_millis(80),
        );
        let dup = env.run_cli(&["--headless"], Some(&env.default_socket), Some(&cfg));
        assert_eq!(dup.exit_code(), 0);
        assert!(dup.stdout.contains("Safe Your Eyes is already running"));
    });

    let errs = errors.into_inner().unwrap_or_default();
    assert!(
        errs.is_empty(),
        "Status bar pollers observed failures: {:?}",
        &errs[..errs.len().min(5)]
    );
    let states = observed_states.into_inner().unwrap_or_default();
    for required in ["waiting", "stopped", "break"] {
        assert!(
            states.contains(required),
            "Expected waiting, stopped, break in poller trace; got {states:?}"
        );
    }
    assert_eq!(
        env.run_cli(&["--quit"], Some(&env.default_socket), None)
            .exit_code(),
        0
    );
    assert_eq!(daemon.wait(Duration::from_secs(5)).code(), Some(0));
}

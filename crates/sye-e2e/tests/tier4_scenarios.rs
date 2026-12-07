use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sye_e2e::{DaemonOptions, SyeTestEnv, normalize_state};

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

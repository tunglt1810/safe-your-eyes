use std::process::{Child, Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

pub fn configure_daemon_command(cmd: &mut Command) {
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

#[cfg_attr(
    unix,
    expect(unsafe_code, reason = "Send SIGTERM to daemon process via libc::kill")
)]
pub fn send_sigterm(child: &mut Child) {
    #[cfg(unix)]
    {
        if let Ok(pid) = i32::try_from(child.id()) {
            // SAFETY: `pid` is the live OS process ID of `child`.
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
    }
}

#[cfg_attr(
    unix,
    expect(
        unsafe_code,
        reason = "Signal isolated daemon process group on teardown"
    )
)]
pub fn signal_group_term(pid: u32) {
    #[cfg(unix)]
    if let Ok(pgid) = i32::try_from(pid) {
        // SAFETY: `pgid` was created as its own process group by `process_group(0)`.
        unsafe {
            libc::killpg(pgid, libc::SIGTERM);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
}

#[cfg_attr(
    unix,
    expect(
        unsafe_code,
        reason = "Force-kill isolated daemon process group on teardown"
    )
)]
pub fn signal_group_kill(pid: u32) {
    #[cfg(unix)]
    if let Ok(pgid) = i32::try_from(pid) {
        // SAFETY: `pgid` was created as its own process group by `process_group(0)`.
        unsafe {
            libc::killpg(pgid, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
}

pub fn wait_timeout(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        if Instant::now() >= deadline {
            return child.try_wait().ok().flatten();
        }
        thread::sleep(Duration::from_millis(25));
    }
}

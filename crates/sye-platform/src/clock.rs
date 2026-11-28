use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sye_core::Clock;

#[derive(Debug, Clone, Copy)]
pub struct SystemClock {
    origin: Instant,
    #[cfg(target_os = "windows")]
    unbiased_origin_100ns: Option<u64>,
}

impl SystemClock {
    #[must_use]
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
            #[cfg(target_os = "windows")]
            unbiased_origin_100ns: query_unbiased_100ns(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now_monotonic(&self) -> Duration {
        // Windows `Instant` (`QueryPerformanceCounter`) continues advancing during sleep,
        // so use `QueryUnbiasedInterruptTime` to match Linux/macOS sleep-pausing semantics.
        #[cfg(target_os = "windows")]
        if let (Some(origin), Some(now)) = (self.unbiased_origin_100ns, query_unbiased_100ns()) {
            return unbiased_ticks_to_duration(origin, now);
        }
        self.origin.elapsed()
    }

    fn now_wall_unix(&self) -> Duration {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO)
    }
}

#[cfg(any(target_os = "windows", test))]
fn unbiased_ticks_to_duration(origin_100ns: u64, now_100ns: u64) -> Duration {
    const TICKS_PER_SEC: u64 = 10_000_000;
    let delta = now_100ns.saturating_sub(origin_100ns);
    Duration::from_secs(delta / TICKS_PER_SEC) + Duration::from_nanos((delta % TICKS_PER_SEC) * 100)
}

#[cfg(target_os = "windows")]
fn query_unbiased_100ns() -> Option<u64> {
    use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;

    let mut ticks_100ns = 0u64;
    // SAFETY: `ticks_100ns` is a valid, properly aligned out-pointer for a single `u64`.
    #[expect(unsafe_code, reason = "Win32 QueryUnbiasedInterruptTime FFI")]
    let ok = unsafe { QueryUnbiasedInterruptTime(&mut ticks_100ns) };
    (ok != 0).then_some(ticks_100ns)
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn monotonic_clock_is_non_decreasing() {
        let clock = SystemClock::new();
        let t1 = clock.now_monotonic();
        thread::sleep(Duration::from_millis(2));
        let t2 = clock.now_monotonic();
        assert!(t2 >= t1);
    }

    #[test]
    fn wall_clock_returns_plausible_unix_timestamp() {
        let clock = SystemClock::default();
        let wall = clock.now_wall_unix();
        assert!(wall.as_secs() > 1_700_000_000);

        let clock_ref: &SystemClock = &clock;
        assert!(clock_ref.now_wall_unix().as_secs() > 1_700_000_000);
    }

    #[test]
    fn unbiased_ticks_convert_without_overflow_or_underflow() {
        assert_eq!(unbiased_ticks_to_duration(100, 50), Duration::ZERO);
        assert_eq!(
            unbiased_ticks_to_duration(1_000, 10_001_005),
            Duration::new(1, 500)
        );
        assert_eq!(
            unbiased_ticks_to_duration(0, u64::MAX),
            Duration::new(1_844_674_407_370, 955_161_500)
        );
    }
}

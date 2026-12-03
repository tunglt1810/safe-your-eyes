use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sye_core::{Clock, LocalDate};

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

/// Returns the current local calendar date, falling back to UTC epoch-day math if OS lookup fails.
#[must_use]
pub fn local_today() -> LocalDate {
    try_os_local_today().unwrap_or_else(utc_today_fallback)
}

fn utc_today_fallback() -> LocalDate {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    utc_date_from_unix_secs(secs)
}

fn utc_date_from_unix_secs(secs: u64) -> LocalDate {
    let days = i64::try_from(secs / 86_400).unwrap_or(i64::MAX);
    LocalDate::from_days_since_epoch(days)
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn try_local_date(year: i32, month: u32, day: u32) -> Option<LocalDate> {
    if !(0..=9999).contains(&year) {
        return None;
    }
    LocalDate::parse_ymd(&format!("{year:04}-{month:02}-{day:02}"))
}

#[cfg(target_os = "macos")]
fn try_os_local_today() -> Option<LocalDate> {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let time = libc::time_t::try_from(secs).ok()?;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: `time` is a valid `time_t` and `tm` points to writable `MaybeUninit<libc::tm>`
    // storage; `localtime_r` initializes the struct before returning a non-null pointer.
    #[expect(unsafe_code, reason = "macOS libc localtime_r FFI")]
    let tm = unsafe {
        if libc::localtime_r(&time, tm.as_mut_ptr()).is_null() {
            return None;
        }
        tm.assume_init()
    };
    let year = tm.tm_year.checked_add(1900)?;
    let month = u32::try_from(tm.tm_mon.checked_add(1)?).ok()?;
    let day = u32::try_from(tm.tm_mday).ok()?;
    try_local_date(year, month, day)
}

#[cfg(target_os = "windows")]
fn try_os_local_today() -> Option<LocalDate> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;

    let mut st = std::mem::MaybeUninit::<SYSTEMTIME>::uninit();
    // SAFETY: `st` points to writable `SYSTEMTIME` storage and `GetLocalTime` always initializes it.
    #[expect(unsafe_code, reason = "Win32 GetLocalTime FFI")]
    let st = unsafe {
        GetLocalTime(st.as_mut_ptr());
        st.assume_init()
    };
    try_local_date(
        i32::from(st.wYear),
        u32::from(st.wMonth),
        u32::from(st.wDay),
    )
}

#[cfg(all(unix, not(target_os = "macos")))]
fn try_os_local_today() -> Option<LocalDate> {
    let output = std::process::Command::new("date")
        .arg("+%Y-%m-%d")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = std::str::from_utf8(&output.stdout).ok()?.trim();
    LocalDate::parse_ymd(stdout)
}

#[cfg(not(any(target_os = "macos", target_os = "windows", unix)))]
fn try_os_local_today() -> Option<LocalDate> {
    None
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

    #[test]
    fn local_today_returns_plausible_gregorian_date() {
        let today = crate::local_today();
        assert!(today.year >= 2024);
        assert!((1..=12).contains(&today.month));
        assert!((1..=31).contains(&today.day));
    }

    #[test]
    fn try_local_date_validates_calendar_bounds_and_leap_years() {
        assert_eq!(
            try_local_date(2024, 2, 29),
            Some(LocalDate {
                year: 2024,
                month: 2,
                day: 29,
            })
        );
        assert_eq!(try_local_date(2023, 2, 29), None);
        assert_eq!(try_local_date(2024, 13, 1), None);
        assert_eq!(try_local_date(-1, 1, 1), None);
        assert_eq!(try_local_date(10_000, 1, 1), None);
    }

    #[test]
    fn utc_date_from_unix_secs_matches_epoch_and_day_boundaries() {
        assert_eq!(
            utc_date_from_unix_secs(0),
            LocalDate {
                year: 1970,
                month: 1,
                day: 1,
            }
        );
        assert_eq!(
            utc_date_from_unix_secs(86_399),
            LocalDate {
                year: 1970,
                month: 1,
                day: 1,
            }
        );
        assert_eq!(
            utc_date_from_unix_secs(86_400),
            LocalDate {
                year: 1970,
                month: 1,
                day: 2,
            }
        );
    }
}

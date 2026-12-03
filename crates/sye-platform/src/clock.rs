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
    LocalDate::from_unix_secs(i64::try_from(secs).unwrap_or(i64::MAX))
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn try_local_date(year: i32, month: u32, day: u32) -> Option<LocalDate> {
    if !(0..=9999).contains(&year) {
        return None;
    }
    LocalDate::parse_ymd(&format!("{year:04}-{month:02}-{day:02}"))
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn read_be_u32(bytes: &[u8], offset: usize) -> Option<usize> {
    let slice: [u8; 4] = bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    usize::try_from(u32::from_be_bytes(slice)).ok()
}

/// Parses a `TZif` (RFC 8536 v1/v2/v3/v4) binary buffer and returns the local UTC offset in seconds.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn utc_offset_from_tzif(bytes: &[u8], unix_secs: i64) -> Option<i32> {
    const HEADER_LEN: usize = 44;

    if bytes.get(0..4)? != b"TZif" || bytes.len() < HEADER_LEN {
        return None;
    }
    let v1_version = *bytes.get(4)?;
    let v1_isut = read_be_u32(bytes, 20)?;
    let v1_isstd = read_be_u32(bytes, 24)?;
    let v1_leap = read_be_u32(bytes, 28)?;
    let v1_timecnt = read_be_u32(bytes, 32)?;
    let v1_typecnt = read_be_u32(bytes, 36)?;
    let v1_charcnt = read_be_u32(bytes, 40)?;

    let (data_start, time_size, timecnt, typecnt) = if matches!(v1_version, b'2' | b'3' | b'4') {
        let v1_body = v1_timecnt
            .checked_mul(4)?
            .checked_add(v1_timecnt)?
            .checked_add(v1_typecnt.checked_mul(6)?)?
            .checked_add(v1_charcnt)?
            .checked_add(v1_leap.checked_mul(8)?)?
            .checked_add(v1_isstd)?
            .checked_add(v1_isut)?;
        let v2_hdr = HEADER_LEN.checked_add(v1_body)?;
        if bytes.get(v2_hdr..v2_hdr.checked_add(4)?)? != b"TZif" {
            return None;
        }
        let v2_timecnt = read_be_u32(bytes, v2_hdr.checked_add(32)?)?;
        let v2_typecnt = read_be_u32(bytes, v2_hdr.checked_add(36)?)?;
        (
            v2_hdr.checked_add(HEADER_LEN)?,
            8usize,
            v2_timecnt,
            v2_typecnt,
        )
    } else if v1_version == 0 {
        (HEADER_LEN, 4usize, v1_timecnt, v1_typecnt)
    } else {
        return None;
    };

    if typecnt == 0 {
        return None;
    }

    let times_len = timecnt.checked_mul(time_size)?;
    let types_start = data_start.checked_add(times_len)?;
    let ttinfo_start = types_start.checked_add(timecnt)?;
    let ttinfo_end = ttinfo_start.checked_add(typecnt.checked_mul(6)?)?;
    if bytes.len() < ttinfo_end {
        return None;
    }

    let mut applied_before = 0usize;
    for i in 0..timecnt {
        let pos = data_start.checked_add(i.checked_mul(time_size)?)?;
        let transition = if time_size == 8 {
            let arr: [u8; 8] = bytes.get(pos..pos.checked_add(8)?)?.try_into().ok()?;
            i64::from_be_bytes(arr)
        } else {
            let arr: [u8; 4] = bytes.get(pos..pos.checked_add(4)?)?.try_into().ok()?;
            i64::from(i32::from_be_bytes(arr))
        };
        if transition <= unix_secs {
            applied_before = i + 1;
        } else {
            break;
        }
    }

    let type_idx = if applied_before == 0 {
        0usize
    } else {
        usize::from(*bytes.get(types_start.checked_add(applied_before - 1)?)?)
    };
    if type_idx >= typecnt {
        return None;
    }
    let info_pos = ttinfo_start.checked_add(type_idx.checked_mul(6)?)?;
    let off_bytes: [u8; 4] = bytes
        .get(info_pos..info_pos.checked_add(4)?)?
        .try_into()
        .ok()?;
    Some(i32::from_be_bytes(off_bytes))
}

/// Parses fixed-offset POSIX `TZ` strings without DST rules (e.g. `UTC`, `<+07>-7`, `ICT-7`).
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn parse_simple_posix_tz_offset(spec: &str) -> Option<i32> {
    let trimmed = spec.trim();
    if trimmed.is_empty() || trimmed.contains(',') {
        return None;
    }
    let rest = if let Some(after_open) = trimmed.strip_prefix('<') {
        let (_, after_close) = after_open.split_once('>')?;
        after_close
    } else {
        let abbr_len = trimmed.bytes().take_while(u8::is_ascii_alphabetic).count();
        if abbr_len < 3 {
            return None;
        }
        &trimmed[abbr_len..]
    };
    if rest.is_empty() {
        return Some(0);
    }
    if rest.bytes().any(|b| b.is_ascii_alphabetic()) {
        return None;
    }

    // POSIX sign is inverted from ISO: `UTC-7` means 7 hours east of UTC (+25200s).
    let (sign, digits) = if let Some(r) = rest.strip_prefix('+') {
        (-1_i32, r)
    } else if let Some(r) = rest.strip_prefix('-') {
        (1_i32, r)
    } else {
        (-1_i32, rest)
    };

    let mut parts = digits.split(':');
    let h: i32 = parts.next()?.parse().ok()?;
    let m: i32 = parts.next().map_or(Ok(0), str::parse).ok()?;
    let s: i32 = parts.next().map_or(Ok(0), str::parse).ok()?;
    if parts.next().is_some()
        || !(0..=167).contains(&h)
        || !(0..=59).contains(&m)
        || !(0..=59).contains(&s)
    {
        return None;
    }
    let total = h.checked_mul(3600)?.checked_add(m * 60 + s)?;
    Some(sign * total)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn local_date_from_tzif_path(path: &std::path::Path, unix_secs: i64) -> Option<LocalDate> {
    let bytes = std::fs::read(path).ok()?;
    let offset = utc_offset_from_tzif(&bytes, unix_secs)?;
    Some(LocalDate::from_unix_secs(
        unix_secs.saturating_add(i64::from(offset)),
    ))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn local_date_via_date_cmd() -> Option<LocalDate> {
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
    let unix_secs_u64 = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let unix_secs = i64::try_from(unix_secs_u64).ok()?;

    if let Ok(tz) = std::env::var("TZ") {
        let trimmed = tz.trim();
        if !trimmed.is_empty() {
            if let Some(path_str) = trimmed
                .strip_prefix(':')
                .or_else(|| trimmed.starts_with('/').then_some(trimmed))
            {
                return local_date_from_tzif_path(std::path::Path::new(path_str), unix_secs)
                    .or_else(local_date_via_date_cmd);
            }
            let rel = std::path::Path::new(trimmed);
            if rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                let zone_path = std::path::Path::new("/usr/share/zoneinfo").join(rel);
                if let Some(date) = local_date_from_tzif_path(&zone_path, unix_secs) {
                    return Some(date);
                }
            }
            if let Some(offset) = parse_simple_posix_tz_offset(trimmed) {
                return Some(LocalDate::from_unix_secs(
                    unix_secs.saturating_add(i64::from(offset)),
                ));
            }
            return local_date_via_date_cmd();
        }
    }

    local_date_from_tzif_path(std::path::Path::new("/etc/localtime"), unix_secs)
        .or_else(local_date_via_date_cmd)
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

    fn build_test_tzif_v2(transitions: &[(i64, u8)], offsets_secs: &[i32]) -> Vec<u8> {
        let mut out = Vec::new();
        // Minimal v1 header + empty v1 body (just marker `2` and zero counts).
        out.extend_from_slice(b"TZif2");
        out.resize(44, 0);

        // v2 header at offset 44.
        out.extend_from_slice(b"TZif2");
        out.extend_from_slice(&[0u8; 15]);
        out.extend_from_slice(&0u32.to_be_bytes()); // ttisutcnt
        out.extend_from_slice(&0u32.to_be_bytes()); // ttisstdcnt
        out.extend_from_slice(&0u32.to_be_bytes()); // leapcnt
        out.extend_from_slice(&(transitions.len() as u32).to_be_bytes()); // timecnt
        out.extend_from_slice(&(offsets_secs.len() as u32).to_be_bytes()); // typecnt
        out.extend_from_slice(&0u32.to_be_bytes()); // charcnt

        for &(ts, _) in transitions {
            out.extend_from_slice(&ts.to_be_bytes());
        }
        for &(_, ty) in transitions {
            out.push(ty);
        }
        for &off in offsets_secs {
            out.extend_from_slice(&off.to_be_bytes());
            out.push(0); // isdst
            out.push(0); // idx
        }
        out
    }

    #[test]
    fn tzif_v2_parser_resolves_transitions_and_rejects_malformed() {
        // Transition at 2026-12-03 17:00:00 UTC:
        // before: UTC+0, from 17:00 UTC onward: UTC+7 (+25200s) -> already 2026-12-04 locally.
        let t_1700_utc = 1_796_317_200_i64;
        let bytes = build_test_tzif_v2(&[(t_1700_utc, 1)], &[0, 25_200]);

        assert_eq!(utc_offset_from_tzif(&bytes, t_1700_utc - 1), Some(0));
        assert_eq!(utc_offset_from_tzif(&bytes, t_1700_utc), Some(25_200));

        let local_before = LocalDate::from_unix_secs(t_1700_utc - 1);
        let local_after = LocalDate::from_unix_secs(t_1700_utc + 25_200);
        assert_eq!(
            local_before,
            LocalDate {
                year: 2026,
                month: 12,
                day: 3,
            }
        );
        assert_eq!(
            local_after,
            LocalDate {
                year: 2026,
                month: 12,
                day: 4,
            }
        );

        assert_eq!(utc_offset_from_tzif(b"not-tzif", 0), None);
        assert_eq!(utc_offset_from_tzif(&bytes[..20], 0), None);
    }

    #[test]
    fn simple_posix_tz_offset_parses_fixed_zones_and_rejects_dst_rules() {
        assert_eq!(parse_simple_posix_tz_offset("UTC"), Some(0));
        assert_eq!(parse_simple_posix_tz_offset("UTC0"), Some(0));
        assert_eq!(parse_simple_posix_tz_offset("<+07>-7"), Some(25_200));
        assert_eq!(parse_simple_posix_tz_offset("ICT-7"), Some(25_200));
        assert_eq!(parse_simple_posix_tz_offset("EST5"), Some(-18_000));
        assert_eq!(parse_simple_posix_tz_offset("IST-5:30"), Some(19_800));
        assert_eq!(parse_simple_posix_tz_offset("EST5EDT,M3.2.0,M11.1.0"), None);
        assert_eq!(parse_simple_posix_tz_offset(""), None);
    }

    #[test]
    fn tzif_against_system_etc_localtime_matches_local_today_when_present() {
        let Ok(bytes) = std::fs::read("/etc/localtime") else {
            return;
        };
        let before = crate::local_today();
        let Ok(now_secs) = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        else {
            return;
        };
        let offset = utc_offset_from_tzif(&bytes, now_secs);
        assert!(offset.is_some());
        if let Some(off) = offset {
            let tz_date = LocalDate::from_unix_secs(now_secs.saturating_add(i64::from(off)));
            let after = crate::local_today();
            assert!(tz_date == before || tz_date == after);
        }
    }
}

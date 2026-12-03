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

    let (data_start, time_size, timecnt, typecnt, footer_start) =
        if matches!(v1_version, b'2' | b'3' | b'4') {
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
            let v2_isut = read_be_u32(bytes, v2_hdr.checked_add(20)?)?;
            let v2_isstd = read_be_u32(bytes, v2_hdr.checked_add(24)?)?;
            let v2_leap = read_be_u32(bytes, v2_hdr.checked_add(28)?)?;
            let v2_timecnt = read_be_u32(bytes, v2_hdr.checked_add(32)?)?;
            let v2_typecnt = read_be_u32(bytes, v2_hdr.checked_add(36)?)?;
            let v2_charcnt = read_be_u32(bytes, v2_hdr.checked_add(40)?)?;
            let v2_start = v2_hdr.checked_add(HEADER_LEN)?;
            let v2_body = v2_timecnt
                .checked_mul(8)?
                .checked_add(v2_timecnt)?
                .checked_add(v2_typecnt.checked_mul(6)?)?
                .checked_add(v2_charcnt)?
                .checked_add(v2_leap.checked_mul(12)?)?
                .checked_add(v2_isstd)?
                .checked_add(v2_isut)?;
            (
                v2_start,
                8usize,
                v2_timecnt,
                v2_typecnt,
                Some(v2_start.checked_add(v2_body)?),
            )
        } else if v1_version == 0 {
            (HEADER_LEN, 4usize, v1_timecnt, v1_typecnt, None)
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

    // In slim TZif v2+ files, transitions stop years before present and a POSIX TZ footer
    // governs all timestamps at or after the final explicit transition.
    if (timecnt == 0 || applied_before == timecnt)
        && let Some(start) = footer_start
        && let Some(after_nl) = bytes.get(start..).and_then(|s| s.strip_prefix(b"\n"))
    {
        let footer_bytes = after_nl
            .iter()
            .position(|&b| b == b'\n')
            .map_or(after_nl, |end| &after_nl[..end]);
        let footer = std::str::from_utf8(footer_bytes).ok()?.trim();
        if !footer.is_empty() {
            return parse_posix_tz_offset(footer, unix_secs);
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

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn read_tz_abbr(input: &str) -> Option<&str> {
    if let Some(after_open) = input.strip_prefix('<') {
        let (name, after_close) = after_open.split_once('>')?;
        if name.len() < 3
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-')
        {
            return None;
        }
        return Some(after_close);
    }
    let len = input.bytes().take_while(u8::is_ascii_alphabetic).count();
    if len < 3 {
        return None;
    }
    Some(&input[len..])
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn parse_ascii_uint(input: &str, max_digits: usize) -> Option<(i32, &str)> {
    let count = input
        .bytes()
        .take_while(u8::is_ascii_digit)
        .take(max_digits)
        .count();
    if count == 0 {
        return None;
    }
    let next_is_digit = input.as_bytes().get(count).is_some_and(u8::is_ascii_digit);
    if next_is_digit {
        return None;
    }
    let val: i32 = input[..count].parse().ok()?;
    Some((val, &input[count..]))
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn parse_hms_prefix(input: &str, max_hours: i32) -> Option<(i32, &str)> {
    let (h, mut rest) = parse_ascii_uint(input, 3)?;
    if !(0..=max_hours).contains(&h) {
        return None;
    }
    let mut m = 0_i32;
    let mut s = 0_i32;
    if let Some(after_colon) = rest.strip_prefix(':') {
        let (mins, after_m) = parse_ascii_uint(after_colon, 2)?;
        if !(0..=59).contains(&mins) {
            return None;
        }
        m = mins;
        rest = after_m;
        if let Some(after_sec_colon) = rest.strip_prefix(':') {
            let (secs, after_s) = parse_ascii_uint(after_sec_colon, 2)?;
            if !(0..=59).contains(&secs) {
                return None;
            }
            s = secs;
            rest = after_s;
        }
    }
    let total = h.checked_mul(3600)?.checked_add(m * 60 + s)?;
    Some((total, rest))
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn parse_posix_offset_prefix(input: &str) -> Option<(i32, &str)> {
    // POSIX sign is inverted from ISO: `UTC-7` means 7 hours east of UTC (+25200s).
    let (sign, digits) = if let Some(r) = input.strip_prefix('+') {
        (-1_i32, r)
    } else if let Some(r) = input.strip_prefix('-') {
        (1_i32, r)
    } else {
        (-1_i32, input)
    };
    let (secs, rest) = parse_hms_prefix(digits, 167)?;
    Some((sign * secs, rest))
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
#[derive(Clone, Copy)]
struct PosixMwdRule {
    month: u8,
    week: u8,
    weekday_sun0: u8,
    time_secs: i64,
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn parse_mwd_rule(input: &str) -> Option<PosixMwdRule> {
    let body = input.strip_prefix('M')?;
    let (m_i32, after_m) = parse_ascii_uint(body, 2)?;
    let (w_i32, after_w) = parse_ascii_uint(after_m.strip_prefix('.')?, 1)?;
    let (d_i32, after_d) = parse_ascii_uint(after_w.strip_prefix('.')?, 1)?;
    if !(1..=12).contains(&m_i32) || !(1..=5).contains(&w_i32) || !(0..=6).contains(&d_i32) {
        return None;
    }
    let time_secs = if after_d.is_empty() {
        7200_i64
    } else {
        let time_str = after_d.strip_prefix('/')?;
        let (sign, digits) = if let Some(r) = time_str.strip_prefix('-') {
            (-1_i64, r)
        } else if let Some(r) = time_str.strip_prefix('+') {
            (1_i64, r)
        } else {
            (1_i64, time_str)
        };
        let (mag, rest) = parse_hms_prefix(digits, 167)?;
        if !rest.is_empty() {
            return None;
        }
        sign * i64::from(mag)
    };
    Some(PosixMwdRule {
        month: u8::try_from(m_i32).ok()?,
        week: u8::try_from(w_i32).ok()?,
        weekday_sun0: u8::try_from(d_i32).ok()?,
        time_secs,
    })
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
const fn gregorian_month_days(year: i32, month: u8) -> u8 {
    let leap = (year.rem_euclid(4) == 0 && year.rem_euclid(100) != 0) || year.rem_euclid(400) == 0;
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn rule_transition_utc_secs(year: i32, rule: PosixMwdRule, active_offset_secs: i32) -> i64 {
    let first = LocalDate {
        year,
        month: rule.month,
        day: 1,
    };
    let first_sun0 = (first.weekday() + 1) % 7;
    let offset_days = (rule.weekday_sun0 + 7 - first_sun0) % 7;
    let max_day = gregorian_month_days(year, rule.month);
    let mut day = 1 + offset_days + (rule.week - 1) * 7;
    while day > max_day {
        day = day.saturating_sub(7);
    }
    let date = LocalDate {
        year,
        month: rule.month,
        day,
    };
    date.to_days_since_epoch()
        .saturating_mul(86_400)
        .saturating_add(rule.time_secs)
        .saturating_sub(i64::from(active_offset_secs))
}

/// Parses POSIX `TZ` strings (fixed offset and standard `Mm.w.d[/time]` DST rules).
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn parse_posix_tz_offset(spec: &str, unix_secs: i64) -> Option<i32> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }
    let after_std = read_tz_abbr(trimmed)?;
    if after_std.is_empty() {
        return Some(0);
    }
    let (std_utoff, after_std_off) = parse_posix_offset_prefix(after_std)?;
    if after_std_off.is_empty() {
        return Some(std_utoff);
    }

    let after_dst = read_tz_abbr(after_std_off)?;
    let (dst_utoff, after_dst_off) = if after_dst.is_empty() || after_dst.starts_with(',') {
        (std_utoff.checked_add(3600)?, after_dst)
    } else {
        parse_posix_offset_prefix(after_dst)?
    };

    let rules_str = after_dst_off.strip_prefix(',')?;
    let (start_str, end_str) = rules_str.split_once(',')?;
    if end_str.contains(',') {
        return None;
    }
    let start_rule = parse_mwd_rule(start_str)?;
    let end_rule = parse_mwd_rule(end_str)?;

    let year = LocalDate::from_unix_secs(unix_secs.saturating_add(i64::from(std_utoff))).year;
    let start_utc = rule_transition_utc_secs(year, start_rule, std_utoff);
    let end_utc = rule_transition_utc_secs(year, end_rule, dst_utoff);
    let in_dst = if start_utc < end_utc {
        unix_secs >= start_utc && unix_secs < end_utc
    } else {
        unix_secs >= start_utc || unix_secs < end_utc
    };
    Some(if in_dst { dst_utoff } else { std_utoff })
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn resolve_tz_file_path(tz_trimmed: &str) -> Option<std::path::PathBuf> {
    let target = tz_trimmed.strip_prefix(':')?;
    if target.is_empty() {
        return Some(std::path::PathBuf::from("/etc/localtime"));
    }
    let path = std::path::Path::new(target);
    if target.starts_with('/') || path.is_absolute() {
        return Some(path.to_path_buf());
    }
    if path
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Some(std::path::Path::new("/usr/share/zoneinfo").join(path));
    }
    None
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
            if trimmed.starts_with(':') {
                return resolve_tz_file_path(trimmed)
                    .and_then(|path| local_date_from_tzif_path(&path, unix_secs))
                    .or_else(local_date_via_date_cmd);
            }
            let path = std::path::Path::new(trimmed);
            if path.is_absolute() {
                return local_date_from_tzif_path(path, unix_secs).or_else(local_date_via_date_cmd);
            }
            if path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                let zone_path = std::path::Path::new("/usr/share/zoneinfo").join(path);
                if let Some(date) = local_date_from_tzif_path(&zone_path, unix_secs) {
                    return Some(date);
                }
            }
            if let Some(offset) = parse_posix_tz_offset(trimmed, unix_secs) {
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

    fn build_test_tzif_v2(
        transitions: &[(i64, u8)],
        offsets_secs: &[i32],
        footer: Option<&str>,
    ) -> Vec<u8> {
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
        if let Some(f) = footer {
            out.push(b'\n');
            out.extend_from_slice(f.as_bytes());
            out.push(b'\n');
        }
        out
    }

    #[test]
    fn tzif_v2_parser_resolves_transitions_slim_dst_footer_and_rejects_malformed() {
        // Transition at 2026-12-03 17:00:00 UTC:
        // before: UTC+0, from 17:00 UTC onward: UTC+7 (+25200s) -> already 2026-12-04 locally.
        let t_1700_utc = 1_796_317_200_i64;
        let bytes = build_test_tzif_v2(&[(t_1700_utc, 1)], &[0, 25_200], None);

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

        // Slim TZif where transitions end in 2007 and 2026 DST comes from POSIX footer.
        let slim_ny = build_test_tzif_v2(
            &[(1_194_156_000, 0)],
            &[-18_000, -14_400],
            Some("EST5EDT,M3.2.0,M11.1.0"),
        );
        // 2026-03-08 06:59:59 UTC (just before 02:00 EST -> EDT)
        let ny_spring_before = 1_772_953_199_i64;
        assert_eq!(
            utc_offset_from_tzif(&slim_ny, ny_spring_before),
            Some(-18_000)
        );
        assert_eq!(
            utc_offset_from_tzif(&slim_ny, ny_spring_before + 1),
            Some(-14_400)
        );
        // 2026-11-01 05:59:59 UTC (just before 02:00 EDT -> EST)
        let ny_fall_before = 1_793_512_799_i64;
        assert_eq!(
            utc_offset_from_tzif(&slim_ny, ny_fall_before),
            Some(-14_400)
        );
        assert_eq!(
            utc_offset_from_tzif(&slim_ny, ny_fall_before + 1),
            Some(-18_000)
        );

        assert_eq!(utc_offset_from_tzif(b"not-tzif", 0), None);
        assert_eq!(utc_offset_from_tzif(&bytes[..20], 0), None);
    }

    #[test]
    fn posix_tz_offset_handles_fixed_dst_week5_southern_hemisphere_and_rejects_malformed() {
        assert_eq!(parse_posix_tz_offset("UTC", 0), Some(0));
        assert_eq!(parse_posix_tz_offset("UTC0", 0), Some(0));
        assert_eq!(parse_posix_tz_offset("<+07>-7", 0), Some(25_200));
        assert_eq!(parse_posix_tz_offset("ICT-7", 0), Some(25_200));
        assert_eq!(parse_posix_tz_offset("EST5", 0), Some(-18_000));
        assert_eq!(parse_posix_tz_offset("IST-5:30", 0), Some(19_800));

        // Europe/London week 5 (last Sunday of March at 01:00 UTC, last Sunday of October at 01:00 UTC)
        let london_spring_2026 = 1_774_746_000_i64; // 2026-03-29 01:00:00 UTC
        assert_eq!(
            parse_posix_tz_offset("GMT0BST,M3.5.0/1,M10.5.0", london_spring_2026 - 1),
            Some(0)
        );
        assert_eq!(
            parse_posix_tz_offset("GMT0BST,M3.5.0/1,M10.5.0", london_spring_2026),
            Some(3_600)
        );
        let london_fall_2026 = 1_792_890_000_i64; // 2026-10-25 01:00:00 UTC
        assert_eq!(
            parse_posix_tz_offset("GMT0BST,M3.5.0/1,M10.5.0", london_fall_2026 - 1),
            Some(3_600)
        );
        assert_eq!(
            parse_posix_tz_offset("GMT0BST,M3.5.0/1,M10.5.0", london_fall_2026),
            Some(0)
        );

        // Southern hemisphere: Australia/Sydney (Jan = AEDT +11, Jul = AEST +10)
        let jan_2026 = 1_768_435_200_i64; // 2026-01-15 00:00:00 UTC
        let jul_2026 = 1_784_073_600_i64; // 2026-07-15 00:00:00 UTC
        assert_eq!(
            parse_posix_tz_offset("AEST-10AEDT,M10.1.0,M4.1.0/3", jan_2026),
            Some(39_600)
        );
        assert_eq!(
            parse_posix_tz_offset("AEST-10AEDT,M10.1.0,M4.1.0/3", jul_2026),
            Some(36_000)
        );

        // Malformed rejections
        assert_eq!(parse_posix_tz_offset("", 0), None);
        assert_eq!(parse_posix_tz_offset("<>0", 0), None);
        assert_eq!(parse_posix_tz_offset("<ab>0", 0), None);
        assert_eq!(parse_posix_tz_offset("UTC-+5", 0), None);
        assert_eq!(parse_posix_tz_offset("UTC+-5", 0), None);
        assert_eq!(parse_posix_tz_offset("EST5EDT", 0), None);
    }

    #[test]
    fn resolve_tz_file_path_handles_colon_variants_and_blocks_traversal() {
        assert_eq!(
            resolve_tz_file_path(":Asia/Ho_Chi_Minh"),
            Some(std::path::PathBuf::from(
                "/usr/share/zoneinfo/Asia/Ho_Chi_Minh"
            ))
        );
        assert_eq!(
            resolve_tz_file_path(":"),
            Some(std::path::PathBuf::from("/etc/localtime"))
        );
        assert_eq!(
            resolve_tz_file_path(":/custom/tz"),
            Some(std::path::PathBuf::from("/custom/tz"))
        );
        assert_eq!(resolve_tz_file_path(":../etc/passwd"), None);
        assert_eq!(resolve_tz_file_path("Asia/Ho_Chi_Minh"), None);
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

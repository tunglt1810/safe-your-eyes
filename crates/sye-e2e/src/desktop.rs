use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleWindow {
    pub handle: isize,
    pub title: String,
    pub width: i32,
    pub height: i32,
}

#[must_use]
pub fn active_display_count() -> usize {
    #[cfg(target_os = "linux")]
    {
        linux::active_display_count()
    }
    #[cfg(target_os = "macos")]
    {
        macos::active_display_count()
    }
    #[cfg(windows)]
    {
        windows::active_display_count()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        1
    }
}

#[must_use]
pub fn visible_windows(pid: u32) -> Vec<VisibleWindow> {
    #[cfg(target_os = "linux")]
    {
        linux::visible_windows(pid)
    }
    #[cfg(target_os = "macos")]
    {
        macos::visible_windows(pid)
    }
    #[cfg(windows)]
    {
        windows::visible_windows(pid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = pid;
        Vec::new()
    }
}

#[must_use]
pub fn windows_titled(title: &str) -> Vec<VisibleWindow> {
    #[cfg(target_os = "linux")]
    {
        linux::windows_titled(title)
    }
    #[cfg(windows)]
    {
        windows::windows_titled(title)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = title;
        Vec::new()
    }
}

pub fn close_window(handle: isize) {
    #[cfg(target_os = "linux")]
    linux::close_window(handle);
    #[cfg(windows)]
    windows::close_window(handle);
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = handle;
}

#[cfg(target_os = "macos")]
pub fn macos_request_quit(pid: u32) {
    macos::request_quit(pid);
}

#[must_use]
pub fn wait_for_windows(
    pid: u32,
    min_count: usize,
    min_width: i32,
    min_height: i32,
    timeout: Duration,
) -> Vec<VisibleWindow> {
    let deadline = Instant::now() + timeout;
    let mut last = Vec::new();
    while Instant::now() < deadline {
        let found: Vec<VisibleWindow> = visible_windows(pid)
            .into_iter()
            .filter(|w| w.width >= min_width && w.height >= min_height)
            .collect();
        if found.len() >= min_count {
            return found;
        }
        last = found;
        thread::sleep(Duration::from_millis(200));
    }
    panic!(
        "Expected >= {min_count} visible window(s) (>= {min_width}x{min_height}) for pid {pid} within {:.1}s; saw {last:?}",
        timeout.as_secs_f64()
    );
}

#[cfg(target_os = "linux")]
mod linux {
    use std::process::{Command, Stdio};

    use super::VisibleWindow;

    pub(super) fn active_display_count() -> usize {
        let out = Command::new("xrandr")
            .arg("--listmonitors")
            .stderr(Stdio::null())
            .output()
            .unwrap_or_else(|err| panic!("failed to run xrandr --listmonitors: {err}"));
        assert!(
            out.status.success(),
            "xrandr --listmonitors failed with {}",
            out.status
        );
        let text = String::from_utf8_lossy(&out.stdout);
        let count = text
            .lines()
            .filter(|line| {
                let trimmed = line.trim_start();
                let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
                digits > 0 && trimmed.as_bytes().get(digits) == Some(&b':')
            })
            .count();
        assert!(count >= 1, "xrandr reported no active monitors: {text:?}");
        count
    }

    pub(super) fn visible_windows(pid: u32) -> Vec<VisibleWindow> {
        let pid_str = pid.to_string();
        search_windows(&["--pid", &pid_str])
    }

    pub(super) fn windows_titled(title: &str) -> Vec<VisibleWindow> {
        let escaped = escape_xdotool_regex(title);
        search_windows(&["--name", &escaped])
            .into_iter()
            .filter(|w| w.title == title)
            .collect()
    }

    pub(super) fn close_window(handle: isize) {
        // Under bare Xvfb without an EWMH window manager, Ctrl+W triggers GTK's close-request path.
        let handle_str = handle.to_string();
        let _ = Command::new("xdotool")
            .args(["key", "--window", &handle_str, "ctrl+w"])
            .output();
    }

    fn escape_xdotool_regex(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len() + 8);
        for ch in raw.chars() {
            if matches!(
                ch,
                '\\' | '.' | '^' | '$' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            ) {
                out.push('\\');
            }
            out.push(ch);
        }
        out
    }

    fn search_windows(search_args: &[&str]) -> Vec<VisibleWindow> {
        let Ok(proc) = Command::new("xdotool")
            .args(["search", "--onlyvisible"])
            .args(search_args)
            .output()
        else {
            return Vec::new();
        };
        if !proc.status.success() {
            return Vec::new();
        }
        let stdout = String::from_utf8_lossy(&proc.stdout);
        let mut windows = Vec::new();
        for raw_id in stdout.split_whitespace() {
            let Ok(wid) = raw_id.parse::<isize>() else {
                continue;
            };
            let Ok(info) = Command::new("xwininfo").args(["-id", raw_id]).output() else {
                continue;
            };
            if !info.status.success() {
                continue;
            }
            let text = String::from_utf8_lossy(&info.stdout);
            if !text.contains("Map State: IsViewable") {
                continue;
            }
            let width = parse_xwininfo_dim(&text, "Width:").unwrap_or(0);
            let height = parse_xwininfo_dim(&text, "Height:").unwrap_or(0);
            if width <= 0 || height <= 0 {
                continue;
            }
            let title = parse_xwininfo_title(&text);
            windows.push(VisibleWindow {
                handle: wid,
                title,
                width,
                height,
            });
        }
        windows
    }

    fn parse_xwininfo_dim(text: &str, label: &str) -> Option<i32> {
        let pos = text.find(label)?;
        let rest = text[pos + label.len()..].trim_start();
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    }

    fn parse_xwininfo_title(text: &str) -> String {
        for line in text.lines() {
            let trimmed = line.trim_start();
            if let Some(rest) = trimmed.strip_prefix("xwininfo: Window id:")
                && let Some(first_q) = rest.find('"')
                && let Some(last_q) = rest.rfind('"')
                && last_q > first_q
            {
                return rest[first_q + 1..last_q].to_owned();
            }
        }
        String::new()
    }
}

#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "Query Quartz onscreen windows and request AppKit app termination"
)]
mod macos {
    use std::ptr;

    use objc2_app_kit::NSRunningApplication;
    use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFString, CFType, CGRect};
    use objc2_core_graphics::{
        CGError, CGGetActiveDisplayList, CGRectMakeWithDictionaryRepresentation,
        CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowAlpha,
        kCGWindowBounds, kCGWindowName, kCGWindowNumber, kCGWindowOwnerPID,
    };

    use super::VisibleWindow;

    pub(super) fn active_display_count() -> usize {
        let mut count: u32 = 0;
        // SAFETY: `displays` is null so CoreGraphics writes only the active display count into `count`.
        let err = unsafe { CGGetActiveDisplayList(0, ptr::null_mut(), &raw mut count) };
        assert!(
            err == CGError::Success && count >= 1,
            "CGGetActiveDisplayList failed (err={err:?}, count={count})"
        );
        usize::try_from(count).unwrap_or(1)
    }

    pub(super) fn visible_windows(pid: u32) -> Vec<VisibleWindow> {
        let opts =
            CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
        let Some(list) = CGWindowListCopyWindowInfo(opts, kCGNullWindowID) else {
            return Vec::new();
        };
        // SAFETY: `CGWindowListCopyWindowInfo` returns a `CFArray` of `CFDictionary` (`CFType`) entries.
        let typed_list: &CFArray<CFType> = unsafe { list.cast_unchecked() };
        let target_pid = i64::from(pid);

        let mut windows = Vec::new();
        for idx in 0..typed_list.len() {
            let Some(item) = typed_list.get(idx) else {
                continue;
            };
            let Ok(raw_dict) = item.downcast::<CFDictionary>() else {
                continue;
            };
            // SAFETY: CoreGraphics window info dictionaries use `CFString` keys and `CFType` values.
            let dict: &CFDictionary<CFString, CFType> = unsafe { raw_dict.cast_unchecked() };
            let owner_pid = dict
                .get(unsafe { kCGWindowOwnerPID })
                .and_then(|v| v.downcast::<CFNumber>().ok())
                .and_then(|n| n.as_i64());
            if owner_pid != Some(target_pid) {
                continue;
            }
            let alpha = dict
                .get(unsafe { kCGWindowAlpha })
                .and_then(|v| v.downcast::<CFNumber>().ok())
                .and_then(|n| n.as_f64())
                .unwrap_or(1.0);
            if alpha <= 0.0 {
                continue;
            }
            let Some(bounds_dict) = dict
                .get(unsafe { kCGWindowBounds })
                .and_then(|v| v.downcast::<CFDictionary>().ok())
            else {
                continue;
            };
            let mut rect = CGRect::default();
            // SAFETY: `bounds_dict` is a `CFDictionary` and `rect` is writable storage.
            let ok = unsafe {
                CGRectMakeWithDictionaryRepresentation(Some(&*bounds_dict), &raw mut rect)
            };
            if !ok {
                continue;
            }
            let width = rect.size.width as i32;
            let height = rect.size.height as i32;
            if width <= 0 || height <= 0 {
                continue;
            }
            let handle = dict
                .get(unsafe { kCGWindowNumber })
                .and_then(|v| v.downcast::<CFNumber>().ok())
                .and_then(|n| n.as_i64())
                .and_then(|n| isize::try_from(n).ok())
                .unwrap_or(0);
            let title = dict
                .get(unsafe { kCGWindowName })
                .and_then(|v| v.downcast::<CFString>().ok())
                .map(|s| s.to_string())
                .unwrap_or_default();
            windows.push(VisibleWindow {
                handle,
                title,
                width,
                height,
            });
        }
        windows
    }

    pub(super) fn request_quit(pid: u32) {
        let raw_pid = i32::try_from(pid)
            .unwrap_or_else(|err| panic!("pid {pid} out of range for i32: {err}"));
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(raw_pid)
            .unwrap_or_else(|| {
                panic!("NSRunningApplication.runningApplicationWithProcessIdentifier({pid}) returned nil")
            });
        assert!(
            app.terminate(),
            "NSRunningApplication.terminate failed for pid {pid}"
        );
    }
}

#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "Query Win32 top-level windows and post WM_CLOSE in GUI smoke tests"
)]
mod windows {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, TRUE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetSystemMetrics, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SM_CMONITORS, WM_CLOSE,
    };
    use windows_sys::core::BOOL;

    use super::VisibleWindow;

    pub(super) fn active_display_count() -> usize {
        // SAFETY: `SM_CMONITORS` is a standard read-only system metric.
        let raw = unsafe { GetSystemMetrics(SM_CMONITORS) };
        usize::try_from(raw.max(1)).unwrap_or(1)
    }

    pub(super) fn visible_windows(pid: u32) -> Vec<VisibleWindow> {
        enum_windows(Some(pid), None)
    }

    pub(super) fn windows_titled(title: &str) -> Vec<VisibleWindow> {
        enum_windows(None, Some(title))
    }

    pub(super) fn close_window(handle: isize) {
        let hwnd: HWND = handle as HWND;
        // SAFETY: `hwnd` was enumerated as a live top-level window handle.
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }

    struct EnumState<'a> {
        pid: Option<u32>,
        title: Option<&'a str>,
        out: Vec<VisibleWindow>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points to the live `EnumState` on `enum_windows`'s stack frame.
        let state = unsafe { &mut *(lparam as *mut EnumState<'_>) };
        // SAFETY: `hwnd` is a top-level window handle supplied by `EnumWindows`.
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return TRUE;
        }
        let mut owner_pid: u32 = 0;
        // SAFETY: `owner_pid` is writable storage.
        unsafe { GetWindowThreadProcessId(hwnd, &raw mut owner_pid) };
        if let Some(expected_pid) = state.pid
            && owner_pid != expected_pid
        {
            return TRUE;
        }
        let mut rect = RECT::default();
        // SAFETY: `rect` is writable storage.
        if unsafe { GetWindowRect(hwnd, &raw mut rect) } == 0 {
            return TRUE;
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 {
            return TRUE;
        }
        // SAFETY: reads the window text length and copies at most `len + 1` UTF-16 units.
        let win_title = unsafe {
            let len = GetWindowTextLengthW(hwnd).max(0);
            let mut buf = vec![0u16; usize::try_from(len).unwrap_or(0) + 1];
            let written = GetWindowTextW(
                hwnd,
                buf.as_mut_ptr(),
                i32::try_from(buf.len()).unwrap_or(i32::MAX),
            );
            let used = usize::try_from(written.max(0)).unwrap_or(0).min(buf.len());
            String::from_utf16_lossy(&buf[..used])
        };
        if let Some(expected_title) = state.title
            && win_title != expected_title
        {
            return TRUE;
        }
        state.out.push(VisibleWindow {
            handle: hwnd as isize,
            title: win_title,
            width,
            height,
        });
        TRUE
    }

    fn enum_windows(pid: Option<u32>, title: Option<&str>) -> Vec<VisibleWindow> {
        let mut state = EnumState {
            pid,
            title,
            out: Vec::new(),
        };
        let ptr = (&raw mut state) as LPARAM;
        // SAFETY: `state` outlives `EnumWindows` and is only accessed on this thread during enumeration.
        unsafe {
            EnumWindows(Some(enum_proc), ptr);
        }
        state.out
    }
}

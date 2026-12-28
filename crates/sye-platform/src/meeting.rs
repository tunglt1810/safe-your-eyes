#[cfg(any(target_os = "linux", test))]
use std::fs;
#[cfg(any(target_os = "linux", test))]
use std::path::Path;

#[cfg(any(target_os = "linux", test))]
use sye_core::{
    is_active_call_helper_process, is_excluded_meeting_process, is_meeting_window_title,
};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct MeetingSnapshot {
    pub(crate) detected: bool,
    pub(crate) app_names: Vec<String>,
}

impl MeetingSnapshot {
    pub(crate) fn push_app(&mut self, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        self.detected = true;
        let lower = trimmed.to_lowercase();
        if !self
            .app_names
            .iter()
            .any(|existing| existing.to_lowercase() == lower)
        {
            self.app_names.push(trimmed.to_owned());
        }
    }

    pub(crate) const fn mark_detected(&mut self) {
        self.detected = true;
    }

    #[cfg(any(target_os = "linux", test))]
    fn merge(&mut self, other: Self) {
        if other.detected {
            self.detected = true;
        }
        for name in other.app_names {
            self.push_app(&name);
        }
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct X11WindowInfo {
    pub(crate) process_name: Option<String>,
    pub(crate) title: String,
}

#[cfg(target_os = "macos")]
pub(crate) fn query_meeting_snapshot() -> MeetingSnapshot {
    macos_impl::query_meeting_snapshot()
}

#[cfg(target_os = "windows")]
pub(crate) fn query_meeting_snapshot() -> MeetingSnapshot {
    windows_impl::query_meeting_snapshot()
}

#[cfg(target_os = "linux")]
pub(crate) fn query_meeting_snapshot_linux(x11_windows: &[X11WindowInfo]) -> MeetingSnapshot {
    linux_impl::query_meeting_snapshot(x11_windows)
}

#[cfg(any(target_os = "linux", test))]
fn parse_pactl_prop_line(line: &str) -> Option<(&str, &str)> {
    let (key, raw_val) = line.split_once('=')?;
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    let val = raw_val.trim();
    let val = val
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(val)
        .trim();
    Some((key, val))
}

#[cfg(any(target_os = "linux", test))]
#[derive(Default)]
struct PactlStreamBlock<'a> {
    active: bool,
    corked: bool,
    stream_monitor: bool,
    media_name: Option<&'a str>,
    media_role: Option<&'a str>,
    app_id: Option<&'a str>,
    app_name: Option<&'a str>,
    process_binary: Option<&'a str>,
}

#[cfg(any(target_os = "linux", test))]
impl<'a> PactlStreamBlock<'a> {
    fn feed_line(&mut self, trimmed: &'a str) {
        if let Some((key, val)) = parse_pactl_prop_line(trimmed) {
            match key {
                "stream.monitor" => {
                    self.stream_monitor = val.eq_ignore_ascii_case("true") || val == "1";
                }
                "media.name" => self.media_name = Some(val),
                "media.role" => self.media_role = Some(val),
                "application.id" => self.app_id = Some(val),
                "application.name" => self.app_name = Some(val),
                "application.process.binary" => self.process_binary = Some(val),
                _ => {}
            }
            return;
        }
        if let Some((key, val)) = trimmed.split_once(':')
            && key.trim().eq_ignore_ascii_case("Corked")
        {
            self.corked = val.trim().eq_ignore_ascii_case("yes");
        }
    }

    fn candidate_name(&self) -> Option<String> {
        self.process_binary
            .and_then(crate::dnd::extract_executable_file_name)
            .or_else(|| {
                self.app_name
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
    }

    fn is_excluded_stream(&self) -> bool {
        self.stream_monitor
            || self
                .media_name
                .is_some_and(|name| name.eq_ignore_ascii_case("peak detect"))
            || self.media_role.is_some_and(|role| {
                role.eq_ignore_ascii_case("dsp") || role.eq_ignore_ascii_case("filter")
            })
            || is_excluded_meeting_process(self.process_binary)
            || is_excluded_meeting_process(self.app_name)
            || self.app_id.is_some_and(|id| {
                id.eq_ignore_ascii_case("org.PulseAudio.pavucontrol")
                    || is_excluded_meeting_process(Some(id))
            })
    }
}

#[cfg(any(target_os = "linux", test))]
fn parse_pactl_source_outputs(output: &str) -> MeetingSnapshot {
    let mut snapshot = MeetingSnapshot::default();
    let mut block = PactlStreamBlock::default();

    let flush = |blk: &PactlStreamBlock<'_>, out: &mut MeetingSnapshot| {
        if !blk.active || blk.corked || blk.is_excluded_stream() {
            return;
        }
        if let Some(name) = blk.candidate_name() {
            if !is_excluded_meeting_process(Some(&name)) {
                out.push_app(&name);
            }
        } else {
            out.mark_detected();
        }
    };

    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Source Output #") {
            flush(&block, &mut snapshot);
            block = PactlStreamBlock {
                active: true,
                ..PactlStreamBlock::default()
            };
        } else if block.active {
            block.feed_line(trimmed);
        }
    }
    flush(&block, &mut snapshot);
    snapshot
}

#[cfg(any(target_os = "linux", test))]
fn parse_pactl_sink_inputs(output: &str) -> MeetingSnapshot {
    let mut snapshot = MeetingSnapshot::default();
    let mut block = PactlStreamBlock::default();

    let flush = |blk: &PactlStreamBlock<'_>, out: &mut MeetingSnapshot| {
        if !blk.active || blk.corked {
            return;
        }
        let is_call_role = blk.media_role.is_some_and(|role| {
            role.eq_ignore_ascii_case("phone") || role.eq_ignore_ascii_case("communication")
        });
        if !is_call_role || blk.is_excluded_stream() {
            return;
        }
        if let Some(name) = blk.candidate_name() {
            if !is_excluded_meeting_process(Some(&name)) {
                out.push_app(&name);
            }
        } else {
            out.mark_detected();
        }
    };

    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Sink Input #") {
            flush(&block, &mut snapshot);
            block = PactlStreamBlock {
                active: true,
                ..PactlStreamBlock::default()
            };
        } else if block.active {
            block.feed_line(trimmed);
        }
    }
    flush(&block, &mut snapshot);
    snapshot
}

#[cfg(any(target_os = "linux", test))]
fn is_alsa_substream_running(status: &str) -> bool {
    status.lines().any(|line| {
        line.trim().split_once(':').is_some_and(|(key, val)| {
            key.trim().eq_ignore_ascii_case("state") && val.trim().eq_ignore_ascii_case("RUNNING")
        })
    })
}

#[cfg(any(target_os = "linux", test))]
fn has_running_alsa_capture_in(asound_root: &Path) -> bool {
    let Ok(cards) = fs::read_dir(asound_root) else {
        return false;
    };
    for card in cards.flatten() {
        let Some(card_name) = card.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !card_name.starts_with("card") {
            continue;
        }
        let Ok(pcms) = fs::read_dir(card.path()) else {
            continue;
        };
        for pcm in pcms.flatten() {
            let Some(pcm_name) = pcm.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !(pcm_name.starts_with("pcm") && pcm_name.ends_with('c')) {
                continue;
            }
            let Ok(subs) = fs::read_dir(pcm.path()) else {
                continue;
            };
            for sub in subs.flatten() {
                let Some(sub_name) = sub.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if !sub_name.starts_with("sub") {
                    continue;
                }
                if fs::read_to_string(sub.path().join("status"))
                    .ok()
                    .is_some_and(|content| is_alsa_substream_running(&content))
                {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(all(unix, any(target_os = "linux", test)))]
fn matches_proc_uid(meta: &fs::Metadata, expected_uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    meta.uid() == expected_uid
}

#[cfg(all(unix, any(target_os = "linux", test)))]
fn proc_uses_video_device(proc_dir: &Path) -> bool {
    let Ok(fds) = fs::read_dir(proc_dir.join("fd")) else {
        return false;
    };
    for fd in fds.flatten() {
        if let Ok(target) = fs::read_link(fd.path())
            && target.to_string_lossy().starts_with("/dev/video")
        {
            return true;
        }
    }
    false
}

#[cfg(all(unix, any(target_os = "linux", test)))]
fn collect_linux_camera_users_in(
    proc_root: &Path,
    self_pid: u32,
    my_uid: Option<u32>,
    snapshot: &mut MeetingSnapshot,
) {
    let Ok(entries) = fs::read_dir(proc_root) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == 0 || pid == self_pid {
            continue;
        }
        if let Some(uid) = my_uid {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !matches_proc_uid(&meta, uid) {
                continue;
            }
        }
        let proc_dir = entry.path();
        let (process_name, _) = crate::dnd::read_proc_identity(&proc_dir);
        if is_excluded_meeting_process(process_name.as_deref()) {
            continue;
        }
        if is_active_call_helper_process(process_name.as_deref()) {
            if let Some(name) = process_name.as_deref() {
                snapshot.push_app(name);
            }
            continue;
        }
        if proc_uses_video_device(&proc_dir) {
            if let Some(name) = process_name.as_deref() {
                snapshot.push_app(name);
            } else {
                snapshot.mark_detected();
            }
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn collect_x11_window_meetings(x11_windows: &[X11WindowInfo], snapshot: &mut MeetingSnapshot) {
    for win in x11_windows {
        let proc_name = win.process_name.as_deref();
        if is_excluded_meeting_process(proc_name) {
            continue;
        }
        if is_active_call_helper_process(proc_name)
            || is_meeting_window_title(proc_name, &win.title)
        {
            if let Some(name) = proc_name {
                snapshot.push_app(name);
            } else {
                snapshot.mark_detected();
            }
        }
    }
}

#[cfg(any(target_os = "windows", test))]
fn decode_windows_consent_store_nonpackaged_name(subkey_name: &str) -> Option<String> {
    let trimmed = subkey_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let decoded = trimmed.replace('#', "\\");
    crate::dnd::extract_executable_file_name(&decoded)
}

#[cfg(any(target_os = "windows", test))]
fn normalize_windows_uwp_app_name(subkey_name: &str) -> Option<String> {
    let trimmed = subkey_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed
        .rsplit_once('_')
        .map(|(prefix, _)| prefix.trim())
        .filter(|prefix| !prefix.is_empty())
        .unwrap_or(trimmed);
    Some(normalized.to_owned())
}

#[cfg(any(target_os = "windows", test))]
const WINDOWS_FILETIME_UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
#[cfg(any(target_os = "windows", test))]
const WINDOWS_BOOT_SKEW_TOLERANCE_TICKS: u64 = 600_000_000;

#[cfg(any(target_os = "windows", test))]
fn compute_windows_boot_floor_filetime(unix_epoch_nanos: u128, uptime_ms: u64) -> Option<u64> {
    let unix_ticks = u64::try_from(unix_epoch_nanos / 100).ok()?;
    let now_filetime = WINDOWS_FILETIME_UNIX_EPOCH_TICKS.checked_add(unix_ticks)?;
    let uptime_ticks = uptime_ms.saturating_mul(10_000);
    Some(
        now_filetime
            .saturating_sub(uptime_ticks)
            .saturating_sub(WINDOWS_BOOT_SKEW_TOLERANCE_TICKS),
    )
}

#[cfg(any(target_os = "windows", test))]
const fn is_windows_consent_timestamp_active(
    start: Option<u64>,
    stop: Option<u64>,
    boot_floor_filetime: Option<u64>,
) -> bool {
    let (Some(start_ticks), Some(0)) = (start, stop) else {
        return false;
    };
    if start_ticks == 0 {
        return false;
    }
    if let Some(floor) = boot_floor_filetime {
        start_ticks >= floor
    } else {
        true
    }
}

#[cfg(any(target_os = "windows", test))]
fn should_accept_windows_render_comm_session(
    comm_endpoint_id: Option<&str>,
    console_endpoint_id: Option<&str>,
    process_name: Option<&str>,
) -> bool {
    comm_endpoint_id.is_some_and(|_| comm_endpoint_id != console_endpoint_id)
        || sye_core::is_known_communication_app(process_name)
}

#[cfg(any(target_os = "macos", test))]
fn is_macos_excluded_audio_device(name: Option<&str>, is_virtual_transport: bool) -> bool {
    is_virtual_transport || name.is_some_and(sye_core::is_excluded_virtual_device)
}

#[cfg(any(target_os = "macos", test))]
fn is_macos_excluded_camera_device(name: Option<&str>) -> bool {
    name.is_some_and(sye_core::is_excluded_virtual_device)
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MacOsInputDeviceState {
    RunningPhysical,
    Idle,
    Unavailable,
}

#[cfg(any(target_os = "macos", test))]
fn is_macos_aggregate_excluded<T>(
    sub_devices: Option<impl IntoIterator<Item = T>>,
    mut has_physical_input: impl FnMut(&T) -> bool,
) -> bool {
    let Some(sub_devices) = sub_devices else {
        return false;
    };
    !sub_devices.into_iter().any(|sub| has_physical_input(&sub))
}

#[cfg(any(target_os = "macos", test))]
fn classify_macos_input_devices<T>(
    devices: Option<impl IntoIterator<Item = T>>,
    mut is_physical_input: impl FnMut(&T) -> bool,
    mut is_running: impl FnMut(&T) -> bool,
) -> MacOsInputDeviceState {
    let Some(devices) = devices else {
        return MacOsInputDeviceState::Unavailable;
    };
    for dev in devices {
        if !is_physical_input(&dev) {
            continue;
        }
        if is_running(&dev) {
            return MacOsInputDeviceState::RunningPhysical;
        }
    }
    MacOsInputDeviceState::Idle
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MacOsProcessInputBinding {
    Physical,
    VirtualOnly,
    NoInputDevice,
    Unknown,
}

#[cfg(any(target_os = "macos", test))]
fn classify_macos_process_input_binding<T>(
    device_ids: Option<impl IntoIterator<Item = T>>,
    mut is_known_excluded: impl FnMut(&T) -> bool,
) -> MacOsProcessInputBinding {
    let Some(device_ids) = device_ids else {
        return MacOsProcessInputBinding::Unknown;
    };
    let mut saw_any = false;
    for dev_id in device_ids {
        saw_any = true;
        if !is_known_excluded(&dev_id) {
            return MacOsProcessInputBinding::Physical;
        }
    }
    if saw_any {
        MacOsProcessInputBinding::VirtualOnly
    } else {
        MacOsProcessInputBinding::NoInputDevice
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct MacOsActiveInputProcess {
    excluded: bool,
    app_id: Option<String>,
    binding: MacOsProcessInputBinding,
}

#[cfg(any(target_os = "macos", test))]
fn apply_macos_mic_detection(
    input_state: MacOsInputDeviceState,
    process_list: Option<&[MacOsActiveInputProcess]>,
    snapshot: &mut MeetingSnapshot,
) {
    if input_state == MacOsInputDeviceState::Idle {
        return;
    }
    let Some(processes) = process_list else {
        if input_state == MacOsInputDeviceState::RunningPhysical {
            snapshot.mark_detected();
        }
        return;
    };
    let has_physical_process = processes
        .iter()
        .any(|proc_info| proc_info.binding == MacOsProcessInputBinding::Physical);
    for proc_info in processes {
        if proc_info.excluded {
            continue;
        }
        let accepted = match proc_info.binding {
            MacOsProcessInputBinding::Physical | MacOsProcessInputBinding::Unknown => true,
            MacOsProcessInputBinding::VirtualOnly => has_physical_process,
            MacOsProcessInputBinding::NoInputDevice => false,
        };
        if !accepted {
            continue;
        }
        if let Some(app_id) = proc_info
            .app_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            snapshot.push_app(app_id);
        } else {
            snapshot.mark_detected();
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use std::fs;
    use std::os::unix::fs::MetadataExt as _;
    use std::path::Path;
    use std::process::Command;

    use super::{
        MeetingSnapshot, X11WindowInfo, collect_linux_camera_users_in, collect_x11_window_meetings,
        has_running_alsa_capture_in, parse_pactl_sink_inputs, parse_pactl_source_outputs,
    };

    fn run_pactl(subcommand: &str) -> Option<String> {
        let output = Command::new("pactl")
            .env("LC_ALL", "C")
            .args(["list", subcommand])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub(super) fn query_meeting_snapshot(x11_windows: &[X11WindowInfo]) -> MeetingSnapshot {
        let mut snapshot = MeetingSnapshot::default();

        if let Some(stdout) = run_pactl("source-outputs") {
            snapshot.merge(parse_pactl_source_outputs(&stdout));
        } else if has_running_alsa_capture_in(Path::new("/proc/asound")) {
            snapshot.mark_detected();
        }

        if let Some(stdout) = run_pactl("sink-inputs") {
            snapshot.merge(parse_pactl_sink_inputs(&stdout));
        }

        let my_uid = fs::metadata("/proc/self").ok().map(|meta| meta.uid());
        collect_linux_camera_users_in(
            Path::new("/proc"),
            std::process::id(),
            my_uid,
            &mut snapshot,
        );
        collect_x11_window_meetings(x11_windows, &mut snapshot);

        snapshot
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::{self, NonNull};

    use objc2::rc::autoreleasepool;
    use objc2_app_kit::{NSRunningApplication, NSWorkspace};
    use objc2_core_foundation::{CFRetained, CFString};
    use sye_core::{is_active_call_helper_process, is_excluded_meeting_process};

    use super::{
        MacOsActiveInputProcess, MacOsInputDeviceState, MeetingSnapshot, apply_macos_mic_detection,
        classify_macos_input_devices, classify_macos_process_input_binding,
        is_macos_aggregate_excluded, is_macos_excluded_audio_device,
        is_macos_excluded_camera_device,
    };
    use crate::dnd::extract_executable_file_name;

    const fn fourcc(bytes: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*bytes)
    }

    const K_AUDIO_OBJECT_SYSTEM_OBJECT: u32 = 1;
    const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = fourcc(b"glob");
    const K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT: u32 = fourcc(b"inpt");
    const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;
    const K_AUDIO_OBJECT_PROPERTY_NAME: u32 = fourcc(b"lnam");
    const K_AUDIO_HARDWARE_PROPERTY_DEVICES: u32 = fourcc(b"dev#");
    const K_AUDIO_HARDWARE_PROPERTY_PROCESS_OBJECT_LIST: u32 = fourcc(b"prs#");
    const K_AUDIO_PROCESS_PROPERTY_PID: u32 = fourcc(b"ppid");
    const K_AUDIO_PROCESS_PROPERTY_BUNDLE_ID: u32 = fourcc(b"pbid");
    const K_AUDIO_PROCESS_PROPERTY_DEVICES: u32 = fourcc(b"pdv#");
    const K_AUDIO_PROCESS_PROPERTY_IS_RUNNING_INPUT: u32 = fourcc(b"piri");
    const K_AUDIO_DEVICE_PROPERTY_TRANSPORT_TYPE: u32 = fourcc(b"tran");
    const K_AUDIO_DEVICE_TRANSPORT_TYPE_AGGREGATE: u32 = fourcc(b"grup");
    const K_AUDIO_DEVICE_TRANSPORT_TYPE_AUTO_AGGREGATE: u32 = fourcc(b"fgrp");
    const K_AUDIO_DEVICE_TRANSPORT_TYPE_VIRTUAL: u32 = fourcc(b"virt");
    const K_AUDIO_AGGREGATE_DEVICE_PROPERTY_ACTIVE_SUB_DEVICE_LIST: u32 = fourcc(b"agrp");
    const K_AUDIO_DEVICE_PROPERTY_STREAMS: u32 = fourcc(b"stm#");
    const K_AUDIO_DEVICE_PROPERTY_DEVICE_IS_RUNNING_SOMEWHERE: u32 = fourcc(b"gone");

    const K_CMIO_OBJECT_SYSTEM_OBJECT: u32 = 1;
    const K_CMIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = fourcc(b"glob");
    const K_CMIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;
    const K_CMIO_OBJECT_PROPERTY_NAME: u32 = fourcc(b"lnam");
    const K_CMIO_HARDWARE_PROPERTY_DEVICES: u32 = fourcc(b"dev#");
    const K_CMIO_DEVICE_PROPERTY_DEVICE_IS_RUNNING_SOMEWHERE: u32 = fourcc(b"gone");

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioObjectPropertyAddress {
        m_selector: u32,
        m_scope: u32,
        m_element: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CmioObjectPropertyAddress {
        m_selector: u32,
        m_scope: u32,
        m_element: u32,
    }

    #[link(name = "CoreAudio", kind = "framework")]
    #[expect(unsafe_code, reason = "CoreAudio framework FFI")]
    unsafe extern "C" {
        fn AudioObjectHasProperty(
            in_object_id: u32,
            in_address: *const AudioObjectPropertyAddress,
        ) -> u8;
        fn AudioObjectGetPropertyDataSize(
            in_object_id: u32,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            out_data_size: *mut u32,
        ) -> i32;
        fn AudioObjectGetPropertyData(
            in_object_id: u32,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            io_data_size: *mut u32,
            out_data: *mut c_void,
        ) -> i32;
    }

    #[link(name = "CoreMediaIO", kind = "framework")]
    #[expect(unsafe_code, reason = "CoreMediaIO framework FFI")]
    unsafe extern "C" {
        fn CMIOObjectHasProperty(object_id: u32, address: *const CmioObjectPropertyAddress) -> u8;
        fn CMIOObjectGetPropertyDataSize(
            object_id: u32,
            address: *const CmioObjectPropertyAddress,
            qualifier_data_size: u32,
            qualifier_data: *const c_void,
            data_size: *mut u32,
        ) -> i32;
        fn CMIOObjectGetPropertyData(
            object_id: u32,
            address: *const CmioObjectPropertyAddress,
            qualifier_data_size: u32,
            qualifier_data: *const c_void,
            data_size: u32,
            data_used: *mut u32,
            data: *mut c_void,
        ) -> i32;
    }

    fn take_cf_string(raw: *const CFString) -> Option<String> {
        let ptr = NonNull::new(raw.cast_mut())?;
        // SAFETY: CoreAudio and CoreMediaIO return a `+1` retained `CFStringRef` for
        // `CFString` properties; wrapping with `CFRetained::from_raw` releases it on drop.
        #[expect(unsafe_code, reason = "Release CoreFoundation CFStringRef")]
        let retained = unsafe { CFRetained::<CFString>::from_raw(ptr) };
        let text = retained.to_string();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    }

    fn read_audio_u32(object_id: u32, selector: u32) -> Option<u32> {
        let addr = AudioObjectPropertyAddress {
            m_selector: selector,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut size = u32::try_from(size_of::<u32>()).ok()?;
        let mut val: u32 = 0;
        // SAFETY: `addr` and `val` are valid stack allocations matching `size` bytes.
        #[expect(unsafe_code, reason = "CoreAudio u32 property query")]
        let status = unsafe {
            AudioObjectGetPropertyData(
                object_id,
                &raw const addr,
                0,
                ptr::null(),
                &raw mut size,
                (&raw mut val).cast::<c_void>(),
            )
        };
        if status == 0 { Some(val) } else { None }
    }

    fn read_audio_i32(object_id: u32, selector: u32) -> Option<i32> {
        let addr = AudioObjectPropertyAddress {
            m_selector: selector,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut size = u32::try_from(size_of::<i32>()).ok()?;
        let mut val: i32 = 0;
        // SAFETY: `addr` and `val` are valid stack allocations matching `size` bytes.
        #[expect(unsafe_code, reason = "CoreAudio pid_t property query")]
        let status = unsafe {
            AudioObjectGetPropertyData(
                object_id,
                &raw const addr,
                0,
                ptr::null(),
                &raw mut size,
                (&raw mut val).cast::<c_void>(),
            )
        };
        if status == 0 { Some(val) } else { None }
    }

    fn read_audio_cf_string(object_id: u32, selector: u32) -> Option<String> {
        let addr = AudioObjectPropertyAddress {
            m_selector: selector,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut size = u32::try_from(size_of::<*const CFString>()).ok()?;
        let mut cf_str: *const CFString = ptr::null();
        // SAFETY: `cf_str` holds a pointer-sized output buffer receiving a `+1` CFStringRef.
        #[expect(unsafe_code, reason = "CoreAudio CFString property query")]
        let status = unsafe {
            AudioObjectGetPropertyData(
                object_id,
                &raw const addr,
                0,
                ptr::null(),
                &raw mut size,
                (&raw mut cf_str).cast::<c_void>(),
            )
        };
        if status != 0 {
            return None;
        }
        take_cf_string(cf_str)
    }

    fn read_audio_object_id_list(object_id: u32, selector: u32, scope: u32) -> Option<Vec<u32>> {
        let addr = AudioObjectPropertyAddress {
            m_selector: selector,
            m_scope: scope,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        // SAFETY: `addr` is a valid `AudioObjectPropertyAddress` for `object_id`.
        #[expect(unsafe_code, reason = "CoreAudio property availability check")]
        let has_prop = unsafe { AudioObjectHasProperty(object_id, &raw const addr) };
        if has_prop == 0 {
            return None;
        }
        let mut size: u32 = 0;
        // SAFETY: `addr` and `size` are valid stack references.
        #[expect(unsafe_code, reason = "CoreAudio array size query")]
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                object_id,
                &raw const addr,
                0,
                ptr::null(),
                &raw mut size,
            )
        };
        if status != 0 {
            return None;
        }
        let elem_size = size_of::<u32>();
        let byte_len = usize::try_from(size).ok()?;
        if byte_len == 0 {
            return Some(Vec::new());
        }
        if byte_len % elem_size != 0 {
            return None;
        }
        let count = byte_len / elem_size;
        let mut ids = vec![0u32; count];
        let mut io_size = size;
        // SAFETY: `ids` has capacity `io_size` bytes for `count` `AudioObjectID` values.
        #[expect(unsafe_code, reason = "CoreAudio array data query")]
        let status = unsafe {
            AudioObjectGetPropertyData(
                object_id,
                &raw const addr,
                0,
                ptr::null(),
                &raw mut io_size,
                ids.as_mut_ptr().cast::<c_void>(),
            )
        };
        if status != 0 {
            return None;
        }
        let actual_count = usize::try_from(io_size).ok()?.min(byte_len) / elem_size;
        ids.truncate(actual_count);
        Some(ids)
    }

    fn query_macos_proc_name(pid: i32) -> Option<String> {
        if pid <= 0 {
            return None;
        }
        let mut buf = [0u8; 256];
        let cap = u32::try_from(buf.len()).unwrap_or(256);
        // SAFETY: `buf` provides `cap` writable bytes for Darwin `proc_name`.
        #[expect(unsafe_code, reason = "Darwin proc_name lookup")]
        let len = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast::<c_void>(), cap) };
        let len = usize::try_from(len).ok().filter(|&n| n > 0)?;
        let slice = buf.get(..len)?;
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        let name = String::from_utf8_lossy(&slice[..end]).trim().to_owned();
        if name.is_empty() { None } else { Some(name) }
    }

    fn inspect_ns_running_app_names(pid: i32) -> (Option<String>, Option<String>) {
        if pid <= 0 {
            return (None, None);
        }
        autoreleasepool(|_| {
            let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
            else {
                return (None, None);
            };
            let exe_name = app
                .executableURL()
                .and_then(|url| url.path())
                .and_then(|p| extract_executable_file_name(&p.to_string()));
            let localized = app
                .localizedName()
                .map(|s| s.to_string())
                .filter(|s| !s.trim().is_empty());
            (exe_name, localized)
        })
    }

    fn is_audio_device_excluded(device_id: u32) -> bool {
        is_audio_device_excluded_inner(device_id, true)
    }

    fn is_audio_device_excluded_inner(device_id: u32, check_aggregate: bool) -> bool {
        let transport = read_audio_u32(device_id, K_AUDIO_DEVICE_PROPERTY_TRANSPORT_TYPE);
        if transport == Some(K_AUDIO_DEVICE_TRANSPORT_TYPE_VIRTUAL) {
            return true;
        }
        let name = read_audio_cf_string(device_id, K_AUDIO_OBJECT_PROPERTY_NAME);
        if is_macos_excluded_audio_device(name.as_deref(), false) {
            return true;
        }
        if check_aggregate
            && matches!(
                transport,
                Some(
                    K_AUDIO_DEVICE_TRANSPORT_TYPE_AGGREGATE
                        | K_AUDIO_DEVICE_TRANSPORT_TYPE_AUTO_AGGREGATE
                )
            )
        {
            return is_macos_aggregate_excluded(
                read_audio_object_id_list(
                    device_id,
                    K_AUDIO_AGGREGATE_DEVICE_PROPERTY_ACTIVE_SUB_DEVICE_LIST,
                    K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
                ),
                |&sub_id| {
                    audio_device_has_input_streams(sub_id)
                        && !is_audio_device_excluded_inner(sub_id, false)
                },
            );
        }
        false
    }

    fn query_process_mic_list(self_pid: i32) -> Option<Vec<MacOsActiveInputProcess>> {
        let process_ids = read_audio_object_id_list(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            K_AUDIO_HARDWARE_PROPERTY_PROCESS_OBJECT_LIST,
            K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
        )?;
        let mut processes = Vec::new();
        for proc_obj_id in process_ids {
            if !read_audio_u32(proc_obj_id, K_AUDIO_PROCESS_PROPERTY_IS_RUNNING_INPUT)
                .is_some_and(|running| running != 0)
            {
                continue;
            }
            let pid = read_audio_i32(proc_obj_id, K_AUDIO_PROCESS_PROPERTY_PID).unwrap_or(-1);
            if pid > 0 && pid == self_pid {
                continue;
            }
            let bundle_id = read_audio_cf_string(proc_obj_id, K_AUDIO_PROCESS_PROPERTY_BUNDLE_ID);
            let (ns_exe_name, ns_localized_name) = inspect_ns_running_app_names(pid);
            let proc_name = query_macos_proc_name(pid);

            let excluded = is_excluded_meeting_process(bundle_id.as_deref())
                || is_excluded_meeting_process(ns_exe_name.as_deref())
                || is_excluded_meeting_process(ns_localized_name.as_deref())
                || is_excluded_meeting_process(proc_name.as_deref());
            let binding = classify_macos_process_input_binding(
                read_audio_object_id_list(
                    proc_obj_id,
                    K_AUDIO_PROCESS_PROPERTY_DEVICES,
                    K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT,
                ),
                |&dev_id| is_audio_device_excluded(dev_id),
            );
            let app_id = bundle_id
                .or(ns_exe_name)
                .or(ns_localized_name)
                .or(proc_name);
            processes.push(MacOsActiveInputProcess {
                excluded,
                app_id,
                binding,
            });
        }
        Some(processes)
    }

    fn audio_device_has_input_streams(device_id: u32) -> bool {
        let addr = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_DEVICE_PROPERTY_STREAMS,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut size: u32 = 0;
        // SAFETY: `addr` and `size` are valid stack values for querying input stream array byte size.
        #[expect(unsafe_code, reason = "CoreAudio input stream query")]
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                device_id,
                &raw const addr,
                0,
                ptr::null(),
                &raw mut size,
            )
        };
        status == 0 && size > 0
    }

    fn query_physical_input_device_state() -> MacOsInputDeviceState {
        let device_ids = read_audio_object_id_list(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            K_AUDIO_HARDWARE_PROPERTY_DEVICES,
            K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
        );
        classify_macos_input_devices(
            device_ids,
            |&device_id| {
                audio_device_has_input_streams(device_id) && !is_audio_device_excluded(device_id)
            },
            |&device_id| {
                read_audio_u32(
                    device_id,
                    K_AUDIO_DEVICE_PROPERTY_DEVICE_IS_RUNNING_SOMEWHERE,
                )
                .is_some_and(|running| running != 0)
            },
        )
    }

    fn read_cmio_u32(object_id: u32, selector: u32) -> Option<u32> {
        let addr = CmioObjectPropertyAddress {
            m_selector: selector,
            m_scope: K_CMIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_CMIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let data_size = u32::try_from(size_of::<u32>()).ok()?;
        let mut data_used: u32 = 0;
        let mut val: u32 = 0;
        // SAFETY: `addr`, `data_used`, and `val` are valid stack storage matching `data_size`.
        #[expect(unsafe_code, reason = "CoreMediaIO u32 property query")]
        let status = unsafe {
            CMIOObjectGetPropertyData(
                object_id,
                &raw const addr,
                0,
                ptr::null(),
                data_size,
                &raw mut data_used,
                (&raw mut val).cast::<c_void>(),
            )
        };
        if status == 0 && data_used >= data_size {
            Some(val)
        } else {
            None
        }
    }

    fn read_cmio_cf_string(object_id: u32, selector: u32) -> Option<String> {
        let addr = CmioObjectPropertyAddress {
            m_selector: selector,
            m_scope: K_CMIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_CMIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let data_size = u32::try_from(size_of::<*const CFString>()).ok()?;
        let mut data_used: u32 = 0;
        let mut cf_str: *const CFString = ptr::null();
        // SAFETY: `cf_str` holds a pointer-sized output buffer receiving a `+1` CFStringRef.
        #[expect(unsafe_code, reason = "CoreMediaIO CFString property query")]
        let status = unsafe {
            CMIOObjectGetPropertyData(
                object_id,
                &raw const addr,
                0,
                ptr::null(),
                data_size,
                &raw mut data_used,
                (&raw mut cf_str).cast::<c_void>(),
            )
        };
        if status != 0 {
            return None;
        }
        take_cf_string(cf_str)
    }

    fn query_active_cameras(snapshot: &mut MeetingSnapshot) {
        let addr = CmioObjectPropertyAddress {
            m_selector: K_CMIO_HARDWARE_PROPERTY_DEVICES,
            m_scope: K_CMIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_CMIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        // SAFETY: `addr` is a valid `CmioObjectPropertyAddress` for the system object.
        #[expect(unsafe_code, reason = "CoreMediaIO property availability check")]
        let has_prop =
            unsafe { CMIOObjectHasProperty(K_CMIO_OBJECT_SYSTEM_OBJECT, &raw const addr) };
        if has_prop == 0 {
            return;
        }
        let mut size: u32 = 0;
        // SAFETY: `addr` and `size` are valid stack values.
        #[expect(unsafe_code, reason = "CoreMediaIO device array size query")]
        let status = unsafe {
            CMIOObjectGetPropertyDataSize(
                K_CMIO_OBJECT_SYSTEM_OBJECT,
                &raw const addr,
                0,
                ptr::null(),
                &raw mut size,
            )
        };
        if status != 0 || size == 0 {
            return;
        }
        let elem_size = size_of::<u32>();
        let Ok(byte_len) = usize::try_from(size) else {
            return;
        };
        if byte_len % elem_size != 0 {
            return;
        }
        let mut device_ids = vec![0u32; byte_len / elem_size];
        let mut data_used: u32 = 0;
        // SAFETY: `device_ids` provides `size` writable bytes for `CMIODeviceID` elements.
        #[expect(unsafe_code, reason = "CoreMediaIO device array query")]
        let status = unsafe {
            CMIOObjectGetPropertyData(
                K_CMIO_OBJECT_SYSTEM_OBJECT,
                &raw const addr,
                0,
                ptr::null(),
                size,
                &raw mut data_used,
                device_ids.as_mut_ptr().cast::<c_void>(),
            )
        };
        if status != 0 {
            return;
        }
        let Ok(used_len) = usize::try_from(data_used) else {
            return;
        };
        device_ids.truncate(used_len.min(byte_len) / elem_size);

        for device_id in device_ids {
            let name = read_cmio_cf_string(device_id, K_CMIO_OBJECT_PROPERTY_NAME);
            if is_macos_excluded_camera_device(name.as_deref()) {
                continue;
            }
            if read_cmio_u32(
                device_id,
                K_CMIO_DEVICE_PROPERTY_DEVICE_IS_RUNNING_SOMEWHERE,
            )
            .is_some_and(|running| running != 0)
            {
                snapshot.mark_detected();
                return;
            }
        }
    }

    fn query_active_call_helpers(self_pid: i32, snapshot: &mut MeetingSnapshot) {
        autoreleasepool(|_| {
            let apps = NSWorkspace::sharedWorkspace().runningApplications();
            for app in apps {
                if app.isTerminated() || app.processIdentifier() == self_pid {
                    continue;
                }
                let exe_name = app
                    .executableURL()
                    .and_then(|url| url.path())
                    .and_then(|p| extract_executable_file_name(&p.to_string()));
                let localized = app
                    .localizedName()
                    .map(|s| s.to_string())
                    .filter(|s| !s.trim().is_empty());
                if is_active_call_helper_process(exe_name.as_deref())
                    || is_active_call_helper_process(localized.as_deref())
                {
                    if let Some(name) = exe_name.or(localized) {
                        snapshot.push_app(&name);
                    } else {
                        snapshot.mark_detected();
                    }
                }
            }
        });
    }

    pub(super) fn query_meeting_snapshot() -> MeetingSnapshot {
        let mut snapshot = MeetingSnapshot::default();
        let self_pid = i32::try_from(std::process::id()).unwrap_or(-1);

        // CoreAudio sets `kAudioProcessPropertyIsRunningInput` for system audio taps and
        // virtual-only inputs; gate on physical input hardware and per-process input devices.
        let input_state = query_physical_input_device_state();
        let process_list = if input_state == MacOsInputDeviceState::Idle {
            None
        } else {
            query_process_mic_list(self_pid)
        };
        apply_macos_mic_detection(input_state, process_list.as_deref(), &mut snapshot);
        query_active_cameras(&mut snapshot);
        query_active_call_helpers(self_pid, &mut snapshot);

        snapshot
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr;
    use std::time::{SystemTime, UNIX_EPOCH};

    use sye_core::{
        is_active_call_helper_process, is_excluded_meeting_process, is_meeting_window_title,
    };
    use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows::Win32::Media::Audio::{
        AudioSessionStateActive, EDataFlow, ERole, IAudioSessionControl2, IAudioSessionManager2,
        IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eCommunications, eConsole,
        eRender,
    };
    use windows::Win32::System::Com::{
        CLSCTX, CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    use windows::core::{GUID, HRESULT, IUnknown_Vtbl, Interface as _};
    use windows_sys::Win32::Foundation::{
        ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HWND, LPARAM, TRUE,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_QWORD, RegCloseKey, RegEnumKeyExW,
        RegGetValueW, RegOpenKeyExW,
    };
    use windows_sys::Win32::System::SystemInformation::GetTickCount64;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    };

    use super::{
        MeetingSnapshot, compute_windows_boot_floor_filetime,
        decode_windows_consent_store_nonpackaged_name, is_windows_consent_timestamp_active,
        normalize_windows_uwp_app_name, should_accept_windows_render_comm_session,
    };
    use crate::console::encode_wide_nul;
    use crate::dnd::windows_process_executable_for_pid;

    const CONSENT_STORE_KEYS: &[&str] = &[
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam",
    ];

    struct RegKeyGuard(HKEY);

    impl RegKeyGuard {
        fn open(root: HKEY, subkey: &str) -> Option<Self> {
            let subkey_w = encode_wide_nul(subkey);
            let mut hkey: HKEY = ptr::null_mut();
            // SAFETY: `subkey_w` is NUL-terminated UTF-16 and `hkey` receives an owned handle on success.
            #[expect(unsafe_code, reason = "Win32 Registry key open")]
            let status = unsafe { RegOpenKeyExW(root, subkey_w.as_ptr(), 0, KEY_READ, &mut hkey) };
            if status == ERROR_SUCCESS && !hkey.is_null() {
                Some(Self(hkey))
            } else {
                None
            }
        }
    }

    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            // SAFETY: `self.0` was opened via `RegOpenKeyExW` and is closed once on drop.
            #[expect(unsafe_code, reason = "Win32 Registry key close")]
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }

    fn read_reg_u64(hkey: HKEY, value_name: &str) -> Option<u64> {
        let name_w = encode_wide_nul(value_name);
        let mut val: u64 = 0;
        let mut size = u32::try_from(size_of::<u64>()).ok()?;
        // SAFETY: `hkey` is an open registry key, `name_w` is NUL-terminated UTF-16,
        // and `val` provides `size` writable bytes for `REG_QWORD`.
        #[expect(unsafe_code, reason = "Win32 Registry QWORD query")]
        let status = unsafe {
            RegGetValueW(
                hkey,
                ptr::null(),
                name_w.as_ptr(),
                RRF_RT_REG_QWORD,
                ptr::null_mut(),
                (&raw mut val).cast::<c_void>(),
                &mut size,
            )
        };
        if status == ERROR_SUCCESS && usize::try_from(size).ok() == Some(size_of::<u64>()) {
            Some(val)
        } else {
            None
        }
    }

    fn query_boot_floor_filetime() -> Option<u64> {
        let unix_nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos();
        // SAFETY: `GetTickCount64` takes no parameters and returns milliseconds since system boot.
        #[expect(unsafe_code, reason = "Win32 GetTickCount64")]
        let uptime_ms = unsafe { GetTickCount64() };
        compute_windows_boot_floor_filetime(unix_nanos, uptime_ms)
    }

    fn is_consent_entry_active(hkey: HKEY, boot_floor: Option<u64>) -> bool {
        let start = read_reg_u64(hkey, "LastUsedTimeStart");
        let stop = read_reg_u64(hkey, "LastUsedTimeStop");
        is_windows_consent_timestamp_active(start, stop, boot_floor)
    }

    fn enum_registry_subkeys(hkey: HKEY) -> Vec<String> {
        let mut names = Vec::new();
        let mut index: u32 = 0;
        loop {
            let mut buf = [0u16; 512];
            let mut len = u32::try_from(buf.len()).unwrap_or(512);
            // SAFETY: `hkey` is open and `buf` holds `len` writable `u16` code units.
            #[expect(unsafe_code, reason = "Win32 Registry subkey enumeration")]
            let status = unsafe {
                RegEnumKeyExW(
                    hkey,
                    index,
                    buf.as_mut_ptr(),
                    &mut len,
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            index = index.saturating_add(1);
            if status == ERROR_NO_MORE_ITEMS {
                break;
            }
            if status == ERROR_MORE_DATA {
                continue;
            }
            if status != ERROR_SUCCESS {
                break;
            }
            if let Ok(n) = usize::try_from(len)
                && let Some(slice) = buf.get(..n)
            {
                let name = String::from_utf16_lossy(slice);
                if !name.trim().is_empty() {
                    names.push(name);
                }
            }
        }
        names
    }

    fn collect_consent_store(snapshot: &mut MeetingSnapshot) {
        let boot_floor = query_boot_floor_filetime();
        for base_path in CONSENT_STORE_KEYS {
            let Some(base_key) = RegKeyGuard::open(HKEY_CURRENT_USER, base_path) else {
                continue;
            };
            for subkey in enum_registry_subkeys(base_key.0) {
                let Some(entry_key) = RegKeyGuard::open(base_key.0, &subkey) else {
                    continue;
                };
                if subkey.eq_ignore_ascii_case("NonPackaged") {
                    for np_subkey in enum_registry_subkeys(entry_key.0) {
                        let Some(np_key) = RegKeyGuard::open(entry_key.0, &np_subkey) else {
                            continue;
                        };
                        if !is_consent_entry_active(np_key.0, boot_floor) {
                            continue;
                        }
                        let decoded = decode_windows_consent_store_nonpackaged_name(&np_subkey);
                        if is_excluded_meeting_process(decoded.as_deref()) {
                            continue;
                        }
                        if let Some(name) = decoded {
                            snapshot.push_app(&name);
                        } else {
                            snapshot.mark_detected();
                        }
                    }
                } else if is_consent_entry_active(entry_key.0, boot_floor) {
                    let app_name = normalize_windows_uwp_app_name(&subkey);
                    if is_excluded_meeting_process(app_name.as_deref()) {
                        continue;
                    }
                    if let Some(name) = app_name {
                        snapshot.push_app(&name);
                    } else {
                        snapshot.mark_detected();
                    }
                }
            }
        }
    }

    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn init() -> Option<Self> {
            // SAFETY: Initializes COM on the current thread; `RPC_E_CHANGED_MODE` means COM is
            // already initialized in STA so we proceed without uninitializing it on drop.
            #[expect(unsafe_code, reason = "Win32 COM initialization for WASAPI")]
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr == S_OK || hr == S_FALSE {
                Some(Self {
                    should_uninit: true,
                })
            } else if hr == RPC_E_CHANGED_MODE {
                Some(Self {
                    should_uninit: false,
                })
            } else {
                None
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                // SAFETY: Paired with a `S_OK` or `S_FALSE` `CoInitializeEx` on this thread.
                #[expect(unsafe_code, reason = "Win32 COM uninitialization")]
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    #[repr(C)]
    struct RawImmDeviceVtbl {
        _base: IUnknown_Vtbl,
        // `IMMDevice::Activate` is cfg-gated behind `Win32_System_Com_StructuredStorage` +
        // `Win32_System_Variant` in `windows` 0.62, while slot 3 of the COM vtable accepts a
        // nullable `PROPVARIANT*` (always null when activating `IAudioSessionManager2`).
        activate: unsafe extern "system" fn(
            this: *mut c_void,
            iid: *const GUID,
            clsctx: CLSCTX,
            activation_params: *const c_void,
            out_interface: *mut *mut c_void,
        ) -> HRESULT,
    }

    fn activate_audio_session_manager(device: &IMMDevice) -> Option<IAudioSessionManager2> {
        let raw = device.as_raw();
        let mut out: *mut c_void = ptr::null_mut();
        // SAFETY: `device` is a valid `IMMDevice` COM pointer whose vtable begins with
        // `IUnknown` followed by `IMMDevice::Activate` at slot 3; `out` receives an owned
        // `IAudioSessionManager2` pointer on success.
        #[expect(unsafe_code, reason = "Win32 COM IMMDevice::Activate vtable call")]
        let hr = unsafe {
            let vtbl = &**raw.cast::<*const RawImmDeviceVtbl>();
            (vtbl.activate)(
                raw,
                &IAudioSessionManager2::IID,
                CLSCTX_ALL,
                ptr::null(),
                &mut out,
            )
        };
        if hr.is_err() || out.is_null() {
            return None;
        }
        // SAFETY: `Activate` succeeded and transferred ownership of a valid `IAudioSessionManager2`.
        #[expect(unsafe_code, reason = "Adopt COM IAudioSessionManager2 pointer")]
        let manager = unsafe { IAudioSessionManager2::from_raw(out) };
        Some(manager)
    }

    fn device_endpoint_id(device: &IMMDevice) -> Option<String> {
        // SAFETY: `device` is a valid `IMMDevice`; `GetId` allocates a CoTaskMem UTF-16 string.
        #[expect(unsafe_code, reason = "Win32 IMMDevice::GetId")]
        let pwstr = unsafe { device.GetId() }.ok()?;
        if pwstr.is_null() {
            return None;
        }
        // SAFETY: `pwstr` is a NUL-terminated UTF-16 string returned by `IMMDevice::GetId`.
        #[expect(unsafe_code, reason = "Read and free CoTaskMem PWSTR")]
        let id = unsafe {
            let text = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.as_ptr().cast::<c_void>()));
            text
        };
        id.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
    }

    fn default_endpoint(
        enumerator: &IMMDeviceEnumerator,
        flow: EDataFlow,
        role: ERole,
    ) -> Option<(IMMDevice, Option<String>)> {
        // SAFETY: `enumerator` is a valid `IMMDeviceEnumerator` COM interface.
        #[expect(
            unsafe_code,
            reason = "Win32 IMMDeviceEnumerator::GetDefaultAudioEndpoint"
        )]
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(flow, role) }.ok()?;
        let id = device_endpoint_id(&device);
        Some((device, id))
    }

    fn active_endpoint_session_processes(device: &IMMDevice, self_pid: u32) -> Vec<Option<String>> {
        let Some(manager) = activate_audio_session_manager(device) else {
            return Vec::new();
        };
        // SAFETY: `manager` is a valid `IAudioSessionManager2` COM interface.
        #[expect(unsafe_code, reason = "Win32 WASAPI GetSessionEnumerator")]
        let Ok(sessions) = (unsafe { manager.GetSessionEnumerator() }) else {
            return Vec::new();
        };
        // SAFETY: `sessions` is a valid `IAudioSessionEnumerator` COM interface.
        #[expect(unsafe_code, reason = "Win32 WASAPI GetCount")]
        let Ok(count) = (unsafe { sessions.GetCount() }) else {
            return Vec::new();
        };

        let mut results = Vec::new();
        for idx in 0..count {
            // SAFETY: `idx` is within `0..count` from `GetCount`.
            #[expect(unsafe_code, reason = "Win32 WASAPI GetSession")]
            let Ok(session) = (unsafe { sessions.GetSession(idx) }) else {
                continue;
            };
            // SAFETY: `session` is a valid `IAudioSessionControl` COM interface.
            #[expect(unsafe_code, reason = "Win32 WASAPI GetState")]
            let Ok(state) = (unsafe { session.GetState() }) else {
                continue;
            };
            if state != AudioSessionStateActive {
                continue;
            }
            let Ok(ctrl2) = session.cast::<IAudioSessionControl2>() else {
                continue;
            };
            // SAFETY: `ctrl2` is a valid `IAudioSessionControl2` COM interface.
            #[expect(unsafe_code, reason = "Win32 WASAPI IsSystemSoundsSession")]
            let is_sys = unsafe { ctrl2.IsSystemSoundsSession() };
            if is_sys == S_OK {
                continue;
            }
            // SAFETY: `ctrl2` is a valid `IAudioSessionControl2` COM interface.
            #[expect(unsafe_code, reason = "Win32 WASAPI GetProcessId")]
            let Ok(pid) = (unsafe { ctrl2.GetProcessId() }) else {
                continue;
            };
            if pid == 0 || pid == self_pid {
                continue;
            }
            let (process_name, _) = windows_process_executable_for_pid(pid);
            if is_excluded_meeting_process(process_name.as_deref()) {
                continue;
            }
            results.push(process_name);
        }
        results
    }

    fn record_session_list(sessions: Vec<Option<String>>, snapshot: &mut MeetingSnapshot) {
        for process_name in sessions {
            if let Some(name) = process_name {
                snapshot.push_app(&name);
            } else {
                snapshot.mark_detected();
            }
        }
    }

    fn collect_wasapi(self_pid: u32, snapshot: &mut MeetingSnapshot) {
        let Some(_com) = ComGuard::init() else {
            return;
        };
        // SAFETY: COM is initialized on this thread via `ComGuard` and `MMDeviceEnumerator` is
        // a system-provided out-of-proc/in-proc audio device enumerator CLSID.
        #[expect(unsafe_code, reason = "Win32 COM CoCreateInstance MMDeviceEnumerator")]
        let Ok(enumerator) = (unsafe {
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        }) else {
            return;
        };

        let capture_comm = default_endpoint(&enumerator, eCapture, eCommunications);
        let capture_console = default_endpoint(&enumerator, eCapture, eConsole);

        if let Some((ref dev, _)) = capture_comm {
            record_session_list(active_endpoint_session_processes(dev, self_pid), snapshot);
        }
        if let Some((ref dev, ref console_id)) = capture_console {
            let comm_id = capture_comm.as_ref().and_then(|(_, id)| id.as_deref());
            if comm_id.is_none() || console_id.as_deref() != comm_id {
                record_session_list(active_endpoint_session_processes(dev, self_pid), snapshot);
            }
        }

        if let Some((render_comm_dev, render_comm_id)) =
            default_endpoint(&enumerator, eRender, eCommunications)
        {
            let render_console_id =
                default_endpoint(&enumerator, eRender, eConsole).and_then(|(_, id)| id);
            for process_name in active_endpoint_session_processes(&render_comm_dev, self_pid) {
                if should_accept_windows_render_comm_session(
                    render_comm_id.as_deref(),
                    render_console_id.as_deref(),
                    process_name.as_deref(),
                ) {
                    if let Some(name) = process_name {
                        snapshot.push_app(&name);
                    } else {
                        snapshot.mark_detected();
                    }
                }
            }
        }
    }

    struct WindowScan<'a> {
        self_pid: u32,
        snapshot: &'a mut MeetingSnapshot,
    }

    fn query_window_title(hwnd: HWND) -> String {
        let mut buf = [0u16; 512];
        let max_len = i32::try_from(buf.len()).unwrap_or(512);
        // SAFETY: `hwnd` is a valid handle from `EnumWindows` and `buf` has capacity `max_len`.
        #[expect(unsafe_code, reason = "Win32 GetWindowTextW")]
        let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), max_len) };
        usize::try_from(len)
            .ok()
            .filter(|&n| n > 0)
            .and_then(|n| buf.get(..n))
            .map(|slice| String::from_utf16_lossy(slice).trim().to_owned())
            .unwrap_or_default()
    }

    #[expect(unsafe_code, reason = "Win32 EnumWindows callback")]
    unsafe extern "system" fn scan_meeting_window_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `hwnd` is supplied by `EnumWindows`.
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return TRUE;
        }
        let mut pid: u32 = 0;
        // SAFETY: `hwnd` is valid and `pid` is valid writable storage.
        let _ = unsafe { GetWindowThreadProcessId(hwnd, &raw mut pid) };
        // SAFETY: `lparam` points to the caller's live `WindowScan` for the duration of `EnumWindows`.
        let scan = unsafe { &mut *(lparam as *mut WindowScan<'_>) };
        if pid == 0 || pid == scan.self_pid {
            return TRUE;
        }

        let (process_name, _) = windows_process_executable_for_pid(pid);
        if is_excluded_meeting_process(process_name.as_deref()) {
            return TRUE;
        }
        if is_active_call_helper_process(process_name.as_deref()) {
            if let Some(name) = process_name {
                scan.snapshot.push_app(&name);
            }
            return TRUE;
        }

        let title = query_window_title(hwnd);
        if is_meeting_window_title(process_name.as_deref(), &title) {
            if let Some(name) = process_name {
                scan.snapshot.push_app(&name);
            } else {
                scan.snapshot.mark_detected();
            }
        }
        TRUE
    }

    fn collect_meeting_windows(self_pid: u32, snapshot: &mut MeetingSnapshot) {
        let mut scan = WindowScan { self_pid, snapshot };
        // SAFETY: `scan_meeting_window_proc` runs synchronously inside `EnumWindows` with `&mut scan`.
        #[expect(unsafe_code, reason = "Win32 EnumWindows")]
        let _ = unsafe {
            EnumWindows(
                Some(scan_meeting_window_proc),
                ptr::from_mut(&mut scan) as LPARAM,
            )
        };
    }

    pub(super) fn query_meeting_snapshot() -> MeetingSnapshot {
        let mut snapshot = MeetingSnapshot::default();
        // SAFETY: `GetCurrentProcessId` takes no parameters and returns the current process ID.
        #[expect(unsafe_code, reason = "Win32 GetCurrentProcessId")]
        let self_pid = unsafe { GetCurrentProcessId() };

        collect_consent_store(&mut snapshot);
        collect_wasapi(self_pid, &mut snapshot);
        collect_meeting_windows(self_pid, &mut snapshot);

        snapshot
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::test_util::TestTempDir;

    #[test]
    fn meeting_snapshot_push_app_normalizes_dedups_and_marks_detected() {
        let mut snap = MeetingSnapshot::default();
        assert!(!snap.detected);
        assert!(snap.app_names.is_empty());

        snap.push_app("");
        snap.push_app("   \t\n ");
        assert!(!snap.detected);
        assert!(snap.app_names.is_empty());

        snap.push_app("  Zoom.exe  ");
        snap.push_app("zoom.exe");
        snap.push_app("ZOOM.EXE");
        snap.push_app("Slack");
        snap.push_app("slack");

        assert!(snap.detected);
        assert_eq!(snap.app_names, vec!["Zoom.exe", "Slack"]);

        let mut merged = MeetingSnapshot::default();
        merged.merge(MeetingSnapshot::default());
        assert!(!merged.detected);
        assert!(merged.app_names.is_empty());

        let mut anon = MeetingSnapshot::default();
        anon.mark_detected();
        merged.merge(anon);
        assert!(merged.detected);
        assert!(merged.app_names.is_empty());

        merged.merge(snap);
        let mut dup = MeetingSnapshot::default();
        dup.push_app("ZOOM.EXE");
        dup.push_app("Discord");
        merged.merge(dup);
        assert_eq!(merged.app_names, vec!["Zoom.exe", "Slack", "Discord"]);
    }

    #[test]
    fn pactl_source_outputs_parser_filters_corked_meters_and_excluded_processes() {
        let sample = r#"
Source Output #12
	Driver: PipeWire
	Corked: yes
	Properties:
		media.name = "RecordStream"
		application.name = "Zoom"
		application.process.binary = "zoom"

Source Output #13
	Driver: PipeWire
	Corked: no
	Properties:
		application.id = "org.PulseAudio.pavucontrol"
		application.name = "PulseAudio Volume Control"
		media.name = "Peak detect"
		application.process.binary = "pavucontrol"

Source Output #14
	Driver: PipeWire
	Corked: no
	Properties:
		application.name = "GNOME Settings"
		media.name = "Peak detect"
		application.process.binary = "gnome-control-center"

Source Output #15
	Driver: PipeWire
	Corked: no
	Properties:
		application.name = "Audacity"
		application.process.binary = "audacity"

Source Output #16
	Driver: PipeWire
	Corked: no
	Properties:
		application.name = "OBS Studio"
		application.process.binary = "obs"

Source Output #17
	Driver: PipeWire
	Corked: no
	Properties:
		media.name = "WebRTC Audio"
		application.name = "Google Chrome"
		application.process.binary = "chrome"

Source Output #18
	Driver: PipeWire
	Corked: no
	Properties:
		media.name = "Voice Call"
		application.name = "Discord"

Source Output #19
	Driver: PipeWire
	Corked: no
	Properties:
		application.name = "Audacity Path"
		application.process.binary = "/usr/bin/audacity"

Source Output #20
	Driver: PipeWire
	Corked: no
	Properties:
		application.name = "Zoom Workplace"
		application.process.binary = "/opt/zoom/zoom"
"#;

        let snap = parse_pactl_source_outputs(sample);
        assert!(snap.detected);
        assert_eq!(snap.app_names, vec!["chrome", "Discord", "zoom"]);

        let only_excluded = r#"
Source Output #1
	Corked: no
	Properties:
		application.name = "PipeWire"
		application.process.binary = "pipewire"

Source Output #2
	Corked: no
	Properties:
		application.name = "Some Meter"
		media.name = "Peak detect"

Source Output #3
	Corked: no
	Properties:
		media.role = "DSP"
		application.name = "Easy Effects"
		application.process.binary = "easyeffects"

Source Output #4
	Corked: no
	Properties:
		stream.monitor = "true"
		application.name = "Plasma Audio Volume"
		application.process.binary = "plasmashell"

Source Output #5
	Corked: no
	Properties:
		stream.monitor = true
		application.process.binary = "zoom"
"#;
        let empty_snap = parse_pactl_source_outputs(only_excluded);
        assert!(!empty_snap.detected);
        assert!(empty_snap.app_names.is_empty());

        let anon_mic = r#"
Source Output #9
	Corked: no
	Properties:
		media.name = "RecordStream"
"#;
        let anon_mic_snap = parse_pactl_source_outputs(anon_mic);
        assert!(anon_mic_snap.detected);
        assert!(anon_mic_snap.app_names.is_empty());
    }

    #[test]
    fn pactl_sink_inputs_parser_accepts_only_uncorked_phone_or_communication_streams() {
        let sample = r#"
Sink Input #40
	Corked: no
	Properties:
		media.role = "music"
		application.name = "Spotify"
		application.process.binary = "spotify"

Sink Input #41
	Corked: yes
	Properties:
		media.role = "phone"
		application.name = "Zoom"
		application.process.binary = "zoom"

Sink Input #42
	Corked: no
	Properties:
		media.role = "phone"
		application.name = "Google Chrome"
		application.process.binary = "chrome"

Sink Input #43
	Corked: no
	Properties:
		media.role = "communication"
		application.name = "Slack"
"#;

        let snap = parse_pactl_sink_inputs(sample);
        assert!(snap.detected);
        assert_eq!(snap.app_names, vec!["chrome", "Slack"]);

        let music_only = r#"
Sink Input #7
	Corked: no
	Properties:
		media.role = "video"
		application.name = "VLC"
		application.process.binary = "vlc"

Sink Input #8
	Corked: no
	Properties:
		media.role = "communication"
		application.process.binary = "obs"
"#;
        let music_snap = parse_pactl_sink_inputs(music_only);
        assert!(!music_snap.detected);
        assert!(music_snap.app_names.is_empty());

        let anon_comm = r#"
Sink Input #99
	Corked: no
	Properties:
		media.role = "communication"
"#;
        let anon_snap = parse_pactl_sink_inputs(anon_comm);
        assert!(anon_snap.detected);
        assert!(anon_snap.app_names.is_empty());
    }

    #[test]
    fn alsa_substream_status_parser_and_capture_tree_detect_running_capture()
    -> Result<(), Box<dyn std::error::Error>> {
        assert!(is_alsa_substream_running(
            "state: RUNNING\nowner_pid   : 1234\ntrigger_time: 100.0\n"
        ));
        assert!(!is_alsa_substream_running("closed\n"));
        assert!(!is_alsa_substream_running("state: SUSPENDED\n"));
        assert!(!is_alsa_substream_running("state: PREPARED\n"));

        let tmp = TestTempDir::new("meeting-alsa")?;
        let root = tmp.path();
        assert!(!has_running_alsa_capture_in(root));

        // Playback substream (`pcm0p`) running must not trigger capture detection.
        fs::create_dir_all(root.join("card0/pcm0p/sub0"))?;
        fs::write(root.join("card0/pcm0p/sub0/status"), "state: RUNNING\n")?;
        assert!(!has_running_alsa_capture_in(root));

        // Capture substream (`pcm0c`) closed must not trigger.
        fs::create_dir_all(root.join("card0/pcm0c/sub0"))?;
        fs::write(root.join("card0/pcm0c/sub0/status"), "closed\n")?;
        assert!(!has_running_alsa_capture_in(root));

        // Capture substream (`pcm1c`) running must trigger.
        fs::create_dir_all(root.join("card1/pcm1c/sub0"))?;
        fs::write(root.join("card1/pcm1c/sub0/status"), "state: RUNNING\n")?;
        assert!(has_running_alsa_capture_in(root));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn linux_camera_proc_scan_filters_excluded_and_detects_active_video_fd()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::symlink;

        let tmp = TestTempDir::new("meeting-proc-cam")?;
        let proc_root = tmp.path();

        // Excluded background pipewire holding /dev/video0 must be ignored.
        fs::create_dir_all(proc_root.join("200/fd"))?;
        fs::write(proc_root.join("200/comm"), "pipewire\n")?;
        symlink("/dev/video0", proc_root.join("200/fd/10"))?;

        // Real meeting app holding /dev/video0 must be detected.
        fs::create_dir_all(proc_root.join("300/fd"))?;
        fs::write(proc_root.join("300/comm"), "zoom\n")?;
        symlink("/dev/video0", proc_root.join("300/fd/12"))?;

        // Active call helper process without video fd must also be detected.
        fs::create_dir_all(proc_root.join("400/fd"))?;
        fs::write(proc_root.join("400/comm"), "CptHost\n")?;

        let mut snap = MeetingSnapshot::default();
        collect_linux_camera_users_in(proc_root, 100, None, &mut snap);
        assert!(snap.detected);
        snap.app_names.sort();
        assert_eq!(snap.app_names, vec!["CptHost", "zoom"]);
        Ok(())
    }

    #[test]
    fn x11_window_meeting_helper_matches_titles_and_call_helpers() {
        let windows = [
            X11WindowInfo {
                process_name: Some("code".to_owned()),
                title: "Meet - abc-defg-hij - Chrome".to_owned(),
            },
            X11WindowInfo {
                process_name: Some("chrome".to_owned()),
                title: "Meet - Weekly Sync - Google Chrome".to_owned(),
            },
            X11WindowInfo {
                process_name: Some("cpthost".to_owned()),
                title: String::new(),
            },
        ];
        let mut snap = MeetingSnapshot::default();
        collect_x11_window_meetings(&windows, &mut snap);
        assert!(snap.detected);
        assert_eq!(snap.app_names, vec!["chrome", "cpthost"]);
    }

    #[test]
    fn windows_consent_store_and_render_comm_helpers_work_cross_platform() {
        assert_eq!(
            decode_windows_consent_store_nonpackaged_name("C:#Program Files#Zoom#bin#Zoom.exe"),
            Some("Zoom.exe".to_owned())
        );
        assert_eq!(
            decode_windows_consent_store_nonpackaged_name(
                "C:#Users#alex#AppData#Local#Discord#app-1.0.9#Discord.exe"
            ),
            Some("Discord.exe".to_owned())
        );
        assert_eq!(decode_windows_consent_store_nonpackaged_name("   "), None);

        assert_eq!(
            normalize_windows_uwp_app_name("Microsoft.Teams_8wekyb3d8bbwe"),
            Some("Microsoft.Teams".to_owned())
        );
        assert_eq!(
            normalize_windows_uwp_app_name("CustomCommApp"),
            Some("CustomCommApp".to_owned())
        );

        let unix_nanos: u128 = 1_700_000_000_000_000_000;
        let uptime_ms: u64 = 3_600_000;
        let floor = compute_windows_boot_floor_filetime(unix_nanos, uptime_ms);
        assert!(floor.is_some());
        let boot_floor = floor.unwrap_or(0);
        // Active session started during the current boot -> accepted.
        assert!(is_windows_consent_timestamp_active(
            Some(boot_floor + 1_000_000),
            Some(0),
            floor
        ));
        // Orphaned `LastUsedTimeStop == 0` from before reboot/BSOD -> rejected.
        assert!(!is_windows_consent_timestamp_active(
            Some(boot_floor - 1),
            Some(0),
            floor
        ));
        // Closed session (`LastUsedTimeStop > 0`) or zero start -> rejected.
        assert!(!is_windows_consent_timestamp_active(
            Some(boot_floor + 100),
            Some(boot_floor + 200),
            floor
        ));
        assert!(!is_windows_consent_timestamp_active(
            Some(0),
            Some(0),
            floor
        ));

        // Single speaker (`comm == console`): reject general apps, accept known comm apps.
        assert!(!should_accept_windows_render_comm_session(
            Some("spk-1"),
            Some("spk-1"),
            Some("chrome.exe")
        ));
        assert!(should_accept_windows_render_comm_session(
            Some("spk-1"),
            Some("spk-1"),
            Some("Zoom.exe")
        ));
        // Separate communications headset (`comm != console`): accept even browser call audio.
        assert!(should_accept_windows_render_comm_session(
            Some("headset-2"),
            Some("spk-1"),
            Some("chrome.exe")
        ));
        // Missing endpoint ID still accepts known communication apps and rejects general apps.
        assert!(should_accept_windows_render_comm_session(
            None,
            Some("spk-1"),
            Some("Zoom.exe")
        ));
        assert!(!should_accept_windows_render_comm_session(
            None,
            Some("spk-1"),
            Some("chrome.exe")
        ));
    }

    #[test]
    fn macos_virtual_device_and_fallback_filters_work_cross_platform() {
        assert!(is_macos_excluded_audio_device(Some("BlackHole 2ch"), false));
        assert!(is_macos_excluded_audio_device(
            Some("ZoomAudioDevice"),
            false
        ));
        assert!(is_macos_excluded_audio_device(Some("Custom Device"), true));
        assert!(!is_macos_excluded_audio_device(
            Some("MacBook Pro Microphone"),
            false
        ));
        assert!(!is_macos_excluded_audio_device(None, false));

        assert!(is_macos_excluded_camera_device(Some("OBS Virtual Camera")));
        assert!(is_macos_excluded_camera_device(Some("Snap Camera")));
        assert!(!is_macos_excluded_camera_device(Some("FaceTime HD Camera")));
        assert!(!is_macos_excluded_camera_device(None));

        assert_eq!(
            classify_macos_input_devices(None::<[u32; 0]>, |_| false, |_| true),
            MacOsInputDeviceState::Unavailable
        );
        assert_eq!(
            classify_macos_input_devices(Some([] as [u32; 0]), |_| false, |_| true),
            MacOsInputDeviceState::Idle
        );

        // Output-only and excluded/virtual devices must never query `is_running`.
        let mut queried_running = Vec::new();
        let idle_state = classify_macos_input_devices(
            Some([10u32, 20, 30, 40]),
            |_| false,
            |&id| {
                queried_running.push(id);
                true
            },
        );
        assert_eq!(idle_state, MacOsInputDeviceState::Idle);
        assert!(queried_running.is_empty());

        // Idle physical mic returns Idle.
        let all_idle = classify_macos_input_devices(Some([1u32]), |_| true, |_| false);
        assert_eq!(all_idle, MacOsInputDeviceState::Idle);

        // Short-circuits immediately when the first physical running mic is found.
        let mut inspected = Vec::new();
        let mut running_checks = Vec::new();
        let running_state = classify_macos_input_devices(
            Some([1u32, 2, 3]),
            |&id| {
                inspected.push(id);
                true
            },
            |&id| {
                running_checks.push(id);
                id == 2
            },
        );
        assert_eq!(running_state, MacOsInputDeviceState::RunningPhysical);
        assert_eq!(inspected, vec![1, 2]);
        assert_eq!(running_checks, vec![1, 2]);

        // Aggregate device filtering: unreadable fails open, tap-only / virtual-only excluded.
        assert!(!is_macos_aggregate_excluded(None::<[u32; 0]>, |_| false));
        assert!(is_macos_aggregate_excluded(Some([] as [u32; 0]), |_| true));
        assert!(is_macos_aggregate_excluded(Some([10u32, 20]), |_| false));
        assert!(!is_macos_aggregate_excluded(Some([10u32, 20]), |&id| {
            id == 20
        }));

        // Process input device binding classification.
        assert_eq!(
            classify_macos_process_input_binding(None::<[u32; 0]>, |_| false),
            MacOsProcessInputBinding::Unknown
        );
        assert_eq!(
            classify_macos_process_input_binding(Some([] as [u32; 0]), |_| false),
            MacOsProcessInputBinding::NoInputDevice
        );
        assert_eq!(
            classify_macos_process_input_binding(Some([1u32, 2]), |_| true),
            MacOsProcessInputBinding::VirtualOnly
        );
        assert_eq!(
            classify_macos_process_input_binding(Some([1u32, 2]), |&id| id == 1),
            MacOsProcessInputBinding::Physical
        );

        let proc_entry = |excluded: bool, app_id: Option<&str>, binding| MacOsActiveInputProcess {
            excluded,
            app_id: app_id.map(str::to_owned),
            binding,
        };

        // Idle physical mic suppresses even a non-excluded physical process entry.
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::Idle,
            Some(&[proc_entry(
                false,
                Some("Zoom"),
                MacOsProcessInputBinding::Physical,
            )]),
            &mut snap,
        );
        assert!(!snap.detected);
        assert!(snap.app_names.is_empty());

        // Duplex headset playing music (RunningPhysical) with process tap (NoInputDevice).
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::RunningPhysical,
            Some(&[proc_entry(
                false,
                Some("CleanShot"),
                MacOsProcessInputBinding::NoInputDevice,
            )]),
            &mut snap,
        );
        assert!(!snap.detected);
        assert!(snap.app_names.is_empty());

        // Duplex playback with virtual-only consumer and no physical process.
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::RunningPhysical,
            Some(&[proc_entry(
                false,
                Some("BlackHoleApp"),
                MacOsProcessInputBinding::VirtualOnly,
            )]),
            &mut snap,
        );
        assert!(!snap.detected);
        assert!(snap.app_names.is_empty());

        // Excluded physical mic wrapper (Krisp) + non-excluded virtual consumer (Zoom).
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::RunningPhysical,
            Some(&[
                proc_entry(true, Some("Krisp"), MacOsProcessInputBinding::Physical),
                proc_entry(false, Some("Zoom"), MacOsProcessInputBinding::VirtualOnly),
            ]),
            &mut snap,
        );
        assert!(snap.detected);
        assert_eq!(snap.app_names, vec!["Zoom"]);

        // Real call mixed with unexcluded tap and excluded UI daemon does not pollute app_names.
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::RunningPhysical,
            Some(&[
                proc_entry(false, Some("Zoom"), MacOsProcessInputBinding::Physical),
                proc_entry(
                    false,
                    Some("CleanShot"),
                    MacOsProcessInputBinding::NoInputDevice,
                ),
                proc_entry(
                    true,
                    Some("MediaRemoteUIService"),
                    MacOsProcessInputBinding::NoInputDevice,
                ),
            ]),
            &mut snap,
        );
        assert!(snap.detected);
        assert_eq!(snap.app_names, vec!["Zoom"]);

        // Excluded physical mic user only does not trigger fallback.
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::RunningPhysical,
            Some(&[proc_entry(
                true,
                Some("Audacity"),
                MacOsProcessInputBinding::Physical,
            )]),
            &mut snap,
        );
        assert!(!snap.detected);
        assert!(snap.app_names.is_empty());

        // Unknown binding on non-excluded app is accepted fail-open.
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::RunningPhysical,
            Some(&[proc_entry(
                false,
                Some("Zoom"),
                MacOsProcessInputBinding::Unknown,
            )]),
            &mut snap,
        );
        assert!(snap.detected);
        assert_eq!(snap.app_names, vec!["Zoom"]);

        // Anonymous physical process marks detected without app name.
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::RunningPhysical,
            Some(&[proc_entry(false, None, MacOsProcessInputBinding::Physical)]),
            &mut snap,
        );
        assert!(snap.detected);
        assert!(snap.app_names.is_empty());

        // Duplex playback on macOS 14.2+ with zero active input processes must not trigger.
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(MacOsInputDeviceState::RunningPhysical, Some(&[]), &mut snap);
        assert!(!snap.detected);
        assert!(snap.app_names.is_empty());

        // Excluded process with Unknown binding does not trigger.
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::RunningPhysical,
            Some(&[proc_entry(
                true,
                Some("Audacity"),
                MacOsProcessInputBinding::Unknown,
            )]),
            &mut snap,
        );
        assert!(!snap.detected);
        assert!(snap.app_names.is_empty());

        // Whitespace-only app_id still marks detected without pushing an empty name.
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::RunningPhysical,
            Some(&[proc_entry(
                false,
                Some("   "),
                MacOsProcessInputBinding::Physical,
            )]),
            &mut snap,
        );
        assert!(snap.detected);
        assert!(snap.app_names.is_empty());

        // macOS < 14.2 fallback when physical mic runs and process list is unavailable.
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(MacOsInputDeviceState::RunningPhysical, None, &mut snap);
        assert!(snap.detected);
        assert!(snap.app_names.is_empty());

        // Unavailable device list still trusts bound processes and rejects empty-device taps or virtual-only.
        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::Unavailable,
            Some(&[proc_entry(
                false,
                Some("Zoom"),
                MacOsProcessInputBinding::Physical,
            )]),
            &mut snap,
        );
        assert!(snap.detected);
        assert_eq!(snap.app_names, vec!["Zoom"]);

        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::Unavailable,
            Some(&[proc_entry(
                false,
                Some("BlackHoleApp"),
                MacOsProcessInputBinding::VirtualOnly,
            )]),
            &mut snap,
        );
        assert!(!snap.detected);
        assert!(snap.app_names.is_empty());

        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(
            MacOsInputDeviceState::Unavailable,
            Some(&[proc_entry(
                false,
                Some("Tap"),
                MacOsProcessInputBinding::NoInputDevice,
            )]),
            &mut snap,
        );
        assert!(!snap.detected);
        assert!(snap.app_names.is_empty());

        let mut snap = MeetingSnapshot::default();
        apply_macos_mic_detection(MacOsInputDeviceState::Unavailable, None, &mut snap);
        assert!(!snap.detected);
        assert!(snap.app_names.is_empty());
    }
}

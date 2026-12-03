#[cfg(all(unix, not(target_os = "macos")))]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU8, Ordering};
#[cfg(all(unix, not(target_os = "macos")))]
use std::sync::{Arc, Mutex, PoisonError};
#[cfg(any(target_os = "macos", windows, test))]
use std::time::Instant;

#[cfg(all(unix, not(target_os = "macos")))]
use notify_rust::{Hint, Notification, Timeout};
#[cfg(any(target_os = "macos", windows, test))]
use sye_core::cozy;
use sye_core::{
    BreakType, Locale, PlatformError, PreBreakControls, ThemeMode, localize_exercise_name,
};

#[cfg(all(unix, not(target_os = "macos")))]
const APP_NAME: &str = "Safe Your Eyes";
#[cfg(all(unix, not(target_os = "macos")))]
const APP_ICON: &str = "safe-your-eyes";

const fn encode_locale(locale: Locale) -> u8 {
    match locale {
        Locale::En => 0,
        Locale::Vi => 1,
    }
}

const fn decode_locale(raw: u8) -> Locale {
    match raw {
        1 => Locale::Vi,
        _ => Locale::En,
    }
}

const fn encode_theme_mode(mode: ThemeMode) -> u8 {
    match mode {
        ThemeMode::System => 0,
        ThemeMode::Light => 1,
        ThemeMode::Dark => 2,
    }
}

const fn decode_theme_mode(raw: u8) -> ThemeMode {
    match raw {
        1 => ThemeMode::Light,
        2 => ThemeMode::Dark,
        _ => ThemeMode::System,
    }
}

#[cfg(any(target_os = "macos", windows, test))]
#[must_use]
pub(crate) const fn resolve_dark_mode(mode: ThemeMode, system_dark: bool) -> bool {
    match mode {
        ThemeMode::System => system_dark,
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
    }
}

#[cfg(any(target_os = "macos", windows, test))]
const PRE_BREAK_URGENT_SECS: u64 = 3;

#[cfg(any(target_os = "macos", windows, test))]
const PROGRESS_DRIFT_TOLERANCE_SECS: f64 = 1.25;

#[cfg(any(target_os = "macos", windows))]
mod banner_layout {
    pub(crate) const BANNER_WIDTH: i32 = 380;
    pub(crate) const MIN_NOTICE_HEIGHT: i32 = 68;
    pub(crate) const PAD_X: i32 = 16;
    pub(crate) const PAD_Y: i32 = 16;
    pub(crate) const ICON_SIZE: i32 = 36;
    pub(crate) const ICON_GAP: i32 = 12;
    pub(crate) const TEXT_X: i32 = PAD_X + ICON_SIZE + ICON_GAP;
    pub(crate) const LINE_GAP: i32 = 4;
    pub(crate) const BADGE_MIN_WIDTH: i32 = 60;
    pub(crate) const BADGE_MAX_WIDTH: i32 = 96;
    pub(crate) const BADGE_HEIGHT: i32 = 32;
    pub(crate) const BADGE_PAD_X: i32 = 10;
    pub(crate) const BADGE_GAP: i32 = 12;
    pub(crate) const PAUSE_ICON_W: i32 = 8;
    pub(crate) const PAUSE_ICON_H: i32 = 10;
    pub(crate) const PAUSE_ICON_GAP: i32 = 5;

    #[cfg(target_os = "macos")]
    pub(crate) fn clamp_badge_width(text_width: i32, held: bool) -> i32 {
        let icon = if held {
            PAUSE_ICON_W + PAUSE_ICON_GAP
        } else {
            0
        };
        (text_width + icon + BADGE_PAD_X * 2).clamp(BADGE_MIN_WIDTH, BADGE_MAX_WIDTH)
    }
}

// Cozy v0.2.0 motion tokens (`tunglt1810/cozy`: `tokens/cozy.tokens.json`).
#[cfg(any(target_os = "macos", windows, test))]
const COZY_EASE_OUT: (f32, f32, f32, f32) = (0.22, 1.0, 0.36, 1.0);
#[cfg(any(windows, test))]
const COZY_EASE_IN: (f32, f32, f32, f32) = (0.4, 0.0, 1.0, 1.0);
#[cfg(any(target_os = "macos", test))]
const COZY_FAST_DURATION_SECS: f64 = 0.16;

#[cfg(any(windows, test))]
fn cubic_bezier_y(x1: f64, y1: f64, x2: f64, y2: f64, t: f64) -> f64 {
    if t.is_nan() || t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let sample = |u: f64, p1: f64, p2: f64| {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * p1 + 3.0 * inv * u * u * p2 + u * u * u
    };
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..16 {
        let mid = 0.5 * (lo + hi);
        if sample(mid, x1, x2) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    sample(0.5 * (lo + hi), y1, y2).clamp(0.0, 1.0)
}

#[cfg(any(windows, test))]
#[must_use]
pub(crate) fn cozy_ease_out_t(t: f64) -> f64 {
    cubic_bezier_y(
        f64::from(COZY_EASE_OUT.0),
        f64::from(COZY_EASE_OUT.1),
        f64::from(COZY_EASE_OUT.2),
        f64::from(COZY_EASE_OUT.3),
        t,
    )
}

#[cfg(any(windows, test))]
#[must_use]
pub(crate) fn cozy_ease_in_t(t: f64) -> f64 {
    cubic_bezier_y(
        f64::from(COZY_EASE_IN.0),
        f64::from(COZY_EASE_IN.1),
        f64::from(COZY_EASE_IN.2),
        f64::from(COZY_EASE_IN.3),
        t,
    )
}

// Cozy v0.2.0 color tokens (`tunglt1810/cozy`: `tokens/cozy.tokens.json`).
#[cfg(any(target_os = "macos", windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BannerPalette {
    pub(crate) surface: u32,
    pub(crate) muted: u32,
    pub(crate) border: u32,
    pub(crate) title: u32,
    pub(crate) body: u32,
    pub(crate) badge_bg: u32,
    pub(crate) badge_border: u32,
    pub(crate) badge_text: u32,
    pub(crate) urgent_bg: u32,
    pub(crate) urgent_border: u32,
    pub(crate) urgent_text: u32,
    pub(crate) primary_hover: u32,
    pub(crate) primary_pressed: u32,
    pub(crate) secondary_hover: u32,
    pub(crate) secondary_pressed: u32,
    pub(crate) divider: u32,
    pub(crate) track: u32,
    pub(crate) fill: u32,
}

#[cfg(any(target_os = "macos", windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonVisualState {
    Normal,
    Hovered,
    Pressed,
    Active,
}

#[cfg(any(target_os = "macos", windows, test))]
pub(crate) const COZY_LIGHT_PALETTE: BannerPalette = BannerPalette {
    surface: cozy::LIGHT_SURFACE,
    muted: cozy::LIGHT_MUTED,
    border: cozy::LIGHT_BORDER_EMPHASIZED,
    title: cozy::LIGHT_TEXT_PRIMARY,
    body: cozy::LIGHT_TEXT_SECONDARY,
    badge_bg: cozy::LIGHT_WARNING_SOFT,
    badge_border: cozy::LIGHT_YELLOW_BORDER,
    badge_text: cozy::LIGHT_YELLOW_TEXT,
    urgent_bg: cozy::LIGHT_ACCENT,
    urgent_border: cozy::LIGHT_FOCUS_RING,
    urgent_text: cozy::LIGHT_ON_ACCENT,
    primary_hover: 0xF39C73,
    primary_pressed: 0xE27F52,
    secondary_hover: cozy::LIGHT_TRACK,
    secondary_pressed: 0xDCBE9E,
    divider: 0xE8D6C2,
    track: cozy::LIGHT_TRACK,
    fill: cozy::LIGHT_ACCENT,
};

#[cfg(any(target_os = "macos", windows, test))]
pub(crate) const COZY_DARK_PALETTE: BannerPalette = BannerPalette {
    surface: cozy::DARK_SURFACE,
    muted: cozy::DARK_MUTED,
    border: cozy::DARK_BORDER_EMPHASIZED,
    title: cozy::DARK_TEXT_PRIMARY,
    body: cozy::DARK_TEXT_SECONDARY,
    badge_bg: cozy::DARK_WARNING_SOFT,
    badge_border: cozy::DARK_YELLOW_BORDER,
    badge_text: cozy::DARK_YELLOW_TEXT,
    urgent_bg: cozy::DARK_ACCENT,
    urgent_border: cozy::DARK_FOCUS_RING,
    urgent_text: cozy::DARK_ON_ACCENT,
    primary_hover: 0xF39D75,
    primary_pressed: 0xDF7E53,
    secondary_hover: 0x3B3127,
    secondary_pressed: 0x453A2F,
    divider: 0x3A322A,
    track: cozy::DARK_TRACK,
    fill: cozy::DARK_ACCENT,
};

#[cfg(any(target_os = "macos", windows, test))]
impl BannerPalette {
    #[must_use]
    pub(crate) const fn for_dark(dark: bool) -> Self {
        if dark {
            COZY_DARK_PALETTE
        } else {
            COZY_LIGHT_PALETTE
        }
    }

    #[must_use]
    pub(crate) const fn badge_colors(self, urgent: bool) -> (u32, u32, u32) {
        if urgent {
            (self.urgent_bg, self.urgent_border, self.urgent_text)
        } else {
            (self.badge_bg, self.badge_border, self.badge_text)
        }
    }

    #[must_use]
    pub(crate) const fn button_colors(
        self,
        primary: bool,
        state: ButtonVisualState,
    ) -> (u32, Option<u32>, u32) {
        if primary {
            let bg = match state {
                ButtonVisualState::Normal | ButtonVisualState::Active => self.urgent_bg,
                ButtonVisualState::Hovered => self.primary_hover,
                ButtonVisualState::Pressed => self.primary_pressed,
            };
            (bg, None, self.urgent_text)
        } else {
            let bg = match state {
                ButtonVisualState::Normal => self.muted,
                ButtonVisualState::Hovered => self.secondary_hover,
                ButtonVisualState::Pressed => self.secondary_pressed,
                ButtonVisualState::Active => self.track,
            };
            (bg, Some(self.border), self.title)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PreBreakCountdown {
    pub(crate) remaining_secs: u64,
    pub(crate) total_secs: u64,
}

impl PreBreakCountdown {
    #[cfg(any(target_os = "macos", windows, test))]
    #[must_use]
    pub(crate) const fn is_urgent(self) -> bool {
        self.remaining_secs <= PRE_BREAK_URGENT_SECS
    }

    #[cfg(any(target_os = "macos", windows, test))]
    #[must_use]
    pub(crate) fn badge_text(self) -> String {
        // `MM:SS` needs 6 characters from 100 minutes, which do not fit in the badge.
        if self.remaining_secs >= 100 * 60 {
            format!("{}m", self.remaining_secs.div_ceil(60))
        } else if self.remaining_secs >= 60 {
            format!(
                "{}:{:02}",
                self.remaining_secs / 60,
                self.remaining_secs % 60
            )
        } else {
            format!("{}s", self.remaining_secs)
        }
    }

    #[must_use]
    pub(crate) fn progress_ratio(self) -> f64 {
        if self.total_secs == 0 {
            return 0.0;
        }
        (self.remaining_secs as f64 / self.total_secs as f64).clamp(0.0, 1.0)
    }

    #[cfg(any(all(unix, not(target_os = "macos")), test))]
    #[must_use]
    pub(crate) fn progress_percent(self) -> i32 {
        let pct = (self.progress_ratio() * 100.0).round();
        if !pct.is_finite() || pct <= 0.0 {
            0
        } else if pct >= 100.0 {
            100
        } else {
            pct as i32
        }
    }
}

#[cfg(any(target_os = "macos", windows, test))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct ProgressTimeline {
    started_at: Instant,
    start_ratio: f64,
    duration_secs: f64,
    total_secs: u64,
    last_remaining_secs: u64,
}

#[cfg(any(target_os = "macos", windows, test))]
impl ProgressTimeline {
    #[must_use]
    pub(crate) fn start(now: Instant, countdown: PreBreakCountdown) -> Self {
        Self {
            started_at: now,
            start_ratio: countdown.progress_ratio(),
            duration_secs: countdown.remaining_secs as f64,
            total_secs: countdown.total_secs,
            last_remaining_secs: countdown.remaining_secs,
        }
    }

    #[must_use]
    pub(crate) fn ratio_at(self, now: Instant) -> f64 {
        if self.duration_secs <= 0.0 || self.start_ratio <= 0.0 {
            return 0.0;
        }
        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f64();
        (self.start_ratio * (1.0 - elapsed / self.duration_secs)).clamp(0.0, self.start_ratio)
    }

    pub(crate) fn sync_or_restart(&mut self, now: Instant, countdown: PreBreakCountdown) -> bool {
        let expected = self.ratio_at(now);
        let target = countdown.progress_ratio();
        let drift_secs = (expected - target).abs() * (countdown.total_secs as f64);
        let needs_restart = countdown.total_secs != self.total_secs
            || countdown.remaining_secs > self.last_remaining_secs
            || drift_secs > PROGRESS_DRIFT_TOLERANCE_SECS;
        if needs_restart {
            *self = Self::start(now, countdown);
            true
        } else {
            self.last_remaining_secs = countdown.remaining_secs;
            false
        }
    }

    pub(crate) fn update_or_restart(
        slot: &mut Option<Self>,
        now: Instant,
        countdown: PreBreakCountdown,
        force_restart: bool,
    ) -> bool {
        if force_restart {
            *slot = Some(Self::start(now, countdown));
            return true;
        }
        match slot.as_mut() {
            Some(timeline) => timeline.sync_or_restart(now, countdown),
            None => {
                *slot = Some(Self::start(now, countdown));
                true
            }
        }
    }
}

pub struct OsNotifier {
    enabled: bool,
    locale: AtomicU8,
    theme_mode: AtomicU8,
    #[cfg(all(unix, not(target_os = "macos")))]
    active: Mutex<Option<LinuxActive>>,
}

#[cfg(all(unix, not(target_os = "macos")))]
struct LinuxActive {
    handle: notify_rust::NotificationHandle,
    listened_id: u32,
    user_closed: Arc<AtomicBool>,
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
const LINUX_ACTION_POSTPONE: &str = "postpone";
#[cfg(any(all(unix, not(target_os = "macos")), test))]
const LINUX_ACTION_SKIP: &str = "skip";
#[cfg(any(all(unix, not(target_os = "macos")), test))]
const LINUX_ACTION_PAUSE_30M: &str = "pause_30m";

#[cfg(any(all(unix, not(target_os = "macos")), test))]
#[must_use]
pub(crate) fn linux_action_to_command(id: &str) -> Option<BannerCommand> {
    match id {
        LINUX_ACTION_POSTPONE => Some(BannerCommand::Postpone),
        LINUX_ACTION_SKIP => Some(BannerCommand::Skip),
        LINUX_ACTION_PAUSE_30M => Some(BannerCommand::Pause { minutes: Some(30) }),
        _ => None,
    }
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
#[must_use]
pub(crate) fn linux_notification_actions(
    locale: Locale,
    controls: PreBreakControls,
) -> Vec<(&'static str, String)> {
    let labels = pre_break_button_labels(locale, controls.postpone_secs);
    let mut actions = Vec::new();
    if let Some(postpone) = labels.postpone {
        actions.push((LINUX_ACTION_POSTPONE, postpone));
    }
    if controls.can_skip {
        actions.push((LINUX_ACTION_SKIP, labels.skip.to_owned()));
    }
    if controls.can_pause {
        actions.push((
            LINUX_ACTION_PAUSE_30M,
            format!("{} {}", labels.pause, labels.pause_30m),
        ));
    }
    actions
}

#[cfg(all(unix, not(target_os = "macos")))]
fn spawn_close_listener(id: u32, user_closed: &Arc<AtomicBool>) {
    let user_closed = Arc::clone(user_closed);
    let _ = std::thread::Builder::new()
        .name("sye-notify-close".to_owned())
        .spawn(move || {
            let _ = notify_rust::handle_action(id, |response: &notify_rust::ActionResponse| {
                match response {
                    notify_rust::ActionResponse::Custom(action_id) => {
                        if let Some(cmd) = linux_action_to_command(action_id) {
                            push_banner_command(cmd);
                        }
                    }
                    notify_rust::ActionResponse::Closed(notify_rust::CloseReason::Dismissed) => {
                        user_closed.store(true, Ordering::Release);
                    }
                    notify_rust::ActionResponse::Closed(_) => {}
                }
            });
        });
}

impl std::fmt::Debug for OsNotifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OsNotifier")
            .field("enabled", &self.enabled)
            .field("locale", &self.locale())
            .field("theme_mode", &self.theme_mode())
            .finish_non_exhaustive()
    }
}

impl OsNotifier {
    #[must_use]
    pub const fn new() -> Self {
        Self::with_locale(Locale::En)
    }

    #[must_use]
    pub const fn with_locale(locale: Locale) -> Self {
        Self {
            enabled: true,
            locale: AtomicU8::new(encode_locale(locale)),
            theme_mode: AtomicU8::new(encode_theme_mode(ThemeMode::System)),
            #[cfg(all(unix, not(target_os = "macos")))]
            active: Mutex::new(None),
        }
    }

    #[must_use]
    pub const fn noop() -> Self {
        Self {
            enabled: false,
            locale: AtomicU8::new(encode_locale(Locale::En)),
            theme_mode: AtomicU8::new(encode_theme_mode(ThemeMode::System)),
            #[cfg(all(unix, not(target_os = "macos")))]
            active: Mutex::new(None),
        }
    }

    pub fn set_locale(&self, locale: Locale) {
        self.locale.store(encode_locale(locale), Ordering::Release);
    }

    #[must_use]
    pub fn locale(&self) -> Locale {
        decode_locale(self.locale.load(Ordering::Acquire))
    }

    pub fn set_theme_mode(&self, mode: ThemeMode) {
        self.theme_mode
            .store(encode_theme_mode(mode), Ordering::Release);
    }

    #[must_use]
    pub fn theme_mode(&self) -> ThemeMode {
        decode_theme_mode(self.theme_mode.load(Ordering::Acquire))
    }

    pub fn show_notice(&self, summary: &str, body: &str) -> Result<(), PlatformError> {
        if !self.enabled {
            return Ok(());
        }

        #[cfg(target_os = "macos")]
        {
            let accessible = format_notice_accessibility_label(summary, body);
            macos_impl::show_banner(summary, body, &accessible, None, None, self.theme_mode())
        }

        #[cfg(windows)]
        {
            let accessible = format_notice_accessibility_label(summary, body);
            windows_impl::show_banner(summary, body, &accessible, None, None, self.theme_mode())
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let mut notification = Notification::new();
            notification
                .appname(APP_NAME)
                .icon(APP_ICON)
                .summary(summary)
                .body(body)
                .timeout(Timeout::Milliseconds(5_000));
            notification
                .show()
                .map(|_| ())
                .map_err(|err| PlatformError::Unavailable(err.to_string()))
        }
    }
}

impl Default for OsNotifier {
    fn default() -> Self {
        Self::new()
    }
}

fn pre_break_copy_parts(
    break_type: BreakType,
    title: &str,
    locale: Locale,
) -> (&'static str, String) {
    let kind_label = match (locale, break_type) {
        (Locale::En, BreakType::Short) => "Short break",
        (Locale::En, BreakType::Long) => "Long break",
        (Locale::Vi, BreakType::Short) => "Nghỉ ngắn",
        (Locale::Vi, BreakType::Long) => "Nghỉ dài",
    };
    let trimmed = title.trim();
    let body = if trimmed.is_empty() {
        match locale {
            Locale::En => "Prepare to rest your eyes.".to_owned(),
            Locale::Vi => "Chuẩn bị cho mắt nghỉ ngơi.".to_owned(),
        }
    } else {
        localize_exercise_name(trimmed, locale).to_owned()
    };
    (kind_label, body)
}

#[must_use]
pub fn format_pre_break_notification_localized(
    break_type: BreakType,
    title: &str,
    warning_secs: u64,
    locale: Locale,
) -> (String, String) {
    let (kind_label, body) = pre_break_copy_parts(break_type, title, locale);
    let summary = match locale {
        Locale::En => format!("Safe Your Eyes — {kind_label} in {warning_secs}s"),
        Locale::Vi => format!("Safe Your Eyes — {kind_label} sau {warning_secs} giây"),
    };
    (summary, body)
}

#[cfg(any(target_os = "macos", windows, test))]
#[must_use]
pub(crate) fn format_notice_accessibility_label(summary: &str, body: &str) -> String {
    let summary = summary.trim();
    let body = body.trim();
    match (summary.is_empty(), body.is_empty()) {
        (false, false) => format!("{summary}. {body}"),
        (false, true) => summary.to_owned(),
        (true, false) => body.to_owned(),
        (true, true) => String::new(),
    }
}

#[cfg(any(target_os = "macos", windows, test))]
#[must_use]
pub(crate) fn format_pre_break_banner_copy_localized(
    break_type: BreakType,
    title: &str,
    locale: Locale,
) -> (String, String, String) {
    let (kind_label, body) = pre_break_copy_parts(break_type, title, locale);
    // The label is set once per banner, so it must not carry a countdown number that goes stale.
    let accessible = match locale {
        Locale::En => format!("Safe Your Eyes: {kind_label} starting soon. {body}"),
        Locale::Vi => format!("Safe Your Eyes: {kind_label} sắp bắt đầu. {body}"),
    };
    (kind_label.to_owned(), body, accessible)
}

#[cfg(any(windows, test))]
#[must_use]
pub(crate) const fn rgb_to_bgr(rgb: u32) -> u32 {
    ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF)
}

#[cfg(any(windows, test))]
#[must_use]
pub(crate) const fn compute_windows_banner_origin(
    work_area: (i32, i32, i32, i32),
    banner_size: (i32, i32),
    margin: i32,
) -> (i32, i32) {
    let (left, top, right, _bottom) = work_area;
    let min_x = left + margin;
    let x = left + (right - left - banner_size.0) / 2;
    (if x > min_x { x } else { min_x }, top + margin)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerCommand {
    Postpone,
    Skip,
    /// `None` pauses until the user resumes.
    Pause {
        minutes: Option<u64>,
    },
    Hold(bool),
}

static BANNER_COMMANDS: std::sync::Mutex<Vec<BannerCommand>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn push_banner_command(cmd: BannerCommand) {
    BANNER_COMMANDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(cmd);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreBreakButtonLabels {
    pub(crate) postpone: Option<String>,
    pub(crate) skip: &'static str,
    pub(crate) pause: &'static str,
    pub(crate) pause_30m: &'static str,
    pub(crate) pause_1h: &'static str,
    pub(crate) pause_until_enabled: &'static str,
}

#[must_use]
pub(crate) fn pre_break_button_labels(
    locale: Locale,
    postpone_secs: Option<u64>,
) -> PreBreakButtonLabels {
    let postpone = postpone_secs.map(|secs| {
        let whole_minutes = secs >= 60 && secs % 60 == 0;
        match (locale, whole_minutes) {
            (Locale::Vi, true) => format!("Hoãn {} phút", secs / 60),
            (Locale::Vi, false) => format!("Hoãn {secs} giây"),
            (Locale::En, true) => format!("Postpone {} min", secs / 60),
            (Locale::En, false) => format!("Postpone {secs} s"),
        }
    });
    match locale {
        Locale::Vi => PreBreakButtonLabels {
            postpone,
            skip: "Bỏ qua",
            pause: "Tạm dừng",
            pause_30m: "30 phút",
            pause_1h: "1 giờ",
            pause_until_enabled: "Đến khi bật lại",
        },
        Locale::En => PreBreakButtonLabels {
            postpone,
            skip: "Skip",
            pause: "Pause",
            pause_30m: "30 minutes",
            pause_1h: "1 hour",
            pause_until_enabled: "Until I resume",
        },
    }
}

#[cfg(any(target_os = "macos", windows))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BannerActions {
    pub(crate) controls: PreBreakControls,
    pub(crate) held: bool,
    pub(crate) labels: PreBreakButtonLabels,
}

#[cfg(any(target_os = "macos", windows))]
pub(crate) const BANNER_SLIDE_IN_SECS: f64 = 0.32;
#[cfg(any(target_os = "macos", windows))]
pub(crate) const BANNER_SLIDE_OUT_SECS: f64 = 0.22;
#[cfg(any(target_os = "macos", windows, test))]
pub(crate) const BUTTON_ARM_DELAY_MS: u64 = 500;

#[cfg(any(target_os = "macos", windows, test))]
#[must_use]
pub(crate) const fn buttons_armed(ms_since_show: u64) -> bool {
    ms_since_show >= 320 + BUTTON_ARM_DELAY_MS
}

#[cfg(any(target_os = "macos", windows, test))]
#[must_use]
pub(crate) const fn hover_wants_hold(
    inside: bool,
    menu_open: bool,
    holds: bool,
    closing: bool,
) -> bool {
    (inside || menu_open) && holds && !closing
}

/// The UI freezes the ring as soon as the pointer enters, before the scheduler answers.
/// A held-to-unheld update means the scheduler ended the hold at the cap, and a falling
/// countdown means it refused the hold, so the ring must drain again in both cases.
#[cfg(any(target_os = "macos", windows, test))]
#[must_use]
pub(crate) fn hover_freeze_ended(
    held: bool,
    was_held: bool,
    freeze_remaining_secs: Option<u64>,
    remaining_secs: u64,
) -> bool {
    !held && (was_held || freeze_remaining_secs.is_some_and(|secs| remaining_secs < secs))
}

/// Windows sends `WM_MOUSEMOVE` when a window slides under a still cursor, so a
/// move counts only once the cursor leaves the spot it had when the banner appeared.
#[cfg(any(windows, test))]
#[must_use]
pub(crate) fn pointer_moved_since_show(parked: Option<(i32, i32)>, now: (i32, i32)) -> bool {
    parked != Some(now)
}

/// A notice that turns into a countdown banner in place gets new buttons under a
/// pointer that may already be clicking, so it must arm and track hover anew.
#[cfg(any(target_os = "macos", windows, test))]
#[must_use]
pub(crate) const fn banner_starts_fresh(was_visible: bool, mode_changed: bool) -> bool {
    !was_visible || mode_changed
}

#[cfg(any(target_os = "macos", test))]
#[must_use]
pub(crate) const fn concentric_corner_radius(outer_radius: f64, inset: f64) -> f64 {
    let r = outer_radius - inset;
    if r > 0.0 { r } else { 0.0 }
}

/// Odd GDI geometric pen width centered on the outer pixel ring (`0..=span`) so the
/// visible inner half covers exactly `visible_width` pixels while the outer half
/// overdraws past the window/DWM corner clip (for `visible_width >= 2`, i.e. the progress ring).
#[cfg(any(windows, test))]
#[must_use]
pub(crate) const fn windows_outer_stroke_pen_width(visible_width: i32) -> i32 {
    if visible_width <= 1 {
        1
    } else {
        visible_width.saturating_mul(2).saturating_sub(1)
    }
}

/// Points on the rounded card edge, clockwise from the top-center, covering the
/// last `remaining` fraction of the perimeter so the stroke ends at the top-center.
#[cfg(any(windows, test))]
#[must_use]
pub(crate) fn border_progress_polyline(
    w: f64,
    h: f64,
    radius: f64,
    remaining: f64,
) -> Vec<(f64, f64)> {
    use std::f64::consts::{FRAC_PI_2, PI};
    const ARC_STEPS: usize = 24;

    if !remaining.is_finite()
        || remaining <= 0.0
        || !w.is_finite()
        || !h.is_finite()
        || w <= 0.0
        || h <= 0.0
    {
        return Vec::new();
    }
    let remaining = remaining.clamp(0.0, 1.0);
    let r = if radius.is_finite() {
        radius.max(0.0).min(w / 2.0).min(h / 2.0)
    } else {
        0.0
    };
    let mut path = vec![(w / 2.0, 0.0), (w - r, 0.0)];
    if r > 0.0 {
        let arc = |cx: f64, cy: f64, start: f64, path: &mut Vec<(f64, f64)>| {
            for i in 1..=ARC_STEPS {
                #[expect(clippy::cast_precision_loss, reason = "ARC_STEPS is tiny")]
                let a = start + FRAC_PI_2 * (i as f64) / (ARC_STEPS as f64);
                path.push((cx + r * a.cos(), cy + r * a.sin()));
            }
        };
        arc(w - r, r, -FRAC_PI_2, &mut path);
        path.push((w, h - r));
        arc(w - r, h - r, 0.0, &mut path);
        path.push((r, h));
        arc(r, h - r, FRAC_PI_2, &mut path);
        path.push((0.0, r));
        arc(r, r, PI, &mut path);
    } else {
        path.push((w, h));
        path.push((0.0, h));
        path.push((0.0, 0.0));
    }
    path.push((w / 2.0, 0.0));

    let seg_len = |a: (f64, f64), b: (f64, f64)| (b.0 - a.0).hypot(b.1 - a.1);
    let total: f64 = path.windows(2).map(|p| seg_len(p[0], p[1])).sum();
    if !total.is_finite() || total <= 0.0 {
        return Vec::new();
    }
    let mut skip = total * (1.0 - remaining);
    let mut out = Vec::new();
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let len = seg_len(a, b);
        if out.is_empty() {
            if skip >= len {
                skip -= len;
                continue;
            }
            let t = if len > 0.0 { skip / len } else { 0.0 };
            out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
        }
        out.push(b);
    }
    out
}

#[cfg(any(target_os = "macos", test))]
#[must_use]
pub(crate) const fn macos_slide_from_top_offset(offset: f64, superlayer_flipped: bool) -> f64 {
    if superlayer_flipped { -offset } else { offset }
}

#[cfg(any(target_os = "macos", windows, test))]
#[must_use]
pub(crate) fn select_banner_display<T>(
    was_visible: bool,
    anchored_display: impl FnOnce() -> Option<T>,
    cursor_display: impl FnOnce() -> Option<T>,
) -> Option<T> {
    if was_visible {
        anchored_display().or_else(cursor_display)
    } else {
        cursor_display().or_else(anchored_display)
    }
}

#[cfg(any(target_os = "macos", test))]
#[must_use]
pub(crate) fn compute_macos_banner_origin(
    screen_frame: crate::tray::ScreenRect,
    visible_frame: crate::tray::ScreenRect,
    banner_size: (f64, f64),
) -> (f64, f64) {
    const SCREEN_MARGIN: f64 = 16.0;

    // A side Dock shrinks `visibleFrame`, so the center comes from the full screen frame.
    let min_x = visible_frame.x + SCREEN_MARGIN;
    let max_x = (visible_frame.x + visible_frame.width - banner_size.0 - SCREEN_MARGIN).max(min_x);
    let x = (screen_frame.x + (screen_frame.width - banner_size.0) / 2.0).clamp(min_x, max_x);
    let min_y = visible_frame.y + SCREEN_MARGIN;
    let max_y = (visible_frame.y + visible_frame.height - banner_size.1 - SCREEN_MARGIN).max(min_y);
    (x.round(), max_y.round())
}

impl OsNotifier {
    pub fn show_pre_break(
        &self,
        break_type: BreakType,
        title: &str,
        warning_secs: u64,
        total_secs: u64,
        controls: PreBreakControls,
        held: bool,
    ) -> Result<(), PlatformError> {
        if !self.enabled {
            return Ok(());
        }

        let locale = self.locale();
        let countdown = PreBreakCountdown {
            remaining_secs: warning_secs,
            total_secs: total_secs.max(warning_secs).max(1),
        };

        #[cfg(target_os = "macos")]
        {
            let (banner_title, body, accessible) =
                format_pre_break_banner_copy_localized(break_type, title, locale);
            let actions = BannerActions {
                controls,
                held,
                labels: pre_break_button_labels(locale, controls.postpone_secs),
            };
            macos_impl::show_banner(
                &banner_title,
                &body,
                &accessible,
                Some(countdown),
                Some(&actions),
                self.theme_mode(),
            )
        }

        #[cfg(windows)]
        {
            let (banner_title, body, accessible) =
                format_pre_break_banner_copy_localized(break_type, title, locale);
            let actions = BannerActions {
                controls,
                held,
                labels: pre_break_button_labels(locale, controls.postpone_secs),
            };
            windows_impl::show_banner(
                &banner_title,
                &body,
                &accessible,
                Some(countdown),
                Some(&actions),
                self.theme_mode(),
            )
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let _ = held;
            let (summary, body) =
                format_pre_break_notification_localized(break_type, title, warning_secs, locale);
            let timeout_ms = u32::try_from(warning_secs.saturating_mul(1000)).unwrap_or(u32::MAX);
            let progress_pct = countdown.progress_percent();
            let actions = linux_notification_actions(locale, controls);

            {
                let mut guard = self.active.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(active) = guard.as_mut() {
                    if active.user_closed.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    active.handle.actions.clear();
                    for (id, label) in &actions {
                        active.handle.action(id, label);
                    }
                    active
                        .handle
                        .summary(&summary)
                        .body(&body)
                        .hint(Hint::CustomInt("value".to_owned(), progress_pct))
                        .timeout(Timeout::Milliseconds(timeout_ms));
                    if active.handle.update().is_ok() {
                        let id = active.handle.id();
                        if id != active.listened_id {
                            active.listened_id = id;
                            spawn_close_listener(id, &active.user_closed);
                        }
                        return Ok(());
                    }
                    *guard = None;
                }
            }

            let mut notification = Notification::new();
            notification
                .appname(APP_NAME)
                .icon(APP_ICON)
                .summary(&summary)
                .body(&body)
                .hint(Hint::CustomInt("value".to_owned(), progress_pct))
                .timeout(Timeout::Milliseconds(timeout_ms));
            for (id, label) in &actions {
                notification.action(id, label);
            }
            let handle = notification
                .show()
                .map_err(|err| PlatformError::Unavailable(err.to_string()))?;
            let user_closed = Arc::new(AtomicBool::new(false));
            let listened_id = handle.id();
            spawn_close_listener(listened_id, &user_closed);
            let mut guard = self.active.lock().unwrap_or_else(PoisonError::into_inner);
            *guard = Some(LinuxActive {
                handle,
                listened_id,
                user_closed,
            });
            drop(guard);
            Ok(())
        }
    }

    #[must_use]
    pub fn take_commands(&self) -> Vec<BannerCommand> {
        #[cfg(target_os = "macos")]
        macos_impl::reconcile_hover();
        #[cfg(windows)]
        windows_impl::reconcile_hover();
        std::mem::take(
            &mut *BANNER_COMMANDS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    pub fn dismiss(&self) -> Result<(), PlatformError> {
        if !self.enabled {
            return Ok(());
        }

        #[cfg(target_os = "macos")]
        macos_impl::dismiss();

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let handle = {
                let mut guard = self.active.lock().unwrap_or_else(PoisonError::into_inner);
                guard.take()
            };
            if let Some(active) = handle {
                active.handle.close();
            }
        }

        #[cfg(windows)]
        windows_impl::dismiss();

        Ok(())
    }
}

#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "Non-activating AppKit NSPanel banner for in-place pre-break countdown"
)]
mod macos_impl {
    use std::cell::{Cell, RefCell};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    use block2::RcBlock;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        NSBackingStoreType, NSColor, NSCursor, NSEvent, NSFont, NSFontWeightBold,
        NSFontWeightRegular, NSFontWeightSemibold, NSImage, NSImageView, NSLineBreakMode, NSPanel,
        NSResponder, NSScreen, NSStatusWindowLevel, NSTextField, NSTrackingArea,
        NSTrackingAreaOptions, NSView, NSWindow, NSWindowAnimationBehavior,
        NSWindowCollectionBehavior, NSWindowStyleMask, NSWorkspace,
    };
    use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{CGColor, CGMutablePath, CGPath};
    use objc2_foundation::{
        NSData, NSNumber, NSObject, NSPoint, NSRect, NSSize, NSString, ns_string,
    };
    use objc2_quartz_core::{
        CAAnimation, CABasicAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CAShapeLayer,
        CATransaction, kCACornerCurveCircular, kCALineCapRound, kCAMediaTimingFunctionLinear,
    };
    use sye_core::{PlatformError, ThemeMode};

    use super::banner_layout as layout;
    use super::{
        BANNER_SLIDE_IN_SECS, BANNER_SLIDE_OUT_SECS, BannerActions, BannerCommand, BannerPalette,
        ButtonVisualState, COZY_EASE_OUT, COZY_FAST_DURATION_SECS, PreBreakCountdown,
        ProgressTimeline, banner_starts_fresh, buttons_armed, compute_macos_banner_origin,
        concentric_corner_radius, hover_freeze_ended, hover_wants_hold,
        macos_slide_from_top_offset, push_banner_command, resolve_dark_mode, select_banner_display,
    };
    use crate::theme_reveal::{quiet_ca, system_prefers_dark};
    use crate::tray::{ScreenRect, ns_rect_to_screen_rect};

    const APP_ICON_PNG: &[u8] =
        include_bytes!("../../../assets/icons/hicolor/128x128/apps/safe-your-eyes.png");
    const BANNER_WIDTH: f64 = layout::BANNER_WIDTH as f64;
    const MIN_NOTICE_HEIGHT: f64 = layout::MIN_NOTICE_HEIGHT as f64;
    const CORNER_RADIUS: f64 = 16.0;
    const SHADOW_PAD_X: f64 = 20.0;
    const SHADOW_PAD_TOP: f64 = 14.0;
    const SHADOW_PAD_BOTTOM: f64 = 28.0;
    const SHADOW_RADIUS: f64 = 12.0;
    const SHADOW_OFFSET_Y: f64 = -6.0;
    const PAD_X: f64 = layout::PAD_X as f64;
    const PAD_Y: f64 = layout::PAD_Y as f64;
    const ICON_SIZE: f64 = layout::ICON_SIZE as f64;
    const TEXT_X: f64 = layout::TEXT_X as f64;
    const LINE_GAP: f64 = layout::LINE_GAP as f64;
    const BADGE_MIN_WIDTH: f64 = layout::BADGE_MIN_WIDTH as f64;
    const BADGE_MAX_WIDTH: f64 = layout::BADGE_MAX_WIDTH as f64;
    const BADGE_HEIGHT: f64 = layout::BADGE_HEIGHT as f64;
    const BADGE_PAD_X: f64 = layout::BADGE_PAD_X as f64;
    const BADGE_GAP: f64 = layout::BADGE_GAP as f64;
    const PAUSE_ICON_W: f64 = layout::PAUSE_ICON_W as f64;
    const PAUSE_ICON_H: f64 = layout::PAUSE_ICON_H as f64;
    const PAUSE_ICON_GAP: f64 = layout::PAUSE_ICON_GAP as f64;
    const INNER_WIDTH: f64 = BANNER_WIDTH - PAD_X * 2.0;
    const BUTTON_HEIGHT: f64 = 32.0;
    const BUTTON_RADIUS: f64 = 8.0;
    const BUTTON_GAP: f64 = 8.0;
    const MENU_GAP: f64 = 12.0;
    const ROW_GAP: f64 = 12.0;
    const BORDER_WIDTH: f64 = 1.0;
    const RING_WIDTH: f64 = 3.0;
    const SURFACE_INSET: f64 = BORDER_WIDTH * 0.5;
    const SLIDE_OFFSET: f64 = 24.0;
    const PANEL_PAD_TOP: f64 = SHADOW_PAD_TOP + SLIDE_OFFSET;
    const COZY_EASE_IN: (f32, f32, f32, f32) = (0.4, 0.0, 1.0, 1.0);
    const FULL_TEXT_WIDTH: f64 = BANNER_WIDTH - TEXT_X - PAD_X;
    const MAX_FIT_HEIGHT: f64 = 10_000.0;

    static USER_DISMISSED: AtomicBool = AtomicBool::new(false);

    thread_local! {
        static BANNER: RefCell<Option<PreBreakBanner>> = const { RefCell::new(None) };
    }

    fn system_reduce_motion() -> bool {
        NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }

    fn srgb_color_alpha(hex: u32, alpha: f64) -> Retained<NSColor> {
        let r = f64::from((hex >> 16) & 0xFF) / 255.0;
        let g = f64::from((hex >> 8) & 0xFF) / 255.0;
        let b = f64::from(hex & 0xFF) / 255.0;
        NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, alpha)
    }

    fn srgb_color(hex: u32) -> Retained<NSColor> {
        srgb_color_alpha(hex, 1.0)
    }

    fn cozy_ease_out() -> Retained<CAMediaTimingFunction> {
        let (x1, y1, x2, y2) = COZY_EASE_OUT;
        CAMediaTimingFunction::functionWithControlPoints(x1, y1, x2, y2)
    }

    fn set_ca_layer_colors(layer: &CALayer, bg: &NSColor, border: Option<&NSColor>) {
        // SAFETY: `NSColor.CGColor` returns a valid `CGColorRef` for the color's lifetime,
        // and `CALayer` retains assigned color properties.
        unsafe {
            let bg_cg: *const CGColor = msg_send![bg, CGColor];
            let (): () = msg_send![layer, setBackgroundColor: bg_cg];
            if let Some(border_color) = border {
                let border_cg: *const CGColor = msg_send![border_color, CGColor];
                let (): () = msg_send![layer, setBorderColor: border_cg];
                layer.setBorderWidth(1.0);
            } else {
                layer.setBorderWidth(0.0);
            }
        }
    }

    fn set_view_colors(view: &NSView, bg: &NSColor, border: Option<&NSColor>) {
        if let Some(layer) = view.layer() {
            set_ca_layer_colors(&layer, bg, border);
        }
    }

    fn clear_view_background(view: &NSView) {
        if let Some(layer) = view.layer() {
            // SAFETY: null `CGColorRef` clears the layer background so transparent areas stay clear.
            unsafe {
                let clear_cg: *const CGColor = ptr::null();
                let (): () = msg_send![&*layer, setBackgroundColor: clear_cg];
            }
        }
    }

    fn set_shape_stroke_color(layer: &CAShapeLayer, color: &NSColor) {
        // SAFETY: `NSColor.CGColor` returns a valid `CGColorRef` retained by `CAShapeLayer`.
        unsafe {
            let cg: *const CGColor = msg_send![color, CGColor];
            let (): () = msg_send![layer, setStrokeColor: cg];
        }
    }

    fn set_shape_fill_color(layer: &CAShapeLayer, color: &NSColor) {
        // SAFETY: `NSColor.CGColor` returns a valid `CGColorRef` retained by `CAShapeLayer`.
        unsafe {
            let cg: *const CGColor = msg_send![color, CGColor];
            let (): () = msg_send![layer, setFillColor: cg];
        }
    }

    fn surface_frame(card_size: NSSize) -> NSRect {
        NSRect::new(
            NSPoint::new(SURFACE_INSET, SURFACE_INSET),
            NSSize::new(
                (card_size.width - SURFACE_INSET * 2.0).max(0.0),
                (card_size.height - SURFACE_INSET * 2.0).max(0.0),
            ),
        )
    }

    fn build_clockwise_border_path(size: NSSize) -> CFRetained<CGMutablePath> {
        let (left, bottom) = (0.0, 0.0);
        let (right, top) = (size.width, size.height);
        let r = CORNER_RADIUS.min(size.width * 0.5).min(size.height * 0.5);
        let mid_x = size.width * 0.5;
        let path = CGMutablePath::new();
        // SAFETY: a null transform means the identity transform. The path runs clockwise on
        // screen from the top-center so `strokeStart` drains toward that point.
        unsafe {
            let t = ptr::null();
            CGMutablePath::move_to_point(Some(&path), t, mid_x, top);
            CGMutablePath::add_arc_to_point(Some(&path), t, right, top, right, top - r, r);
            CGMutablePath::add_arc_to_point(Some(&path), t, right, bottom, right - r, bottom, r);
            CGMutablePath::add_arc_to_point(Some(&path), t, left, bottom, left, bottom + r, r);
            CGMutablePath::add_arc_to_point(Some(&path), t, left, top, left + r, top, r);
            CGMutablePath::add_line_to_point(Some(&path), t, mid_x, top);
        }
        path
    }

    fn build_pause_icon_path() -> CFRetained<CGMutablePath> {
        let path = CGMutablePath::new();
        let bar_w = 2.5;
        let gap = PAUSE_ICON_W - bar_w * 2.0;
        let left_bar = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(bar_w, PAUSE_ICON_H));
        let right_bar = CGRect::new(
            CGPoint::new(bar_w + gap, 0.0),
            CGSize::new(bar_w, PAUSE_ICON_H),
        );
        // SAFETY: a null transform means the identity transform.
        unsafe {
            CGMutablePath::add_rounded_rect(Some(&path), ptr::null(), left_bar, 1.0, 1.0);
            CGMutablePath::add_rounded_rect(Some(&path), ptr::null(), right_bar, 1.0, 1.0);
        }
        path
    }

    fn set_view_shadow(view: &NSView, shadow: &NSColor) {
        if let Some(layer) = view.layer() {
            // SAFETY: `NSColor.CGColor` returns a valid `CGColorRef` retained by `CALayer`.
            unsafe {
                let shadow_cg: *const CGColor = msg_send![shadow, CGColor];
                let (): () = msg_send![&*layer, setShadowColor: shadow_cg];
            }
            layer.setShadowOpacity(1.0);
            layer.setShadowRadius(SHADOW_RADIUS);
            layer.setShadowOffset(CGSize::new(0.0, SHADOW_OFFSET_Y));
        }
    }

    // An explicit path stops Core Animation from re-rendering the shadow off-screen on every
    // frame of the progress drain animation.
    fn set_shadow_path(view: &NSView, size: NSSize) {
        let Some(layer) = view.layer() else {
            return;
        };
        let path = CGMutablePath::new();
        let rect = CGRect::new(CGPoint::new(0.0, 0.0), size);
        // SAFETY: a null transform means the identity transform.
        unsafe {
            CGMutablePath::add_rounded_rect(
                Some(&path),
                ptr::null(),
                rect,
                CORNER_RADIUS,
                CORNER_RADIUS,
            );
        }
        let shadow_path: &CGPath = &path;
        layer.setShadowPath(Some(shadow_path));
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum ButtonSlotId {
        Action(usize),
        Menu(usize),
    }

    #[derive(Debug, Clone, Copy)]
    enum Hit {
        Command(BannerCommand),
        TogglePauseMenu,
    }

    #[derive(Debug, Clone, Copy)]
    struct HitEntry {
        slot: ButtonSlotId,
        rect: NSRect,
        primary: bool,
        active: bool,
        hit: Hit,
    }

    thread_local! {
        static HITS: RefCell<Vec<HitEntry>> = const { RefCell::new(Vec::new()) };
        static HOVER_HOLDS: Cell<bool> = const { Cell::new(false) };
        static COUNTDOWN_MODE: Cell<bool> = const { Cell::new(false) };
        static SHOWN_AT: Cell<Option<Instant>> = const { Cell::new(None) };
        static CLOSE_GENERATION: Cell<u64> = const { Cell::new(0) };
        static HOVER_SENT: Cell<bool> = const { Cell::new(false) };
        static POINTER_SEEN: Cell<bool> = const { Cell::new(false) };
        static MENU_OPEN: Cell<bool> = const { Cell::new(false) };
    }

    fn hit_at_point(point: NSPoint) -> Option<HitEntry> {
        HITS.with(|hits| {
            hits.borrow()
                .iter()
                .find(|entry| rect_contains(entry.rect, point))
                .copied()
        })
    }

    // Tracking-area enter/exit pairs drop or reorder on fast pointer moves, so the hold follows
    // the real pointer position instead of the event kind.
    fn pointer_inside(view: &NSView) -> bool {
        let Some(window) = view.window() else {
            return false;
        };
        let rect = window.convertRectToScreen(view.convertRect_toView(view.bounds(), None));
        rect_contains(rect, NSEvent::mouseLocation())
    }

    fn pointer_point_in_view(view: &NSView) -> Option<NSPoint> {
        let window = view.window()?;
        let screen_pt = NSEvent::mouseLocation();
        let win_rect = window.convertRectFromScreen(NSRect::new(screen_pt, NSSize::ZERO));
        let local_pt = view.convertPoint_fromView(win_rect.origin, None);
        rect_contains(view.bounds(), local_pt).then_some(local_pt)
    }

    fn sync_hover_hold(inside: bool, closing: bool) -> Option<bool> {
        let want = hover_wants_hold(
            inside,
            MENU_OPEN.with(Cell::get),
            HOVER_HOLDS.with(Cell::get),
            closing,
        );
        if HOVER_SENT.with(Cell::get) == want {
            return None;
        }
        HOVER_SENT.with(|c| c.set(want));
        push_banner_command(BannerCommand::Hold(want));
        Some(want)
    }

    // The scheduler sends no updates while held, so a dropped exit event would keep the hold
    // until the cap. The daemon calls this on every loop pass to repair it.
    pub(super) fn reconcile_hover() {
        if !(POINTER_SEEN.with(Cell::get) || HOVER_SENT.with(Cell::get)) {
            return;
        }
        BANNER.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut()
                && let Some(banner) = slot.as_mut()
            {
                let inside = pointer_inside(&banner.click_shield);
                if let Some(want) = sync_hover_hold(inside, banner.closing) {
                    banner.set_pointer_hold(want);
                }
                if !inside && (banner.hovered_slot.is_some() || banner.pressed_slot.is_some()) {
                    banner.pressed_slot = None;
                    banner.update_hover_state(None, true);
                }
            }
        });
    }

    fn on_pointer_event(view: &NSView, event: &NSEvent) {
        POINTER_SEEN.with(|c| c.set(true));
        let point = view.convertPoint_fromView(event.locationInWindow(), None);
        BANNER.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut()
                && let Some(banner) = slot.as_mut()
            {
                let inside = pointer_inside(view);
                if let Some(want) = sync_hover_hold(inside, banner.closing) {
                    banner.set_pointer_hold(want);
                }
                let local = if banner.closing || !inside {
                    None
                } else {
                    Some(point)
                };
                banner.update_hover_state(local, !banner.closing);
            }
        });
    }

    fn rect_contains(rect: NSRect, point: NSPoint) -> bool {
        point.x >= rect.origin.x
            && point.x <= rect.origin.x + rect.size.width
            && point.y >= rect.origin.y
            && point.y <= rect.origin.y + rect.size.height
    }

    fn armed() -> bool {
        SHOWN_AT.with(Cell::get).is_some_and(|at| {
            buttons_armed(u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX))
        })
    }

    define_class!(
        #[unsafe(super(NSView, NSResponder, NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "SyePreBreakBannerClickView"]
        struct BannerClickView;

        impl BannerClickView {
            #[unsafe(method(acceptsFirstMouse:))]
            fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
                true
            }

            #[unsafe(method(mouseDown:))]
            fn mouse_down(&self, event: &NSEvent) {
                if !COUNTDOWN_MODE.with(Cell::get) {
                    USER_DISMISSED.store(true, Ordering::Release);
                    if let Some(window) = self.window() {
                        window.orderOut(None);
                    }
                    NSCursor::arrowCursor().set();
                    return;
                }
                let point = self.convertPoint_fromView(event.locationInWindow(), None);
                let hit = hit_at_point(point);
                BANNER.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut()
                        && let Some(banner) = guard.as_mut()
                        && !banner.closing
                    {
                        banner.hovered_slot = hit.map(|e| e.slot);
                        banner.pressed_slot = hit.map(|e| e.slot);
                        banner.refresh_button_styles();
                    }
                });
            }

            #[unsafe(method(mouseDragged:))]
            fn mouse_dragged(&self, event: &NSEvent) {
                if !COUNTDOWN_MODE.with(Cell::get) {
                    return;
                }
                let point = self.convertPoint_fromView(event.locationInWindow(), None);
                BANNER.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut()
                        && let Some(banner) = guard.as_mut()
                        && !banner.closing
                    {
                        banner.update_hover_state(Some(point), true);
                    }
                });
            }

            #[unsafe(method(mouseUp:))]
            fn mouse_up(&self, event: &NSEvent) {
                if !COUNTDOWN_MODE.with(Cell::get) {
                    return;
                }
                let point = self.convertPoint_fromView(event.locationInWindow(), None);
                let hit_now = hit_at_point(point);
                let triggered = BANNER.with(|slot| {
                    let Ok(mut guard) = slot.try_borrow_mut() else {
                        return None;
                    };
                    let banner = guard.as_mut()?;
                    let was_pressed = banner.pressed_slot.take();
                    banner.hovered_slot = hit_now.map(|e| e.slot);
                    banner.refresh_button_styles();
                    if banner.hovered_slot.is_some() {
                        NSCursor::pointingHandCursor().set();
                    } else {
                        NSCursor::arrowCursor().set();
                    }
                    if !banner.closing
                        && armed()
                        && let Some(pressed) = was_pressed
                        && let Some(entry) = hit_now
                        && entry.slot == pressed
                    {
                        Some(entry.hit)
                    } else {
                        None
                    }
                });
                match triggered {
                    Some(Hit::Command(cmd)) => push_banner_command(cmd),
                    Some(Hit::TogglePauseMenu) => toggle_pause_menu(),
                    None => {}
                }
            }

            #[unsafe(method(mouseEntered:))]
            fn mouse_entered(&self, event: &NSEvent) {
                on_pointer_event(self, event);
            }

            #[unsafe(method(mouseExited:))]
            fn mouse_exited(&self, event: &NSEvent) {
                on_pointer_event(self, event);
            }

            #[unsafe(method(mouseMoved:))]
            fn mouse_moved(&self, event: &NSEvent) {
                on_pointer_event(self, event);
            }
        }
    );

    define_class!(
        #[unsafe(super(NSView, NSResponder, NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "SyePreBreakBannerStrokeView"]
        struct BannerStrokeView;

        impl BannerStrokeView {
            // Let mouse tracking and button clicks pass straight through to `card_view` and
            // `click_shield` while keeping the border/progress layers above all card subviews.
            #[unsafe(method(hitTest:))]
            fn hit_test(&self, _point: NSPoint) -> *mut NSView {
                ptr::null_mut()
            }
        }
    );

    define_class!(
        #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "SyePreBreakBannerPanel"]
        struct BannerPanel;

        impl BannerPanel {
            // Keep transparent slide-in headroom above `visibleFrame` so AppKit does not clamp
            // the window downward beneath the menu bar.
            #[unsafe(method(constrainFrameRect:toScreen:))]
            fn constrain_frame_rect_to_screen(
                &self,
                frame_rect: NSRect,
                _screen: Option<&NSScreen>,
            ) -> NSRect {
                frame_rect
            }
        }
    );

    struct BannerButton {
        view: Retained<NSView>,
        label: Retained<NSTextField>,
    }

    impl BannerButton {
        fn new(mtm: MainThreadMarker, parent: &NSView, font: &NSFont) -> Self {
            let view = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
            view.setWantsLayer(true);
            if let Some(layer) = view.layer() {
                layer.setCornerRadius(BUTTON_RADIUS);
                layer.setMasksToBounds(true);
            }
            let label = NSTextField::labelWithString(&NSString::new(), mtm);
            label.setFont(Some(font));
            label.setMaximumNumberOfLines(1);
            label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            view.addSubview(&label);
            view.setHidden(true);
            parent.addSubview(&view);
            Self { view, label }
        }

        fn set_style(&self, primary: bool, state: ButtonVisualState, palette: BannerPalette) {
            let (bg_hex, border_hex, fg_hex) = palette.button_colors(primary, state);
            let bg = srgb_color(bg_hex);
            let border = border_hex.map(srgb_color);
            let fg = srgb_color(fg_hex);
            quiet_ca(|| set_view_colors(&self.view, &bg, border.as_deref()));
            self.label.setTextColor(Some(&fg));
        }

        fn place(
            &self,
            frame: NSRect,
            text: &str,
            primary: bool,
            state: ButtonVisualState,
            palette: BannerPalette,
        ) {
            self.set_style(primary, state, palette);
            self.label.setStringValue(&NSString::from_str(text));
            self.view.setFrame(frame);
            let max_w = (frame.size.width - 8.0).max(0.0);
            let fit = self
                .label
                .sizeThatFits(NSSize::new(max_w, frame.size.height));
            let w = fit.width.ceil().min(max_w);
            let h = fit.height.ceil().min(frame.size.height);
            self.label.setFrame(NSRect::new(
                NSPoint::new(
                    ((frame.size.width - w) * 0.5).round(),
                    ((frame.size.height - h) * 0.5).round(),
                ),
                NSSize::new(w, h),
            ));
            self.view.setHidden(false);
        }
    }

    struct PreBreakBanner {
        panel: Retained<BannerPanel>,
        root_view: Retained<NSView>,
        shadow_view: Retained<NSView>,
        card_view: Retained<NSView>,
        surface_view: Retained<NSView>,
        stroke_view: Retained<BannerStrokeView>,
        icon_view: Option<Retained<NSImageView>>,
        title_label: Retained<NSTextField>,
        body_label: Retained<NSTextField>,
        badge_view: Retained<NSView>,
        badge_label: Retained<NSTextField>,
        pause_icon_layer: Retained<CAShapeLayer>,
        border_layer: Retained<CAShapeLayer>,
        ring_layer: Retained<CAShapeLayer>,
        menu_divider: Retained<NSView>,
        buttons: [BannerButton; 3],
        menu_items: [BannerButton; 3],
        click_shield: Retained<BannerClickView>,
        card_size: NSSize,
        badge_width: f64,
        last_summary: String,
        last_body: String,
        last_accessible: String,
        last_has_countdown: bool,
        last_countdown: Option<PreBreakCountdown>,
        last_actions: Option<BannerActions>,
        last_theme_mode: ThemeMode,
        last_dark: Option<bool>,
        last_urgent: Option<bool>,
        last_held: bool,
        ring_frozen: bool,
        freeze_remaining_secs: Option<u64>,
        last_reduce_motion: bool,
        menu_open: bool,
        hovered_slot: Option<ButtonSlotId>,
        pressed_slot: Option<ButtonSlotId>,
        layout_dirty: bool,
        closing: bool,
        slide_headroom: bool,
        timeline: Option<ProgressTimeline>,
    }

    impl PreBreakBanner {
        fn new(mtm: MainThreadMarker) -> Self {
            let initial_card_size = NSSize::new(BANNER_WIDTH, MIN_NOTICE_HEIGHT);
            let initial_card_rect = NSRect::new(NSPoint::new(0.0, 0.0), initial_card_size);
            let initial_panel_size = NSSize::new(
                BANNER_WIDTH + SHADOW_PAD_X * 2.0,
                MIN_NOTICE_HEIGHT + PANEL_PAD_TOP + SHADOW_PAD_BOTTOM,
            );
            let initial_panel_rect = NSRect::new(NSPoint::new(0.0, 0.0), initial_panel_size);
            // SAFETY: `BannerPanel` inherits `-[NSPanel initWithContentRect:styleMask:backing:defer:]`
            // with no custom ivars.
            let panel: Retained<BannerPanel> = unsafe {
                msg_send![
                    BannerPanel::alloc(mtm),
                    initWithContentRect: initial_panel_rect,
                    styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                    backing: NSBackingStoreType::Buffered,
                    defer: false,
                ]
            };
            // SAFETY: `PreBreakBanner` owns `panel` via `Retained<BannerPanel>` and hides it with
            // `orderOut` on drop, so AppKit must not auto-release it on close.
            unsafe {
                panel.setReleasedWhenClosed(false);
            }
            panel.setFloatingPanel(true);
            panel.setBecomesKeyOnlyIfNeeded(true);
            panel.setWorksWhenModal(true);
            panel.setOpaque(false);
            panel.setBackgroundColor(Some(&NSColor::clearColor()));
            // Borderless `NSPanel` window shadows follow the rectangular frame on a layer-backed
            // content view, leaving faint corner halos; draw the rounded Cozy shadow in `shadow_view`.
            panel.setHasShadow(false);
            panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
            panel.setLevel(NSStatusWindowLevel);
            panel.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::Stationary
                    | NSWindowCollectionBehavior::IgnoresCycle
                    | NSWindowCollectionBehavior::FullScreenAuxiliary,
            );

            let root_view = NSView::initWithFrame(NSView::alloc(mtm), initial_panel_rect);
            panel.setContentView(Some(&root_view));
            root_view.setWantsLayer(true);
            if let Some(layer) = root_view.layer() {
                layer.setMasksToBounds(false);
            }
            clear_view_background(&root_view);

            let shadow_view = NSView::initWithFrame(
                NSView::alloc(mtm),
                NSRect::new(
                    NSPoint::new(SHADOW_PAD_X, SHADOW_PAD_BOTTOM),
                    initial_card_size,
                ),
            );
            shadow_view.setWantsLayer(true);
            if let Some(layer) = shadow_view.layer() {
                layer.setCornerRadius(CORNER_RADIUS);
                // SAFETY: `kCACornerCurveCircular` is an immutable QuartzCore constant.
                layer.setCornerCurve(unsafe { kCACornerCurveCircular });
                layer.setMasksToBounds(false);
            }
            clear_view_background(&shadow_view);
            set_shadow_path(&shadow_view, initial_card_size);
            root_view.addSubview(&shadow_view);

            let card_view = NSView::initWithFrame(NSView::alloc(mtm), initial_card_rect);
            card_view.setWantsLayer(true);
            // macOS 14+ defaults `clipsToBounds` to `false` and can sync `layer.masksToBounds`
            // from it during view/appearance updates; enable both so outer stroke halves stay clipped.
            card_view.setClipsToBounds(true);
            if let Some(layer) = card_view.layer() {
                layer.setCornerRadius(CORNER_RADIUS);
                // SAFETY: `kCACornerCurveCircular` is an immutable QuartzCore constant.
                layer.setCornerCurve(unsafe { kCACornerCurveCircular });
                layer.setMasksToBounds(true);
            }
            clear_view_background(&card_view);
            shadow_view.addSubview(&card_view);

            // Inset the opaque surface behind the border/ring strokes so Core Animation never
            // bleeds bright light-theme background pixels past the outer stroke edge.
            let surface_view =
                NSView::initWithFrame(NSView::alloc(mtm), surface_frame(initial_card_size));
            surface_view.setWantsLayer(true);
            surface_view.setClipsToBounds(true);
            if let Some(layer) = surface_view.layer() {
                layer.setCornerRadius(concentric_corner_radius(CORNER_RADIUS, SURFACE_INSET));
                // SAFETY: `kCACornerCurveCircular` is an immutable QuartzCore constant.
                layer.setCornerCurve(unsafe { kCACornerCurveCircular });
                layer.setMasksToBounds(true);
            }
            card_view.addSubview(&surface_view);

            let icon_data = NSData::with_bytes(APP_ICON_PNG);
            let icon_view = NSImage::initWithData(NSImage::alloc(), &icon_data).map(|image| {
                image.setSize(NSSize::new(ICON_SIZE, ICON_SIZE));
                let view = NSImageView::imageViewWithImage(&image, mtm);
                card_view.addSubview(&view);
                view
            });

            // SAFETY: AppKit font weight constants are immutable static values.
            let (title_font, body_font, badge_font, button_font) = unsafe {
                (
                    NSFont::monospacedDigitSystemFontOfSize_weight(14.0, NSFontWeightSemibold),
                    NSFont::systemFontOfSize_weight(12.0, NSFontWeightRegular),
                    NSFont::monospacedDigitSystemFontOfSize_weight(14.0, NSFontWeightBold),
                    NSFont::systemFontOfSize_weight(12.0, NSFontWeightSemibold),
                )
            };

            let title_label = NSTextField::labelWithString(&NSString::new(), mtm);
            title_label.setFont(Some(&title_font));
            title_label.setMaximumNumberOfLines(1);
            title_label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            card_view.addSubview(&title_label);

            let body_label = NSTextField::wrappingLabelWithString(&NSString::new(), mtm);
            body_label.setSelectable(false);
            body_label.setFont(Some(&body_font));
            body_label.setMaximumNumberOfLines(2);
            body_label.setPreferredMaxLayoutWidth(
                BANNER_WIDTH - TEXT_X - PAD_X - BADGE_GAP - BADGE_MIN_WIDTH,
            );
            if let Some(cell) = body_label.cell() {
                cell.setTruncatesLastVisibleLine(true);
            }
            card_view.addSubview(&body_label);

            let badge_rect = NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(BADGE_MIN_WIDTH, BADGE_HEIGHT),
            );
            let badge_view = NSView::initWithFrame(NSView::alloc(mtm), badge_rect);
            badge_view.setWantsLayer(true);
            if let Some(layer) = badge_view.layer() {
                layer.setCornerRadius(BADGE_HEIGHT * 0.5);
                layer.setMasksToBounds(true);
            }
            let badge_label = NSTextField::labelWithString(&NSString::new(), mtm);
            badge_label.setFont(Some(&badge_font));
            badge_label.setMaximumNumberOfLines(1);
            badge_view.addSubview(&badge_label);

            let pause_icon_layer = CAShapeLayer::new();
            let pause_path = build_pause_icon_path();
            let pause_cg: &CGPath = &pause_path;
            quiet_ca(|| {
                pause_icon_layer.setPath(Some(pause_cg));
                pause_icon_layer.setHidden(true);
                if let Some(badge_layer) = badge_view.layer() {
                    badge_layer.addSublayer(&pause_icon_layer);
                }
            });
            card_view.addSubview(&badge_view);

            let menu_divider = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
            menu_divider.setWantsLayer(true);
            menu_divider.setHidden(true);
            card_view.addSubview(&menu_divider);

            let buttons = [
                BannerButton::new(mtm, &card_view, &button_font),
                BannerButton::new(mtm, &card_view, &button_font),
                BannerButton::new(mtm, &card_view, &button_font),
            ];
            let menu_items = [
                BannerButton::new(mtm, &card_view, &button_font),
                BannerButton::new(mtm, &card_view, &button_font),
                BannerButton::new(mtm, &card_view, &button_font),
            ];

            // SAFETY: `BannerClickView` inherits `-[NSView initWithFrame:]` with no custom ivars.
            let click_shield: Retained<BannerClickView> =
                unsafe { msg_send![BannerClickView::alloc(mtm), initWithFrame: initial_card_rect] };
            card_view.addSubview(&click_shield);
            // SAFETY: `click_shield` outlives the tracking area it owns; `InVisibleRect` keeps the
            // area in sync with the view bounds.
            unsafe {
                let area = NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    NSRect::ZERO,
                    NSTrackingAreaOptions::MouseEnteredAndExited
                        | NSTrackingAreaOptions::MouseMoved
                        | NSTrackingAreaOptions::ActiveAlways
                        | NSTrackingAreaOptions::InVisibleRect,
                    Some(&click_shield),
                    None,
                );
                click_shield.addTrackingArea(&area);
            }

            // SAFETY: `BannerStrokeView` inherits `-[NSView initWithFrame:]` with no custom ivars.
            let stroke_view: Retained<BannerStrokeView> = unsafe {
                msg_send![BannerStrokeView::alloc(mtm), initWithFrame: initial_card_rect]
            };
            stroke_view.setWantsLayer(true);
            stroke_view.setClipsToBounds(true);
            if let Some(layer) = stroke_view.layer() {
                layer.setCornerRadius(CORNER_RADIUS);
                // SAFETY: `kCACornerCurveCircular` is an immutable QuartzCore constant.
                layer.setCornerCurve(unsafe { kCACornerCurveCircular });
                layer.setMasksToBounds(true);
            }
            clear_view_background(&stroke_view);
            // Stack `stroke_view` as the last subview inside `card_view` so the rounded clip
            // trims the outer half of the double-width strokes flush with the card edge.
            card_view.addSubview(&stroke_view);

            let border_layer = CAShapeLayer::new();
            let ring_layer = CAShapeLayer::new();
            quiet_ca(|| {
                border_layer.setLineWidth(BORDER_WIDTH * 2.0);
                border_layer.setZPosition(0.0);
                ring_layer.setLineWidth(RING_WIDTH * 2.0);
                ring_layer.setZPosition(1.0);
                // SAFETY: `kCALineCapRound` is an immutable QuartzCore constant.
                ring_layer.setLineCap(unsafe { kCALineCapRound });
                // SAFETY: a null `CGColorRef` disables the shape fill.
                unsafe {
                    let clear_cg: *const CGColor = ptr::null();
                    let (): () = msg_send![&*border_layer, setFillColor: clear_cg];
                    let (): () = msg_send![&*ring_layer, setFillColor: clear_cg];
                }
                ring_layer.setStrokeStart(1.0);
                if let Some(stroke_layer) = stroke_view.layer() {
                    stroke_layer.addSublayer(&border_layer);
                    stroke_layer.addSublayer(&ring_layer);
                }
            });

            Self {
                panel,
                root_view,
                shadow_view,
                card_view,
                surface_view,
                stroke_view,
                icon_view,
                title_label,
                body_label,
                badge_view,
                badge_label,
                pause_icon_layer,
                border_layer,
                ring_layer,
                menu_divider,
                buttons,
                menu_items,
                click_shield,
                card_size: initial_card_size,
                badge_width: BADGE_MIN_WIDTH,
                last_summary: String::new(),
                last_body: String::new(),
                last_accessible: String::new(),
                last_has_countdown: false,
                last_countdown: None,
                last_actions: None,
                last_theme_mode: ThemeMode::System,
                last_dark: None,
                last_urgent: None,
                last_held: false,
                ring_frozen: false,
                freeze_remaining_secs: None,
                last_reduce_motion: false,
                menu_open: false,
                hovered_slot: None,
                pressed_slot: None,
                layout_dirty: false,
                closing: false,
                slide_headroom: true,
                timeline: None,
            }
        }

        const fn panel_pad_top(&self) -> f64 {
            if self.slide_headroom {
                PANEL_PAD_TOP
            } else {
                SHADOW_PAD_TOP
            }
        }

        // The slide headroom sits over the menu bar, so the panel keeps it only while a slide
        // runs. The panel origin is its bottom edge, so the card does not move on screen.
        fn set_slide_headroom(&mut self, on: bool) {
            if self.slide_headroom == on {
                return;
            }
            self.slide_headroom = on;
            let mut frame = self.panel.frame();
            frame.size.height = self.card_size.height + self.panel_pad_top() + SHADOW_PAD_BOTTOM;
            self.panel.setFrame_display(frame, self.panel.isVisible());
        }

        fn button_visual_state(&self, slot: ButtonSlotId, active: bool) -> ButtonVisualState {
            if self.pressed_slot == Some(slot) && self.hovered_slot == Some(slot) {
                ButtonVisualState::Pressed
            } else if self.hovered_slot == Some(slot) {
                ButtonVisualState::Hovered
            } else if active {
                ButtonVisualState::Active
            } else {
                ButtonVisualState::Normal
            }
        }

        fn apply_slot_style(
            &self,
            slot: ButtonSlotId,
            primary: bool,
            active: bool,
            palette: BannerPalette,
        ) {
            let state = self.button_visual_state(slot, active);
            match slot {
                ButtonSlotId::Action(idx) => {
                    if let Some(btn) = self.buttons.get(idx) {
                        btn.set_style(primary, state, palette);
                    }
                }
                ButtonSlotId::Menu(idx) => {
                    if let Some(btn) = self.menu_items.get(idx) {
                        btn.set_style(primary, state, palette);
                    }
                }
            }
        }

        fn refresh_button_styles(&self) {
            let palette = BannerPalette::for_dark(self.last_dark.unwrap_or(false));
            HITS.with(|hits| {
                for entry in hits.borrow().iter() {
                    self.apply_slot_style(entry.slot, entry.primary, entry.active, palette);
                }
            });
        }

        fn update_hover_state(&mut self, point_in_card: Option<NSPoint>, update_cursor: bool) {
            let new_hovered = if COUNTDOWN_MODE.with(Cell::get) {
                point_in_card.and_then(hit_at_point).map(|entry| entry.slot)
            } else {
                None
            };
            if self.hovered_slot != new_hovered {
                self.hovered_slot = new_hovered;
                self.refresh_button_styles();
            }
            if update_cursor {
                if self.hovered_slot.is_some() || self.pressed_slot.is_some() {
                    NSCursor::pointingHandCursor().set();
                } else {
                    NSCursor::arrowCursor().set();
                }
            }
        }

        fn sync_layer_scales(&self) {
            let scale = self
                .panel
                .screen()
                .map_or_else(
                    || self.panel.backingScaleFactor(),
                    |s| s.backingScaleFactor(),
                )
                .max(1.0);
            quiet_ca(|| {
                self.border_layer.setContentsScale(scale);
                self.ring_layer.setContentsScale(scale);
                self.pause_icon_layer.setContentsScale(scale);
            });
        }

        fn apply_card_theme(&self, dark: bool, palette: BannerPalette) {
            // SAFETY: `NSAppearanceNameDarkAqua` and `NSAppearanceNameAqua` are immutable AppKit constants.
            let appearance_name = unsafe {
                if dark {
                    NSAppearanceNameDarkAqua
                } else {
                    NSAppearanceNameAqua
                }
            };
            let appearance = NSAppearance::appearanceNamed(appearance_name);
            self.panel.setAppearance(appearance.as_deref());

            let surface = srgb_color(palette.surface);
            let border = srgb_color(palette.border);
            let divider = srgb_color(palette.divider);
            let shadow = if dark {
                srgb_color_alpha(0x18140E, 0.42)
            } else {
                srgb_color_alpha(0x6E4A2A, 0.18)
            };
            let title = srgb_color(palette.title);
            let body = srgb_color(palette.body);

            self.title_label.setTextColor(Some(&title));
            self.body_label.setTextColor(Some(&body));
            quiet_ca(|| {
                clear_view_background(&self.root_view);
                clear_view_background(&self.shadow_view);
                clear_view_background(&self.card_view);
                clear_view_background(&self.stroke_view);
                set_view_shadow(&self.shadow_view, &shadow);
                set_view_colors(&self.surface_view, &surface, None);
                set_shape_stroke_color(&self.border_layer, &border);
                set_view_colors(&self.menu_divider, &divider, None);
            });
        }

        fn set_ring_color(&self, color: &NSColor) {
            set_shape_stroke_color(&self.ring_layer, color);
        }

        fn set_border_and_ring_paths(&self, size: NSSize) {
            let perimeter_path = build_clockwise_border_path(size);
            let perimeter_cg: &CGPath = &perimeter_path;
            let frame = CGRect::new(CGPoint::new(0.0, 0.0), size);
            quiet_ca(|| {
                self.border_layer.setFrame(frame);
                self.border_layer.setPath(Some(perimeter_cg));
                self.ring_layer.setFrame(frame);
                self.ring_layer.setPath(Some(perimeter_cg));
            });
            self.sync_layer_scales();
        }

        fn set_ring_static(&self, remaining_ratio: f64) {
            self.ring_layer
                .removeAnimationForKey(ns_string!("cozyRingDrain"));
            let clamped = remaining_ratio.clamp(0.0, 1.0);
            quiet_ca(|| {
                self.ring_layer.setStrokeStart(1.0 - clamped);
                // Hide at 0% so `kCALineCapRound` does not leave a 6pt semicircle dot at top-center.
                self.ring_layer.setHidden(clamped <= 0.0);
            });
        }

        // Freeze and resume use the drawn position, not the whole-second countdown, so the ring
        // does not jump by up to one second of progress on hover.
        fn freeze_ring(&mut self) {
            // SAFETY: `presentationLayer` of a `CAShapeLayer` is a `CAShapeLayer` or nil.
            let shown: Option<Retained<CAShapeLayer>> =
                unsafe { msg_send![&*self.ring_layer, presentationLayer] };
            let start = shown.map_or_else(|| self.ring_layer.strokeStart(), |l| l.strokeStart());
            self.ring_layer
                .removeAnimationForKey(ns_string!("cozyRingDrain"));
            quiet_ca(|| {
                self.ring_layer.setStrokeStart(start);
                self.ring_layer.setHidden(start >= 1.0);
            });
            self.timeline = None;
            self.ring_frozen = true;
        }

        fn resume_ring(&mut self, countdown: PreBreakCountdown) {
            let ratio = (1.0 - self.ring_layer.strokeStart()).clamp(0.0, 1.0);
            let duration_secs = ratio * countdown.total_secs as f64;
            self.start_ring_drain(ratio, duration_secs);
            self.timeline = Some(ProgressTimeline {
                started_at: Instant::now(),
                start_ratio: ratio,
                duration_secs,
                total_secs: countdown.total_secs,
                last_remaining_secs: countdown.remaining_secs,
            });
            self.ring_frozen = false;
        }

        fn set_pointer_hold(&mut self, hold: bool) {
            if self.last_reduce_motion {
                return;
            }
            if hold {
                self.freeze_remaining_secs = self.last_countdown.map(|c| c.remaining_secs);
                if !self.ring_frozen {
                    self.freeze_ring();
                }
            } else {
                self.freeze_remaining_secs = None;
                if self.ring_frozen
                    && !self.last_held
                    && let Some(countdown) = self.last_countdown
                {
                    self.resume_ring(countdown);
                }
            }
        }

        fn start_ring_drain(&self, start_ratio: f64, duration_secs: f64) {
            let key = ns_string!("cozyRingDrain");
            self.ring_layer.removeAnimationForKey(key);
            if start_ratio <= 0.0 || duration_secs <= 0.0 {
                quiet_ca(|| {
                    self.ring_layer.setStrokeStart(1.0);
                    self.ring_layer.setHidden(true);
                });
                return;
            }
            // Set the model value to the drained end before adding the explicit animation so the
            // ring never snaps back when the animation completes.
            quiet_ca(|| {
                self.ring_layer.setHidden(false);
                self.ring_layer.setStrokeStart(1.0);
            });
            let animation = CABasicAnimation::animationWithKeyPath(Some(ns_string!("strokeStart")));
            animation.setDuration(duration_secs);
            // SAFETY: `kCAMediaTimingFunctionLinear` is an immutable QuartzCore constant.
            let linear =
                CAMediaTimingFunction::functionWithName(unsafe { kCAMediaTimingFunctionLinear });
            animation.setTimingFunction(Some(&linear));
            let from_num = NSNumber::numberWithDouble((1.0 - start_ratio).clamp(0.0, 1.0));
            let to_num = NSNumber::numberWithDouble(1.0);
            // SAFETY: `strokeStart` expects numeric `NSNumber` values.
            unsafe {
                animation.setFromValue(Some(from_num.as_ref()));
                animation.setToValue(Some(to_num.as_ref()));
            }
            let ca_animation: &CAAnimation = &animation;
            self.ring_layer.addAnimation_forKey(ca_animation, Some(key));
        }

        fn add_number_animation(
            layer: &CALayer,
            key_path: &NSString,
            key: &NSString,
            from: f64,
            to: f64,
            duration_secs: f64,
            timing: &CAMediaTimingFunction,
        ) {
            let animation = CABasicAnimation::animationWithKeyPath(Some(key_path));
            animation.setDuration(duration_secs);
            animation.setTimingFunction(Some(timing));
            let from_num = NSNumber::numberWithDouble(from);
            let to_num = NSNumber::numberWithDouble(to);
            // SAFETY: `opacity` and `transform.translation.y` expect numeric `NSNumber` values.
            unsafe {
                animation.setFromValue(Some(from_num.as_ref()));
                animation.setToValue(Some(to_num.as_ref()));
            }
            let ca_animation: &CAAnimation = &animation;
            layer.addAnimation_forKey(ca_animation, Some(key));
        }

        fn play_entrance_animation(&self, reduce_motion: bool) {
            let Some(layer) = self.shadow_view.layer() else {
                return;
            };
            let timing = cozy_ease_out();
            let generation = CLOSE_GENERATION.with(Cell::get);
            let completion = RcBlock::new(move || end_slide_headroom_deferred(generation));
            CATransaction::begin();
            // SAFETY: `CATransaction` copies the completion block before `commit` returns.
            unsafe {
                CATransaction::setCompletionBlock(Some(&completion));
            }
            quiet_ca(|| layer.setOpacity(1.0));
            Self::add_number_animation(
                &layer,
                ns_string!("opacity"),
                ns_string!("cozyBannerEnter"),
                0.0,
                1.0,
                BANNER_SLIDE_IN_SECS,
                &timing,
            );
            if !reduce_motion {
                let slide_y = macos_slide_from_top_offset(
                    SLIDE_OFFSET,
                    layer.superlayer().is_some_and(|s| s.isGeometryFlipped()),
                );
                Self::add_number_animation(
                    &layer,
                    ns_string!("transform.translation.y"),
                    ns_string!("cozyBannerSlideIn"),
                    slide_y,
                    0.0,
                    BANNER_SLIDE_IN_SECS,
                    &timing,
                );
            }
            CATransaction::commit();
            CATransaction::flush();
        }

        fn play_exit_animation(&mut self, generation: u64) {
            let Some(layer) = self.shadow_view.layer() else {
                clear_banner_deferred(generation);
                return;
            };
            self.closing = true;
            if self.hovered_slot.take().is_some() || self.pressed_slot.take().is_some() {
                NSCursor::arrowCursor().set();
            }
            self.panel.setIgnoresMouseEvents(true);
            self.set_slide_headroom(true);
            let (x1, y1, x2, y2) = COZY_EASE_IN;
            let timing = CAMediaTimingFunction::functionWithControlPoints(x1, y1, x2, y2);
            let completion = RcBlock::new(move || clear_banner_deferred(generation));
            CATransaction::begin();
            // SAFETY: `CATransaction` copies the completion block before `commit` returns.
            unsafe {
                CATransaction::setCompletionBlock(Some(&completion));
            }
            quiet_ca(|| layer.setOpacity(0.0));
            Self::add_number_animation(
                &layer,
                ns_string!("opacity"),
                ns_string!("cozyBannerExit"),
                1.0,
                0.0,
                BANNER_SLIDE_OUT_SECS,
                &timing,
            );
            if !system_reduce_motion() {
                let slide_y = macos_slide_from_top_offset(
                    SLIDE_OFFSET,
                    layer.superlayer().is_some_and(|s| s.isGeometryFlipped()),
                );
                Self::add_number_animation(
                    &layer,
                    ns_string!("transform.translation.y"),
                    ns_string!("cozyBannerSlideOut"),
                    0.0,
                    slide_y,
                    BANNER_SLIDE_OUT_SECS,
                    &timing,
                );
            }
            CATransaction::commit();
            CATransaction::flush();
        }

        fn cancel_exit(&mut self) {
            if !self.closing {
                return;
            }
            self.closing = false;
            CLOSE_GENERATION.with(|g| g.set(g.get().wrapping_add(1)));
            self.panel.setIgnoresMouseEvents(false);
            if let Some(layer) = self.shadow_view.layer() {
                layer.removeAllAnimations();
                quiet_ca(|| layer.setOpacity(1.0));
            }
        }

        fn animate_layer_color(
            layer: &CALayer,
            key_path: &NSString,
            anim_key: &NSString,
            from: &NSColor,
            to: &NSColor,
        ) {
            let animation = CABasicAnimation::animationWithKeyPath(Some(key_path));
            animation.setDuration(COZY_FAST_DURATION_SECS);
            let timing = cozy_ease_out();
            animation.setTimingFunction(Some(&timing));
            // SAFETY: `NSColor.CGColor` returns a valid toll-free bridged `CGColorRef` kept alive
            // by `from`/`to`; `CABasicAnimation` retains assigned `fromValue`/`toValue`.
            unsafe {
                let from_cg: *const CGColor = msg_send![from, CGColor];
                let to_cg: *const CGColor = msg_send![to, CGColor];
                animation.setFromValue(from_cg.cast::<AnyObject>().as_ref());
                animation.setToValue(to_cg.cast::<AnyObject>().as_ref());
            }
            let ca_animation: &CAAnimation = &animation;
            layer.addAnimation_forKey(ca_animation, Some(anim_key));
        }

        #[expect(
            clippy::too_many_arguments,
            reason = "One call site passes layout state"
        )]
        fn apply_countdown_style(
            &mut self,
            countdown: PreBreakCountdown,
            held: bool,
            palette: BannerPalette,
            was_visible: bool,
            mode_changed: bool,
            theme_changed: bool,
            reduce_motion: bool,
        ) {
            let urgent = countdown.is_urgent();
            let (bg_hex, border_hex, text_hex) = palette.badge_colors(urgent);
            let badge_bg = srgb_color(bg_hex);
            let badge_border = srgb_color(border_hex);
            let badge_text = srgb_color(text_hex);

            let animate_badge = was_visible
                && !mode_changed
                && !theme_changed
                && !reduce_motion
                && self.last_urgent.is_some_and(|prev| prev != urgent);
            quiet_ca(|| {
                set_view_colors(&self.badge_view, &badge_bg, Some(&badge_border));
            });
            if animate_badge && let Some(layer) = self.badge_view.layer() {
                let (prev_bg_hex, prev_border_hex, _) = palette.badge_colors(!urgent);
                let prev_bg = srgb_color(prev_bg_hex);
                let prev_border = srgb_color(prev_border_hex);
                Self::animate_layer_color(
                    &layer,
                    ns_string!("backgroundColor"),
                    ns_string!("cozyBadgeBg"),
                    &prev_bg,
                    &badge_bg,
                );
                Self::animate_layer_color(
                    &layer,
                    ns_string!("borderColor"),
                    ns_string!("cozyBadgeBorder"),
                    &prev_border,
                    &badge_border,
                );
            }
            self.last_urgent = Some(urgent);
            self.badge_label.setTextColor(Some(&badge_text));
            let ring_color = srgb_color(if urgent {
                palette.urgent_border
            } else {
                palette.fill
            });
            quiet_ca(|| self.set_ring_color(&ring_color));

            let held_icon_w = if held {
                PAUSE_ICON_W + PAUSE_ICON_GAP
            } else {
                0.0
            };
            let max_lbl_w = (self.badge_width - BADGE_PAD_X * 2.0 - held_icon_w).max(0.0);
            let fit = self
                .badge_label
                .sizeThatFits(NSSize::new(max_lbl_w, BADGE_HEIGHT));
            let lbl_w = fit.width.ceil().min(max_lbl_w);
            let lbl_h = fit.height.ceil().min(BADGE_HEIGHT);
            let content_w = lbl_w + held_icon_w;
            let start_x = ((self.badge_width - content_w) * 0.5).round();
            quiet_ca(|| {
                self.pause_icon_layer.setHidden(!held);
                if held {
                    self.pause_icon_layer.setFrame(CGRect::new(
                        CGPoint::new(start_x, ((BADGE_HEIGHT - PAUSE_ICON_H) * 0.5).round()),
                        CGSize::new(PAUSE_ICON_W, PAUSE_ICON_H),
                    ));
                    set_shape_fill_color(&self.pause_icon_layer, &badge_text);
                }
            });
            self.badge_label.setFrame(NSRect::new(
                NSPoint::new(
                    start_x + held_icon_w,
                    ((BADGE_HEIGHT - lbl_h) * 0.5).round(),
                ),
                NSSize::new(lbl_w, lbl_h),
            ));

            if hover_freeze_ended(
                held,
                self.last_held,
                self.freeze_remaining_secs,
                countdown.remaining_secs,
            ) {
                self.freeze_remaining_secs = None;
            }
            self.last_held = held;
            if reduce_motion {
                self.timeline = None;
                self.ring_frozen = false;
                self.set_ring_static(countdown.progress_ratio());
                return;
            }
            if held || self.freeze_remaining_secs.is_some() {
                if !self.ring_frozen {
                    self.freeze_ring();
                }
                return;
            }
            if self.ring_frozen {
                self.resume_ring(countdown);
                return;
            }

            let now = Instant::now();
            let force_restart = !was_visible || mode_changed || self.last_reduce_motion;
            if ProgressTimeline::update_or_restart(
                &mut self.timeline,
                now,
                countdown,
                force_restart,
            ) && let Some(timeline) = self.timeline
            {
                self.start_ring_drain(timeline.start_ratio, timeline.duration_secs);
            }
        }

        fn layout_actions(&self, actions: Option<&BannerActions>, palette: BannerPalette) -> f64 {
            for button in self.buttons.iter().chain(self.menu_items.iter()) {
                button.view.setHidden(true);
            }
            self.menu_divider.setHidden(true);
            let mut hits = Vec::new();
            let Some(actions) = actions.filter(|a| a.controls.any()) else {
                HITS.with(|h| *h.borrow_mut() = hits);
                return 0.0;
            };
            let labels = &actions.labels;
            let mut y = PAD_Y;
            if self.menu_open && actions.controls.can_pause {
                let items = [
                    (labels.pause_30m, Some(30)),
                    (labels.pause_1h, Some(60)),
                    (labels.pause_until_enabled, None),
                ];
                let w = (INNER_WIDTH - BUTTON_GAP * 2.0) / 3.0;
                for (idx, (text, minutes)) in items.into_iter().enumerate() {
                    #[expect(clippy::cast_precision_loss, reason = "idx is at most 2")]
                    let x = PAD_X + (w + BUTTON_GAP) * idx as f64;
                    let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(w, BUTTON_HEIGHT));
                    let slot = ButtonSlotId::Menu(idx);
                    let state = self.button_visual_state(slot, false);
                    let hit = Hit::Command(BannerCommand::Pause { minutes });
                    self.menu_items[idx].place(frame, text, false, state, palette);
                    hits.push(HitEntry {
                        slot,
                        rect: frame,
                        primary: false,
                        active: false,
                        hit,
                    });
                }
                let divider_y = (y + BUTTON_HEIGHT + (MENU_GAP - 1.0) * 0.5).round();
                self.menu_divider.setFrame(NSRect::new(
                    NSPoint::new(PAD_X, divider_y),
                    NSSize::new(INNER_WIDTH, 1.0),
                ));
                self.menu_divider.setHidden(false);
                y += BUTTON_HEIGHT + MENU_GAP;
            }

            let pause_text = format!(
                "{} {}",
                labels.pause,
                if self.menu_open {
                    "\u{25B4}"
                } else {
                    "\u{25BE}"
                }
            );
            let mut row: Vec<(String, bool, bool, Hit)> = Vec::new();
            if let Some(text) = &labels.postpone {
                row.push((
                    text.clone(),
                    true,
                    false,
                    Hit::Command(BannerCommand::Postpone),
                ));
            }
            if actions.controls.can_skip {
                row.push((
                    labels.skip.to_owned(),
                    false,
                    false,
                    Hit::Command(BannerCommand::Skip),
                ));
            }
            if actions.controls.can_pause {
                row.push((pause_text, false, self.menu_open, Hit::TogglePauseMenu));
            }
            #[expect(clippy::cast_precision_loss, reason = "at most 3 buttons")]
            let count = row.len() as f64;
            let w = (INNER_WIDTH - BUTTON_GAP * (count - 1.0)) / count;
            for (idx, (text, primary, active, hit)) in row.into_iter().enumerate() {
                #[expect(clippy::cast_precision_loss, reason = "idx is at most 2")]
                let x = PAD_X + (w + BUTTON_GAP) * idx as f64;
                let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(w, BUTTON_HEIGHT));
                let slot = ButtonSlotId::Action(idx);
                let state = self.button_visual_state(slot, active);
                self.buttons[idx].place(frame, &text, primary, state, palette);
                hits.push(HitEntry {
                    slot,
                    rect: frame,
                    primary,
                    active,
                    hit,
                });
            }
            HITS.with(|h| *h.borrow_mut() = hits);
            y + BUTTON_HEIGHT + ROW_GAP - PAD_Y
        }

        #[expect(
            clippy::too_many_arguments,
            reason = "Mirrors the public show_banner inputs"
        )]
        fn show_or_update(
            &mut self,
            summary: &str,
            body: &str,
            accessible_label: &str,
            countdown: Option<PreBreakCountdown>,
            actions: Option<&BannerActions>,
            theme_mode: ThemeMode,
            mtm: MainThreadMarker,
        ) -> Result<(), PlatformError> {
            let was_closing = self.closing;
            self.cancel_exit();
            let summary_changed = self.last_summary != summary;
            let body_changed = self.last_body != body;
            let has_countdown = countdown.is_some();
            let mode_changed = self.last_has_countdown != has_countdown;
            let actions_changed = self.last_actions.as_ref() != actions;
            let was_visible = self.panel.isVisible() && !was_closing;
            if !was_visible {
                self.slide_headroom = true;
            }
            if !was_visible || !actions.is_some_and(|a| a.controls.can_pause) {
                self.menu_open = false;
                MENU_OPEN.with(|c| c.set(false));
            }
            let dark = resolve_dark_mode(theme_mode, system_prefers_dark().unwrap_or(false));
            let reduce_motion = system_reduce_motion();
            let palette = BannerPalette::for_dark(dark);

            COUNTDOWN_MODE.with(|c| c.set(has_countdown));
            HOVER_HOLDS.with(|c| c.set(actions.is_some_and(|a| a.controls.any())));
            if banner_starts_fresh(was_visible, mode_changed) {
                HOVER_SENT.with(|c| c.set(false));
                POINTER_SEEN.with(|c| c.set(false));
                SHOWN_AT.with(|c| c.set(Some(Instant::now())));
                self.ring_frozen = false;
                self.freeze_remaining_secs = None;
                self.hovered_slot = None;
                self.pressed_slot = None;
            }

            let held = actions.is_some_and(|a| a.held);
            let new_badge_width = if let Some(cd) = countdown {
                self.badge_label
                    .setStringValue(&NSString::from_str(&cd.badge_text()));
                let fit = self
                    .badge_label
                    .sizeThatFits(NSSize::new(BADGE_MAX_WIDTH, BADGE_HEIGHT));
                f64::from(layout::clamp_badge_width(fit.width.ceil() as i32, held))
            } else {
                BADGE_MIN_WIDTH
            };
            let badge_width_changed =
                has_countdown && (new_badge_width - self.badge_width).abs() > 0.5;
            self.badge_width = new_badge_width;

            let theme_changed = self.last_dark != Some(dark);
            if theme_changed {
                self.last_dark = Some(dark);
                self.apply_card_theme(dark, palette);
            }

            if summary_changed {
                self.last_summary.clear();
                self.last_summary.push_str(summary);
                self.title_label
                    .setStringValue(&NSString::from_str(summary));
            }
            if !was_visible || summary_changed || body_changed || mode_changed {
                let a11y = NSString::from_str(accessible_label);
                // SAFETY: `NSView` implements `setAccessibilityLabel:` via `NSAccessibility`.
                unsafe {
                    let (): () = msg_send![&*self.card_view, setAccessibilityLabel: &*a11y];
                }
            }
            self.last_accessible.clear();
            self.last_accessible.push_str(accessible_label);
            self.last_countdown = countdown;
            self.last_theme_mode = theme_mode;

            let (screen_frame, visible) = select_banner_display(
                was_visible,
                || self.panel.screen().map(|s| screen_frames(&s)),
                || active_screen_frames(mtm),
            )
            .ok_or_else(|| {
                PlatformError::Unavailable("macOS display screen unavailable".to_owned())
            })?;
            let prev_frame = self.panel.frame();
            let needs_layout = !was_visible
                || body_changed
                || mode_changed
                || actions_changed
                || theme_changed
                || badge_width_changed
                || std::mem::take(&mut self.layout_dirty);
            if actions_changed {
                self.last_actions = actions.cloned();
            }
            if needs_layout {
                self.last_has_countdown = has_countdown;
                let text_width = if has_countdown {
                    BANNER_WIDTH - TEXT_X - PAD_X - BADGE_GAP - self.badge_width
                } else {
                    FULL_TEXT_WIDTH
                };
                self.body_label.setPreferredMaxLayoutWidth(text_width);
                if body_changed {
                    self.last_body.clear();
                    self.last_body.push_str(body);
                    self.body_label.setStringValue(&NSString::from_str(body));
                }

                let fit_bounds = NSSize::new(text_width, MAX_FIT_HEIGHT);
                let title_h = self.title_label.sizeThatFits(fit_bounds).height.ceil();
                let body_h = self.body_label.sizeThatFits(fit_bounds).height.ceil();
                let text_block_h = title_h + LINE_GAP + body_h;
                let row_h =
                    text_block_h
                        .max(ICON_SIZE)
                        .max(if has_countdown { BADGE_HEIGHT } else { 0.0 });
                let actions_h = if has_countdown {
                    self.layout_actions(actions, palette)
                } else {
                    self.layout_actions(None, palette)
                };
                let (banner_h, row_bottom) = if has_countdown {
                    (
                        (PAD_Y + actions_h + row_h + PAD_Y).ceil(),
                        PAD_Y + actions_h,
                    )
                } else {
                    let h = (PAD_Y + row_h + PAD_Y).max(MIN_NOTICE_HEIGHT).ceil();
                    (h, (h - row_h) * 0.5)
                };
                let card_size = NSSize::new(BANNER_WIDTH, banner_h);
                self.card_size = card_size;
                let panel_size = NSSize::new(
                    BANNER_WIDTH + SHADOW_PAD_X * 2.0,
                    banner_h + self.panel_pad_top() + SHADOW_PAD_BOTTOM,
                );

                self.root_view
                    .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), panel_size));
                self.shadow_view.setFrame(NSRect::new(
                    NSPoint::new(SHADOW_PAD_X, SHADOW_PAD_BOTTOM),
                    card_size,
                ));
                quiet_ca(|| set_shadow_path(&self.shadow_view, card_size));
                self.card_view
                    .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), card_size));
                self.surface_view.setFrame(surface_frame(card_size));
                self.stroke_view
                    .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), card_size));
                self.click_shield
                    .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), card_size));
                self.set_border_and_ring_paths(card_size);
                quiet_ca(|| self.ring_layer.setHidden(!has_countdown));
                if let Some(icon_view) = &self.icon_view {
                    let icon_y = (row_bottom + (row_h - ICON_SIZE) * 0.5).round();
                    icon_view.setFrame(NSRect::new(
                        NSPoint::new(PAD_X, icon_y),
                        NSSize::new(ICON_SIZE, ICON_SIZE),
                    ));
                }

                let body_y = (row_bottom + (row_h - text_block_h) * 0.5).round();
                let title_y = body_y + body_h + LINE_GAP;
                self.body_label.setFrame(NSRect::new(
                    NSPoint::new(TEXT_X, body_y),
                    NSSize::new(text_width, body_h),
                ));
                self.title_label.setFrame(NSRect::new(
                    NSPoint::new(TEXT_X, title_y),
                    NSSize::new(text_width, title_h),
                ));

                self.badge_view.setHidden(!has_countdown);
                if has_countdown {
                    let badge_x = BANNER_WIDTH - PAD_X - self.badge_width;
                    let badge_y = (row_bottom + (row_h - BADGE_HEIGHT) * 0.5).round();
                    self.badge_view.setFrame(NSRect::new(
                        NSPoint::new(badge_x, badge_y),
                        NSSize::new(self.badge_width, BADGE_HEIGHT),
                    ));
                }
            }

            if let Some(cd) = countdown {
                self.apply_countdown_style(
                    cd,
                    held,
                    palette,
                    was_visible,
                    mode_changed,
                    theme_changed,
                    reduce_motion,
                );
            } else {
                self.timeline = None;
                self.last_urgent = None;
                self.ring_layer
                    .removeAnimationForKey(ns_string!("cozyRingDrain"));
            }
            self.last_reduce_motion = reduce_motion;

            let (card_x, card_y) = compute_macos_banner_origin(
                screen_frame,
                visible,
                (self.card_size.width, self.card_size.height),
            );
            let ox = card_x - SHADOW_PAD_X;
            let oy = card_y - SHADOW_PAD_BOTTOM;
            let panel_size = NSSize::new(
                self.card_size.width + SHADOW_PAD_X * 2.0,
                self.card_size.height + self.panel_pad_top() + SHADOW_PAD_BOTTOM,
            );
            let origin_changed =
                (prev_frame.origin.x - ox).abs() > 0.5 || (prev_frame.origin.y - oy).abs() > 0.5;
            let height_changed = (prev_frame.size.height - panel_size.height).abs() > 0.5;
            if needs_layout || origin_changed || height_changed {
                self.panel
                    .setFrame_display(NSRect::new(NSPoint::new(ox, oy), panel_size), was_visible);
                self.sync_layer_scales();
            }
            if !was_visible {
                if let Some(layer) = self.shadow_view.layer() {
                    quiet_ca(|| layer.setOpacity(0.0));
                }
                self.panel.orderFrontRegardless();
                self.play_entrance_animation(reduce_motion);
            }
            Ok(())
        }

        fn relayout(&mut self, mtm: MainThreadMarker) {
            self.layout_dirty = true;
            let summary = self.last_summary.clone();
            let body = self.last_body.clone();
            let accessible = self.last_accessible.clone();
            let actions = self.last_actions.clone();
            let _ = self.show_or_update(
                &summary,
                &body,
                &accessible,
                self.last_countdown,
                actions.as_ref(),
                self.last_theme_mode,
                mtm,
            );
        }
    }

    impl Drop for PreBreakBanner {
        fn drop(&mut self) {
            if self.hovered_slot.is_some() || self.pressed_slot.is_some() {
                NSCursor::arrowCursor().set();
            }
            self.panel.orderOut(None);
            HITS.with(|h| h.borrow_mut().clear());
            HOVER_HOLDS.with(|c| c.set(false));
            HOVER_SENT.with(|c| c.set(false));
            POINTER_SEEN.with(|c| c.set(false));
            MENU_OPEN.with(|c| c.set(false));
            COUNTDOWN_MODE.with(|c| c.set(false));
            SHOWN_AT.with(|c| c.set(None));
        }
    }

    fn toggle_pause_menu() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        autoreleasepool(|_| {
            BANNER.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut()
                    && let Some(banner) = guard.as_mut()
                {
                    banner.menu_open = !banner.menu_open;
                    MENU_OPEN.with(|c| c.set(banner.menu_open));
                    let inside = pointer_inside(&banner.click_shield);
                    if let Some(want) = sync_hover_hold(inside, banner.closing) {
                        banner.set_pointer_hold(want);
                    }
                    banner.relayout(mtm);
                    let local = pointer_point_in_view(&banner.click_shield);
                    banner.update_hover_state(local, true);
                }
            });
        });
    }

    fn clear_banner() {
        if MainThreadMarker::new().is_some() {
            autoreleasepool(|_| {
                BANNER.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        let _ = guard.take();
                    }
                });
            });
        }
    }

    fn clear_banner_deferred(generation: u64) {
        if CLOSE_GENERATION.with(Cell::get) == generation {
            clear_banner();
        }
    }

    fn end_slide_headroom_deferred(generation: u64) {
        if CLOSE_GENERATION.with(Cell::get) != generation {
            return;
        }
        BANNER.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut()
                && let Some(banner) = guard.as_mut().filter(|b| !b.closing)
            {
                banner.set_slide_headroom(false);
            }
        });
    }

    fn screen_frames(screen: &NSScreen) -> (ScreenRect, ScreenRect) {
        (
            ns_rect_to_screen_rect(screen.frame()),
            ns_rect_to_screen_rect(screen.visibleFrame()),
        )
    }

    fn active_screen_frames(mtm: MainThreadMarker) -> Option<(ScreenRect, ScreenRect)> {
        let cursor = NSEvent::mouseLocation();
        let screens = NSScreen::screens(mtm);
        for screen in &screens {
            let (full, visible) = screen_frames(&screen);
            if full.contains((cursor.x, cursor.y)) {
                return Some((full, visible));
            }
        }
        NSScreen::mainScreen(mtm).map(|s| screen_frames(&s))
    }

    pub(super) fn show_banner(
        summary: &str,
        body: &str,
        accessible_label: &str,
        countdown: Option<PreBreakCountdown>,
        actions: Option<&BannerActions>,
        theme_mode: ThemeMode,
    ) -> Result<(), PlatformError> {
        if USER_DISMISSED.load(Ordering::Acquire) {
            clear_banner();
            return Ok(());
        }
        let mtm = MainThreadMarker::new().ok_or_else(|| {
            PlatformError::Unavailable(
                "macOS pre-break banner must run on the main thread".to_owned(),
            )
        })?;
        autoreleasepool(|_| {
            BANNER.with(|slot| {
                let mut guard = slot.try_borrow_mut().map_err(|_| {
                    PlatformError::Unavailable("macOS pre-break banner busy".to_owned())
                })?;
                let banner = guard.get_or_insert_with(|| PreBreakBanner::new(mtm));
                banner.show_or_update(
                    summary,
                    body,
                    accessible_label,
                    countdown,
                    actions,
                    theme_mode,
                    mtm,
                )
            })
        })
    }

    pub(super) fn dismiss() {
        USER_DISMISSED.store(false, Ordering::Release);
        if MainThreadMarker::new().is_none() {
            return;
        }
        let animated = autoreleasepool(|_| {
            BANNER.with(|slot| {
                let Ok(mut guard) = slot.try_borrow_mut() else {
                    return false;
                };
                let Some(banner) = guard.as_mut() else {
                    return true;
                };
                if banner.closing {
                    return true;
                }
                if !banner.panel.isVisible() {
                    return false;
                }
                let generation = CLOSE_GENERATION.with(|g| {
                    let next = g.get().wrapping_add(1);
                    g.set(next);
                    next
                });
                banner.play_exit_animation(generation);
                true
            })
        });
        if !animated {
            clear_banner();
        }
    }
}

#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "Win32 non-activating popup banner for in-place pre-break countdown"
)]
mod windows_impl {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    use sye_core::{PlatformError, ThemeMode};
    use windows_sys::Win32::Foundation::{
        COLORREF, ERROR_SUCCESS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, S_OK,
        WPARAM,
    };
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        BS_SOLID, BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
        CreateFontIndirectW, CreatePen, CreateSolidBrush, DRAW_TEXT_FORMAT, DT_CALCRECT, DT_CENTER,
        DT_EDITCONTROL, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK,
        DeleteDC, DeleteObject, DrawTextW, EndPaint, ExtCreatePen, FillRect, GetDC,
        GetMonitorInfoW, GetStockObject, GetTextMetricsW, HDC, HFONT, InvalidateRect, LOGBRUSH,
        MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
        MonitorFromWindow, NULL_BRUSH, PAINTSTRUCT, PS_ENDCAP_ROUND, PS_GEOMETRIC, PS_INSIDEFRAME,
        PS_JOIN_ROUND, PS_SOLID, Polyline, Rectangle, ReleaseDC, RoundRect, SRCCOPY, SelectObject,
        SetBkMode, SetTextColor, TEXTMETRICW, TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor,
        MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext, SystemParametersInfoForDpi,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CS_DROPSHADOW, CreateWindowExW, DI_NORMAL, DefWindowProcW, DestroyIcon, DestroyWindow,
        DrawIconEx, GCL_STYLE, GetClientRect, GetCursorPos, GetWindowRect, HICON, HWND_TOPMOST,
        IDC_ARROW, IDC_HAND, IMAGE_ICON, IsWindowVisible, KillTimer, LR_DEFAULTCOLOR, LWA_ALPHA,
        LoadCursorW, LoadImageW, MA_NOACTIVATE, NONCLIENTMETRICSW, RegisterClassExW,
        SPI_GETCLIENTAREAANIMATION, SPI_GETNONCLIENTMETRICS, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetClassLongPtrW, SetCursor,
        SetLayeredWindowAttributes, SetTimer, SetWindowPos, SetWindowTextW, ShowWindow,
        SystemParametersInfoW, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
        WM_MOUSEMOVE, WM_PAINT, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    use super::banner_layout::{
        BADGE_GAP, BADGE_HEIGHT, BADGE_MAX_WIDTH, BADGE_MIN_WIDTH, BADGE_PAD_X, BANNER_WIDTH,
        ICON_SIZE, LINE_GAP, MIN_NOTICE_HEIGHT, PAD_X, PAD_Y, PAUSE_ICON_GAP, PAUSE_ICON_H,
        PAUSE_ICON_W, TEXT_X,
    };
    use super::{
        BANNER_SLIDE_IN_SECS, BANNER_SLIDE_OUT_SECS, BannerActions, BannerCommand, BannerPalette,
        ButtonVisualState, PreBreakCountdown, ProgressTimeline, banner_starts_fresh,
        border_progress_polyline, buttons_armed, compute_windows_banner_origin, cozy_ease_in_t,
        cozy_ease_out_t, hover_freeze_ended, hover_wants_hold, pointer_moved_since_show,
        push_banner_command, resolve_dark_mode, rgb_to_bgr, select_banner_display,
        windows_outer_stroke_pen_width,
    };
    use crate::console::encode_wide_nul as wide_z;

    const CLASS_NAME: &str = "SyePreBreakBanner";
    const WINDOW_TITLE: &str = "Safe Your Eyes";
    const APP_ICON_RESOURCE_ID: usize = 1;
    const BASE_DPI: i32 = 96;
    const MARGIN: i32 = 16;
    const BODY_MAX_LINES: i32 = 2;
    const TITLE_FONT_WEIGHT: i32 = 600;
    const BADGE_FONT_WEIGHT: i32 = 700;
    const BUTTON_HEIGHT: i32 = 32;
    const BUTTON_RADIUS: i32 = 8;
    const BUTTON_GAP: i32 = 8;
    const MENU_GAP: i32 = 12;
    const ROW_GAP: i32 = 12;
    const RING_WIDTH: i32 = 3;
    const DWM_CORNER_RADIUS: i32 = 8;
    const DWMWA_COLOR_NONE: COLORREF = 0xFFFF_FFFE;
    const HTCLIENT_CODE: isize = 1;
    const SLIDE_OFFSET: i32 = 24;
    const PROGRESS_TIMER_ID: usize = 1;
    const PROGRESS_FRAME_MS: u32 = 16;
    const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    const APPS_USE_LIGHT_THEME: &str = "AppsUseLightTheme";

    #[derive(Clone, Copy)]
    struct WinPalette {
        surface: COLORREF,
        border: COLORREF,
        title: COLORREF,
        body: COLORREF,
        divider: COLORREF,
        fill: COLORREF,
        urgent_border: COLORREF,
    }

    impl WinPalette {
        const fn from_cozy(palette: BannerPalette) -> Self {
            Self {
                surface: rgb_to_bgr(palette.surface),
                border: rgb_to_bgr(palette.border),
                title: rgb_to_bgr(palette.title),
                body: rgb_to_bgr(palette.body),
                divider: rgb_to_bgr(palette.divider),
                fill: rgb_to_bgr(palette.fill),
                urgent_border: rgb_to_bgr(palette.urgent_border),
            }
        }
    }

    #[derive(Clone, Copy)]
    enum Hit {
        Command(BannerCommand),
        TogglePauseMenu,
    }

    struct ButtonSlot {
        rect: RECT,
        label: Vec<u16>,
        primary: bool,
        active: bool,
        hit: Hit,
    }

    #[derive(Clone, Copy)]
    enum SlideState {
        Idle,
        Entering {
            started_at: Instant,
            reduce_motion: bool,
        },
        Exiting {
            started_at: Instant,
            reduce_motion: bool,
        },
    }

    static USER_DISMISSED: AtomicBool = AtomicBool::new(false);

    thread_local! {
        static BANNER: RefCell<Option<Banner>> = const { RefCell::new(None) };
    }

    const fn size_u32<T>() -> u32 {
        size_of::<T>() as u32
    }

    const fn scale(value: i32, dpi: i32) -> i32 {
        value * dpi / BASE_DPI
    }

    const fn rect_contains_point(rect: RECT, x: i32, y: i32) -> bool {
        x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
    }

    unsafe fn fill_round_rect(
        hdc: HDC,
        rect: RECT,
        radius: i32,
        fill: COLORREF,
        border: COLORREF,
        border_w: i32,
    ) {
        // SAFETY: `hdc` is a live GDI device context; brush and pen are restored and deleted.
        unsafe {
            let brush = CreateSolidBrush(fill);
            let pen = CreatePen(PS_SOLID, border_w, border);
            let prev_brush = SelectObject(hdc, brush);
            let prev_pen = SelectObject(hdc, pen);
            RoundRect(
                hdc,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                radius,
                radius,
            );
            SelectObject(hdc, prev_pen);
            SelectObject(hdc, prev_brush);
            DeleteObject(pen);
            DeleteObject(brush);
        }
    }

    fn draw_text(hdc: HDC, text: &[u16], rect: &mut RECT, format: DRAW_TEXT_FORMAT) -> i32 {
        let len = i32::try_from(text.len()).unwrap_or(i32::MAX);
        // SAFETY: `DrawTextW` writes to the text buffer only with `DT_MODIFYSTRING`, which no
        // caller passes, and `rect` is a valid writable `RECT`.
        unsafe { DrawTextW(hdc, text.as_ptr().cast_mut(), len, rect, format) }
    }

    fn apps_use_dark_theme() -> bool {
        let key = wide_z(PERSONALIZE_KEY);
        let value = wide_z(APPS_USE_LIGHT_THEME);
        let mut data: u32 = 1;
        let mut size = size_u32::<u32>();
        // SAFETY: both names are NUL-terminated and `data` is writable storage of `size` bytes.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                ptr::null_mut(),
                (&raw mut data).cast::<c_void>(),
                &mut size,
            )
        };
        status == ERROR_SUCCESS && data == 0
    }

    fn windows_reduce_motion() -> bool {
        let mut enabled: i32 = 1;
        // SAFETY: `enabled` is writable `BOOL` storage for `SPI_GETCLIENTAREAANIMATION`.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&raw mut enabled).cast::<c_void>(),
                0,
            )
        };
        ok != 0 && enabled == 0
    }

    fn message_font(dpi: i32, weight: Option<i32>, height_pct: i32) -> HFONT {
        // SAFETY: all-zero bytes are a valid `NONCLIENTMETRICSW` value.
        let mut metrics: NONCLIENTMETRICSW = unsafe { zeroed() };
        metrics.cbSize = size_u32::<NONCLIENTMETRICSW>();
        // SAFETY: `metrics` is writable storage of `cbSize` bytes. On failure the zeroed
        // `LOGFONTW` still yields the default GUI font.
        unsafe {
            SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                (&raw mut metrics).cast::<c_void>(),
                0,
                dpi.unsigned_abs(),
            );
        }
        let mut font = metrics.lfMessageFont;
        if let Some(weight) = weight {
            font.lfWeight = weight;
        }
        if height_pct != 100 && font.lfHeight != 0 {
            font.lfHeight = (font.lfHeight * height_pct) / 100;
        }
        // SAFETY: `font` is a fully initialized `LOGFONTW`.
        unsafe { CreateFontIndirectW(&font) }
    }

    struct DpiScope(DPI_AWARENESS_CONTEXT);

    impl DpiScope {
        fn per_monitor() -> Self {
            // SAFETY: the predefined context constant is always a valid argument.
            Self(unsafe {
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            })
        }
    }

    impl Drop for DpiScope {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is the context that `SetThreadDpiAwarenessContext` returned.
                unsafe {
                    SetThreadDpiAwarenessContext(self.0);
                }
            }
        }
    }

    struct Banner {
        hwnd: HWND,
        hinstance: HINSTANCE,
        dwm_rounded: bool,
        dpi: i32,
        dark: Option<bool>,
        icon: HICON,
        title_font: HFONT,
        body_font: HFONT,
        badge_font: HFONT,
        button_font: HFONT,
        summary: Vec<u16>,
        body: Vec<u16>,
        badge_text: Vec<u16>,
        countdown: Option<PreBreakCountdown>,
        actions: Option<BannerActions>,
        menu_open: bool,
        buttons: Vec<ButtonSlot>,
        hovered_button: Option<usize>,
        pressed_button: Option<usize>,
        divider_rect: Option<RECT>,
        badge_width: i32,
        timeline: Option<ProgressTimeline>,
        last_reduce_motion: bool,
        last_held: bool,
        ring_frozen: bool,
        frozen_ratio: f64,
        freeze_remaining_secs: Option<u64>,
        last_ring_step: i32,
        shown_at: Option<Instant>,
        target_origin: (i32, i32),
        slide: SlideState,
        tracking_leave: bool,
        hover_sent: bool,
        pointer_seen: bool,
        parked_cursor: Option<(i32, i32)>,
        timer_active: bool,
        size: (i32, i32),
        icon_rect: RECT,
        title_rect: RECT,
        body_rect: RECT,
        badge_rect: RECT,
    }

    impl Banner {
        fn new() -> Result<Self, PlatformError> {
            // SAFETY: a null module name returns the handle of the current executable.
            let hinstance = unsafe { GetModuleHandleW(ptr::null()) };
            let class_name = wide_z(CLASS_NAME);
            let window_title = wide_z(WINDOW_TITLE);
            // SAFETY: all-zero bytes are a valid `WNDCLASSEXW` (null handles, no window procedure).
            let mut class: WNDCLASSEXW = unsafe { zeroed() };
            class.cbSize = size_u32::<WNDCLASSEXW>();
            class.lpfnWndProc = Some(wnd_proc);
            class.hInstance = hinstance;
            // SAFETY: `IDC_ARROW` is a predefined system cursor.
            class.hCursor = unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) };
            class.lpszClassName = class_name.as_ptr();
            // SAFETY: `class` and `class_name` stay alive for the call. Registration fails with
            // `ERROR_CLASS_ALREADY_EXISTS` after the first banner, which is harmless.
            unsafe {
                RegisterClassExW(&class);
            }

            // SAFETY: the class is registered above and both strings are NUL-terminated.
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                    class_name.as_ptr(),
                    window_title.as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    hinstance,
                    ptr::null(),
                )
            };
            if hwnd.is_null() {
                // SAFETY: reads the calling thread's last-error value.
                let code = unsafe { GetLastError() };
                return Err(PlatformError::Unavailable(format!(
                    "Windows pre-break banner creation failed (error {code})"
                )));
            }

            let corner = DWMWCP_ROUND;
            // SAFETY: `corner` outlives the call and the size matches its type. Windows 10 rejects
            // the attribute and keeps square corners with a GDI Cozy border fallback.
            let dwm_rounded = unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                    (&raw const corner).cast::<c_void>(),
                    size_u32::<i32>(),
                ) == S_OK
            };
            // DWM already draws a rounded shadow. `CS_DROPSHADOW` adds a square one behind the
            // rounded corners, so the class gets it only when DWM rounding is not available.
            if !dwm_rounded {
                // SAFETY: `hwnd` is the live banner window created above.
                unsafe {
                    SetClassLongPtrW(hwnd, GCL_STYLE, CS_DROPSHADOW as isize);
                }
            }

            Ok(Self {
                hwnd,
                hinstance,
                dwm_rounded,
                dpi: 0,
                dark: None,
                icon: ptr::null_mut(),
                title_font: ptr::null_mut(),
                body_font: ptr::null_mut(),
                badge_font: ptr::null_mut(),
                button_font: ptr::null_mut(),
                summary: Vec::new(),
                body: Vec::new(),
                badge_text: Vec::new(),
                countdown: None,
                actions: None,
                menu_open: false,
                buttons: Vec::new(),
                hovered_button: None,
                pressed_button: None,
                divider_rect: None,
                badge_width: 0,
                timeline: None,
                last_reduce_motion: false,
                last_held: false,
                ring_frozen: false,
                frozen_ratio: 0.0,
                freeze_remaining_secs: None,
                last_ring_step: -1,
                shown_at: None,
                target_origin: (0, 0),
                slide: SlideState::Idle,
                tracking_leave: false,
                hover_sent: false,
                pointer_seen: false,
                parked_cursor: None,
                timer_active: false,
                size: (0, 0),
                icon_rect: RECT::default(),
                title_rect: RECT::default(),
                body_rect: RECT::default(),
                badge_rect: RECT::default(),
            })
        }

        fn start_progress_timer(&mut self) {
            if !self.timer_active {
                // SAFETY: `self.hwnd` is the live banner window; timer delivers `WM_TIMER` to `wnd_proc`.
                let id = unsafe { SetTimer(self.hwnd, PROGRESS_TIMER_ID, PROGRESS_FRAME_MS, None) };
                self.timer_active = id != 0;
            }
        }

        fn stop_progress_timer(&mut self) {
            if self.timer_active {
                // SAFETY: `self.hwnd` is the live banner window that owns `PROGRESS_TIMER_ID`.
                unsafe {
                    KillTimer(self.hwnd, PROGRESS_TIMER_ID);
                }
                self.timer_active = false;
            }
        }

        fn sync_timer(&mut self, now: Instant) {
            let animating_slide = !matches!(self.slide, SlideState::Idle);
            let draining_ring = !self.last_reduce_motion
                && !self.ring_frozen
                && self.timeline.is_some_and(|tl| tl.ratio_at(now) > 0.0);
            if animating_slide || draining_ring {
                self.start_progress_timer();
            } else {
                self.stop_progress_timer();
            }
        }

        fn release_resources(&mut self) {
            // SAFETY: each handle is either null or owned by this banner and not selected into a DC.
            unsafe {
                if !self.title_font.is_null() {
                    DeleteObject(self.title_font);
                }
                if !self.body_font.is_null() {
                    DeleteObject(self.body_font);
                }
                if !self.badge_font.is_null() {
                    DeleteObject(self.badge_font);
                }
                if !self.button_font.is_null() {
                    DeleteObject(self.button_font);
                }
                if !self.icon.is_null() {
                    DestroyIcon(self.icon);
                }
            }
            self.title_font = ptr::null_mut();
            self.body_font = ptr::null_mut();
            self.badge_font = ptr::null_mut();
            self.button_font = ptr::null_mut();
            self.icon = ptr::null_mut();
        }

        fn sync_dwm_border(&self) {
            if !self.dwm_rounded {
                return;
            }
            let border = if self.countdown.is_some() {
                DWMWA_COLOR_NONE
            } else {
                let dark = self.dark.unwrap_or(false);
                WinPalette::from_cozy(BannerPalette::for_dark(dark)).border
            };
            // SAFETY: `border` outlives the call and matches `DWMWA_BORDER_COLOR` (`COLORREF`).
            unsafe {
                DwmSetWindowAttribute(
                    self.hwnd,
                    DWMWA_BORDER_COLOR as u32,
                    (&raw const border).cast::<c_void>(),
                    size_u32::<COLORREF>(),
                );
            }
        }

        fn apply_theme(&mut self, dark: bool) {
            self.dark = Some(dark);
            let enabled = i32::from(dark);
            // SAFETY: `enabled` outlives the call and matches `DWMWA_USE_IMMERSIVE_DARK_MODE`.
            unsafe {
                DwmSetWindowAttribute(
                    self.hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                    (&raw const enabled).cast::<c_void>(),
                    size_u32::<i32>(),
                );
            }
            self.sync_dwm_border();
        }

        fn apply_dpi(&mut self, dpi: i32) {
            self.release_resources();
            self.dpi = dpi;
            self.title_font = message_font(dpi, Some(TITLE_FONT_WEIGHT), 108);
            self.body_font = message_font(dpi, None, 96);
            self.badge_font = message_font(dpi, Some(BADGE_FONT_WEIGHT), 112);
            self.button_font = message_font(dpi, Some(TITLE_FONT_WEIGHT), 92);
            let icon_px = scale(ICON_SIZE, dpi);
            // SAFETY: the resource ID is a valid `MAKEINTRESOURCEW` value. Test executables have
            // no icon resource and get null, so the banner draws text only.
            self.icon = unsafe {
                LoadImageW(
                    self.hinstance,
                    ptr::without_provenance(APP_ICON_RESOURCE_ID),
                    IMAGE_ICON,
                    icon_px,
                    icon_px,
                    LR_DEFAULTCOLOR,
                )
            };
        }

        fn measure(&self, hdc: HDC, font: HFONT, text: &[u16], format: DRAW_TEXT_FORMAT) -> i32 {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: self.text_width(),
                bottom: 0,
            };
            // SAFETY: `hdc` is a live DC and `font` a live font owned by this banner.
            let previous = unsafe { SelectObject(hdc, font) };
            draw_text(hdc, text, &mut rect, format | DT_CALCRECT | DT_NOPREFIX);
            // SAFETY: restores the object that `SelectObject` returned.
            unsafe { SelectObject(hdc, previous) };
            rect.bottom
        }

        fn measure_single_line(hdc: HDC, font: HFONT, text: &[u16]) -> i32 {
            let mut rect = RECT::default();
            // SAFETY: `hdc` is a live DC and `font` a live font owned by this banner.
            let previous = unsafe { SelectObject(hdc, font) };
            draw_text(
                hdc,
                text,
                &mut rect,
                DT_SINGLELINE | DT_CALCRECT | DT_NOPREFIX,
            );
            // SAFETY: restores the object that `SelectObject` returned.
            unsafe { SelectObject(hdc, previous) };
            (rect.right - rect.left).max(0)
        }

        fn line_height(hdc: HDC, font: HFONT) -> i32 {
            // SAFETY: all-zero bytes are a valid `TEXTMETRICW` value.
            let mut metrics: TEXTMETRICW = unsafe { zeroed() };
            // SAFETY: `hdc` is a live DC, `font` a live font, and `metrics` writable storage.
            unsafe {
                let previous = SelectObject(hdc, font);
                GetTextMetricsW(hdc, &mut metrics);
                SelectObject(hdc, previous);
            }
            metrics.tmHeight
        }

        fn text_width(&self) -> i32 {
            let width = scale(BANNER_WIDTH, self.dpi);
            let text_x = scale(TEXT_X, self.dpi);
            let pad_x = scale(PAD_X, self.dpi);
            if self.countdown.is_some() {
                let badge_w = if self.badge_width > 0 {
                    self.badge_width
                } else {
                    scale(BADGE_MIN_WIDTH, self.dpi)
                };
                (width - text_x - pad_x - scale(BADGE_GAP, self.dpi) - badge_w).max(0)
            } else {
                (width - text_x - pad_x).max(0)
            }
        }

        fn button_index_at(&self, x: i32, y: i32) -> Option<usize> {
            self.countdown?;
            self.buttons
                .iter()
                .position(|btn| rect_contains_point(btn.rect, x, y))
        }

        fn button_visual_state(&self, idx: usize, active: bool) -> ButtonVisualState {
            if self.pressed_button == Some(idx) && self.hovered_button == Some(idx) {
                ButtonVisualState::Pressed
            } else if self.hovered_button == Some(idx) {
                ButtonVisualState::Hovered
            } else if active {
                ButtonVisualState::Active
            } else {
                ButtonVisualState::Normal
            }
        }

        fn push_button_row(&mut self, y: i32, entries: Vec<(String, bool, bool, Hit)>) {
            let count = i32::try_from(entries.len()).unwrap_or(0);
            if count <= 0 {
                return;
            }
            let pad_x = scale(PAD_X, self.dpi);
            let gap = scale(BUTTON_GAP, self.dpi);
            let btn_h = scale(BUTTON_HEIGHT, self.dpi);
            let width = scale(BANNER_WIDTH, self.dpi);
            let inner_w = width - pad_x * 2;
            let btn_w = (inner_w - gap * (count - 1)) / count;
            let last_idx = entries.len() - 1;
            for (idx, (text, primary, active, hit)) in entries.into_iter().enumerate() {
                let idx_i32 = i32::try_from(idx).unwrap_or(0);
                let left = pad_x + (btn_w + gap) * idx_i32;
                let right = if idx == last_idx {
                    width - pad_x
                } else {
                    left + btn_w
                };
                self.buttons.push(ButtonSlot {
                    rect: RECT {
                        left,
                        top: y,
                        right,
                        bottom: y + btn_h,
                    },
                    label: text.encode_utf16().collect(),
                    primary,
                    active,
                    hit,
                });
            }
        }

        fn layout(&mut self) {
            let dpi = self.dpi;
            let has_countdown = self.countdown.is_some();
            let held = self.actions.as_ref().is_some_and(|a| a.held);
            // SAFETY: `self.hwnd` is the live banner window.
            let hdc = unsafe { GetDC(self.hwnd) };
            let badge_w = if has_countdown {
                let text_w = Self::measure_single_line(hdc, self.badge_font, &self.badge_text);
                let icon_w = if held {
                    scale(PAUSE_ICON_W + PAUSE_ICON_GAP, dpi)
                } else {
                    0
                };
                (text_w + icon_w + scale(BADGE_PAD_X * 2, dpi))
                    .clamp(scale(BADGE_MIN_WIDTH, dpi), scale(BADGE_MAX_WIDTH, dpi))
            } else {
                0
            };
            self.badge_width = badge_w;
            let title_h = self.measure(hdc, self.title_font, &self.summary, DT_SINGLELINE);
            let body_full_h = self.measure(hdc, self.body_font, &self.body, DT_WORDBREAK);
            let body_line_h = Self::line_height(hdc, self.body_font);
            // SAFETY: releases the DC that `GetDC` returned for this window.
            unsafe { ReleaseDC(self.hwnd, hdc) };

            let body_h = body_full_h.min(body_line_h * BODY_MAX_LINES);
            let pad_x = scale(PAD_X, dpi);
            let pad_y = scale(PAD_Y, dpi);
            let gap = scale(LINE_GAP, dpi);
            let icon = scale(ICON_SIZE, dpi);
            let badge_h = scale(BADGE_HEIGHT, dpi);
            let btn_h = scale(BUTTON_HEIGHT, dpi);
            let row_gap = scale(ROW_GAP, dpi);
            let menu_gap = scale(MENU_GAP, dpi);
            let text_block_h = title_h + gap + body_h;
            let row_h = text_block_h
                .max(icon)
                .max(if has_countdown { badge_h } else { 0 });

            self.buttons.clear();
            self.divider_rect = None;
            let active_actions = if has_countdown {
                self.actions.as_ref().filter(|a| a.controls.any()).cloned()
            } else {
                None
            };

            let width = scale(BANNER_WIDTH, dpi);
            let (height, row_top) = if let Some(actions) = active_actions {
                let row_top = pad_y;
                let btn_top = row_top + row_h + row_gap;
                let mut row = Vec::new();
                if let Some(text) = &actions.labels.postpone {
                    row.push((
                        text.clone(),
                        true,
                        false,
                        Hit::Command(BannerCommand::Postpone),
                    ));
                }
                if actions.controls.can_skip {
                    row.push((
                        actions.labels.skip.to_owned(),
                        false,
                        false,
                        Hit::Command(BannerCommand::Skip),
                    ));
                }
                if actions.controls.can_pause {
                    let arrow = if self.menu_open {
                        "\u{25B4}"
                    } else {
                        "\u{25BE}"
                    };
                    row.push((
                        format!("{} {arrow}", actions.labels.pause),
                        false,
                        self.menu_open,
                        Hit::TogglePauseMenu,
                    ));
                }
                self.push_button_row(btn_top, row);
                let mut bottom = btn_top + btn_h;
                if self.menu_open && actions.controls.can_pause {
                    let div_h = scale(1, dpi).max(1);
                    let div_y = bottom + (menu_gap - div_h) / 2;
                    self.divider_rect = Some(RECT {
                        left: pad_x,
                        top: div_y,
                        right: width - pad_x,
                        bottom: div_y + div_h,
                    });
                    let menu_top = bottom + menu_gap;
                    let menu_entries = [
                        (actions.labels.pause_30m, Some(30)),
                        (actions.labels.pause_1h, Some(60)),
                        (actions.labels.pause_until_enabled, None),
                    ]
                    .into_iter()
                    .map(|(text, minutes)| {
                        (
                            text.to_owned(),
                            false,
                            false,
                            Hit::Command(BannerCommand::Pause { minutes }),
                        )
                    })
                    .collect();
                    self.push_button_row(menu_top, menu_entries);
                    bottom = menu_top + btn_h;
                }
                (bottom + pad_y, row_top)
            } else {
                let h = (pad_y * 2 + row_h).max(scale(MIN_NOTICE_HEIGHT, dpi));
                (h, (h - row_h) / 2)
            };
            self.size = (width, height);

            let icon_y = row_top + (row_h - icon) / 2;
            self.icon_rect = RECT {
                left: pad_x,
                top: icon_y,
                right: pad_x + icon,
                bottom: icon_y + icon,
            };

            let text_x = scale(TEXT_X, dpi);
            let text_right = text_x + self.text_width();
            let title_top = row_top + (row_h - text_block_h) / 2;
            self.title_rect = RECT {
                left: text_x,
                top: title_top,
                right: text_right,
                bottom: title_top + title_h,
            };
            let body_top = title_top + title_h + gap;
            self.body_rect = RECT {
                left: text_x,
                top: body_top,
                right: text_right,
                bottom: body_top + body_h,
            };

            if has_countdown {
                let badge_left = width - pad_x - self.badge_width;
                let badge_top = row_top + (row_h - badge_h) / 2;
                self.badge_rect = RECT {
                    left: badge_left,
                    top: badge_top,
                    right: badge_left + self.badge_width,
                    bottom: badge_top + badge_h,
                };
            } else {
                self.badge_rect = RECT::default();
            }
        }

        fn hover_holds(&self) -> bool {
            self.countdown.is_some() && self.actions.as_ref().is_some_and(|a| a.controls.any())
        }

        fn is_armed(&self) -> bool {
            self.shown_at.is_some_and(|at| {
                buttons_armed(u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX))
            })
        }

        fn current_ring_ratio(&self, now: Instant) -> f64 {
            if self.last_reduce_motion {
                return self
                    .countdown
                    .map_or(0.0, PreBreakCountdown::progress_ratio);
            }
            if self.ring_frozen {
                return self.frozen_ratio;
            }
            self.timeline.map_or_else(
                || {
                    self.countdown
                        .map_or(0.0, PreBreakCountdown::progress_ratio)
                },
                |tl| tl.ratio_at(now),
            )
        }

        fn freeze_ring(&mut self) {
            self.frozen_ratio = self.current_ring_ratio(Instant::now());
            self.timeline = None;
            self.ring_frozen = true;
        }

        fn resume_ring(&mut self, countdown: PreBreakCountdown) {
            let ratio = self.frozen_ratio.clamp(0.0, 1.0);
            #[expect(
                clippy::cast_precision_loss,
                reason = "total_secs fits comfortably in f64"
            )]
            let duration_secs = ratio * (countdown.total_secs as f64);
            self.timeline = Some(ProgressTimeline {
                started_at: Instant::now(),
                start_ratio: ratio,
                duration_secs,
                total_secs: countdown.total_secs,
                last_remaining_secs: countdown.remaining_secs,
            });
            self.ring_frozen = false;
        }

        fn set_pointer_hold(&mut self, hold: bool) {
            if self.last_reduce_motion {
                return;
            }
            if hold {
                self.freeze_remaining_secs = self.countdown.map(|c| c.remaining_secs);
                if !self.ring_frozen {
                    self.freeze_ring();
                }
            } else {
                self.freeze_remaining_secs = None;
                if self.ring_frozen
                    && !self.last_held
                    && let Some(cd) = self.countdown
                {
                    self.resume_ring(cd);
                }
            }
            self.sync_timer(Instant::now());
        }

        fn sync_hover_hold(&mut self, inside: bool) {
            let want = hover_wants_hold(
                inside,
                self.menu_open,
                self.hover_holds(),
                matches!(self.slide, SlideState::Exiting { .. }),
            );
            if self.hover_sent == want {
                return;
            }
            self.hover_sent = want;
            push_banner_command(BannerCommand::Hold(want));
            self.set_pointer_hold(want);
        }

        fn set_alpha(&self, alpha: u8) {
            // SAFETY: `self.hwnd` is a layered window created with `WS_EX_LAYERED`.
            unsafe {
                SetLayeredWindowAttributes(self.hwnd, 0, alpha, LWA_ALPHA);
            }
        }

        fn show_or_update(
            &mut self,
            summary: &str,
            body: &str,
            accessible_label: &str,
            countdown: Option<PreBreakCountdown>,
            actions: Option<&BannerActions>,
            theme_mode: ThemeMode,
        ) -> Result<(), PlatformError> {
            let mut cursor = POINT { x: 0, y: 0 };
            // SAFETY: `cursor` is writable storage for a `POINT`.
            unsafe { GetCursorPos(&mut cursor) };
            let was_exiting = matches!(self.slide, SlideState::Exiting { .. });
            // SAFETY: `self.hwnd` is the live banner window.
            let was_visible = unsafe { IsWindowVisible(self.hwnd) } != 0 && !was_exiting;
            let monitor = select_banner_display(
                was_visible,
                || {
                    // SAFETY: `self.hwnd` is live and `MONITOR_DEFAULTTONEAREST` returns a monitor handle or null.
                    let m = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
                    (!m.is_null()).then_some(m)
                },
                || {
                    // SAFETY: `MONITOR_DEFAULTTOPRIMARY` returns a monitor handle or null.
                    let m = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY) };
                    (!m.is_null()).then_some(m)
                },
            )
            .ok_or_else(|| {
                PlatformError::Unavailable("Windows display monitor unavailable".to_owned())
            })?;
            // SAFETY: all-zero bytes are a valid `MONITORINFO` value.
            let mut info: MONITORINFO = unsafe { zeroed() };
            info.cbSize = size_u32::<MONITORINFO>();
            // SAFETY: `monitor` is non-null and `info.cbSize` is initialized.
            if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
                return Err(PlatformError::Unavailable(
                    "Windows display monitor unavailable".to_owned(),
                ));
            }
            let (mut dpi_x, mut dpi_y) = (BASE_DPI.unsigned_abs(), BASE_DPI.unsigned_abs());
            // SAFETY: `monitor` is non-null and both outputs are writable. On failure the
            // outputs keep the 96 DPI default.
            unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
            let dpi = i32::try_from(dpi_x).unwrap_or(BASE_DPI);

            let summary: Vec<u16> = summary.encode_utf16().collect();
            let body: Vec<u16> = body.encode_utf16().collect();
            let summary_changed = self.summary != summary;
            let body_changed = self.body != body;
            let mode_changed = self.countdown.is_some() != countdown.is_some();
            let dpi_changed = self.dpi != dpi;
            let actions_changed = self.actions.as_ref() != actions;
            let reduce_motion = windows_reduce_motion();
            let held = actions.is_some_and(|a| a.held);
            self.summary = summary;
            self.body = body;
            self.countdown = countdown;
            if actions_changed {
                self.actions = actions.cloned();
            }
            if !was_visible || !actions.is_some_and(|a| a.controls.can_pause) {
                self.menu_open = false;
            }
            if banner_starts_fresh(was_visible, mode_changed) {
                if was_visible {
                    self.shown_at = Some(Instant::now());
                }
                self.tracking_leave = false;
                self.hover_sent = false;
                self.pointer_seen = false;
                self.parked_cursor = Some((cursor.x, cursor.y));
                self.ring_frozen = false;
                self.freeze_remaining_secs = None;
                self.hovered_button = None;
                self.pressed_button = None;
                self.last_ring_step = -1;
            }
            let next_badge_text: Vec<u16> = countdown
                .map_or_else(String::new, PreBreakCountdown::badge_text)
                .encode_utf16()
                .collect();
            let badge_text_changed = self.badge_text != next_badge_text;
            self.badge_text = next_badge_text;
            if !was_visible || summary_changed || body_changed || mode_changed {
                let a11y_title = wide_z(accessible_label);
                // SAFETY: `self.hwnd` is live and `a11y_title` is NUL-terminated UTF-16.
                unsafe { SetWindowTextW(self.hwnd, a11y_title.as_ptr()) };
            }
            if dpi_changed {
                self.apply_dpi(dpi);
            }
            let dark = resolve_dark_mode(theme_mode, apps_use_dark_theme());
            let theme_changed = self.dark != Some(dark);
            if theme_changed {
                self.apply_theme(dark);
            } else if mode_changed {
                self.sync_dwm_border();
            }
            let was_held = self.last_held;
            if !was_visible
                || body_changed
                || mode_changed
                || dpi_changed
                || actions_changed
                || badge_text_changed
                || was_held != held
            {
                self.layout();
            }

            let now = Instant::now();
            self.last_held = held;
            if let Some(cd) = countdown {
                if hover_freeze_ended(
                    held,
                    was_held,
                    self.freeze_remaining_secs,
                    cd.remaining_secs,
                ) {
                    self.freeze_remaining_secs = None;
                }
                if reduce_motion {
                    self.timeline = None;
                    self.ring_frozen = false;
                } else if held || self.freeze_remaining_secs.is_some() {
                    if !self.ring_frozen {
                        self.freeze_ring();
                    }
                } else if self.ring_frozen {
                    self.resume_ring(cd);
                } else {
                    let force_restart = !was_visible || mode_changed || self.last_reduce_motion;
                    let _ = ProgressTimeline::update_or_restart(
                        &mut self.timeline,
                        now,
                        cd,
                        force_restart,
                    );
                }
            } else {
                self.timeline = None;
                self.ring_frozen = false;
                self.freeze_remaining_secs = None;
            }
            self.last_reduce_motion = reduce_motion;

            let work = info.rcWork;
            let (x, y) = compute_windows_banner_origin(
                (work.left, work.top, work.right, work.bottom),
                self.size,
                scale(MARGIN, self.dpi),
            );
            self.target_origin = (x, y);
            if !was_visible {
                self.set_alpha(0);
                let start_y = if reduce_motion {
                    y
                } else {
                    y - scale(SLIDE_OFFSET, self.dpi)
                };
                // SAFETY: `self.hwnd` is the live banner window. `SWP_NOACTIVATE` keeps the
                // foreground app focused.
                unsafe {
                    SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        x,
                        start_y,
                        self.size.0,
                        self.size.1,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                if was_exiting {
                    // SAFETY: `self.hwnd` is the live banner window.
                    unsafe { InvalidateRect(self.hwnd, ptr::null(), 0) };
                }
                self.shown_at = Some(now);
                self.slide = SlideState::Entering {
                    started_at: now,
                    reduce_motion,
                };
            } else {
                let flags = if matches!(self.slide, SlideState::Entering { .. }) {
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER
                } else {
                    SWP_NOACTIVATE
                };
                // SAFETY: `self.hwnd` is the live banner window.
                unsafe {
                    SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        x,
                        y,
                        self.size.0,
                        self.size.1,
                        flags,
                    );
                }
                // SAFETY: `self.hwnd` is the live banner window.
                unsafe { InvalidateRect(self.hwnd, ptr::null(), 0) };
            }
            self.sync_timer(now);
            Ok(())
        }

        fn relayout_and_resize(&mut self) {
            self.layout();
            let flags = if matches!(self.slide, SlideState::Entering { .. }) {
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER
            } else {
                SWP_NOACTIVATE
            };
            // SAFETY: `self.hwnd` is the live banner window.
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    self.target_origin.0,
                    self.target_origin.1,
                    self.size.0,
                    self.size.1,
                    flags,
                );
                InvalidateRect(self.hwnd, ptr::null(), 0);
            }
        }

        fn step_slide(&mut self, now: Instant) -> bool {
            let slide = self.slide;
            match slide {
                SlideState::Idle => false,
                SlideState::Entering {
                    started_at,
                    reduce_motion,
                } => {
                    let raw = (now.saturating_duration_since(started_at).as_secs_f64()
                        / BANNER_SLIDE_IN_SECS)
                        .clamp(0.0, 1.0);
                    let eased = cozy_ease_out_t(raw);
                    let alpha = (eased * 255.0).round().clamp(0.0, 255.0) as u8;
                    self.set_alpha(alpha);
                    if !reduce_motion {
                        let offset = scale(SLIDE_OFFSET, self.dpi);
                        let start_y = self.target_origin.1 - offset;
                        let cur_y = start_y + (f64::from(offset) * eased).round() as i32;
                        // SAFETY: `self.hwnd` is the live banner window.
                        unsafe {
                            SetWindowPos(
                                self.hwnd,
                                HWND_TOPMOST,
                                self.target_origin.0,
                                cur_y,
                                0,
                                0,
                                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
                            );
                        }
                    }
                    if raw >= 1.0 {
                        self.set_alpha(255);
                        self.slide = SlideState::Idle;
                    }
                    false
                }
                SlideState::Exiting {
                    started_at,
                    reduce_motion,
                } => {
                    let raw = (now.saturating_duration_since(started_at).as_secs_f64()
                        / BANNER_SLIDE_OUT_SECS)
                        .clamp(0.0, 1.0);
                    let eased = cozy_ease_in_t(raw);
                    let alpha = ((1.0 - eased) * 255.0).round().clamp(0.0, 255.0) as u8;
                    self.set_alpha(alpha);
                    if !reduce_motion {
                        let offset = scale(SLIDE_OFFSET, self.dpi);
                        let cur_y =
                            self.target_origin.1 - (f64::from(offset) * eased).round() as i32;
                        // SAFETY: `self.hwnd` is the live banner window.
                        unsafe {
                            SetWindowPos(
                                self.hwnd,
                                HWND_TOPMOST,
                                self.target_origin.0,
                                cur_y,
                                0,
                                0,
                                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
                            );
                        }
                    }
                    if raw >= 1.0 {
                        self.stop_progress_timer();
                        self.slide = SlideState::Idle;
                        self.menu_open = false;
                        self.buttons.clear();
                        self.hovered_button = None;
                        self.pressed_button = None;
                        self.divider_rect = None;
                        self.timeline = None;
                        self.shown_at = None;
                        self.ring_frozen = false;
                        self.freeze_remaining_secs = None;
                        self.tracking_leave = false;
                        self.hover_sent = false;
                        self.pointer_seen = false;
                        // SAFETY: `self.hwnd` is hidden here rather than destroyed inside `wnd_proc`.
                        unsafe { ShowWindow(self.hwnd, SW_HIDE) };
                        return true;
                    }
                    false
                }
            }
        }

        fn paint(&self, hdc: HDC, _dirty: RECT) {
            let mut client = RECT::default();
            // SAFETY: `self.hwnd` is the live banner window and `client` is writable storage.
            unsafe { GetClientRect(self.hwnd, &mut client) };
            let width = client.right - client.left;
            let height = client.bottom - client.top;
            if width <= 0 || height <= 0 {
                return;
            }
            // Double-buffer GDI draws so 60fps border progress updates never flicker.
            // SAFETY: `hdc` comes from `BeginPaint` for `self.hwnd`, and every handle is released.
            unsafe {
                let mem_dc = CreateCompatibleDC(hdc);
                let mem_bmp = if mem_dc.is_null() {
                    ptr::null_mut()
                } else {
                    CreateCompatibleBitmap(hdc, width, height)
                };
                if !mem_dc.is_null() && !mem_bmp.is_null() {
                    let prev_bmp = SelectObject(mem_dc, mem_bmp);
                    self.paint_surface(mem_dc, client);
                    BitBlt(hdc, 0, 0, width, height, mem_dc, 0, 0, SRCCOPY);
                    SelectObject(mem_dc, prev_bmp);
                    DeleteObject(mem_bmp);
                    DeleteDC(mem_dc);
                } else {
                    if !mem_dc.is_null() {
                        DeleteDC(mem_dc);
                    }
                    self.paint_surface(hdc, client);
                }
            }
        }

        fn paint_border_progress(
            &self,
            hdc: HDC,
            client: RECT,
            cozy: BannerPalette,
            cd: PreBreakCountdown,
        ) {
            let colors = WinPalette::from_cozy(cozy);
            let outer_r = if self.dwm_rounded {
                f64::from(scale(DWM_CORNER_RADIUS, self.dpi))
            } else {
                0.0
            };
            let span_w = f64::from((client.right - client.left - 1).max(1));
            let span_h = f64::from((client.bottom - client.top - 1).max(1));
            let ring_w = scale(RING_WIDTH, self.dpi).max(2);
            let ratio = self.current_ring_ratio(Instant::now());
            let ring_pts = border_progress_polyline(span_w, span_h, outer_r, ratio);
            if ring_pts.len() < 2 {
                return;
            }
            let gdi_pts: Vec<POINT> = ring_pts
                .into_iter()
                .map(|(px, py)| POINT {
                    x: client.left + px.round() as i32,
                    y: client.top + py.round() as i32,
                })
                .collect();
            let Some(first) = gdi_pts.first() else {
                return;
            };
            // Skip collapsed sub-pixel strokes near 0% so `PS_ENDCAP_ROUND` does not draw a dot.
            if ratio < 0.5 && !gdi_pts.iter().any(|p| p.x != first.x || p.y != first.y) {
                return;
            }
            let ring_color = if cd.is_urgent() {
                colors.urgent_border
            } else {
                colors.fill
            };
            let lb = LOGBRUSH {
                lbStyle: BS_SOLID,
                lbColor: ring_color,
                lbHatch: 0,
            };
            let pen_style =
                (PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_ROUND).unsigned_abs();
            let pen_w = windows_outer_stroke_pen_width(ring_w).unsigned_abs();
            // SAFETY: `hdc` is a live GDI device context; `gdi_pts` stays valid across `Polyline`.
            unsafe {
                let pen = ExtCreatePen(pen_style, pen_w, &lb, 0, ptr::null());
                if !pen.is_null() {
                    let prev_pen = SelectObject(hdc, pen);
                    Polyline(
                        hdc,
                        gdi_pts.as_ptr(),
                        i32::try_from(gdi_pts.len()).unwrap_or(i32::MAX),
                    );
                    SelectObject(hdc, prev_pen);
                    DeleteObject(pen);
                }
            }
        }

        fn paint_surface(&self, hdc: HDC, client: RECT) {
            let mut title_rect = self.title_rect;
            let mut body_rect = self.body_rect;
            let cozy = BannerPalette::for_dark(self.dark.unwrap_or(false));
            let colors = WinPalette::from_cozy(cozy);
            // SAFETY: `hdc` is a live GDI device context and every handle is owned or restored.
            unsafe {
                if self.countdown.is_some() {
                    // Fill the full client area with the base border color and inset the card
                    // surface by `base_w` so bright light-theme pixels never bleed outside the
                    // 1dip border at DWM rounded corners on 100%-175% DPI displays.
                    let border_brush = CreateSolidBrush(colors.border);
                    FillRect(hdc, &client, border_brush);
                    DeleteObject(border_brush);

                    let base_w = scale(1, self.dpi).max(1);
                    let inner = RECT {
                        left: client.left + base_w,
                        top: client.top + base_w,
                        right: (client.right - base_w).max(client.left + base_w),
                        bottom: (client.bottom - base_w).max(client.top + base_w),
                    };
                    if self.dwm_rounded {
                        let inner_r = (scale(DWM_CORNER_RADIUS, self.dpi) - base_w).max(0);
                        fill_round_rect(hdc, inner, inner_r * 2, colors.surface, colors.surface, 1);
                    } else {
                        let surface_brush = CreateSolidBrush(colors.surface);
                        FillRect(hdc, &inner, surface_brush);
                        DeleteObject(surface_brush);
                    }
                } else {
                    let background = CreateSolidBrush(colors.surface);
                    FillRect(hdc, &client, background);
                    DeleteObject(background);

                    if !self.dwm_rounded {
                        let border_w = scale(1, self.dpi).max(1);
                        let border_pen = CreatePen(PS_INSIDEFRAME, border_w, colors.border);
                        let prev_pen = SelectObject(hdc, border_pen);
                        let prev_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                        Rectangle(hdc, client.left, client.top, client.right, client.bottom);
                        SelectObject(hdc, prev_brush);
                        SelectObject(hdc, prev_pen);
                        DeleteObject(border_pen);
                    }
                }

                if !self.icon.is_null() {
                    DrawIconEx(
                        hdc,
                        self.icon_rect.left,
                        self.icon_rect.top,
                        self.icon,
                        self.icon_rect.right - self.icon_rect.left,
                        self.icon_rect.bottom - self.icon_rect.top,
                        0,
                        ptr::null_mut(),
                        DI_NORMAL,
                    );
                }
                SetBkMode(hdc, TRANSPARENT as i32);
                let previous = SelectObject(hdc, self.title_font);
                SetTextColor(hdc, colors.title);
                draw_text(
                    hdc,
                    &self.summary,
                    &mut title_rect,
                    DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                SelectObject(hdc, self.body_font);
                SetTextColor(hdc, colors.body);
                draw_text(
                    hdc,
                    &self.body,
                    &mut body_rect,
                    DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS | DT_NOPREFIX,
                );

                if let Some(cd) = self.countdown {
                    let (bg_hex, border_hex, text_hex) = cozy.badge_colors(cd.is_urgent());
                    let (badge_bg, badge_border, badge_fg) = (
                        rgb_to_bgr(bg_hex),
                        rgb_to_bgr(border_hex),
                        rgb_to_bgr(text_hex),
                    );
                    let mut badge_rect = self.badge_rect;
                    let pill_h = badge_rect.bottom - badge_rect.top;
                    let border_w = scale(1, self.dpi).max(1);
                    fill_round_rect(hdc, badge_rect, pill_h, badge_bg, badge_border, border_w);

                    SelectObject(hdc, self.badge_font);
                    SetTextColor(hdc, badge_fg);
                    if self.last_held {
                        let text_w =
                            Self::measure_single_line(hdc, self.badge_font, &self.badge_text);
                        let icon_w = scale(PAUSE_ICON_W, self.dpi).max(6);
                        let icon_h = scale(PAUSE_ICON_H, self.dpi).max(8);
                        let icon_gap = scale(PAUSE_ICON_GAP, self.dpi).max(3);
                        let total_w = icon_w + icon_gap + text_w;
                        let start_x = badge_rect.left
                            + ((badge_rect.right - badge_rect.left) - total_w).max(0) / 2;
                        let bar_w = (icon_w / 3).max(2);
                        let bar_top = badge_rect.top + (pill_h - icon_h) / 2;
                        let icon_brush = CreateSolidBrush(badge_fg);
                        let bar1 = RECT {
                            left: start_x,
                            top: bar_top,
                            right: start_x + bar_w,
                            bottom: bar_top + icon_h,
                        };
                        let bar2 = RECT {
                            left: start_x + icon_w - bar_w,
                            top: bar_top,
                            right: start_x + icon_w,
                            bottom: bar_top + icon_h,
                        };
                        FillRect(hdc, &bar1, icon_brush);
                        FillRect(hdc, &bar2, icon_brush);
                        DeleteObject(icon_brush);

                        let mut text_rect = RECT {
                            left: start_x + icon_w + icon_gap,
                            top: badge_rect.top,
                            right: badge_rect.right,
                            bottom: badge_rect.bottom,
                        };
                        draw_text(
                            hdc,
                            &self.badge_text,
                            &mut text_rect,
                            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                        );
                    } else {
                        draw_text(
                            hdc,
                            &self.badge_text,
                            &mut badge_rect,
                            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX,
                        );
                    }

                    if let Some(div_rect) = self.divider_rect {
                        let div_brush = CreateSolidBrush(colors.divider);
                        FillRect(hdc, &div_rect, div_brush);
                        DeleteObject(div_brush);
                    }

                    if !self.buttons.is_empty() {
                        let btn_radius = scale(BUTTON_RADIUS, self.dpi) * 2;
                        let pad_h = scale(4, self.dpi);
                        SelectObject(hdc, self.button_font);
                        for (idx, button) in self.buttons.iter().enumerate() {
                            let state = self.button_visual_state(idx, button.active);
                            let (bg_hex, border_hex, fg_hex) =
                                cozy.button_colors(button.primary, state);
                            let bg = rgb_to_bgr(bg_hex);
                            let border = border_hex.map_or(bg, rgb_to_bgr);
                            let fg = rgb_to_bgr(fg_hex);
                            fill_round_rect(hdc, button.rect, btn_radius, bg, border, border_w);
                            let mut text_rect = RECT {
                                left: button.rect.left + pad_h,
                                top: button.rect.top,
                                right: (button.rect.right - pad_h).max(button.rect.left + pad_h),
                                bottom: button.rect.bottom,
                            };
                            SetTextColor(hdc, fg);
                            draw_text(
                                hdc,
                                &button.label,
                                &mut text_rect,
                                DT_SINGLELINE
                                    | DT_CENTER
                                    | DT_VCENTER
                                    | DT_END_ELLIPSIS
                                    | DT_NOPREFIX,
                            );
                        }
                    }

                    self.paint_border_progress(hdc, client, cozy, cd);
                }
                SelectObject(hdc, previous);
            }
        }
    }

    impl Drop for Banner {
        fn drop(&mut self) {
            self.stop_progress_timer();
            // SAFETY: `self.hwnd` is the live banner window owned by this value.
            unsafe {
                DestroyWindow(self.hwnd);
            }
            self.release_resources();
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_MOUSEMOVE => {
                let x = i32::from((lparam & 0xFFFF) as i16);
                let y = i32::from(((lparam >> 16) & 0xFFFF) as i16);
                BANNER.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut()
                        && let Some(banner) = guard.as_mut().filter(|b| b.hwnd == hwnd)
                    {
                        if matches!(banner.slide, SlideState::Exiting { .. }) {
                            return;
                        }
                        let mut cursor = POINT { x: 0, y: 0 };
                        // SAFETY: `cursor` is writable storage for a `POINT`.
                        unsafe { GetCursorPos(&mut cursor) };
                        if !pointer_moved_since_show(banner.parked_cursor, (cursor.x, cursor.y)) {
                            return;
                        }
                        banner.parked_cursor = None;
                        if !banner.tracking_leave {
                            let mut tme = TRACKMOUSEEVENT {
                                cbSize: size_u32::<TRACKMOUSEEVENT>(),
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                dwHoverTime: 0,
                            };
                            // SAFETY: `hwnd` is the live window and `tme.cbSize` is initialized.
                            banner.tracking_leave = unsafe { TrackMouseEvent(&mut tme) } != 0;
                        }
                        banner.pointer_seen = true;
                        banner.sync_hover_hold(true);
                        let hovered = banner.button_index_at(x, y);
                        if banner.hovered_button != hovered {
                            banner.hovered_button = hovered;
                            // SAFETY: `hwnd` is the live banner window.
                            unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
                        }
                    }
                });
                0
            }
            WM_MOUSELEAVE => {
                BANNER.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut()
                        && let Some(banner) = guard.as_mut().filter(|b| b.hwnd == hwnd)
                    {
                        banner.tracking_leave = false;
                        banner.sync_hover_hold(false);
                        if banner.hovered_button.take().is_some()
                            || banner.pressed_button.take().is_some()
                        {
                            // SAFETY: `hwnd` is the live banner window.
                            unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
                        }
                    }
                });
                0
            }
            WM_SETCURSOR => {
                if (lparam & 0xFFFF) == HTCLIENT_CODE {
                    let over_button = BANNER.with(|slot| {
                        slot.try_borrow().ok().is_some_and(|guard| {
                            guard.as_ref().is_some_and(|b| {
                                b.hwnd == hwnd
                                    && b.countdown.is_some()
                                    && (b.hovered_button.is_some() || b.pressed_button.is_some())
                            })
                        })
                    });
                    let cursor_id = if over_button { IDC_HAND } else { IDC_ARROW };
                    // SAFETY: `cursor_id` is a predefined system cursor resource.
                    unsafe {
                        SetCursor(LoadCursorW(ptr::null_mut(), cursor_id));
                    }
                    return 1;
                }
                // SAFETY: forwards the original message arguments.
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
            WM_LBUTTONDOWN => {
                let x = i32::from((lparam & 0xFFFF) as i16);
                let y = i32::from(((lparam >> 16) & 0xFFFF) as i16);
                let mut hide_notice = false;
                BANNER.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut()
                        && let Some(banner) = guard.as_mut().filter(|b| b.hwnd == hwnd)
                    {
                        if matches!(banner.slide, SlideState::Exiting { .. }) {
                            return;
                        }
                        if banner.countdown.is_none() {
                            USER_DISMISSED.store(true, Ordering::Release);
                            banner.stop_progress_timer();
                            hide_notice = true;
                            return;
                        }
                        let hit_idx = banner.button_index_at(x, y);
                        if banner.hovered_button != hit_idx || banner.pressed_button != hit_idx {
                            banner.hovered_button = hit_idx;
                            banner.pressed_button = hit_idx;
                            // SAFETY: `hwnd` is the live banner window.
                            unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
                        }
                    }
                });
                if hide_notice {
                    // Hide only: `DestroyWindow` here would free the window while it dispatches.
                    // SAFETY: `hwnd` is the live banner window that received this message.
                    unsafe {
                        KillTimer(hwnd, PROGRESS_TIMER_ID);
                        ShowWindow(hwnd, SW_HIDE);
                    }
                }
                0
            }
            WM_LBUTTONUP => {
                let x = i32::from((lparam & 0xFFFF) as i16);
                let y = i32::from(((lparam >> 16) & 0xFFFF) as i16);
                BANNER.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut()
                        && let Some(banner) = guard.as_mut().filter(|b| b.hwnd == hwnd)
                    {
                        if banner.countdown.is_none() {
                            return;
                        }
                        let was_pressed = banner.pressed_button.take();
                        let hit_idx = banner.button_index_at(x, y);
                        banner.hovered_button = hit_idx;
                        if !matches!(banner.slide, SlideState::Exiting { .. })
                            && banner.is_armed()
                            && let Some(idx) = was_pressed
                            && hit_idx == Some(idx)
                            && let Some(btn) = banner.buttons.get(idx)
                        {
                            match btn.hit {
                                Hit::Command(cmd) => push_banner_command(cmd),
                                Hit::TogglePauseMenu => {
                                    banner.menu_open = !banner.menu_open;
                                    banner.relayout_and_resize();
                                    banner.hovered_button = banner.button_index_at(x, y);
                                    banner.sync_hover_hold(true);
                                }
                            }
                        }
                        // SAFETY: `hwnd` is the live banner window.
                        unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
                    }
                });
                0
            }
            WM_TIMER if wparam == PROGRESS_TIMER_ID => {
                BANNER.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut()
                        && let Some(banner) = guard.as_mut().filter(|b| b.hwnd == hwnd)
                    {
                        let now = Instant::now();
                        if banner.step_slide(now) {
                            return;
                        }
                        if !banner.last_reduce_motion && !banner.ring_frozen {
                            let step = (banner.current_ring_ratio(now) * 1000.0).round() as i32;
                            if step != banner.last_ring_step {
                                banner.last_ring_step = step;
                                // SAFETY: `hwnd` is the live banner window.
                                unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
                            }
                        }
                        banner.sync_timer(now);
                    }
                });
                0
            }
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let painted = BANNER.with(|slot| {
                    let Ok(guard) = slot.try_borrow() else {
                        return false;
                    };
                    let Some(banner) = guard.as_ref().filter(|b| b.hwnd == hwnd) else {
                        return false;
                    };
                    // SAFETY: all-zero bytes are a valid `PAINTSTRUCT` value.
                    let mut paint: PAINTSTRUCT = unsafe { zeroed() };
                    // SAFETY: `hwnd` is the live banner window and `paint` is writable storage.
                    let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
                    banner.paint(hdc, paint.rcPaint);
                    // SAFETY: ends the paint cycle that `BeginPaint` started.
                    unsafe { EndPaint(hwnd, &paint) };
                    true
                });
                if painted {
                    0
                } else {
                    // SAFETY: forwards the original message arguments.
                    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
                }
            }
            // SAFETY: forwards the original message arguments.
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    pub(super) fn reconcile_hover() {
        BANNER.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut()
                && let Some(banner) = guard.as_mut()
            {
                if !(banner.pointer_seen || banner.hover_sent)
                    || matches!(banner.slide, SlideState::Exiting { .. })
                {
                    return;
                }
                // SAFETY: `banner.hwnd` is live and `cursor`/`rect` are writable storage.
                let visible = unsafe { IsWindowVisible(banner.hwnd) } != 0;
                if !visible {
                    return;
                }
                let mut cursor = POINT { x: 0, y: 0 };
                let mut rect = RECT::default();
                // SAFETY: both pointers are valid writable storage for this live window.
                let ok = unsafe {
                    GetCursorPos(&mut cursor) != 0 && GetWindowRect(banner.hwnd, &mut rect) != 0
                };
                if ok {
                    let inside = rect_contains_point(rect, cursor.x, cursor.y);
                    banner.sync_hover_hold(inside);
                    if !inside
                        && (banner.hovered_button.take().is_some()
                            || banner.pressed_button.take().is_some())
                    {
                        // SAFETY: `banner.hwnd` is the live banner window.
                        unsafe { InvalidateRect(banner.hwnd, ptr::null(), 0) };
                    }
                }
            }
        });
    }

    fn clear_banner() {
        let banner = BANNER.with(|slot| slot.try_borrow_mut().ok().and_then(|mut g| g.take()));
        drop(banner);
    }

    pub(super) fn show_banner(
        summary: &str,
        body: &str,
        accessible_label: &str,
        countdown: Option<PreBreakCountdown>,
        actions: Option<&BannerActions>,
        theme_mode: ThemeMode,
    ) -> Result<(), PlatformError> {
        if countdown.is_none() && USER_DISMISSED.load(Ordering::Acquire) {
            clear_banner();
            return Ok(());
        }
        if countdown.is_some() {
            USER_DISMISSED.store(false, Ordering::Release);
        }
        let _dpi_scope = DpiScope::per_monitor();
        BANNER.with(|slot| {
            let mut guard = slot.try_borrow_mut().map_err(|_| {
                PlatformError::Unavailable("Windows pre-break banner busy".to_owned())
            })?;
            if guard.is_none() {
                *guard = Some(Banner::new()?);
            }
            guard.as_mut().map_or(Ok(()), |banner| {
                banner.show_or_update(
                    summary,
                    body,
                    accessible_label,
                    countdown,
                    actions,
                    theme_mode,
                )
            })
        })
    }

    pub(super) fn dismiss() {
        USER_DISMISSED.store(false, Ordering::Release);
        let animated = BANNER.with(|slot| {
            let Ok(mut guard) = slot.try_borrow_mut() else {
                return false;
            };
            let Some(banner) = guard.as_mut() else {
                return true;
            };
            if matches!(banner.slide, SlideState::Exiting { .. }) {
                return true;
            }
            // SAFETY: `banner.hwnd` is the live banner window.
            if unsafe { IsWindowVisible(banner.hwnd) } == 0 {
                return false;
            }
            banner.tracking_leave = false;
            banner.hover_sent = false;
            banner.slide = SlideState::Exiting {
                started_at: Instant::now(),
                reduce_motion: windows_reduce_motion(),
            };
            banner.start_progress_timer();
            true
        });
        if !animated {
            clear_banner();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray::ScreenRect;

    #[test]
    fn format_pre_break_notification_handles_short_long_and_empty_title() {
        let (summary, body) =
            format_pre_break_notification_localized(BreakType::Short, "Blink", 10, Locale::En);
        assert_eq!(summary, "Safe Your Eyes — Short break in 10s");
        assert_eq!(body, "Blink");

        let (long_summary, long_body) =
            format_pre_break_notification_localized(BreakType::Long, "   ", 15, Locale::En);
        assert_eq!(long_summary, "Safe Your Eyes — Long break in 15s");
        assert_eq!(long_body, "Prepare to rest your eyes.");
    }

    #[test]
    fn format_pre_break_banner_copy_formats_title_body_and_accessibility_label() {
        let (title, body, a11y) =
            format_pre_break_banner_copy_localized(BreakType::Short, "Blink", Locale::En);
        assert_eq!(title, "Short break");
        assert_eq!(body, "Blink");
        assert_eq!(a11y, "Safe Your Eyes: Short break starting soon. Blink");

        let (long_title, long_body, long_a11y) =
            format_pre_break_banner_copy_localized(BreakType::Long, "  ", Locale::En);
        assert_eq!(long_title, "Long break");
        assert_eq!(long_body, "Prepare to rest your eyes.");
        assert_eq!(
            long_a11y,
            "Safe Your Eyes: Long break starting soon. Prepare to rest your eyes."
        );
    }

    #[test]
    fn format_pre_break_localized_translates_vietnamese_and_preserves_custom_title() {
        let (summary, body) = format_pre_break_notification_localized(
            BreakType::Short,
            "Gently close your eyes",
            10,
            Locale::Vi,
        );
        assert_eq!(summary, "Safe Your Eyes — Nghỉ ngắn sau 10 giây");
        assert_eq!(body, "Nhẹ nhàng nhắm mắt lại");

        let (custom_summary, custom_body) = format_pre_break_notification_localized(
            BreakType::Long,
            "Uống trà nóng",
            15,
            Locale::Vi,
        );
        assert_eq!(custom_summary, "Safe Your Eyes — Nghỉ dài sau 15 giây");
        assert_eq!(custom_body, "Uống trà nóng");

        let (title, body, a11y) =
            format_pre_break_banner_copy_localized(BreakType::Short, "Have some water", Locale::Vi);
        assert_eq!(title, "Nghỉ ngắn");
        assert_eq!(body, "Uống một ngụm nước");
        assert_eq!(
            a11y,
            "Safe Your Eyes: Nghỉ ngắn sắp bắt đầu. Uống một ngụm nước"
        );

        let notifier = OsNotifier::with_locale(Locale::Vi);
        assert_eq!(notifier.locale(), Locale::Vi);
        notifier.set_locale(Locale::En);
        assert_eq!(notifier.locale(), Locale::En);
    }

    #[test]
    fn format_notice_accessibility_label_combines_non_empty_parts() {
        assert_eq!(
            format_notice_accessibility_label("Update failed", "Check your connection"),
            "Update failed. Check your connection"
        );
        assert_eq!(
            format_notice_accessibility_label("Update available", "  "),
            "Update available"
        );
        assert_eq!(
            format_notice_accessibility_label("", "Ready to restart"),
            "Ready to restart"
        );
    }

    #[test]
    fn pre_break_countdown_tracks_progress_urgency_and_badge_text() {
        let at = |remaining_secs, total_secs| PreBreakCountdown {
            remaining_secs,
            total_secs,
        };

        let t10 = at(10, 10);
        assert_eq!(
            t10,
            PreBreakCountdown {
                remaining_secs: 10,
                total_secs: 10
            }
        );
        assert!(!t10.is_urgent());
        assert_eq!(t10.badge_text(), "10s");
        assert_eq!(t10.progress_percent(), 100);

        let t5 = at(5, 10);
        assert_eq!(
            t5,
            PreBreakCountdown {
                remaining_secs: 5,
                total_secs: 10
            }
        );
        assert!(!t5.is_urgent());
        assert_eq!(t5.progress_percent(), 50);

        let t3 = at(3, 10);
        assert!(t3.is_urgent());
        assert_eq!(t3.badge_text(), "3s");
        assert_eq!(t3.progress_percent(), 30);

        let long_warn = PreBreakCountdown {
            remaining_secs: 1000,
            total_secs: 1000,
        };
        assert_eq!(long_warn.badge_text(), "16:40");
        assert_eq!(
            PreBreakCountdown {
                remaining_secs: 60,
                total_secs: 60,
            }
            .badge_text(),
            "1:00"
        );
        assert_eq!(
            PreBreakCountdown {
                remaining_secs: 5999,
                total_secs: 6000,
            }
            .badge_text(),
            "99:59"
        );
        assert_eq!(
            PreBreakCountdown {
                remaining_secs: 6000,
                total_secs: 6000,
            }
            .badge_text(),
            "100m"
        );

        // A late first notification still measures against the full warning window.
        assert_eq!(at(7, 10).progress_percent(), 70);
    }

    #[test]
    fn rgb_to_bgr_converts_cozy_colors_for_win32_colorref() {
        assert_eq!(rgb_to_bgr(0xEF8F63), 0x0063_8FEF);
        assert_eq!(rgb_to_bgr(0xFAE1B5), 0x00B5_E1FA);
        assert_eq!(rgb_to_bgr(0x261101), 0x0001_1126);
    }

    #[test]
    fn macos_banner_anchors_top_center_inside_visible_frame() {
        let visible = ScreenRect {
            x: 0.0,
            y: 54.0,
            width: 1512.0,
            height: 904.0,
        };
        assert_eq!(
            compute_macos_banner_origin(visible, visible, (368.0, 68.0)),
            (572.0, 874.0)
        );
        let laptop = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 875.0,
        };
        assert_eq!(
            compute_macos_banner_origin(laptop, laptop, (432.0, 152.0)),
            (504.0, 707.0)
        );

        let tiny = ScreenRect {
            x: 100.0,
            y: 40.0,
            width: 300.0,
            height: 60.0,
        };
        assert_eq!(
            compute_macos_banner_origin(tiny, tiny, (368.0, 68.0)),
            (116.0, 56.0)
        );
    }

    #[test]
    fn macos_banner_centers_on_screen_when_dock_is_on_the_side() {
        let screen = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1800.0,
            height: 1169.0,
        };
        let right_dock = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1720.0,
            height: 1136.0,
        };
        assert_eq!(
            compute_macos_banner_origin(screen, right_dock, (368.0, 152.0)),
            (716.0, 968.0)
        );
        let left_dock = ScreenRect {
            x: 80.0,
            ..right_dock
        };
        assert_eq!(
            compute_macos_banner_origin(screen, left_dock, (368.0, 152.0)),
            (716.0, 968.0)
        );
    }

    #[test]
    fn windows_banner_anchors_top_center_inside_work_area() {
        assert_eq!(
            compute_windows_banner_origin((0, 0, 1920, 1032), (400, 120), 16),
            (760, 16)
        );
        assert_eq!(
            compute_windows_banner_origin((-1280, 0, 0, 984), (460, 85), 20),
            (-870, 20)
        );
        assert_eq!(
            compute_windows_banner_origin((100, 40, 400, 100), (368, 68), 16),
            (116, 56)
        );
    }

    #[test]
    fn cozy_banner_palette_matches_tokens_and_avoids_pure_white_or_black() {
        let light = BannerPalette::for_dark(false);
        assert_eq!(light, COZY_LIGHT_PALETTE);
        assert_eq!(light.surface, 0xFBF1E1);
        assert_eq!(light.muted, 0xF3DFC8);
        assert_eq!(light.border, 0xDFCBB5);
        assert_eq!(light.title, 0x261101);
        assert_eq!(light.body, 0x5B4C3B);
        assert_eq!(light.badge_colors(false), (0xFAE1B5, 0xE5C27D, 0x5E3904));
        assert_eq!(light.badge_colors(true), (0xEF8F63, 0xA84A24, 0x261101));
        assert_eq!(light.primary_hover, 0xF39C73);
        assert_eq!(light.primary_pressed, 0xE27F52);
        assert_eq!(light.secondary_hover, 0xE6D2BC);
        assert_eq!(light.secondary_pressed, 0xDCBE9E);
        assert_eq!(light.divider, 0xE8D6C2);
        assert_eq!(light.track, 0xE6D2BC);
        assert_eq!(light.fill, 0xEF8F63);
        assert_eq!(
            light.button_colors(true, ButtonVisualState::Normal),
            (0xEF8F63, None, 0x261101)
        );
        assert_eq!(
            light.button_colors(true, ButtonVisualState::Hovered),
            (0xF39C73, None, 0x261101)
        );
        assert_eq!(
            light.button_colors(true, ButtonVisualState::Pressed),
            (0xE27F52, None, 0x261101)
        );
        assert_eq!(
            light.button_colors(false, ButtonVisualState::Normal),
            (0xF3DFC8, Some(0xDFCBB5), 0x261101)
        );
        assert_eq!(
            light.button_colors(false, ButtonVisualState::Hovered),
            (0xE6D2BC, Some(0xDFCBB5), 0x261101)
        );
        assert_eq!(
            light.button_colors(false, ButtonVisualState::Pressed),
            (0xDCBE9E, Some(0xDFCBB5), 0x261101)
        );
        assert_eq!(
            light.button_colors(false, ButtonVisualState::Active),
            (0xE6D2BC, Some(0xDFCBB5), 0x261101)
        );

        let dark = BannerPalette::for_dark(true);
        assert_eq!(dark, COZY_DARK_PALETTE);
        assert_eq!(dark.surface, 0x231D16);
        assert_eq!(dark.muted, 0x30261D);
        assert_eq!(dark.border, 0x52493F);
        assert_eq!(dark.title, 0xFFFEF7);
        assert_eq!(dark.body, 0xC2B7B1);
        assert_eq!(dark.badge_colors(false), (0x443A26, 0xC99A44, 0xFCE09B));
        assert_eq!(dark.badge_colors(true), (0xEE8F64, 0xF2A57E, 0x18140E));
        assert_eq!(dark.primary_hover, 0xF39D75);
        assert_eq!(dark.primary_pressed, 0xDF7E53);
        assert_eq!(dark.secondary_hover, 0x3B3127);
        assert_eq!(dark.secondary_pressed, 0x453A2F);
        assert_eq!(dark.divider, 0x3A322A);
        assert_eq!(dark.track, 0x30271E);
        assert_eq!(dark.fill, 0xEE8F64);
        assert_eq!(
            dark.button_colors(true, ButtonVisualState::Hovered),
            (0xF39D75, None, 0x18140E)
        );
        assert_eq!(
            dark.button_colors(false, ButtonVisualState::Pressed),
            (0x453A2F, Some(0x52493F), 0xFFFEF7)
        );

        for p in [light, dark] {
            for color in [
                p.surface,
                p.muted,
                p.border,
                p.title,
                p.body,
                p.badge_bg,
                p.badge_border,
                p.badge_text,
                p.urgent_bg,
                p.urgent_border,
                p.urgent_text,
                p.primary_hover,
                p.primary_pressed,
                p.secondary_hover,
                p.secondary_pressed,
                p.divider,
                p.track,
                p.fill,
            ] {
                assert_ne!(color, 0x000000);
                assert_ne!(color, 0xFFFFFF);
            }
        }

        assert_eq!(COZY_EASE_OUT, (0.22, 1.0, 0.36, 1.0));
        assert!((COZY_FAST_DURATION_SECS - 0.16).abs() < 1e-9);
    }

    #[test]
    fn theme_mode_resolves_explicit_and_system_modes_and_round_trips_on_notifier() {
        assert!(!resolve_dark_mode(ThemeMode::Light, true));
        assert!(!resolve_dark_mode(ThemeMode::Light, false));
        assert!(resolve_dark_mode(ThemeMode::Dark, false));
        assert!(resolve_dark_mode(ThemeMode::Dark, true));
        assert!(!resolve_dark_mode(ThemeMode::System, false));
        assert!(resolve_dark_mode(ThemeMode::System, true));

        let notifier = OsNotifier::new();
        assert_eq!(notifier.theme_mode(), ThemeMode::System);
        notifier.set_theme_mode(ThemeMode::Dark);
        assert_eq!(notifier.theme_mode(), ThemeMode::Dark);
        notifier.set_theme_mode(ThemeMode::Light);
        assert_eq!(notifier.theme_mode(), ThemeMode::Light);
        notifier.set_theme_mode(ThemeMode::System);
        assert_eq!(notifier.theme_mode(), ThemeMode::System);
    }

    #[test]
    fn progress_timeline_interpolates_continuously_without_stuttering_on_second_ticks() {
        use std::time::Duration;

        let t0 = Instant::now();
        let mut tl = ProgressTimeline::start(
            t0,
            PreBreakCountdown {
                remaining_secs: 10,
                total_secs: 10,
            },
        );
        assert!((tl.ratio_at(t0) - 1.0).abs() < 1e-9);
        assert!((tl.ratio_at(t0 + Duration::from_millis(250)) - 0.975).abs() < 1e-6);
        assert!((tl.ratio_at(t0 + Duration::from_millis(500)) - 0.95).abs() < 1e-6);
        assert!((tl.ratio_at(t0 + Duration::from_secs(5)) - 0.5).abs() < 1e-6);
        assert!((tl.ratio_at(t0 + Duration::from_secs(10)) - 0.0).abs() < 1e-9);
        assert!((tl.ratio_at(t0 + Duration::from_secs(12)) - 0.0).abs() < 1e-9);

        assert!(!tl.sync_or_restart(
            t0 + Duration::from_millis(1030),
            PreBreakCountdown {
                remaining_secs: 9,
                total_secs: 10,
            },
        ));
        assert!(!tl.sync_or_restart(
            t0 + Duration::from_secs(9),
            PreBreakCountdown {
                remaining_secs: 1,
                total_secs: 10,
            },
        ));

        let t_drift = t0 + Duration::from_secs(3);
        assert!(tl.sync_or_restart(
            t_drift,
            PreBreakCountdown {
                remaining_secs: 4,
                total_secs: 10,
            },
        ));
        assert!((tl.ratio_at(t_drift) - 0.4).abs() < 1e-9);
        assert!((tl.ratio_at(t_drift + Duration::from_secs(2)) - 0.2).abs() < 1e-6);
        assert!((tl.ratio_at(t_drift + Duration::from_secs(4)) - 0.0).abs() < 1e-9);

        assert!(tl.sync_or_restart(
            t_drift + Duration::from_secs(1),
            PreBreakCountdown {
                remaining_secs: 8,
                total_secs: 10,
            },
        ));
        assert!(tl.sync_or_restart(
            t_drift + Duration::from_secs(2),
            PreBreakCountdown {
                remaining_secs: 7,
                total_secs: 15,
            },
        ));

        let mut slot: Option<ProgressTimeline> = None;
        let cd10 = PreBreakCountdown {
            remaining_secs: 10,
            total_secs: 10,
        };
        assert!(ProgressTimeline::update_or_restart(
            &mut slot, t0, cd10, false
        ));
        assert!(!ProgressTimeline::update_or_restart(
            &mut slot,
            t0 + Duration::from_secs(1),
            PreBreakCountdown {
                remaining_secs: 9,
                total_secs: 10,
            },
            false,
        ));
        assert!(ProgressTimeline::update_or_restart(
            &mut slot,
            t0 + Duration::from_secs(2),
            PreBreakCountdown {
                remaining_secs: 8,
                total_secs: 10,
            },
            true,
        ));
    }

    #[test]
    fn noop_notifier_succeeds_without_display_or_dbus() -> Result<(), Box<dyn std::error::Error>> {
        let notifier = OsNotifier::noop();
        notifier.show_pre_break(
            BreakType::Short,
            "Look away",
            10,
            10,
            PreBreakControls::default(),
            false,
        )?;
        notifier.dismiss()?;
        Ok(())
    }

    #[test]
    fn os_notifier_degrades_gracefully_in_headless_env() {
        let notifier = OsNotifier::new();
        let res = notifier.show_pre_break(
            BreakType::Short,
            "Look away",
            5,
            10,
            PreBreakControls::default(),
            false,
        );
        assert!(matches!(res, Ok(()) | Err(PlatformError::Unavailable(_))));
        assert!(notifier.dismiss().is_ok());
    }

    #[test]
    fn postpone_label_whole_minutes() {
        assert_eq!(
            pre_break_button_labels(Locale::Vi, Some(300))
                .postpone
                .as_deref(),
            Some("Hoãn 5 phút")
        );
        assert_eq!(
            pre_break_button_labels(Locale::En, Some(300))
                .postpone
                .as_deref(),
            Some("Postpone 5 min")
        );
    }

    #[test]
    fn parked_pointer_under_a_new_banner_is_not_a_move() {
        assert!(!super::pointer_moved_since_show(Some((960, 20)), (960, 20)));
        assert!(super::pointer_moved_since_show(Some((960, 20)), (961, 20)));
        assert!(super::pointer_moved_since_show(None, (960, 20)));
    }

    #[test]
    fn hover_freeze_ends_when_the_scheduler_releases_or_refuses_the_hold() {
        assert!(super::hover_freeze_ended(false, true, Some(5), 5));
        assert!(super::hover_freeze_ended(false, false, Some(5), 4));
        assert!(!super::hover_freeze_ended(false, false, Some(5), 5));
        assert!(!super::hover_freeze_ended(true, true, Some(5), 4));
    }

    #[test]
    fn closing_banner_never_holds_the_countdown() {
        assert!(super::hover_wants_hold(true, false, true, false));
        assert!(super::hover_wants_hold(false, true, true, false));
        assert!(!super::hover_wants_hold(true, true, true, true));
        assert!(!super::hover_wants_hold(true, true, false, false));
    }

    #[test]
    fn banner_rearms_when_a_visible_notice_turns_into_a_countdown() {
        assert!(super::banner_starts_fresh(false, false));
        assert!(super::banner_starts_fresh(true, true));
        assert!(!super::banner_starts_fresh(true, false));
    }

    #[test]
    fn postpone_label_uses_seconds_when_not_whole_minutes() {
        assert_eq!(
            pre_break_button_labels(Locale::Vi, Some(90))
                .postpone
                .as_deref(),
            Some("Hoãn 90 giây")
        );
        assert_eq!(
            pre_break_button_labels(Locale::En, Some(90))
                .postpone
                .as_deref(),
            Some("Postpone 90 s")
        );
    }

    #[test]
    fn postpone_label_absent_when_hidden() {
        assert!(pre_break_button_labels(Locale::Vi, None).postpone.is_none());
    }

    #[test]
    fn other_labels_localized() {
        let vi = pre_break_button_labels(Locale::Vi, None);
        assert_eq!(
            (
                vi.skip,
                vi.pause,
                vi.pause_30m,
                vi.pause_1h,
                vi.pause_until_enabled
            ),
            ("Bỏ qua", "Tạm dừng", "30 phút", "1 giờ", "Đến khi bật lại")
        );
        let en = pre_break_button_labels(Locale::En, None);
        assert_eq!(
            (
                en.skip,
                en.pause,
                en.pause_30m,
                en.pause_1h,
                en.pause_until_enabled
            ),
            ("Skip", "Pause", "30 minutes", "1 hour", "Until I resume")
        );
    }

    fn polyline_length(points: &[(f64, f64)]) -> f64 {
        points
            .windows(2)
            .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
            .sum()
    }

    #[test]
    fn border_polyline_starts_top_center_and_shrinks() {
        let (w, h, r) = (400.0, 120.0, 16.0);
        let perimeter = 2.0 * (w + h) - 8.0 * r + 2.0 * std::f64::consts::PI * r;

        let full = border_progress_polyline(w, h, r, 1.0);
        assert_eq!(full.first(), Some(&(w / 2.0, 0.0)));
        assert!((polyline_length(&full) - perimeter).abs() < 1.0);

        let quarter = border_progress_polyline(w, h, r, 0.25);
        assert!((polyline_length(&quarter) - 0.25 * perimeter).abs() < 1.0);
        let last = quarter.last().copied().unwrap_or_default();
        assert!((last.0 - w / 2.0).abs() < 1e-6 && last.1.abs() < 1e-6);

        assert!(border_progress_polyline(w, h, r, 0.0).is_empty());

        let square_full = border_progress_polyline(w, h, 0.0, 1.0);
        assert_eq!(square_full.first(), Some(&(w / 2.0, 0.0)));
        assert_eq!(square_full.len(), 6);
        assert!((polyline_length(&square_full) - 2.0 * (w + h)).abs() < 1e-6);

        let square_quarter = border_progress_polyline(w, h, 0.0, 0.25);
        assert!((polyline_length(&square_quarter) - 0.5 * (w + h)).abs() < 1e-6);
    }

    #[test]
    fn cozy_easing_curves_respect_endpoints_and_shape() {
        assert_eq!(cozy_ease_out_t(0.0), 0.0);
        assert_eq!(cozy_ease_out_t(1.0), 1.0);
        assert!(cozy_ease_out_t(0.5) > 0.5);

        assert_eq!(cozy_ease_in_t(0.0), 0.0);
        assert_eq!(cozy_ease_in_t(1.0), 1.0);
        assert!(cozy_ease_in_t(0.5) < 0.5);
    }

    #[test]
    fn linux_action_maps_known_ids_and_ignores_others() {
        assert_eq!(
            linux_action_to_command("postpone"),
            Some(BannerCommand::Postpone)
        );
        assert_eq!(linux_action_to_command("skip"), Some(BannerCommand::Skip));
        assert_eq!(
            linux_action_to_command("pause_30m"),
            Some(BannerCommand::Pause { minutes: Some(30) })
        );
        assert_eq!(linux_action_to_command("default"), None);
        assert_eq!(linux_action_to_command("unknown"), None);
    }

    #[test]
    fn linux_actions_follow_controls_and_locale() {
        let all = PreBreakControls {
            postpone_secs: Some(300),
            can_skip: true,
            can_pause: true,
        };
        assert_eq!(
            linux_notification_actions(Locale::Vi, all),
            vec![
                ("postpone", "Hoãn 5 phút".to_owned()),
                ("skip", "Bỏ qua".to_owned()),
                ("pause_30m", "Tạm dừng 30 phút".to_owned()),
            ]
        );
        assert!(linux_notification_actions(Locale::En, PreBreakControls::default()).is_empty());

        let only_pause = PreBreakControls {
            postpone_secs: None,
            can_skip: false,
            can_pause: true,
        };
        assert_eq!(
            linux_notification_actions(Locale::En, only_pause),
            vec![("pause_30m", "Pause 30 minutes".to_owned())]
        );
    }

    #[test]
    fn buttons_arm_after_slide_in_plus_delay() {
        assert!(!buttons_armed(819));
        assert!(buttons_armed(820));
    }

    #[test]
    fn take_commands_drains_queue_in_order() {
        let notifier = OsNotifier::noop();
        push_banner_command(BannerCommand::Hold(true));
        push_banner_command(BannerCommand::Postpone);
        assert_eq!(
            notifier.take_commands(),
            vec![BannerCommand::Hold(true), BannerCommand::Postpone]
        );
        assert!(notifier.take_commands().is_empty());
    }

    #[test]
    fn macos_slide_from_top_offset_matches_layer_coordinate_orientation() {
        assert!((macos_slide_from_top_offset(24.0, false) - 24.0).abs() < f64::EPSILON);
        assert!((macos_slide_from_top_offset(24.0, true) + 24.0).abs() < f64::EPSILON);
    }

    #[test]
    fn concentric_corner_radius_subtracts_inset_and_clamps_at_zero() {
        assert!((concentric_corner_radius(16.0, 0.5) - 15.5).abs() < f64::EPSILON);
        assert!((concentric_corner_radius(16.0, 1.5) - 14.5).abs() < f64::EPSILON);
        assert!((concentric_corner_radius(8.0, 1.0) - 7.0).abs() < f64::EPSILON);
        assert_eq!(concentric_corner_radius(1.0, 1.5), 0.0);
        assert_eq!(concentric_corner_radius(0.0, 0.5), 0.0);
    }

    #[test]
    fn windows_outer_stroke_pen_width_covers_inner_pixels_symmetrically() {
        assert_eq!(windows_outer_stroke_pen_width(0), 1);
        assert_eq!(windows_outer_stroke_pen_width(1), 1);
        assert_eq!(windows_outer_stroke_pen_width(2), 3);
        assert_eq!(windows_outer_stroke_pen_width(3), 5);
        assert_eq!(windows_outer_stroke_pen_width(4), 7);
        assert_eq!(windows_outer_stroke_pen_width(5), 9);
        assert_eq!(windows_outer_stroke_pen_width(6), 11);
    }

    #[test]
    fn select_banner_display_keeps_anchored_display_while_visible_and_uses_cursor_on_show() {
        assert_eq!(
            select_banner_display(
                false,
                || -> Option<&'static str> {
                    unreachable!("initial show must prefer cursor display before anchored fallback")
                },
                || Some("cursor-display"),
            ),
            Some("cursor-display")
        );
        assert_eq!(
            select_banner_display(
                true,
                || Some("anchored-display"),
                || -> Option<&'static str> {
                    unreachable!("visible banner must stay anchored to its current display")
                },
            ),
            Some("anchored-display")
        );
        assert_eq!(
            select_banner_display(false, || Some("anchored-fallback"), || None),
            Some("anchored-fallback")
        );
        assert_eq!(
            select_banner_display(true, || None, || Some("cursor-fallback")),
            Some("cursor-fallback")
        );
    }

    fn test_next_u64(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    #[test]
    fn border_progress_polyline_geometry_and_nan_safety_invariants() {
        // Non-finite and non-positive inputs never produce NaN/panic and return empty safely.
        for bad in [
            (0.0, 100.0, 12.0, 0.5),
            (-10.0, 100.0, 12.0, 0.5),
            (100.0, f64::NAN, 12.0, 0.5),
            (100.0, 100.0, 12.0, f64::NAN),
            (100.0, 100.0, 12.0, 0.0),
            (100.0, 100.0, 12.0, -0.5),
            (f64::INFINITY, 100.0, 12.0, 0.5),
            (f64::MAX, 100.0, 0.0, 1.0),
            (f64::MAX, 100.0, 0.0, 0.5),
        ] {
            assert!(border_progress_polyline(bad.0, bad.1, bad.2, bad.3).is_empty());
        }
        let nan_radius = border_progress_polyline(200.0, 80.0, f64::NAN, 0.5);
        assert!(nan_radius.len() >= 2);
        assert!(
            nan_radius
                .iter()
                .all(|&(x, y)| x.is_finite() && y.is_finite())
        );

        // Extreme valid inputs: circle (r == w/2 == h/2), negative/infinite radius -> r=0, remaining > 1.0 -> 1.0.
        let circle = border_progress_polyline(100.0, 100.0, 50.0, 1.0);
        assert!(circle.len() >= 2);
        assert!(
            circle
                .iter()
                .all(|&(x, y)| (0.0..=100.0).contains(&x) && (0.0..=100.0).contains(&y))
        );
        let zero_r = border_progress_polyline(200.0, 80.0, 0.0, 0.5);
        assert_eq!(border_progress_polyline(200.0, 80.0, -5.0, 0.5), zero_r);
        assert_eq!(
            border_progress_polyline(200.0, 80.0, f64::INFINITY, 0.5),
            zero_r
        );
        assert_eq!(
            border_progress_polyline(200.0, 80.0, 12.0, 1.5),
            border_progress_polyline(200.0, 80.0, 12.0, 1.0)
        );

        let mut seed = 0xB04D_E401_u64;
        for _ in 0..80 {
            let w = 40.0 + (test_next_u64(&mut seed) % 400) as f64;
            let h = 30.0 + (test_next_u64(&mut seed) % 200) as f64;
            let radius = (test_next_u64(&mut seed) % 300) as f64;
            let remaining = 0.01 + ((test_next_u64(&mut seed) % 100) as f64) / 100.0;

            let full = border_progress_polyline(w, h, radius, 1.0);
            let pts = border_progress_polyline(w, h, radius, remaining);
            assert!(pts.len() >= 2);
            for &(x, y) in &pts {
                assert!(x.is_finite() && y.is_finite());
                assert!((-1e-9..=w + 1e-9).contains(&x));
                assert!((-1e-9..=h + 1e-9).contains(&y));
            }
            if let Some(&(end_x, end_y)) = pts.last() {
                assert!((end_x - w / 2.0).abs() < 1e-6);
                assert!(end_y.abs() < 1e-6);
            }
            let full_len = polyline_length(&full);
            let part_len = polyline_length(&pts);
            let expected = full_len * remaining.clamp(0.0, 1.0);
            assert!((part_len - expected).abs() < 1e-3);
        }
    }

    #[test]
    fn cubic_bezier_and_progress_timeline_monotonic_invariants() {
        assert_eq!(cubic_bezier_y(0.22, 1.0, 0.36, 1.0, f64::NAN), 0.0);
        assert_eq!(cubic_bezier_y(0.22, 1.0, 0.36, 1.0, f64::NEG_INFINITY), 0.0);
        assert_eq!(cubic_bezier_y(0.22, 1.0, 0.36, 1.0, f64::INFINITY), 1.0);
        assert_eq!(cozy_ease_out_t(0.0), 0.0);
        assert_eq!(cozy_ease_out_t(1.0), 1.0);
        assert_eq!(cozy_ease_in_t(0.0), 0.0);
        assert_eq!(cozy_ease_in_t(1.0), 1.0);

        let mut prev_out = 0.0;
        let mut prev_in = 0.0;
        for step in 0..=100 {
            let t = f64::from(step) / 100.0;
            let y_out = cozy_ease_out_t(t);
            let y_in = cozy_ease_in_t(t);
            assert!((0.0..=1.0).contains(&y_out));
            assert!((0.0..=1.0).contains(&y_in));
            assert!(y_out >= prev_out - 1e-12);
            assert!(y_in >= prev_in - 1e-12);
            prev_out = y_out;
            prev_in = y_in;
        }

        let mut seed = 0xC002_DA7A_u64;
        for _ in 0..60 {
            let total = test_next_u64(&mut seed) % 120;
            let rem = test_next_u64(&mut seed) % 150;
            let cd = PreBreakCountdown {
                remaining_secs: rem,
                total_secs: total,
            };
            let r = cd.progress_ratio();
            assert!((0.0..=1.0).contains(&r));
            assert!((0..=100).contains(&cd.progress_percent()));

            let t0 = Instant::now();
            let tl = ProgressTimeline::start(t0, cd);
            let mut prev = tl.ratio_at(t0);
            for ms in [0, 50, 200, 1000, 5000, 200_000] {
                let cur = tl.ratio_at(t0 + std::time::Duration::from_millis(ms));
                assert!((0.0..=r + 1e-12).contains(&cur));
                assert!(cur <= prev + 1e-12);
                prev = cur;
            }
        }
    }

    #[test]
    fn macos_banner_origin_stays_clamped_inside_visible_frame() {
        let mut seed = 0xA997_E210_u64;
        for _ in 0..80 {
            let sx = ((test_next_u64(&mut seed) % 2000) as f64) - 500.0;
            let sy = ((test_next_u64(&mut seed) % 1000) as f64) - 200.0;
            let sw = 500.0 + (test_next_u64(&mut seed) % 2000) as f64;
            let sh = 300.0 + (test_next_u64(&mut seed) % 1200) as f64;
            let dock_left = (test_next_u64(&mut seed) % 160) as f64;
            let dock_right = (test_next_u64(&mut seed) % 160) as f64;
            let dock_bottom = (test_next_u64(&mut seed) % 120) as f64;
            let menubar_top = 24.0 + (test_next_u64(&mut seed) % 40) as f64;
            let screen = crate::tray::ScreenRect {
                x: sx,
                y: sy,
                width: sw,
                height: sh,
            };
            let visible = crate::tray::ScreenRect {
                x: sx + dock_left,
                y: sy + dock_bottom,
                width: (sw - dock_left - dock_right).max(420.0),
                height: (sh - dock_bottom - menubar_top).max(160.0),
            };
            let banner = (380.0, 96.0);
            let (ox, oy) = compute_macos_banner_origin(screen, visible, banner);
            assert!(ox >= visible.x + 16.0 - 1e-6);
            assert!(ox + banner.0 <= visible.x + visible.width - 16.0 + 1e-6);
            assert!(oy >= visible.y + 16.0 - 1e-6);
            assert!(oy + banner.1 <= visible.y + visible.height - 16.0 + 1e-6);
        }

        // Direct clamp boundary test: wide right dock forces left clamp; wide left dock forces right clamp.
        let screen = crate::tray::ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 800.0,
        };
        let right_dock_visible = crate::tray::ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 450.0,
            height: 750.0,
        };
        let (ox_right_dock, _) =
            compute_macos_banner_origin(screen, right_dock_visible, (380.0, 96.0));
        assert!((ox_right_dock - (450.0 - 380.0 - 16.0)).abs() < 1e-6);

        let left_dock_visible = crate::tray::ScreenRect {
            x: 400.0,
            y: 0.0,
            width: 600.0,
            height: 750.0,
        };
        let (ox_left_dock, _) =
            compute_macos_banner_origin(screen, left_dock_visible, (380.0, 96.0));
        assert!((ox_left_dock - (400.0 + 16.0)).abs() < 1e-6);
    }
}

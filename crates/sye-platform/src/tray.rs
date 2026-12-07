use std::fmt;
use std::sync::mpsc::Sender;

use sye_core::{BreakType, Locale, PlatformError, SchedulerState, TraySnapshot};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

include!(concat!(env!("OUT_DIR"), "/tray_icons.rs"));

const MENU_ID_STATUS: &str = "sye.status";
const MENU_ID_ENABLE: &str = "sye.enable";
const MENU_ID_DISABLE_30M: &str = "sye.disable.30m";
const MENU_ID_DISABLE_1H: &str = "sye.disable.1h";
const MENU_ID_DISABLE_2H: &str = "sye.disable.2h";
const MENU_ID_DISABLE_3H: &str = "sye.disable.3h";
const MENU_ID_DISABLE_FOREVER: &str = "sye.disable.forever";
const MENU_ID_TAKE_ANY: &str = "sye.take.any";
const MENU_ID_TAKE_SHORT: &str = "sye.take.short";
const MENU_ID_TAKE_LONG: &str = "sye.take.long";
const MENU_ID_SETTINGS: &str = "sye.settings";
#[cfg(not(feature = "msstore"))]
const MENU_ID_UPDATE: &str = "sye.update";
const MENU_ID_QUIT: &str = "sye.quit";
#[cfg(not(feature = "msstore"))]
const UPDATE_MENU_INDEX: usize = 6;

struct TrayMenuLabels {
    enable: &'static str,
    disable_submenu: &'static str,
    disable_items: [&'static str; 5],
    take_break_submenu: &'static str,
    take_break_items: [&'static str; 3],
    #[cfg(not(feature = "msstore"))]
    update_default: &'static str,
    settings: &'static str,
    quit: &'static str,
}

const fn menu_labels(locale: Locale) -> TrayMenuLabels {
    match locale {
        Locale::En => TrayMenuLabels {
            enable: "Enable Safe Your Eyes",
            disable_submenu: "Disable Safe Your Eyes",
            disable_items: [
                "For 30 minutes",
                "For 1 hour",
                "For 2 hours",
                "For 3 hours",
                "Until restart",
            ],
            take_break_submenu: "Take a break now",
            take_break_items: ["Any break", "Short break", "Long break"],
            #[cfg(not(feature = "msstore"))]
            update_default: "Update available",
            settings: "Settings",
            quit: "Quit",
        },
        Locale::Vi => TrayMenuLabels {
            enable: "Bật Safe Your Eyes",
            disable_submenu: "Tắt Safe Your Eyes",
            disable_items: [
                "Trong 30 phút",
                "Trong 1 giờ",
                "Trong 2 giờ",
                "Trong 3 giờ",
                "Đến khi khởi động lại",
            ],
            take_break_submenu: "Nghỉ ngay bây giờ",
            take_break_items: ["Nghỉ bất kỳ", "Nghỉ ngắn", "Nghỉ dài"],
            #[cfg(not(feature = "msstore"))]
            update_default: "Có bản cập nhật",
            settings: "Cài đặt",
            quit: "Thoát",
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayIconState {
    Enabled,
    Disabled,
    PreBreak,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    Enable,
    Disable {
        minutes: Option<u64>,
    },
    TakeBreak {
        kind: Option<BreakType>,
    },
    OpenSettings,
    #[cfg(not(feature = "msstore"))]
    UpdateApp,
    Reopen,
    Quit,
}

struct ActiveTray {
    #[cfg(target_os = "macos")]
    menu_timer: macos_menu_timer::MacMenuTimer,
    #[cfg(target_os = "macos")]
    hover_tooltip: macos_hover_tooltip::MacHoverTooltip,
    tray_icon: TrayIcon,
    #[cfg(not(feature = "msstore"))]
    menu: Menu,
    locale: Locale,
    icon_state: TrayIconState,
    last_snapshot: Option<TraySnapshot>,
    status_item: MenuItem,
    enable_item: MenuItem,
    disable_submenu: Submenu,
    disable_items: [MenuItem; 5],
    take_break_submenu: Submenu,
    take_break_items: [MenuItem; 3],
    #[cfg(not(feature = "msstore"))]
    update_item: MenuItem,
    #[cfg(not(feature = "msstore"))]
    update_item_visible: bool,
    #[cfg(not(feature = "msstore"))]
    available_update: Option<String>,
    #[cfg(not(feature = "msstore"))]
    updating: bool,
    settings_item: MenuItem,
    quit_item: MenuItem,
}

pub struct TrayHandle {
    active: ActiveTray,
}

impl fmt::Debug for TrayHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrayHandle").finish_non_exhaustive()
    }
}

impl TrayHandle {
    pub fn try_new_with_locale(
        initial: &TraySnapshot,
        locale: Locale,
        tx: Sender<TrayEvent>,
    ) -> Result<Self, PlatformError> {
        #[cfg(target_os = "macos")]
        if std::thread::current().name() != Some("main") {
            return Err(PlatformError::Unavailable(
                "macOS system tray must be initialized on the main thread".to_owned(),
            ));
        }

        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Self::try_new_inner(initial, locale, tx)
        }))
        .map_err(|_| PlatformError::Unavailable("system tray initialization panicked".to_owned()))?
    }

    fn try_new_inner(
        initial: &TraySnapshot,
        locale: Locale,
        tx: Sender<TrayEvent>,
    ) -> Result<Self, PlatformError> {
        let labels = menu_labels(locale);
        let status_item = MenuItem::with_id(
            MENU_ID_STATUS,
            format_status_label_localized(initial, locale),
            false,
            None,
        );
        let enable_item = MenuItem::with_id(MENU_ID_ENABLE, labels.enable, true, None);

        let disable_30m =
            MenuItem::with_id(MENU_ID_DISABLE_30M, labels.disable_items[0], true, None);
        let disable_1h = MenuItem::with_id(MENU_ID_DISABLE_1H, labels.disable_items[1], true, None);
        let disable_2h = MenuItem::with_id(MENU_ID_DISABLE_2H, labels.disable_items[2], true, None);
        let disable_3h = MenuItem::with_id(MENU_ID_DISABLE_3H, labels.disable_items[3], true, None);
        let disable_forever =
            MenuItem::with_id(MENU_ID_DISABLE_FOREVER, labels.disable_items[4], true, None);
        let disable_submenu = Submenu::with_items(
            labels.disable_submenu,
            true,
            &[
                &disable_30m,
                &disable_1h,
                &disable_2h,
                &disable_3h,
                &disable_forever,
            ],
        )
        .map_err(|err| PlatformError::Unavailable(err.to_string()))?;

        let take_any = MenuItem::with_id(MENU_ID_TAKE_ANY, labels.take_break_items[0], true, None);
        let take_short =
            MenuItem::with_id(MENU_ID_TAKE_SHORT, labels.take_break_items[1], true, None);
        let take_long =
            MenuItem::with_id(MENU_ID_TAKE_LONG, labels.take_break_items[2], true, None);
        let take_break_submenu = Submenu::with_items(
            labels.take_break_submenu,
            true,
            &[&take_any, &take_short, &take_long],
        )
        .map_err(|err| PlatformError::Unavailable(err.to_string()))?;

        #[cfg(not(feature = "msstore"))]
        let update_item = MenuItem::with_id(MENU_ID_UPDATE, labels.update_default, true, None);
        let settings_item = MenuItem::with_id(MENU_ID_SETTINGS, labels.settings, true, None);
        let quit_item = MenuItem::with_id(MENU_ID_QUIT, labels.quit, true, None);

        let sep1 = PredefinedMenuItem::separator();
        let sep2 = PredefinedMenuItem::separator();

        let menu = Menu::with_items(&[
            &status_item,
            &sep1,
            &enable_item,
            &disable_submenu,
            &take_break_submenu,
            &sep2,
            &settings_item,
            &quit_item,
        ])
        .map_err(|err| PlatformError::Unavailable(err.to_string()))?;

        let icon_state = icon_state_for_snapshot(initial);
        let icon = build_tray_icon(icon_state)?;

        #[cfg(not(feature = "msstore"))]
        let builder = TrayIconBuilder::new().with_menu(Box::new(menu.clone()));
        #[cfg(feature = "msstore")]
        let builder = TrayIconBuilder::new().with_menu(Box::new(menu));
        let builder = match tray_tooltip_localized(initial, locale) {
            Some(tooltip) => builder.with_tooltip(tooltip),
            None => builder,
        };
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon);

        let tray_icon = builder
            .build()
            .map_err(|err| PlatformError::Unavailable(err.to_string()))?;

        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if let Some(tray_event) = map_menu_id_to_event(event.id.as_ref()) {
                let _ = tx.send(tray_event);
            }
        }));

        #[cfg(target_os = "macos")]
        let hover_tooltip = macos_hover_tooltip::MacHoverTooltip::new();
        #[cfg(target_os = "macos")]
        let menu_timer = macos_menu_timer::MacMenuTimer::new(
            initial,
            locale,
            status_item.clone(),
            hover_tooltip.shared_panel(),
        );

        let mut handle = Self {
            active: ActiveTray {
                #[cfg(target_os = "macos")]
                menu_timer,
                #[cfg(target_os = "macos")]
                hover_tooltip,
                tray_icon,
                #[cfg(not(feature = "msstore"))]
                menu,
                locale,
                icon_state,
                last_snapshot: None,
                status_item,
                enable_item,
                disable_submenu,
                disable_items: [
                    disable_30m,
                    disable_1h,
                    disable_2h,
                    disable_3h,
                    disable_forever,
                ],
                take_break_submenu,
                take_break_items: [take_any, take_short, take_long],
                #[cfg(not(feature = "msstore"))]
                update_item,
                #[cfg(not(feature = "msstore"))]
                update_item_visible: false,
                #[cfg(not(feature = "msstore"))]
                available_update: None,
                #[cfg(not(feature = "msstore"))]
                updating: false,
                settings_item,
                quit_item,
            },
        };
        handle.update(initial)?;
        Ok(handle)
    }

    pub fn set_locale(&mut self, locale: Locale) {
        let active = &mut self.active;
        if active.locale == locale {
            return;
        }
        active.locale = locale;

        let labels = menu_labels(locale);
        active.enable_item.set_text(labels.enable);
        active.disable_submenu.set_text(labels.disable_submenu);
        for (item, text) in active.disable_items.iter().zip(labels.disable_items) {
            item.set_text(text);
        }
        active
            .take_break_submenu
            .set_text(labels.take_break_submenu);
        for (item, text) in active.take_break_items.iter().zip(labels.take_break_items) {
            item.set_text(text);
        }
        active.settings_item.set_text(labels.settings);
        active.quit_item.set_text(labels.quit);

        #[cfg(not(feature = "msstore"))]
        if let Some(ver) = active.available_update.as_deref() {
            active
                .update_item
                .set_text(format_update_menu_label_localized(
                    ver,
                    active.updating,
                    locale,
                ));
        } else {
            active.update_item.set_text(labels.update_default);
        }

        if let Some(snapshot) = active.last_snapshot {
            let status_label = format_status_label_localized(&snapshot, locale);
            #[cfg(target_os = "macos")]
            active.menu_timer.update(&snapshot, locale, &status_label);
            active.status_item.set_text(status_label);
            if let Some(tooltip) = tray_tooltip_localized(&snapshot, locale) {
                let _ = active.tray_icon.set_tooltip(Some(tooltip));
            }
        }
    }

    #[cfg(not(feature = "msstore"))]
    pub fn set_available_update(&mut self, version: Option<&str>, updating: bool) {
        let active = &mut self.active;
        let next_version = version.map(str::to_owned);
        if active.available_update == next_version && active.updating == updating {
            return;
        }
        active.available_update = next_version;
        active.updating = updating;

        let can_update = active
            .last_snapshot
            .as_ref()
            .map_or(!active.updating, |snap| {
                can_enable_update_item(snap, active.updating)
            });

        if let Some(ver) = active.available_update.as_deref() {
            active
                .update_item
                .set_text(format_update_menu_label_localized(
                    ver,
                    active.updating,
                    active.locale,
                ));
            active.update_item.set_enabled(can_update);
            if !active.update_item_visible
                && active
                    .menu
                    .insert(&active.update_item, UPDATE_MENU_INDEX)
                    .is_ok()
            {
                active.update_item_visible = true;
            }
        } else if active.update_item_visible && active.menu.remove(&active.update_item).is_ok() {
            active.update_item_visible = false;
        }
    }

    pub fn update(&mut self, snapshot: &TraySnapshot) -> Result<(), PlatformError> {
        let active = &mut self.active;
        let locale = active.locale;
        #[cfg(target_os = "macos")]
        active
            .hover_tooltip
            .poll(&active.tray_icon, snapshot, locale);
        if !should_apply_snapshot(&mut active.last_snapshot, snapshot) {
            return Ok(());
        }

        let status_label = format_status_label_localized(snapshot, locale);
        #[cfg(target_os = "macos")]
        active.menu_timer.update(snapshot, locale, &status_label);
        active.status_item.set_text(status_label);

        let unlocked = !snapshot.menu_locked;
        let can_enable = !snapshot.enabled && snapshot.has_breaks && unlocked;
        let can_disable = snapshot.enabled && unlocked;
        let can_take_break =
            snapshot.state == SchedulerState::Waiting && snapshot.has_breaks && unlocked;

        active.enable_item.set_enabled(can_enable);
        active.disable_submenu.set_enabled(can_disable);
        for item in &active.disable_items {
            item.set_enabled(can_disable);
        }
        active.take_break_submenu.set_enabled(can_take_break);
        for item in &active.take_break_items {
            item.set_enabled(can_take_break);
        }
        #[cfg(not(feature = "msstore"))]
        active
            .update_item
            .set_enabled(can_enable_update_item(snapshot, active.updating));
        active
            .settings_item
            .set_enabled(can_enable_settings_item(snapshot));
        active.quit_item.set_enabled(unlocked);

        if let Some(tooltip) = tray_tooltip_localized(snapshot, locale) {
            let _ = active.tray_icon.set_tooltip(Some(tooltip));
        }

        let next_icon_state = icon_state_for_snapshot(snapshot);
        if next_icon_state != active.icon_state {
            let icon = build_tray_icon(next_icon_state)?;
            #[cfg(target_os = "macos")]
            let updated = active.tray_icon.set_icon_templated(Some(icon)).is_ok();
            #[cfg(not(target_os = "macos"))]
            let updated = active.tray_icon.set_icon(Some(icon)).is_ok();
            if updated {
                active.icon_state = next_icon_state;
            }
        }

        Ok(())
    }
}

const fn can_enable_settings_item(snapshot: &TraySnapshot) -> bool {
    !snapshot.menu_locked && !matches!(snapshot.state, SchedulerState::Break | SchedulerState::Quit)
}

#[cfg(not(feature = "msstore"))]
const fn can_enable_update_item(snapshot: &TraySnapshot, updating: bool) -> bool {
    !updating
        && !snapshot.menu_locked
        && !matches!(
            snapshot.state,
            SchedulerState::PreBreak | SchedulerState::Break | SchedulerState::Quit
        )
}

pub(crate) fn should_apply_snapshot(
    last_snapshot: &mut Option<TraySnapshot>,
    next: &TraySnapshot,
) -> bool {
    if last_snapshot.as_ref() == Some(next) {
        return false;
    }
    *last_snapshot = Some(*next);
    true
}

#[cfg(any(target_os = "macos", test))]
#[must_use]
pub(crate) fn advance_snapshot_countdown(
    snapshot: &TraySnapshot,
    elapsed_secs: u64,
) -> TraySnapshot {
    let mut live = *snapshot;
    if live.enabled
        && matches!(
            live.state,
            SchedulerState::Waiting | SchedulerState::PreBreak
        )
    {
        live.seconds_until_next_break = live.seconds_until_next_break.saturating_sub(elapsed_secs);
    }
    live
}

#[cfg(any(target_os = "macos", test))]
pub(crate) const MACOS_TOOLTIP_DELAY: std::time::Duration = std::time::Duration::from_millis(500);

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScreenRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[cfg(any(target_os = "macos", test))]
impl ScreenRect {
    #[must_use]
    pub(crate) fn contains(self, point: (f64, f64)) -> bool {
        self.width > 0.0
            && self.height > 0.0
            && point.0 >= self.x
            && point.0 <= self.x + self.width
            && point.1 >= self.y
            && point.1 <= self.y + self.height
    }

    #[must_use]
    pub(crate) fn intersects(self, other: Self) -> bool {
        self.width > 0.0
            && self.height > 0.0
            && other.width > 0.0
            && other.height > 0.0
            && self.x < other.x + other.width
            && self.x + self.width > other.x
            && self.y < other.y + other.height
            && self.y + self.height > other.y
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Default)]
pub(crate) struct HoverGate {
    hovered_since: Option<std::time::Instant>,
}

#[cfg(any(target_os = "macos", test))]
impl HoverGate {
    #[must_use]
    pub(crate) fn evaluate(&mut self, hovered: bool, now: std::time::Instant) -> bool {
        if !hovered {
            self.hovered_since = None;
            return false;
        }
        let since = *self.hovered_since.get_or_insert(now);
        now.saturating_duration_since(since) >= MACOS_TOOLTIP_DELAY
    }
}

#[cfg(any(target_os = "macos", test))]
#[must_use]
pub(crate) fn is_status_item_hovered(
    cursor: (f64, f64),
    icon_frame: Option<ScreenRect>,
    screen_frame: Option<ScreenRect>,
    mouse_buttons_pressed: bool,
) -> bool {
    if mouse_buttons_pressed {
        return false;
    }
    let Some(icon) = icon_frame else {
        return false;
    };
    if !icon.contains(cursor) {
        return false;
    }
    screen_frame.is_none_or(|screen| icon.intersects(screen))
}

#[cfg(any(target_os = "macos", test))]
#[must_use]
pub(crate) fn compute_macos_tooltip_origin(
    icon_frame: ScreenRect,
    screen_frame: Option<ScreenRect>,
    tooltip_size: (f64, f64),
) -> (f64, f64) {
    const SCREEN_MARGIN: f64 = 6.0;
    const VERTICAL_GAP: f64 = 6.0;

    let mut x = (icon_frame.x + (icon_frame.width - tooltip_size.0) * 0.5).round();
    let mut y = (icon_frame.y - tooltip_size.1 - VERTICAL_GAP).round();
    if let Some(screen) = screen_frame {
        let min_x = screen.x + SCREEN_MARGIN;
        let max_x = (screen.x + screen.width - tooltip_size.0 - SCREEN_MARGIN).max(min_x);
        x = x.clamp(min_x, max_x);
        y = y.max(screen.y + SCREEN_MARGIN);
    }
    (x, y)
}

#[cfg(target_os = "macos")]
pub(crate) use macos_hover_tooltip::ns_rect_to_screen_rect;

#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "Borderless non-activating AppKit tooltip window and NSMenu tracking observer"
)]
mod macos_hover_tooltip {
    use std::cell::{Cell, RefCell};
    use std::ptr::NonNull;
    use std::rc::Rc;
    use std::time::Instant;

    use block2::RcBlock;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::ProtocolObject;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSBackingStoreType, NSColor, NSEvent, NSFont, NSFontWeightRegular,
        NSMenuDidBeginTrackingNotification, NSStatusWindowLevel, NSTextField,
        NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
        NSVisualEffectView, NSWindow, NSWindowAnimationBehavior, NSWindowCollectionBehavior,
        NSWindowStyleMask,
    };
    use objc2_foundation::{
        NSNotification, NSNotificationCenter, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
    };
    use sye_core::{Locale, SchedulerState, TraySnapshot};
    use tray_icon::TrayIcon;

    use super::{
        HoverGate, ScreenRect, compute_macos_tooltip_origin, format_tooltip_localized,
        is_status_item_hovered,
    };

    const PAD_X: f64 = 8.0;
    const PAD_Y: f64 = 4.0;
    const CORNER_RADIUS: f64 = 6.0;

    pub(super) struct TooltipWindow {
        window: Retained<NSWindow>,
        effect_view: Retained<NSVisualEffectView>,
        label: Retained<NSTextField>,
        last_text: String,
    }

    impl TooltipWindow {
        fn new(mtm: MainThreadMarker) -> Self {
            let initial_rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(10.0, 10.0));
            // SAFETY: `mtm` guarantees main-thread execution; `initial_rect` is finite and
            // `NSBackingStoreType::Buffered` is AppKit's standard window backing store.
            let window = unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer(
                    NSWindow::alloc(mtm),
                    initial_rect,
                    NSWindowStyleMask::Borderless,
                    NSBackingStoreType::Buffered,
                    false,
                )
            };
            // SAFETY: `TooltipWindow` owns `window` via `Retained<NSWindow>` and hides it with
            // `orderOut` on drop, so AppKit must not auto-release it on close.
            unsafe {
                window.setReleasedWhenClosed(false);
            }
            window.setOpaque(false);
            window.setBackgroundColor(Some(&NSColor::clearColor()));
            window.setHasShadow(true);
            window.setIgnoresMouseEvents(true);
            window.setAnimationBehavior(NSWindowAnimationBehavior::None);
            window.setLevel(NSStatusWindowLevel + 1);
            window.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::Stationary
                    | NSWindowCollectionBehavior::IgnoresCycle
                    | NSWindowCollectionBehavior::FullScreenAuxiliary,
            );

            let effect_view =
                NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), initial_rect);
            effect_view.setMaterial(NSVisualEffectMaterial::ToolTip);
            effect_view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            effect_view.setState(NSVisualEffectState::Active);
            effect_view.setWantsLayer(true);
            if let Some(layer) = effect_view.layer() {
                layer.setCornerRadius(CORNER_RADIUS);
                layer.setMasksToBounds(true);
            }

            let tip_size = NSFont::toolTipsFontOfSize(0.0).pointSize();
            // SAFETY: `NSFontWeightRegular` is an immutable AppKit constant.
            let tip_font = NSFont::monospacedDigitSystemFontOfSize_weight(tip_size, unsafe {
                NSFontWeightRegular
            });
            let label = NSTextField::labelWithString(&NSString::new(), mtm);
            label.setFont(Some(&tip_font));
            label.setTextColor(Some(&NSColor::labelColor()));
            effect_view.addSubview(&label);
            window.setContentView(Some(&effect_view));

            Self {
                window,
                effect_view,
                label,
                last_text: String::new(),
            }
        }

        fn show_at(
            &mut self,
            text: &str,
            icon_frame: ScreenRect,
            screen_frame: Option<ScreenRect>,
        ) {
            let text_changed = self.last_text != text;
            if text_changed {
                self.last_text.clear();
                self.last_text.push_str(text);
                self.label.setStringValue(&NSString::from_str(text));
                self.label.sizeToFit();
            }
            let label_size = self.label.frame().size;
            let win_size = NSSize::new(
                label_size.width.ceil() + PAD_X * 2.0,
                label_size.height.ceil() + PAD_Y * 2.0,
            );
            let was_visible = self.window.isVisible();
            let prev_frame = self.window.frame();
            let prev_size = prev_frame.size;
            let size_changed = (prev_size.width - win_size.width).abs() > 0.5
                || (prev_size.height - win_size.height).abs() > 0.5;
            if !was_visible || size_changed {
                self.effect_view
                    .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), win_size));
                self.label.setFrameOrigin(NSPoint::new(PAD_X, PAD_Y));
            }
            let (ox, oy) = compute_macos_tooltip_origin(
                icon_frame,
                screen_frame,
                (win_size.width, win_size.height),
            );
            let origin_changed =
                (prev_frame.origin.x - ox).abs() > 0.5 || (prev_frame.origin.y - oy).abs() > 0.5;
            if !was_visible || size_changed || origin_changed {
                self.window
                    .setFrame_display(NSRect::new(NSPoint::new(ox, oy), win_size), was_visible);
            }
            if size_changed && was_visible {
                self.window.invalidateShadow();
            }
            if !was_visible {
                self.window.orderFrontRegardless();
            }
        }
    }

    impl Drop for TooltipWindow {
        fn drop(&mut self) {
            self.window.orderOut(None);
        }
    }

    pub(super) type SharedTooltipPanel = Rc<RefCell<Option<TooltipWindow>>>;

    pub(super) struct MacHoverTooltip {
        panel: SharedTooltipPanel,
        gate: HoverGate,
        menu_opened: Rc<Cell<bool>>,
        menu_observer: Retained<ProtocolObject<dyn NSObjectProtocol>>,
    }

    impl MacHoverTooltip {
        pub(super) fn new() -> Self {
            let panel: SharedTooltipPanel = Rc::new(RefCell::new(None));
            let menu_panel = Rc::clone(&panel);
            let menu_opened = Rc::new(Cell::new(false));
            let menu_opened_flag = Rc::clone(&menu_opened);
            let menu_observer = autoreleasepool(|_| {
                let block = RcBlock::new(move |_note: NonNull<NSNotification>| {
                    menu_opened_flag.set(true);
                    if let Ok(mut guard) = menu_panel.try_borrow_mut() {
                        let _ = guard.take();
                    }
                });
                let center = NSNotificationCenter::defaultCenter();
                // SAFETY: `NSMenuDidBeginTrackingNotification` is an immutable AppKit notification
                // posted on the main thread; the returned token is unregistered in `Drop`.
                unsafe {
                    center.addObserverForName_object_queue_usingBlock(
                        Some(NSMenuDidBeginTrackingNotification),
                        None,
                        None,
                        &block,
                    )
                }
            });
            Self {
                panel,
                gate: HoverGate::default(),
                menu_opened,
                menu_observer,
            }
        }

        pub(super) fn shared_panel(&self) -> SharedTooltipPanel {
            Rc::clone(&self.panel)
        }

        pub(super) fn poll(
            &mut self,
            tray_icon: &TrayIcon,
            snapshot: &TraySnapshot,
            locale: Locale,
        ) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            if self.menu_opened.replace(false) {
                self.gate = HoverGate::default();
            }
            autoreleasepool(|_| {
                let (icon_frame, screen_frame) = status_item_frames(tray_icon, mtm);
                let cursor = NSEvent::mouseLocation();
                let pressed = NSEvent::pressedMouseButtons() != 0;
                let hovered = snapshot.state != SchedulerState::Break
                    && is_status_item_hovered(
                        (cursor.x, cursor.y),
                        icon_frame,
                        screen_frame,
                        pressed,
                    );
                if !self.gate.evaluate(hovered, Instant::now()) {
                    if let Ok(mut guard) = self.panel.try_borrow_mut() {
                        let _ = guard.take();
                    }
                    return;
                }
                let Some(icon) = icon_frame else {
                    return;
                };
                if let Ok(mut guard) = self.panel.try_borrow_mut() {
                    let tooltip = format_tooltip_localized(snapshot, locale);
                    let win = guard.get_or_insert_with(|| TooltipWindow::new(mtm));
                    win.show_at(&tooltip, icon, screen_frame);
                }
            });
        }
    }

    impl Drop for MacHoverTooltip {
        fn drop(&mut self) {
            let center = NSNotificationCenter::defaultCenter();
            // SAFETY: `self.menu_observer` was registered on `defaultCenter` in `Self::new`.
            unsafe {
                center.removeObserver(self.menu_observer.as_ref());
            }
            if let Ok(mut guard) = self.panel.try_borrow_mut() {
                let _ = guard.take();
            }
        }
    }

    pub(crate) fn ns_rect_to_screen_rect(rect: NSRect) -> ScreenRect {
        ScreenRect {
            x: rect.origin.x,
            y: rect.origin.y,
            width: rect.size.width,
            height: rect.size.height,
        }
    }

    fn status_item_frames(
        tray_icon: &TrayIcon,
        mtm: MainThreadMarker,
    ) -> (Option<ScreenRect>, Option<ScreenRect>) {
        let Some(status_item) = tray_icon.ns_status_item() else {
            return (None, None);
        };
        let Some(button) = status_item.button(mtm) else {
            return (None, None);
        };
        let Some(window) = button.window() else {
            return (None, None);
        };
        if !window.isVisible() {
            return (None, None);
        }
        let icon = ns_rect_to_screen_rect(window.frame());
        let screen = window.screen().map(|s| ns_rect_to_screen_rect(s.frame()));
        (Some(icon), screen)
    }
}

#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "NSTimer block scheduling in AppKit NSEventTrackingRunLoopMode"
)]
mod macos_menu_timer {
    use std::cell::RefCell;
    use std::ptr::NonNull;
    use std::rc::Rc;
    use std::time::Instant;

    use block2::RcBlock;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2_app_kit::NSEventTrackingRunLoopMode;
    use objc2_foundation::{NSRunLoop, NSTimer};
    use sye_core::{Locale, TraySnapshot};
    use tray_icon::menu::MenuItem;

    use super::macos_hover_tooltip::SharedTooltipPanel;
    use super::{advance_snapshot_countdown, format_status_label_localized};

    struct MacMenuLiveState {
        snapshot: TraySnapshot,
        locale: Locale,
        updated_at: Instant,
        last_label: String,
        status_item: MenuItem,
    }

    pub(super) struct MacMenuTimer {
        state: Rc<RefCell<MacMenuLiveState>>,
        timer: Retained<NSTimer>,
    }

    impl MacMenuTimer {
        pub(super) fn new(
            initial: &TraySnapshot,
            locale: Locale,
            status_item: MenuItem,
            tooltip_panel: SharedTooltipPanel,
        ) -> Self {
            let state = Rc::new(RefCell::new(MacMenuLiveState {
                snapshot: *initial,
                locale,
                updated_at: Instant::now(),
                last_label: format_status_label_localized(initial, locale),
                status_item,
            }));
            let timer_state = Rc::clone(&state);
            let timer = autoreleasepool(|_| {
                let block = RcBlock::new(move |_timer: NonNull<NSTimer>| {
                    if let Ok(mut panel) = tooltip_panel.try_borrow_mut() {
                        let _ = panel.take();
                    }
                    let Ok(mut guard) = timer_state.try_borrow_mut() else {
                        return;
                    };
                    let elapsed_secs = guard.updated_at.elapsed().as_secs();
                    let live = advance_snapshot_countdown(&guard.snapshot, elapsed_secs);
                    let label = format_status_label_localized(&live, guard.locale);
                    if label != guard.last_label {
                        guard.last_label.clone_from(&label);
                        let item = guard.status_item.clone();
                        drop(guard);
                        item.set_text(label);
                    }
                });
                // SAFETY: `TrayHandle::try_new` enforces main-thread creation on macOS, and the
                // timer is scheduled exclusively on `NSRunLoop::mainRunLoop()`, so `block` only
                // executes on the main thread.
                let timer =
                    unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.25, true, &block) };
                // SAFETY: `NSEventTrackingRunLoopMode` is an immutable AppKit constant.
                unsafe {
                    let mode = NSEventTrackingRunLoopMode;
                    NSRunLoop::mainRunLoop().addTimer_forMode(&timer, mode);
                }
                timer
            });
            Self { state, timer }
        }

        pub(super) fn update(&self, snapshot: &TraySnapshot, locale: Locale, label: &str) {
            if let Ok(mut guard) = self.state.try_borrow_mut() {
                guard.snapshot = *snapshot;
                guard.locale = locale;
                guard.updated_at = Instant::now();
                guard.last_label.clear();
                guard.last_label.push_str(label);
            }
        }
    }

    impl Drop for MacMenuTimer {
        fn drop(&mut self) {
            self.timer.invalidate();
        }
    }
}

#[must_use]
pub const fn icon_state_for_snapshot(snapshot: &TraySnapshot) -> TrayIconState {
    if !snapshot.enabled {
        TrayIconState::Disabled
    } else if matches!(
        snapshot.state,
        SchedulerState::PreBreak | SchedulerState::Break
    ) {
        TrayIconState::PreBreak
    } else {
        TrayIconState::Enabled
    }
}

#[must_use]
pub fn map_menu_id_to_event(id: &str) -> Option<TrayEvent> {
    match id {
        MENU_ID_ENABLE => Some(TrayEvent::Enable),
        MENU_ID_DISABLE_30M => Some(TrayEvent::Disable { minutes: Some(30) }),
        MENU_ID_DISABLE_1H => Some(TrayEvent::Disable { minutes: Some(60) }),
        MENU_ID_DISABLE_2H => Some(TrayEvent::Disable { minutes: Some(120) }),
        MENU_ID_DISABLE_3H => Some(TrayEvent::Disable { minutes: Some(180) }),
        MENU_ID_DISABLE_FOREVER => Some(TrayEvent::Disable { minutes: None }),
        MENU_ID_TAKE_ANY => Some(TrayEvent::TakeBreak { kind: None }),
        MENU_ID_TAKE_SHORT => Some(TrayEvent::TakeBreak {
            kind: Some(BreakType::Short),
        }),
        MENU_ID_TAKE_LONG => Some(TrayEvent::TakeBreak {
            kind: Some(BreakType::Long),
        }),
        MENU_ID_SETTINGS => Some(TrayEvent::OpenSettings),
        #[cfg(not(feature = "msstore"))]
        MENU_ID_UPDATE => Some(TrayEvent::UpdateApp),
        MENU_ID_QUIT => Some(TrayEvent::Quit),
        _ => None,
    }
}

#[cfg(not(feature = "msstore"))]
#[must_use]
pub fn format_update_menu_label_localized(version: &str, updating: bool, locale: Locale) -> String {
    let clean = version.trim().trim_start_matches('v');
    match (locale, updating) {
        (Locale::En, true) => format!("Updating to v{clean}..."),
        (Locale::En, false) => format!("Update available (v{clean})"),
        (Locale::Vi, true) => format!("Đang cập nhật lên v{clean}..."),
        (Locale::Vi, false) => format!("Có bản cập nhật (v{clean})"),
    }
}

#[must_use]
pub fn format_status_label_localized(snapshot: &TraySnapshot, locale: Locale) -> String {
    if !snapshot.has_breaks {
        return match locale {
            Locale::En => "No breaks configured".to_owned(),
            Locale::Vi => "Chưa cấu hình lịch nghỉ".to_owned(),
        };
    }
    match (snapshot.enabled, snapshot.state) {
        (false, _) | (true, SchedulerState::Stopped) => {
            match (locale, snapshot.disabled_until_unix_secs) {
                (Locale::En, Some(_)) => "Disabled (timed)".to_owned(),
                (Locale::En, None) => "Disabled until restart".to_owned(),
                (Locale::Vi, Some(_)) => "Đang tạm tắt (có hẹn giờ)".to_owned(),
                (Locale::Vi, None) => "Tắt đến khi khởi động lại".to_owned(),
            }
        }
        (true, SchedulerState::Waiting) => {
            let mins = snapshot.seconds_until_next_break / 60;
            let secs = snapshot.seconds_until_next_break % 60;
            match locale {
                Locale::En => {
                    let kind = match snapshot.next_break_type {
                        Some(BreakType::Short) => "short break",
                        Some(BreakType::Long) => "long break",
                        None => "break",
                    };
                    format!("Next {kind} in {mins:02}:{secs:02}")
                }
                Locale::Vi => {
                    let kind = match snapshot.next_break_type {
                        Some(BreakType::Short) => "Nghỉ ngắn",
                        Some(BreakType::Long) => "Nghỉ dài",
                        None => "Lần nghỉ tới",
                    };
                    format!("{kind} sau {mins:02}:{secs:02}")
                }
            }
        }
        (true, SchedulerState::PreBreak) => {
            let mins = snapshot.seconds_until_next_break / 60;
            let secs = snapshot.seconds_until_next_break % 60;
            match locale {
                Locale::En => format!("Break starting in {mins:02}:{secs:02}"),
                Locale::Vi => format!("Sắp nghỉ sau {mins:02}:{secs:02}"),
            }
        }
        (true, SchedulerState::Break) => match locale {
            Locale::En => "Break in progress".to_owned(),
            Locale::Vi => "Đang trong giờ nghỉ".to_owned(),
        },
        (true, SchedulerState::Resting) => match locale {
            Locale::En => "Paused (idle/resting)".to_owned(),
            Locale::Vi => "Tạm dừng (đang nghỉ)".to_owned(),
        },
        (true, SchedulerState::Start) => match locale {
            Locale::En => "Initializing".to_owned(),
            Locale::Vi => "Đang khởi tạo".to_owned(),
        },
        (true, SchedulerState::Quit) => match locale {
            Locale::En => "Quitting...".to_owned(),
            Locale::Vi => "Đang thoát...".to_owned(),
        },
    }
}

#[must_use]
pub fn format_tooltip_localized(snapshot: &TraySnapshot, locale: Locale) -> String {
    format!(
        "Safe Your Eyes — {}",
        format_status_label_localized(snapshot, locale)
    )
}

#[must_use]
pub fn tray_tooltip_localized(snapshot: &TraySnapshot, locale: Locale) -> Option<String> {
    tray_tooltip_for_platform_localized(snapshot, cfg!(target_os = "macos"), locale)
}

#[must_use]
pub fn tray_tooltip_for_platform_localized(
    snapshot: &TraySnapshot,
    is_macos: bool,
    locale: Locale,
) -> Option<String> {
    (!is_macos).then(|| format_tooltip_localized(snapshot, locale))
}

fn build_tray_icon(state: TrayIconState) -> Result<Icon, PlatformError> {
    let (rgba, width, height) = render_eye_icon_rgba(state);
    Icon::from_rgba(rgba, width, height).map_err(|err| PlatformError::Io(err.to_string()))
}

#[must_use]
pub fn render_eye_icon_rgba(state: TrayIconState) -> (Vec<u8>, u32, u32) {
    render_tray_icon_rgba(state, cfg!(target_os = "macos"))
}

#[must_use]
pub fn render_tray_icon_rgba(state: TrayIconState, template: bool) -> (Vec<u8>, u32, u32) {
    let encoded = match (template, state) {
        (false, TrayIconState::Enabled) => COLOR_ENABLED_RLE,
        (false, TrayIconState::PreBreak) => COLOR_PRE_BREAK_RLE,
        (false, TrayIconState::Disabled) => COLOR_DISABLED_RLE,
        (true, TrayIconState::Enabled) => TEMPLATE_ENABLED_RLE,
        (true, TrayIconState::PreBreak) => TEMPLATE_PRE_BREAK_RLE,
        (true, TrayIconState::Disabled) => TEMPLATE_DISABLED_RLE,
    };
    (
        sye_core::decode_rle_rgba(encoded, ICON_RGBA_LEN),
        ICON_SIZE,
        ICON_SIZE,
    )
}

const ICON_RGBA_LEN: usize = (ICON_SIZE as usize) * (ICON_SIZE as usize) * 4;

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn sample_snapshot(state: SchedulerState, enabled: bool) -> TraySnapshot {
        TraySnapshot {
            state,
            enabled,
            has_breaks: true,
            menu_locked: false,
            next_break_type: Some(BreakType::Short),
            seconds_until_next_break: 890,
            disabled_until_unix_secs: None,
        }
    }

    #[test]
    fn eye_icons_are_valid_rgba_and_visually_distinct() -> Result<(), Box<dyn std::error::Error>> {
        let expected_bytes = (ICON_SIZE * ICON_SIZE * 4) as usize;
        for template in [false, true] {
            let (enabled, w1, h1) = render_tray_icon_rgba(TrayIconState::Enabled, template);
            let (disabled, w2, h2) = render_tray_icon_rgba(TrayIconState::Disabled, template);
            let (pre_break, w3, h3) = render_tray_icon_rgba(TrayIconState::PreBreak, template);

            assert_eq!((w1, h1), (ICON_SIZE, ICON_SIZE));
            assert_eq!((w2, h2), (ICON_SIZE, ICON_SIZE));
            assert_eq!((w3, h3), (ICON_SIZE, ICON_SIZE));
            assert_eq!(enabled.len(), expected_bytes);
            assert_eq!(disabled.len(), expected_bytes);
            assert_eq!(pre_break.len(), expected_bytes);

            assert_ne!(enabled, disabled);
            assert_ne!(enabled, pre_break);
            assert_ne!(disabled, pre_break);

            if template {
                for rgba in [&enabled, &disabled, &pre_break] {
                    let pixels = rgba.as_chunks::<4>().0;
                    assert!(
                        pixels
                            .iter()
                            .all(|&[r, g, b, _]| r == 0 && g == 0 && b == 0),
                        "macOS template tray icons must encode shape in alpha with RGB=(0,0,0)"
                    );
                    assert!(
                        pixels.iter().any(|&[_, _, _, a]| a > 0),
                        "template tray icon must contain visible pixels"
                    );
                }
            }

            Icon::from_rgba(enabled, w1, h1)?;
            Icon::from_rgba(disabled, w2, h2)?;
            Icon::from_rgba(pre_break, w3, h3)?;
        }

        let (default_enabled, w, h) = render_eye_icon_rgba(TrayIconState::Enabled);
        assert_eq!((w, h), (ICON_SIZE, ICON_SIZE));
        Icon::from_rgba(default_enabled, w, h)?;
        Ok(())
    }

    #[test]
    fn map_menu_id_covers_all_interactive_items() {
        assert_eq!(
            map_menu_id_to_event(MENU_ID_ENABLE),
            Some(TrayEvent::Enable)
        );
        assert_eq!(
            map_menu_id_to_event(MENU_ID_DISABLE_30M),
            Some(TrayEvent::Disable { minutes: Some(30) })
        );
        assert_eq!(
            map_menu_id_to_event(MENU_ID_DISABLE_1H),
            Some(TrayEvent::Disable { minutes: Some(60) })
        );
        assert_eq!(
            map_menu_id_to_event(MENU_ID_DISABLE_2H),
            Some(TrayEvent::Disable { minutes: Some(120) })
        );
        assert_eq!(
            map_menu_id_to_event(MENU_ID_DISABLE_3H),
            Some(TrayEvent::Disable { minutes: Some(180) })
        );
        assert_eq!(
            map_menu_id_to_event(MENU_ID_DISABLE_FOREVER),
            Some(TrayEvent::Disable { minutes: None })
        );
        assert_eq!(
            map_menu_id_to_event(MENU_ID_TAKE_ANY),
            Some(TrayEvent::TakeBreak { kind: None })
        );
        assert_eq!(
            map_menu_id_to_event(MENU_ID_TAKE_SHORT),
            Some(TrayEvent::TakeBreak {
                kind: Some(BreakType::Short)
            })
        );
        assert_eq!(
            map_menu_id_to_event(MENU_ID_TAKE_LONG),
            Some(TrayEvent::TakeBreak {
                kind: Some(BreakType::Long)
            })
        );
        assert_eq!(
            map_menu_id_to_event(MENU_ID_SETTINGS),
            Some(TrayEvent::OpenSettings)
        );
        #[cfg(not(feature = "msstore"))]
        assert_eq!(
            map_menu_id_to_event(MENU_ID_UPDATE),
            Some(TrayEvent::UpdateApp)
        );
        #[cfg(feature = "msstore")]
        assert_eq!(map_menu_id_to_event("sye.update"), None);
        assert_eq!(map_menu_id_to_event(MENU_ID_QUIT), Some(TrayEvent::Quit));
        assert_eq!(map_menu_id_to_event(MENU_ID_STATUS), None);
        assert_eq!(map_menu_id_to_event("unknown"), None);
        #[cfg(not(feature = "msstore"))]
        {
            assert_eq!(
                format_update_menu_label_localized("0.2.0", false, Locale::En),
                "Update available (v0.2.0)"
            );
            assert_eq!(
                format_update_menu_label_localized("v0.2.0", true, Locale::En),
                "Updating to v0.2.0..."
            );
        }
    }

    #[test]
    fn status_and_tooltip_format_all_scheduler_states() {
        let waiting = sample_snapshot(SchedulerState::Waiting, true);
        assert_eq!(
            format_tooltip_localized(&waiting, Locale::En),
            "Safe Your Eyes — Next short break in 14:50"
        );
        assert_eq!(
            tray_tooltip_for_platform_localized(&waiting, true, Locale::En),
            None
        );
        assert_eq!(
            tray_tooltip_for_platform_localized(&waiting, false, Locale::En).as_deref(),
            Some("Safe Your Eyes — Next short break in 14:50")
        );
        assert_eq!(icon_state_for_snapshot(&waiting), TrayIconState::Enabled);

        let mut pre = sample_snapshot(SchedulerState::PreBreak, true);
        pre.seconds_until_next_break = 10;
        assert_eq!(
            format_status_label_localized(&pre, Locale::En),
            "Break starting in 00:10"
        );
        assert_eq!(icon_state_for_snapshot(&pre), TrayIconState::PreBreak);

        let resting = sample_snapshot(SchedulerState::Resting, true);
        assert_eq!(
            format_status_label_localized(&resting, Locale::En),
            "Paused (idle/resting)"
        );

        let mut stopped = sample_snapshot(SchedulerState::Stopped, false);
        assert_eq!(
            format_status_label_localized(&stopped, Locale::En),
            "Disabled until restart"
        );
        assert_eq!(icon_state_for_snapshot(&stopped), TrayIconState::Disabled);

        stopped.disabled_until_unix_secs = Some(1_800_000_000);
        assert_eq!(
            format_status_label_localized(&stopped, Locale::En),
            "Disabled (timed)"
        );

        stopped.has_breaks = false;
        assert_eq!(
            format_status_label_localized(&stopped, Locale::En),
            "No breaks configured"
        );
    }

    #[test]
    fn vietnamese_status_update_and_tooltip_format_all_states() {
        let waiting = sample_snapshot(SchedulerState::Waiting, true);
        assert_eq!(
            format_tooltip_localized(&waiting, Locale::Vi),
            "Safe Your Eyes — Nghỉ ngắn sau 14:50"
        );
        let mut waiting_long = waiting;
        waiting_long.next_break_type = Some(BreakType::Long);
        assert_eq!(
            format_status_label_localized(&waiting_long, Locale::Vi),
            "Nghỉ dài sau 14:50"
        );

        let mut pre = sample_snapshot(SchedulerState::PreBreak, true);
        pre.seconds_until_next_break = 10;
        assert_eq!(
            format_status_label_localized(&pre, Locale::Vi),
            "Sắp nghỉ sau 00:10"
        );

        let resting = sample_snapshot(SchedulerState::Resting, true);
        assert_eq!(
            format_status_label_localized(&resting, Locale::Vi),
            "Tạm dừng (đang nghỉ)"
        );

        let mut stopped = sample_snapshot(SchedulerState::Stopped, false);
        assert_eq!(
            format_status_label_localized(&stopped, Locale::Vi),
            "Tắt đến khi khởi động lại"
        );
        stopped.disabled_until_unix_secs = Some(1_800_000_000);
        assert_eq!(
            format_status_label_localized(&stopped, Locale::Vi),
            "Đang tạm tắt (có hẹn giờ)"
        );
        stopped.has_breaks = false;
        assert_eq!(
            format_status_label_localized(&stopped, Locale::Vi),
            "Chưa cấu hình lịch nghỉ"
        );

        #[cfg(not(feature = "msstore"))]
        {
            assert_eq!(
                format_update_menu_label_localized("0.5.0", false, Locale::Vi),
                "Có bản cập nhật (v0.5.0)"
            );
            assert_eq!(
                format_update_menu_label_localized("v0.5.0", true, Locale::Vi),
                "Đang cập nhật lên v0.5.0..."
            );
        }
    }

    #[test]
    fn try_new_degrades_cleanly_in_headless_env() {
        let (tx, _rx) = mpsc::channel();
        let snap = sample_snapshot(SchedulerState::Waiting, true);
        let res = TrayHandle::try_new_with_locale(&snap, Locale::En, tx);
        assert!(matches!(res, Ok(_) | Err(PlatformError::Unavailable(_))));
    }

    #[test]
    fn snapshot_dedup_and_live_countdown_progression() {
        let mut last = None;
        let waiting = sample_snapshot(SchedulerState::Waiting, true);
        assert!(should_apply_snapshot(&mut last, &waiting));
        assert!(!should_apply_snapshot(&mut last, &waiting));

        let next_sec = advance_snapshot_countdown(&waiting, 1);
        assert_eq!(next_sec.seconds_until_next_break, 889);
        assert_eq!(
            format_status_label_localized(&next_sec, Locale::En),
            "Next short break in 14:49"
        );
        assert!(should_apply_snapshot(&mut last, &next_sec));
        assert!(!should_apply_snapshot(&mut last, &next_sec));

        let saturated = advance_snapshot_countdown(&waiting, 5_000);
        assert_eq!(saturated.seconds_until_next_break, 0);
        assert_eq!(
            format_status_label_localized(&saturated, Locale::En),
            "Next short break in 00:00"
        );

        let mut pre = sample_snapshot(SchedulerState::PreBreak, true);
        pre.seconds_until_next_break = 5;
        assert_eq!(
            format_status_label_localized(&advance_snapshot_countdown(&pre, 2), Locale::En),
            "Break starting in 00:03"
        );

        let resting = sample_snapshot(SchedulerState::Resting, true);
        assert_eq!(advance_snapshot_countdown(&resting, 30), resting);

        let disabled = sample_snapshot(SchedulerState::Waiting, false);
        assert_eq!(advance_snapshot_countdown(&disabled, 30), disabled);
    }

    #[test]
    fn macos_hover_tooltip_gate_and_icon_anchored_positioning() {
        use std::time::{Duration, Instant};

        let screen = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1512.0,
            height: 982.0,
        };
        let icon = ScreenRect {
            x: 1320.0,
            y: 958.0,
            width: 28.0,
            height: 24.0,
        };

        assert!(is_status_item_hovered(
            (1334.0, 970.0),
            Some(icon),
            Some(screen),
            false
        ));
        assert!(!is_status_item_hovered(
            (700.0, 220.0),
            Some(icon),
            Some(screen),
            false
        ));
        assert!(!is_status_item_hovered(
            (1334.0, 970.0),
            Some(icon),
            Some(screen),
            true
        ));
        let hidden_icon = ScreenRect { y: 990.0, ..icon };
        assert!(!is_status_item_hovered(
            (1334.0, 995.0),
            Some(hidden_icon),
            Some(screen),
            false
        ));

        let mut gate = HoverGate::default();
        let t0 = Instant::now();
        assert!(!gate.evaluate(true, t0));
        assert!(!gate.evaluate(true, t0 + Duration::from_millis(200)));
        assert!(!gate.evaluate(false, t0 + Duration::from_millis(250)));
        assert!(!gate.evaluate(true, t0 + Duration::from_millis(600)));
        assert!(gate.evaluate(true, t0 + Duration::from_millis(1100)));
        assert!(!gate.evaluate(false, t0 + Duration::from_millis(1125)));

        assert_eq!(
            compute_macos_tooltip_origin(icon, Some(screen), (240.0, 26.0)),
            (1214.0, 926.0)
        );
        let right_edge_icon = ScreenRect { x: 1490.0, ..icon };
        assert_eq!(
            compute_macos_tooltip_origin(right_edge_icon, Some(screen), (240.0, 26.0)),
            (1266.0, 926.0)
        );
    }

    #[test]
    fn tray_menu_item_enablement_matches_scheduler_guards() {
        let all_states = [
            SchedulerState::Start,
            SchedulerState::Waiting,
            SchedulerState::PreBreak,
            SchedulerState::Break,
            SchedulerState::Stopped,
            SchedulerState::Quit,
            SchedulerState::Resting,
        ];
        for state in all_states {
            for menu_locked in [false, true] {
                let mut snap = sample_snapshot(state, state != SchedulerState::Stopped);
                snap.menu_locked = menu_locked;
                assert_eq!(
                    can_enable_settings_item(&snap),
                    !menu_locked && !matches!(state, SchedulerState::Break | SchedulerState::Quit)
                );
                #[cfg(not(feature = "msstore"))]
                for updating in [false, true] {
                    assert_eq!(
                        can_enable_update_item(&snap, updating),
                        !updating
                            && !menu_locked
                            && !matches!(
                                state,
                                SchedulerState::PreBreak
                                    | SchedulerState::Break
                                    | SchedulerState::Quit
                            )
                    );
                }
            }
        }
    }
}

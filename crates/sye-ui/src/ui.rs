use std::sync::{Arc, OnceLock};

use nsh_base::{button, input, link, switch};
use nsh_core::canvas::{LineCap, LineJoin};
use nsh_core::element::{ImageSrc, Painter, Timing};
use nsh_core::prelude::*;
use sye_core::config::ThemeMode;
use sye_core::{LanguageMode, Locale};

use crate::i18n::{language_mode_a11y_label, language_mode_label, theme_mode_label_localized};
use crate::theme::{SUPPORT_URL, colors, motion, radii};

include!(concat!(env!("OUT_DIR"), "/app_icon.rs"));

const SIDEBAR_ITEM_HEIGHT: f32 = 38.0;
const SIDEBAR_ITEM_GAP: f32 = 4.0;

const GLOBE_ICON_SVG: &str = "\
M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20Z \
M2 12h20 \
M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10Z";
const SUN_ICON_SVG: &str = "\
M12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z \
M12 2v2 M12 20v2 \
M4.93 4.93l1.41 1.41 M17.66 17.66l1.41 1.41 \
M2 12h2 M20 12h2 \
M6.34 17.66l-1.41 1.41 M19.07 4.93l-1.41 1.41";
const MOON_ICON_SVG: &str = "M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z";
const MONITOR_ICON_SVG: &str = "\
M4 4h16a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Z \
M8 21h8 M12 17v4";
#[cfg(not(feature = "msstore"))]
const DOWNLOAD_ICON_SVG: &str = "\
M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4 \
M7 10l5 5 5-5 M12 15V3";
const CLOCK_ICON_SVG: &str = "\
M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20Z \
M12 6v6l4 2";
const ALERT_ICON_SVG: &str = "\
M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20Z \
M12 8v4 M12 16h.01";
const EYE_ICON_SVG: &str = "\
M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7Z \
M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z";
const PAUSE_ICON_SVG: &str = "M9 5v14 M15 5v14";
const DISABLED_ICON_SVG: &str = "\
M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20Z \
M4.93 4.93l14.14 14.14";

const APP_ICON_RGBA_LEN: usize = (APP_ICON_SIZE as usize) * (APP_ICON_SIZE as usize) * 4;

fn app_icon_rgba() -> Arc<[u8]> {
    static PIXELS: OnceLock<Arc<[u8]>> = OnceLock::new();
    Arc::clone(
        PIXELS
            .get_or_init(|| Arc::from(sye_core::decode_rle_rgba(APP_ICON_RLE, APP_ICON_RGBA_LEN))),
    )
}

pub(crate) fn app_icon(size_px: f32) -> impl IntoElement {
    let src = ImageSrc::rgba(APP_ICON_SIZE, APP_ICON_SIZE, app_icon_rgba())
        .size(Size::new(px(size_px), px(size_px)));
    image(src).w(px(size_px)).h(px(size_px)).flex_shrink_0()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KpiTone {
    Sage,
    Peach,
    Butter,
    Mist,
}

impl KpiTone {
    const fn bg(self) -> AdaptiveColor {
        match self {
            Self::Sage => crate::theme::kpi::SAGE_BG,
            Self::Peach => crate::theme::kpi::PEACH_BG,
            Self::Butter => crate::theme::kpi::BUTTER_BG,
            Self::Mist => crate::theme::kpi::MIST_BG,
        }
    }

    const fn accent(self) -> AdaptiveColor {
        match self {
            Self::Sage => crate::theme::kpi::SAGE_ACCENT,
            Self::Peach => crate::theme::kpi::PEACH_ACCENT,
            Self::Butter => crate::theme::kpi::BUTTER_ACCENT,
            Self::Mist => crate::theme::kpi::MIST_ACCENT,
        }
    }
}

pub(crate) fn page_heading(
    title: impl IntoReactive<SharedString>,
    highlight_scale: &AnimatedValue,
) -> impl IntoElement {
    view()
        .gap_1()
        .child(
            text(title)
                .text_2xl()
                .font_weight(FontWeight::BOLD)
                .text_color(colors::TEXT_PRIMARY),
        )
        .child(
            view()
                .w(px(48.0))
                .h(px(4.0))
                .rounded(radii::PILL)
                .bg(colors::HEADING_HIGHLIGHT)
                .origin_left()
                .bind_transform(nsh_core::TransformKind::ScaleX, highlight_scale),
        )
}

pub(crate) fn stagger_item(
    index: usize,
    animate: bool,
    child: impl IntoElement,
) -> impl IntoElement {
    let container = view().child(child);
    if !animate || reduce_motion() {
        return container;
    }
    let delay_ms = motion::row_stagger_delay_ms(index);
    let timing = Timing {
        duration_ms: motion::ROW_ENTER_MS,
        easing: motion::COZY_EASE,
        delay_ms,
        frame_rate: None,
    };
    let opacity = animated_value(0.0);
    let y = animated_value(motion::ROW_ENTER_Y);
    opacity.timing_with(1.0, timing);
    y.timing_with(0.0, timing);
    container.bind_opacity(&opacity).bind_translate_y(&y)
}

fn stroke_icon(
    size: f32,
    line_width: f32,
    stroke_color: impl Fn() -> AdaptiveColor + 'static,
    svg: impl Fn() -> &'static str + 'static,
) -> impl IntoElement {
    let scale = size / 24.0_f32;
    canvas(move || {
        Painter::new()
            .scale(scale, scale)
            .stroke_color(color(stroke_color()))
            .line_width(line_width)
            .line_cap(LineCap::Round)
            .line_join(LineJoin::Round)
            .stroke_svg(svg())
    })
    .w(px(size))
    .h(px(size))
    .flex_shrink_0()
}

fn header_pill_button(
    base: nsh_core::element::View,
    icon: impl IntoElement,
    label: impl IntoReactive<SharedString>,
) -> impl IntoElement {
    let (bx1, by1, bx2, by2) = motion::COZY_STANDARD_BEZIER;
    base.role(AccessibilityRole::Button)
        .focusable(true)
        .window_drag(false)
        .h(px(36.0))
        .px_3()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_2()
        .rounded(radii::PILL)
        .bg(colors::BACKGROUND_SURFACE)
        .border_1()
        .border_color(colors::BORDER_EMPHASIZED)
        .transition()
        .duration(motion::CONTROL_MS)
        .ease_bezier(bx1, by1, bx2, by2)
        .hover(|s| s.bg(colors::OVERLAY_HOVER))
        .active(|s| s.scale(motion::PRESS_SCALE).opacity(0.88))
        .child(icon)
        .child(
            text(label)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors::TEXT_PRIMARY),
        )
}

fn measure_center_into(
    btn_ref: nsh_core::element::ElementRef,
    measured_center: Signal<Option<[f32; 2]>>,
) {
    spawn(async move {
        if let Some(m) = btn_ref.measure().await {
            let cx = m.page.x.0 + m.frame.size.width.0 * 0.5;
            let cy = m.page.y.0 + m.frame.size.height.0 * 0.5;
            measured_center.set(Some([cx, cy]));
        }
    });
}

pub(crate) fn language_toggle_button(
    mode: impl Fn() -> LanguageMode + Copy + 'static,
    locale: impl Fn() -> Locale + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let icon = stroke_icon(15.0, 2.0, || colors::TEXT_PRIMARY, || GLOBE_ICON_SVG);
    let base = view()
        .accessible(true)
        .label(move || language_mode_a11y_label(mode(), locale()))
        .on_press(move |_: &PressEvent| on_press());
    header_pill_button(base, icon, move || language_mode_label(mode(), locale()))
}

pub(crate) fn theme_toggle_button(
    mode: impl Fn() -> ThemeMode + Copy + 'static,
    locale: impl Fn() -> Locale + Copy + 'static,
    measured_center: Signal<Option<[f32; 2]>>,
    on_press: impl Fn(Option<[f32; 2]>) + 'static,
) -> impl IntoElement {
    let btn_ref = element_ref();

    effect(move || {
        let _ = nsh_core::element::desktop::title_bar();
        let _ = nsh_core::element::desktop::window_state();
        let _ = window();
        measure_center_into(btn_ref, measured_center);
    });

    let icon = stroke_icon(
        16.0,
        2.0,
        || colors::TEXT_PRIMARY,
        move || match mode() {
            ThemeMode::Light => SUN_ICON_SVG,
            ThemeMode::Dark => MOON_ICON_SVG,
            ThemeMode::System => MONITOR_ICON_SVG,
        },
    );

    let base = view()
        .accessible(true)
        .label(move || theme_mode_label_localized(mode(), locale()))
        .element_ref(&btn_ref)
        .on_layout(move |_: &Bounds<Points>| {
            measure_center_into(btn_ref, measured_center);
        })
        .on_press(move |ev: &PressEvent| {
            let p = ev.page_position;
            let live_press = (p.x.0 > 0.0 || p.y.0 > 0.0).then_some([p.x.0, p.y.0]);
            let origin = live_press.or_else(|| measured_center.get_untracked());
            on_press(origin);
        });
    header_pill_button(base, icon, move || {
        theme_mode_label_localized(mode(), locale())
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CountdownTone {
    Active,
    Warning,
    Break,
    Paused,
    Disabled,
}

#[derive(Clone, Copy)]
struct CountdownToneStyle {
    bg: AdaptiveColor,
    border: AdaptiveColor,
    icon: AdaptiveColor,
    text: AdaptiveColor,
    chip_bg: AdaptiveColor,
    svg: &'static str,
}

impl CountdownTone {
    const fn style(self) -> CountdownToneStyle {
        use crate::theme::badge;
        match self {
            Self::Active => CountdownToneStyle {
                bg: badge::GREEN_BG,
                border: badge::GREEN_BORDER,
                icon: badge::GREEN_ICON,
                text: badge::GREEN_TEXT,
                chip_bg: badge::GREEN_CHIP_BG,
                svg: CLOCK_ICON_SVG,
            },
            Self::Warning => CountdownToneStyle {
                bg: badge::YELLOW_BG,
                border: badge::YELLOW_BORDER,
                icon: badge::YELLOW_ICON,
                text: badge::YELLOW_TEXT,
                chip_bg: badge::YELLOW_CHIP_BG,
                svg: ALERT_ICON_SVG,
            },
            Self::Break => CountdownToneStyle {
                bg: badge::ORANGE_BG,
                border: badge::ORANGE_BORDER,
                icon: badge::ORANGE_ICON,
                text: badge::ORANGE_TEXT,
                chip_bg: badge::ORANGE_BG,
                svg: EYE_ICON_SVG,
            },
            Self::Paused => CountdownToneStyle {
                bg: badge::BLUE_BG,
                border: badge::BLUE_BORDER,
                icon: badge::BLUE_ICON,
                text: badge::BLUE_TEXT,
                chip_bg: badge::BLUE_BG,
                svg: PAUSE_ICON_SVG,
            },
            Self::Disabled => CountdownToneStyle {
                bg: badge::GRAY_BG,
                border: badge::GRAY_BORDER,
                icon: badge::GRAY_ICON,
                text: badge::GRAY_TEXT,
                chip_bg: badge::GRAY_BG,
                svg: DISABLED_ICON_SVG,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CountdownPillState {
    pub(crate) tone: CountdownTone,
    pub(crate) label: String,
    pub(crate) time: Option<String>,
    pub(crate) accessible_label: String,
}

pub(crate) fn countdown_status_pill(
    tone: impl Fn() -> CountdownTone + Copy + 'static,
    label: impl IntoReactive<SharedString>,
    time: impl Fn() -> Option<String> + Copy + 'static,
    accessible_label: impl IntoReactive<SharedString>,
) -> impl IntoElement {
    let icon = stroke_icon(
        14.0,
        2.0,
        move || tone().style().icon,
        move || tone().style().svg,
    );

    view()
        .accessible(true)
        .role(AccessibilityRole::Timer)
        .label(accessible_label)
        .h(px(36.0))
        .px_3()
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(radii::PILL)
        .bg(move || tone().style().bg)
        .border_1()
        .border_color(move || tone().style().border)
        .transition_colors()
        .duration(motion::CONTROL_MS)
        .ease_out()
        .child(icon)
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || tone().style().text),
        )
        .child(when(
            move || time().is_some(),
            move || {
                view()
                    .px_2()
                    .py(px(2.0))
                    .rounded(radii::PILL)
                    .bg(move || tone().style().chip_bg)
                    .child(
                        text(move || time().unwrap_or_default())
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || tone().style().text)
                            .tabular_nums(),
                    )
            },
        ))
}

pub(crate) fn section_title(title: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(title)
        .text_base()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colors::TEXT_PRIMARY)
}

pub(crate) fn section_header(
    title: impl IntoReactive<SharedString>,
    caption: impl IntoReactive<SharedString>,
) -> impl IntoElement {
    view()
        .gap_1()
        .child(section_title(title))
        .child(text(caption).text_xs().text_color(colors::TEXT_SECONDARY))
}

pub(crate) fn section_divider() -> impl IntoElement {
    view().h(px(1.0)).bg(colors::BORDER)
}

pub(crate) fn primary_button_with_disabled(
    label: impl IntoReactive<SharedString>,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .disabled(disabled)
        .on_press(move || {
            if !disabled() {
                on_press();
            }
        })
        .h(px(36.0))
        .px_4()
        .items_center()
        .justify_center()
        .rounded(radii::PILL)
        .bg(colors::ACCENT)
        .transition()
        .duration(motion::CONTROL_MS)
        .ease_out()
        .hover(|s| s.opacity(0.92))
        .active(|s| s.scale(motion::PRESS_SCALE).opacity(0.88))
        .disabled_style(|s| {
            s.bg(colors::BACKGROUND_MUTED)
                .border_1()
                .border_color(colors::BORDER)
                .opacity(0.55)
        })
        .child(
            text(label)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || {
                    if disabled() {
                        colors::TEXT_SECONDARY
                    } else {
                        colors::ON_ACCENT
                    }
                }),
        )
}

pub(crate) fn secondary_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    secondary_button_with_disabled(label, || false, on_press)
}

pub(crate) fn secondary_button_with_disabled(
    label: impl IntoReactive<SharedString>,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    secondary_button_styled(label, disabled, on_press, false)
}

/// Compact 30px secondary pill button aligned to match `destructive_button` height.
pub(crate) fn compact_secondary_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    secondary_button_styled(label, || false, on_press, true)
}

fn secondary_button_styled(
    label: impl IntoReactive<SharedString>,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
    compact: bool,
) -> impl IntoElement {
    let base = button().disabled(disabled).on_press(move || {
        if !disabled() {
            on_press();
        }
    });
    let base = if compact {
        base.h(px(30.0)).px_3()
    } else {
        base.h(px(36.0)).px_4()
    };
    let text_el = text(label)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colors::TEXT_PRIMARY);
    let text_el = if compact {
        text_el.text_xs()
    } else {
        text_el.text_sm()
    };

    base.items_center()
        .justify_center()
        .rounded(radii::PILL)
        .bg(colors::BACKGROUND_SURFACE)
        .border_1()
        .border_color(colors::BORDER_EMPHASIZED)
        .transition()
        .duration(motion::CONTROL_MS)
        .ease_out()
        .hover(|s| s.bg(colors::OVERLAY_HOVER))
        .active(|s| s.scale(motion::PRESS_SCALE).opacity(0.88))
        .disabled_style(|s| s.opacity(0.45))
        .child(text_el)
}

pub(crate) fn destructive_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    destructive_button_with_disabled(label, || false, on_press)
}

pub(crate) fn destructive_button_with_disabled(
    label: impl IntoReactive<SharedString>,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .disabled(disabled)
        .on_press(move || {
            if !disabled() {
                on_press();
            }
        })
        .h(px(30.0))
        .px_3()
        .items_center()
        .justify_center()
        .rounded(radii::PILL)
        .bg(colors::ERROR_SOFT)
        .transition()
        .duration(motion::CONTROL_MS)
        .ease_out()
        .hover(|s| s.opacity(0.9))
        .active(|s| s.scale(motion::PRESS_SCALE).opacity(0.82))
        .disabled_style(|s| s.opacity(0.45))
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors::ON_ERROR_MUTED),
        )
}

pub(crate) fn pastel_kpi_card(
    tone: KpiTone,
    label: impl IntoReactive<SharedString>,
    value: impl IntoReactive<SharedString>,
) -> impl IntoElement {
    view()
        .flex_1()
        .rounded(radii::KPI)
        .bg(tone.bg())
        .border_1()
        .border_color(colors::BORDER)
        .px_4()
        .py_3()
        .gap_1()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    view()
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded(radii::PILL)
                        .bg(tone.accent()),
                )
                .child(
                    text(label)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(colors::TEXT_SECONDARY),
                ),
        )
        .child(
            text(value)
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .text_color(colors::TEXT_PRIMARY),
        )
}

pub(crate) fn cozy_switch(
    label: impl Fn() -> &'static str + Copy + 'static,
    checked: impl Fn() -> bool + 'static,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoElement {
    cozy_switch_with_disabled(label, checked, || false, on_change)
}

pub(crate) fn cozy_switch_with_disabled(
    label: impl Fn() -> &'static str + Copy + 'static,
    checked: impl Fn() -> bool + 'static,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .h(px(36.0))
        .items_center()
        .justify_between()
        .gap_3()
        .opacity(move || if disabled() { 0.45_f32 } else { 1.0_f32 })
        .child(
            text(label)
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors::TEXT_PRIMARY),
        )
        .child(
            switch()
                .checked(checked)
                .disabled(disabled)
                .on_change(move |val: &bool| {
                    if !disabled() {
                        on_change(*val);
                    }
                })
                .accessibility_label(move || Some(SharedString::from(label())))
                .track_style(|s| {
                    s.w(px(42.0))
                        .h(px(24.0))
                        .flex_row()
                        .items_center()
                        .px(px(2.0))
                        .rounded(radii::PILL)
                        .bg(colors::TRACK)
                        .border_1()
                        .border_color(colors::BORDER_EMPHASIZED)
                        .transition_colors()
                        .duration(motion::CONTROL_MS)
                        .ease_out()
                        .checked(|c| c.bg(colors::ACCENT).border_color(colors::ACCENT))
                })
                .thumb_style(|s| {
                    s.w(px(18.0))
                        .h(px(18.0))
                        .rounded(radii::PILL)
                        .bg(colors::SWITCH_KNOB)
                        .translate_x(px(0.0))
                        .transition_transform()
                        .ease_spring(motion::COZY_SPRING)
                        .checked(|c| c.translate_x(px(18.0)))
                }),
        )
}

pub(crate) fn cozy_input(
    placeholder: impl IntoReactive<String>,
    value: impl Fn() -> String + 'static,
    on_change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    cozy_input_with_disabled(placeholder, value, || false, on_change)
}

pub(crate) fn cozy_input_with_disabled(
    placeholder: impl IntoReactive<String>,
    value: impl Fn() -> String + 'static,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    input()
        .value(value)
        .disabled(disabled)
        .readonly(disabled)
        .on_change(move |raw: &str| {
            if !disabled() {
                on_change(raw);
            }
        })
        .placeholder(placeholder)
        .placeholder_color(|| color(colors::TEXT_DISABLED))
        .caret_color(|| color(colors::ACCENT))
        .h(px(36.0))
        .px_3()
        .text_sm()
        .text_color(colors::TEXT_PRIMARY)
        .rounded(radii::ELEMENT)
        .bg(colors::BACKGROUND_SURFACE)
        .border_1()
        .border_color(colors::BORDER_EMPHASIZED)
        .transition_colors()
        .duration(motion::CONTROL_MS)
        .ease_out()
        .hover(|s| s.border_color(colors::TEXT_DISABLED))
        .focus(|s| s.border_color(colors::FOCUS_RING))
        .disabled_style(|s| s.opacity(0.45))
}

pub(crate) fn cozy_text_area(
    placeholder: impl IntoReactive<String>,
    value: impl Fn() -> String + 'static,
    disabled: impl Fn() -> bool + Copy + 'static,
    max_length: u32,
    on_change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    input()
        .multiline(true)
        .max_length(max_length)
        .value(value)
        .disabled(disabled)
        .readonly(disabled)
        .on_change(move |raw: &str| {
            if !disabled() {
                on_change(raw);
            }
        })
        .placeholder(placeholder)
        .placeholder_color(|| color(colors::TEXT_DISABLED))
        .caret_color(|| color(colors::ACCENT))
        .h(px(64.0))
        .px_3()
        .py_2()
        .text_sm()
        .text_color(colors::TEXT_PRIMARY)
        .rounded(radii::ELEMENT)
        .bg(colors::BACKGROUND_SURFACE)
        .border_1()
        .border_color(colors::BORDER_EMPHASIZED)
        .transition_colors()
        .duration(motion::CONTROL_MS)
        .ease_out()
        .hover(|s| s.border_color(colors::TEXT_DISABLED))
        .focus(|s| s.border_color(colors::FOCUS_RING))
        .disabled_style(|s| s.opacity(0.45))
}

pub(crate) fn sidebar_nav_indicator(active_index: impl Fn() -> u8 + 'static) -> impl IntoElement {
    let step = SIDEBAR_ITEM_HEIGHT + SIDEBAR_ITEM_GAP;
    view()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .z_index(0)
        .h(px(SIDEBAR_ITEM_HEIGHT))
        .rounded(radii::NAV_ITEM)
        .bg(colors::SIDEBAR_ACTIVE)
        .translate_y(move || px(f32::from(active_index()) * step))
        .transition_transform()
        .ease_spring(motion::COZY_SPRING)
}

pub(crate) fn sidebar_nav_item(
    label: impl IntoReactive<SharedString>,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .selected(selected)
        .z_index(1)
        .h(px(SIDEBAR_ITEM_HEIGHT))
        .px_3()
        .items_start()
        .justify_center()
        .rounded(radii::NAV_ITEM)
        .transition_colors()
        .duration(motion::CONTROL_MS)
        .ease_out()
        .hover(|s| s.bg(colors::OVERLAY_HOVER))
        .child(
            text(label)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors::SIDEBAR_TEXT),
        )
}

pub(crate) fn status_banner(
    is_error: bool,
    message: impl IntoReactive<SharedString>,
) -> impl IntoElement {
    let (bg, fg, border) = if is_error {
        (colors::ERROR_SOFT, colors::ON_ERROR_MUTED, colors::ERROR)
    } else {
        (
            colors::WARNING_SOFT,
            colors::ON_WARNING_MUTED,
            colors::WARNING,
        )
    };
    view()
        .rounded(radii::ELEMENT)
        .bg(bg)
        .border_1()
        .border_color(border)
        .px_3()
        .py_2()
        .child(
            text(message)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg),
        )
}

pub(crate) fn support_link(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    external_link_button(label, SUPPORT_URL, true)
}

pub(crate) fn external_link_button(
    label: impl IntoReactive<SharedString>,
    href: &'static str,
    primary: bool,
) -> impl IntoElement {
    let base = link()
        .href(href)
        .h(px(36.0))
        .px_4()
        .items_center()
        .justify_center()
        .rounded(radii::PILL)
        .transition()
        .duration(motion::CONTROL_MS)
        .ease_out()
        .active(|s| s.scale(motion::PRESS_SCALE).opacity(0.88));
    if primary {
        base.bg(colors::ACCENT)
            .hover(|s| s.opacity(0.92))
            .child(
                text(label)
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors::ON_ACCENT),
            )
            .into_element()
    } else {
        base.bg(colors::BACKGROUND_SURFACE)
            .border_1()
            .border_color(colors::BORDER_EMPHASIZED)
            .hover(|s| s.bg(colors::OVERLAY_HOVER))
            .child(
                text(label)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors::TEXT_PRIMARY),
            )
            .into_element()
    }
}

#[cfg(not(feature = "msstore"))]
pub(crate) fn version_update_badge(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let icon = stroke_icon(12.0, 2.25, || colors::ON_ACCENT, || DOWNLOAD_ICON_SVG);

    button()
        .on_press(on_press)
        .h(px(22.0))
        .px_2()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_1()
        .rounded(radii::PILL)
        .bg(colors::ACCENT)
        .transition()
        .duration(motion::CONTROL_MS)
        .ease_out()
        .hover(|s| s.opacity(0.92))
        .active(|s| s.scale(motion::PRESS_SCALE).opacity(0.88))
        .child(icon)
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors::ON_ACCENT),
        )
}

pub(crate) fn build_support_qr_matrix() -> Option<&'static (usize, Box<[bool]>)> {
    static MATRIX: OnceLock<Option<(usize, Box<[bool]>)>> = OnceLock::new();
    MATRIX
        .get_or_init(|| {
            let code = qrcode::QrCode::new(SUPPORT_URL.as_bytes()).ok()?;
            let width = code.width();
            let modules: Box<[bool]> = code
                .into_colors()
                .into_iter()
                .map(|c| c == qrcode::Color::Dark)
                .collect();
            Some((width, modules))
        })
        .as_ref()
}

const QR_PX_PER_MODULE: usize = 5;
const QR_BG_HEX: u32 = 0xFFFEF7;
const QR_FG_HEX: u32 = 0x261101;

const fn hex_to_rgba(hex: u32) -> [u8; 4] {
    [
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
        u8::MAX,
    ]
}

pub(crate) fn support_qr_rgba() -> Option<&'static (u32, Arc<[u8]>)> {
    static RGBA: OnceLock<Option<(u32, Arc<[u8]>)>> = OnceLock::new();
    RGBA.get_or_init(|| {
        let (width, modules) = build_support_qr_matrix()?;
        let side_usize = width.checked_mul(QR_PX_PER_MODULE)?;
        let side = u32::try_from(side_usize).ok()?;
        let total_bytes = side_usize.checked_mul(side_usize)?.checked_mul(4)?;
        let fg = hex_to_rgba(QR_FG_HEX);
        let bg = hex_to_rgba(QR_BG_HEX);
        let mut pixels = vec![0u8; total_bytes];

        for (r, row_modules) in modules.chunks_exact(*width).enumerate() {
            for (c, &is_dark) in row_modules.iter().enumerate() {
                let color = if is_dark { fg } else { bg };
                let y0 = r * QR_PX_PER_MODULE;
                let x0 = c * QR_PX_PER_MODULE;
                for dy in 0..QR_PX_PER_MODULE {
                    let row_start = ((y0 + dy) * side_usize + x0) * 4;
                    for dx in 0..QR_PX_PER_MODULE {
                        let idx = row_start + dx * 4;
                        pixels[idx..idx + 4].copy_from_slice(&color);
                    }
                }
            }
        }

        Some((side, Arc::from(pixels)))
    })
    .as_ref()
}

pub(crate) fn support_qr_card(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    let module_px = 2.5_f32;
    let card = view()
        .accessible(true)
        .label(label)
        .flex_shrink_0()
        .p_2()
        .rounded(radii::CONTAINER)
        .bg(rgb(QR_BG_HEX))
        .border_1()
        .border_color(colors::BORDER_EMPHASIZED);

    if let Some((side, pixels)) = support_qr_rgba() {
        let display_pt = (*side as f32 / QR_PX_PER_MODULE as f32) * module_px;
        card.child(
            image(
                ImageSrc::rgba(*side, *side, Arc::clone(pixels))
                    .size(Size::new(px(display_pt), px(display_pt))),
            )
            .w(px(display_pt))
            .h(px(display_pt)),
        )
    } else {
        card.child(view())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn support_qr_matrix_encodes_buy_me_a_coffee_url() {
        let matrix = build_support_qr_matrix();
        assert!(matrix.is_some());
        if let Some((width, modules)) = matrix {
            assert!(
                *width >= 21,
                "QR code width must be at least Version 1 (21)"
            );
            assert_eq!(modules.len(), *width * *width);
            assert_eq!(modules.first().copied(), Some(true));
        }
    }

    #[test]
    fn support_qr_rgba_scales_matrix_to_exact_pixels() {
        let matrix = build_support_qr_matrix();
        let rgba = support_qr_rgba();
        assert!(matrix.is_some());
        assert!(rgba.is_some());
        let (Some((width, modules)), Some((side, pixels))) = (matrix, rgba) else {
            return;
        };

        let side_usize = *side as usize;
        assert_eq!(side_usize, *width * QR_PX_PER_MODULE);
        assert_eq!(pixels.len(), side_usize * side_usize * 4);

        let dark = hex_to_rgba(QR_FG_HEX);
        let light = hex_to_rgba(QR_BG_HEX);
        let pixel_at = |px_x: usize, px_y: usize| -> &[u8] {
            let off = (px_y * side_usize + px_x) * 4;
            &pixels[off..off + 4]
        };

        // Top-left finder corner is dark; module (0, 7) is its light separator in the QR standard.
        assert_eq!(pixel_at(0, 0), dark);
        assert_eq!(pixel_at(7 * QR_PX_PER_MODULE, 0), light);

        for (r, c) in [
            (0, 0),
            (0, 7),
            (3, 3),
            (*width / 2, *width / 3),
            (*width - 1, *width - 1),
        ] {
            let expected = if modules[r * *width + c] { dark } else { light };
            for dy in 0..QR_PX_PER_MODULE {
                for dx in 0..QR_PX_PER_MODULE {
                    assert_eq!(
                        pixel_at(c * QR_PX_PER_MODULE + dx, r * QR_PX_PER_MODULE + dy),
                        expected
                    );
                }
            }
        }
    }

    #[test]
    fn embedded_app_icon_decodes_to_exact_rgba_buffer() {
        let pixels = app_icon_rgba();
        assert_eq!(pixels.len(), APP_ICON_RGBA_LEN);
        assert!(pixels.as_chunks::<4>().0.iter().any(|&[_, _, _, a]| a > 0));
    }

    #[test]
    fn cozy_switch_moves_thumb_translate_x_when_toggled() -> Result<(), String> {
        use std::sync::Mutex;

        use nsh_core::MountItem;
        use nsh_engine::{EngineConfig, Points, Root, Size};
        use nsh_testing::Headless;

        #[component]
        fn SwitchHost() -> impl IntoElement {
            let checked = signal(false);
            view().p_4().child(cozy_switch(
                || "Smart Pause on idle",
                move || checked.get(),
                move |next| checked.set(next),
            ))
        }

        let observed_x: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&observed_x);

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(400.0), Points(120.0)),
            ..EngineConfig::new(Root::of::<SwitchHost>())
        })
        .map_err(|e| e.to_string())?;
        app.observe(move |_step, batch| {
            for item in &batch.items {
                if let MountItem::ViewStyle { style, .. } = item {
                    for op in style.transform.ops() {
                        if op.kind == nsh_core::TransformKind::TranslateX
                            && let Ok(mut guard) = sink.lock()
                        {
                            guard.push(op.value);
                        }
                    }
                }
            }
        });

        app.wait_for("Smart Pause on idle")?;
        let nodes = app.screen().layout_nodes();
        let thumb = nodes
            .iter()
            .find(|n| {
                (n.bounds.size.width.0 - 18.0).abs() < 0.01
                    && (n.bounds.size.height.0 - 18.0).abs() < 0.01
            })
            .ok_or_else(|| format!("expected 18x18 switch thumb node, got {nodes:#?}"))?;
        let track = nodes
            .iter()
            .find(|n| n.id == thumb.parent)
            .ok_or_else(|| format!("expected parent track node for thumb, got {nodes:#?}"))?;
        assert!(
            (track.bounds.size.width.0 - 42.0).abs() < 0.01
                && (track.bounds.size.height.0 - 24.0).abs() < 0.01,
            "Expected 42x24 switch track parent, got {:?}",
            track.bounds
        );
        let left_inset = thumb.bounds.origin.x.0 - track.bounds.origin.x.0;
        let top_inset = thumb.bounds.origin.y.0 - track.bounds.origin.y.0;
        let bottom_inset = (track.bounds.origin.y.0 + track.bounds.size.height.0)
            - (thumb.bounds.origin.y.0 + thumb.bounds.size.height.0);
        assert!(
            (left_inset - 3.0).abs() < 0.01
                && (top_inset - 3.0).abs() < 0.01
                && (bottom_inset - 3.0).abs() < 0.01,
            "Expected symmetric 3pt thumb inset inside 42x24 track, got left={left_inset}, top={top_inset}, bottom={bottom_inset}"
        );

        app.press("Smart Pause on idle")?;
        app.settle();
        let on_values = observed_x.lock().map_err(|e| e.to_string())?.clone();
        let on_dx = on_values
            .last()
            .copied()
            .ok_or_else(|| "expected TranslateX on toggle ON".to_owned())?;
        let right_inset_on = (track.bounds.origin.x.0 + track.bounds.size.width.0)
            - (thumb.bounds.origin.x.0 + on_dx + thumb.bounds.size.width.0);
        assert!(
            (on_dx - 18.0).abs() < 0.01 && (right_inset_on - 3.0).abs() < 0.01,
            "Expected switch thumb TranslateX=18.0 and right_inset=3.0 when ON, got dx={on_dx}, right_inset={right_inset_on}"
        );

        app.press("Smart Pause on idle")?;
        app.settle();
        let off_values = observed_x.lock().map_err(|e| e.to_string())?.clone();
        assert_eq!(
            off_values.last().copied(),
            Some(0.0),
            "Expected switch thumb TranslateX to return to 0.0 when toggled OFF, got {off_values:?}"
        );
        Ok(())
    }

    #[test]
    fn theme_toggle_button_cycles_mode_and_reports_fresh_origin() -> Result<(), String> {
        use std::sync::Mutex;

        use nsh_engine::{EngineConfig, Points, Root, Size};
        use nsh_testing::Headless;

        static LAST_ORIGIN: Mutex<Option<[f32; 2]>> = Mutex::new(None);

        #[component]
        fn ToggleHost() -> impl IntoElement {
            let mode = signal(ThemeMode::System);
            let measured = signal(None::<[f32; 2]>);
            let shift = signal(0.0_f32);
            view()
                .p_3()
                .child(view().h(move || px(shift.get())))
                .child(secondary_button("Shift", move || shift.set(36.0)))
                .child(theme_toggle_button(
                    move || mode.get(),
                    || Locale::En,
                    measured,
                    move |origin| {
                        if let Ok(mut guard) = LAST_ORIGIN.lock() {
                            *guard = origin;
                        }
                        mode.update(|m| *m = crate::theme::next_theme_mode(*m));
                    },
                ))
        }

        if let Ok(mut guard) = LAST_ORIGIN.lock() {
            *guard = None;
        }
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(400.0), Points(200.0)),
            ..EngineConfig::new(Root::of::<ToggleHost>())
        })
        .map_err(|e| e.to_string())?;
        app.wait_for("Theme: System")?;

        app.press("Theme: System")?;
        app.wait_for("Theme: Light")?;
        let before = LAST_ORIGIN
            .lock()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "expected non-None origin on initial press".to_owned())?;

        app.press("Shift")?;
        app.settle();
        app.press("Theme: Light")?;
        app.wait_for("Theme: Dark")?;
        let after = LAST_ORIGIN
            .lock()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "expected non-None origin after shift".to_owned())?;
        assert!(
            after[1] - before[1] > 30.0,
            "Expected fresh origin y to shift by ~36pt, before={before:?}, after={after:?}"
        );

        app.press("Theme: Dark")?;
        app.wait_for("Theme: System")?;
        Ok(())
    }
}

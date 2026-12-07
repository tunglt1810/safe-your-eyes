use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use nsh_core::prelude::*;
use sye_core::{DailyBarPoint, InsightsStore, InsightsSummary, LocalDate, Locale};

use crate::i18n::ui_text;
use crate::theme::{colors, kpi, radii};
use crate::ui::{
    compact_secondary_button, destructive_button, destructive_button_with_disabled,
    section_divider, stagger_item,
};

const BAR_MAX_HEIGHT_PX: f32 = 96.0;
const BAR_MIN_NONZERO_HEIGHT_PX: f32 = 8.0;
const BAR_EMPTY_HEIGHT_PX: f32 = 4.0;
const BAR_WIDTH_PX: f32 = 28.0;

/// Callback invoked when the user confirms clearing all locally stored insights.
pub type ClearInsightsCallback = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

/// Callback returning the current calendar date in the user's local timezone.
pub type LocalTodayCallback = Arc<dyn Fn() -> LocalDate + Send + Sync>;

/// Configuration hooks and storage path for the Settings `Insights` tab.
#[derive(Clone, Default)]
pub struct SettingsInsightsConfig {
    pub insights_path: Option<PathBuf>,
    pub local_today: Option<LocalTodayCallback>,
    pub on_clear_insights: Option<ClearInsightsCallback>,
}

#[derive(Clone)]
pub(crate) struct InsightsUiState {
    pub(crate) store: Signal<InsightsStore>,
    pub(crate) today: Signal<LocalDate>,
    pub(crate) confirming_clear: Signal<bool>,
    pub(crate) error: Signal<Option<String>>,
    pub(crate) load_error: Signal<Option<String>>,
    insights_path: Option<PathBuf>,
    local_today: Option<LocalTodayCallback>,
    on_clear_insights: Option<ClearInsightsCallback>,
}

impl InsightsUiState {
    pub(crate) fn load(config: SettingsInsightsConfig) -> Self {
        let (initial_store, initial_load_err) = config.insights_path.as_deref().map_or_else(
            || (InsightsStore::default(), None),
            InsightsStore::load_or_default,
        );
        let initial_today = resolve_today(config.local_today.as_ref());
        Self {
            store: signal(initial_store),
            today: signal(initial_today),
            confirming_clear: signal(false),
            error: signal(None),
            load_error: signal(initial_load_err.map(|err| err.to_string())),
            insights_path: config.insights_path,
            local_today: config.local_today,
            on_clear_insights: config.on_clear_insights,
        }
    }

    pub(crate) fn reload_data(&self) {
        self.today.set(resolve_today(self.local_today.as_ref()));
        if let Some(path) = self.insights_path.as_deref() {
            let (loaded, err) = InsightsStore::load_or_default(path);
            self.store.set(loaded);
            self.load_error.set(err.map(|e| e.to_string()));
        }
    }

    pub(crate) fn refresh_if_date_changed(&self) {
        let now = resolve_today(self.local_today.as_ref());
        if now != self.today.get_untracked() {
            self.reload_data();
        }
    }

    pub(crate) fn on_tab_activated(&self) {
        self.reload_data();
        self.confirming_clear.set(false);
        self.error.set(None);
    }

    pub(crate) fn clear_transient(&self) {
        self.confirming_clear.set(false);
        self.error.set(None);
    }

    fn start_confirm_clear(&self) {
        self.confirming_clear.set(true);
    }

    fn cancel_clear(&self) {
        self.confirming_clear.set(false);
    }

    fn confirm_clear(&self) {
        let result = if let Some(cb) = &self.on_clear_insights {
            cb()
        } else if let Some(path) = self.insights_path.as_deref() {
            InsightsStore::default()
                .save_to_path(path)
                .map_err(|err| err.to_string())
        } else {
            Ok(())
        };

        self.confirming_clear.set(false);
        match result {
            Ok(()) => {
                self.store.set(InsightsStore::default());
                self.error.set(None);
                self.load_error.set(None);
            }
            Err(err) => {
                self.error.set(Some(err));
            }
        }
    }
}

fn resolve_today(local_today: Option<&LocalTodayCallback>) -> LocalDate {
    local_today.map_or_else(utc_today, |cb| cb())
}

fn utc_today() -> LocalDate {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_i64, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    LocalDate::from_unix_secs(secs)
}

/// Formats today's rest duration for the Settings `Insights` summary row.
#[must_use]
pub(crate) fn format_today_rest_duration(secs: u64, locale: Locale) -> String {
    if secs == 0 {
        return "0s".to_owned();
    }
    if secs < 60 {
        return match locale {
            Locale::En => format!("{secs}s"),
            Locale::Vi => format!("{secs}g"),
        };
    }
    if secs < 3600 {
        let mins = secs / 60;
        let rem_secs = secs % 60;
        return match locale {
            Locale::En => format!("{mins}m {rem_secs}s"),
            Locale::Vi => format!("{mins}p {rem_secs}g"),
        };
    }
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    match locale {
        Locale::En => format!("{hours}h {mins}m"),
        Locale::Vi => format!("{hours}g {mins}p"),
    }
}

/// Formats cumulative all-time eye rest duration for the Settings `Insights` summary row.
#[must_use]
pub(crate) fn format_total_rest_duration(secs: u64, locale: Locale) -> String {
    if secs == 0 {
        return match locale {
            Locale::En => "0 min".to_owned(),
            Locale::Vi => "0 phút".to_owned(),
        };
    }
    if secs < 60 {
        return match locale {
            Locale::En => format!("{secs} sec"),
            Locale::Vi => format!("{secs} giây"),
        };
    }
    if secs < 3600 {
        let mins = secs / 60;
        return match locale {
            Locale::En => format!("{mins} min"),
            Locale::Vi => format!("{mins} phút"),
        };
    }
    let tenths = secs.saturating_add(180) / 360;
    let whole = tenths / 10;
    let frac = tenths % 10;
    match locale {
        Locale::En => format!("{whole}.{frac} hrs"),
        Locale::Vi => format!("{whole},{frac} giờ"),
    }
}

#[must_use]
fn format_today_summary(summary: &InsightsSummary, locale: Locale) -> String {
    if summary.today_completed == 0 && summary.today_skipped == 0 && summary.today_postponed == 0 {
        return ui_text(locale).insights_no_breaks_today.to_owned();
    }
    let dur = format_today_rest_duration(summary.today_rest_secs, locale);
    match locale {
        Locale::En => {
            let break_word = if summary.today_completed == 1 {
                "break"
            } else {
                "breaks"
            };
            let mut out = if summary.today_completed == 0 {
                format!("0 {break_word}")
            } else {
                format!(
                    "{} {break_word} ({} short · {} long) · {dur}",
                    summary.today_completed,
                    summary.today_short_completed,
                    summary.today_long_completed,
                )
            };
            if summary.today_skipped > 0 {
                out.push_str(&format!(" · {} skipped", summary.today_skipped));
            }
            if summary.today_postponed > 0 {
                out.push_str(&format!(" · {} postponed", summary.today_postponed));
            }
            out
        }
        Locale::Vi => {
            let mut out = if summary.today_completed == 0 {
                "0 lần nghỉ".to_owned()
            } else {
                format!(
                    "{} lần nghỉ ({} ngắn · {} dài) · {dur}",
                    summary.today_completed,
                    summary.today_short_completed,
                    summary.today_long_completed,
                )
            };
            if summary.today_skipped > 0 {
                out.push_str(&format!(" · {} bỏ qua", summary.today_skipped));
            }
            if summary.today_postponed > 0 {
                out.push_str(&format!(" · {} hoãn", summary.today_postponed));
            }
            out
        }
    }
}

#[must_use]
fn format_total_summary(summary: &InsightsSummary, locale: Locale) -> String {
    let dur = format_total_rest_duration(summary.total_rest_secs, locale);
    match locale {
        Locale::En => {
            let break_word = if summary.total_completed == 1 {
                "break"
            } else {
                "breaks"
            };
            format!("{dur} · {} {break_word}", summary.total_completed)
        }
        Locale::Vi => format!("{dur} · {} lần nghỉ", summary.total_completed),
    }
}

#[must_use]
fn format_week_total_pill(week_total: u64, locale: Locale) -> String {
    match locale {
        Locale::En => {
            let word = if week_total == 1 { "break" } else { "breaks" };
            format!("{week_total} {word}")
        }
        Locale::Vi => format!("{week_total} lần nghỉ"),
    }
}

#[must_use]
const fn format_weekday_short(date: LocalDate, is_today: bool, locale: Locale) -> &'static str {
    if is_today {
        return match locale {
            Locale::En => "Today",
            Locale::Vi => "Hôm nay",
        };
    }
    match (locale, date.weekday()) {
        (Locale::En, 0) => "Mon",
        (Locale::En, 1) => "Tue",
        (Locale::En, 2) => "Wed",
        (Locale::En, 3) => "Thu",
        (Locale::En, 4) => "Fri",
        (Locale::En, 5) => "Sat",
        (Locale::En, _) => "Sun",
        (Locale::Vi, 0) => "T2",
        (Locale::Vi, 1) => "T3",
        (Locale::Vi, 2) => "T4",
        (Locale::Vi, 3) => "T5",
        (Locale::Vi, 4) => "T6",
        (Locale::Vi, 5) => "T7",
        (Locale::Vi, _) => "CN",
    }
}

#[must_use]
fn format_day_month(date: LocalDate) -> String {
    format!("{:02}/{:02}", date.day, date.month)
}

#[must_use]
fn bar_height_px(completed: u64, max_completed: u64) -> f32 {
    if completed == 0 || max_completed == 0 {
        return BAR_EMPTY_HEIGHT_PX;
    }
    let ratio = (completed as f32) / (max_completed as f32);
    (ratio * BAR_MAX_HEIGHT_PX).clamp(BAR_MIN_NONZERO_HEIGHT_PX, BAR_MAX_HEIGHT_PX)
}

fn summary_card(state: &InsightsUiState, active_locale: Memo<Locale>) -> impl IntoElement {
    let store = state.store;
    let today = state.today;
    let summary = computed(move || {
        let day = today.get();
        store.with(|s| s.summary(day))
    });

    view()
        .rounded(radii::CONTAINER)
        .bg(colors::BACKGROUND_SURFACE)
        .border_1()
        .border_color(colors::BORDER_EMPHASIZED)
        .px_4()
        .py_3()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    text(move || ui_text(active_locale.get()).insights_today_label)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(colors::TEXT_PRIMARY)
                        .flex_shrink_0(),
                )
                .child(
                    text(move || summary.with(|s| format_today_summary(s, active_locale.get())))
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || {
                            let has_today = summary.with(|s| {
                                s.today_completed > 0
                                    || s.today_skipped > 0
                                    || s.today_postponed > 0
                            });
                            if has_today {
                                colors::TEXT_PRIMARY
                            } else {
                                colors::TEXT_SECONDARY
                            }
                        })
                        .tabular_nums(),
                ),
        )
        .child(section_divider())
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    text(move || ui_text(active_locale.get()).insights_total_label)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(colors::TEXT_PRIMARY)
                        .flex_shrink_0(),
                )
                .child(
                    text(move || summary.with(|s| format_total_summary(s, active_locale.get())))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors::TEXT_PRIMARY)
                        .tabular_nums(),
                ),
        )
}

fn chart_bar_column(
    idx: usize,
    points: Memo<Vec<DailyBarPoint>>,
    max_count: Memo<u64>,
    active_locale: Memo<Locale>,
) -> impl IntoElement {
    let is_today = idx == 6;
    let point_at = move || points.with(|pts| pts.get(idx).copied());

    view()
        .flex_1()
        .items_center()
        .gap_1()
        .child(
            text(move || point_at().map_or_else(|| "0".to_owned(), |p| p.completed.to_string()))
                .text_xs()
                .font_weight(if is_today {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(move || {
                    let count = point_at().map_or(0, |p| p.completed);
                    if count > 0 {
                        colors::TEXT_PRIMARY
                    } else {
                        colors::TEXT_SECONDARY
                    }
                })
                .tabular_nums(),
        )
        .child(
            view()
                .h(px(BAR_MAX_HEIGHT_PX))
                .justify_end()
                .items_center()
                .child(
                    view()
                        .w(px(BAR_WIDTH_PX))
                        .h(move || {
                            let count = point_at().map_or(0, |p| p.completed);
                            px(bar_height_px(count, max_count.get()))
                        })
                        .rounded(px(6.0))
                        .bg(move || {
                            let count = point_at().map_or(0, |p| p.completed);
                            if count == 0 {
                                colors::TRACK
                            } else if is_today {
                                kpi::SAGE_ACCENT
                            } else {
                                colors::BORDER_EMPHASIZED
                            }
                        }),
                ),
        )
        .child(
            text(move || {
                point_at().map_or("", |p| {
                    format_weekday_short(p.date, is_today, active_locale.get())
                })
            })
            .text_xs()
            .font_weight(if is_today {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if is_today {
                colors::TEXT_PRIMARY
            } else {
                colors::TEXT_SECONDARY
            }),
        )
        .child(
            text(move || point_at().map_or_else(String::new, |p| format_day_month(p.date)))
                .text_xs()
                .text_color(colors::TEXT_SECONDARY)
                .tabular_nums(),
        )
}

fn weekly_chart_card(state: &InsightsUiState, active_locale: Memo<Locale>) -> impl IntoElement {
    let store = state.store;
    let today = state.today;
    let points = computed(move || {
        let day = today.get();
        store.with(|s| s.last_7_days(day))
    });
    let week_total = computed(move || {
        points.with(|pts| {
            pts.iter()
                .map(|p| p.completed)
                .fold(0_u64, u64::saturating_add)
        })
    });
    let max_count =
        computed(move || points.with(|pts| pts.iter().map(|p| p.completed).max().unwrap_or(0)));

    view()
        .rounded(radii::CONTAINER)
        .bg(colors::BACKGROUND_SURFACE)
        .border_1()
        .border_color(colors::BORDER_EMPHASIZED)
        .p_4()
        .gap_4()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    view()
                        .gap_1()
                        .child(
                            text(move || ui_text(active_locale.get()).insights_last_7_days_title)
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors::TEXT_PRIMARY),
                        )
                        .child(
                            text(move || ui_text(active_locale.get()).insights_last_7_days_caption)
                                .text_xs()
                                .text_color(colors::TEXT_SECONDARY),
                        ),
                )
                .child(
                    view()
                        .px_3()
                        .py_1()
                        .rounded(radii::PILL)
                        .bg(colors::BACKGROUND_MUTED)
                        .border_1()
                        .border_color(colors::BORDER)
                        .child(
                            text(move || {
                                format_week_total_pill(week_total.get(), active_locale.get())
                            })
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors::TEXT_PRIMARY)
                            .tabular_nums(),
                        ),
                ),
        )
        .child(when(
            move || week_total.get() == 0,
            move || {
                view()
                    .py(px(28.0))
                    .px_4()
                    .items_center()
                    .justify_center()
                    .child(
                        text(move || ui_text(active_locale.get()).insights_empty_history)
                            .text_sm()
                            .text_color(colors::TEXT_SECONDARY),
                    )
            },
        ))
        .child(when(
            move || week_total.get() > 0,
            move || {
                let mut row = view()
                    .flex_row()
                    .items_end()
                    .justify_between()
                    .gap_2()
                    .pt_2();
                for idx in 0..7 {
                    row = row.child(chart_bar_column(idx, points, max_count, active_locale));
                }
                row
            },
        ))
}

fn data_footer_row(state: InsightsUiState, active_locale: Memo<Locale>) -> impl IntoElement {
    let store = state.store;
    let load_error = state.load_error;
    let confirming = state.confirming_clear;
    let is_empty =
        computed(move || store.with(|s| s.days.is_empty()) && load_error.with(Option::is_none));

    let start_state = state.clone();
    let cancel_state = state.clone();
    let confirm_state = state;

    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            text(move || ui_text(active_locale.get()).insights_privacy_note)
                .text_xs()
                .text_color(colors::TEXT_SECONDARY),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(when(
                    move || !confirming.get(),
                    move || {
                        let s = start_state.clone();
                        destructive_button_with_disabled(
                            move || ui_text(active_locale.get()).insights_clear_history,
                            move || is_empty.get(),
                            move || s.start_confirm_clear(),
                        )
                    },
                ))
                .child(when(
                    move || confirming.get(),
                    move || {
                        let c_cancel = cancel_state.clone();
                        let c_confirm = confirm_state.clone();
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(compact_secondary_button(
                                move || ui_text(active_locale.get()).insights_clear_cancel,
                                move || c_cancel.cancel_clear(),
                            ))
                            .child(destructive_button(
                                move || ui_text(active_locale.get()).insights_clear_confirm,
                                move || c_confirm.confirm_clear(),
                            ))
                    },
                )),
        )
}

/// Builds the Settings `Insights` tab containing the summary card, 7-day chart, and local data footer.
pub(crate) fn insights_section(
    state: InsightsUiState,
    active_locale: Memo<Locale>,
    animate: bool,
) -> impl IntoElement {
    view()
        .gap_4()
        .child(stagger_item(
            0,
            animate,
            summary_card(&state, active_locale),
        ))
        .child(stagger_item(
            1,
            animate,
            weekly_chart_card(&state, active_locale),
        ))
        .child(stagger_item(
            2,
            animate,
            data_footer_row(state, active_locale),
        ))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};

    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;
    use sye_core::config::BreakType;
    use sye_core::scheduler::{SchedulerState, StatusSnapshot};
    use sye_core::{BreakInsightEvent, InsightOutcome};

    use super::*;
    use crate::settings::{
        SettingsStatusConfig, SettingsViewModel, build_settings_view_with_insights,
    };

    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct RepoTempDir {
        path: PathBuf,
    }

    impl RepoTempDir {
        fn new(label: &str) -> std::io::Result<Self> {
            let id = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join(".tmp")
                .join(format!(
                    "sye-ui-insights-{label}-{}-{id}",
                    std::process::id()
                ));
            fs::create_dir_all(&root)?;
            Ok(Self { path: root })
        }

        fn file(&self, name: &str) -> PathBuf {
            self.path.join(name)
        }
    }

    impl Drop for RepoTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    const fn ymd(year: i32, month: u8, day: u8) -> LocalDate {
        LocalDate { year, month, day }
    }

    #[test]
    fn format_today_rest_duration_matches_spec() {
        assert_eq!(format_today_rest_duration(0, Locale::En), "0s");
        assert_eq!(format_today_rest_duration(0, Locale::Vi), "0s");

        assert_eq!(format_today_rest_duration(1, Locale::En), "1s");
        assert_eq!(format_today_rest_duration(45, Locale::En), "45s");
        assert_eq!(format_today_rest_duration(45, Locale::Vi), "45g");

        assert_eq!(format_today_rest_duration(60, Locale::En), "1m 0s");
        assert_eq!(format_today_rest_duration(135, Locale::En), "2m 15s");
        assert_eq!(format_today_rest_duration(135, Locale::Vi), "2p 15g");
        assert_eq!(format_today_rest_duration(3599, Locale::En), "59m 59s");
        assert_eq!(format_today_rest_duration(3599, Locale::Vi), "59p 59g");

        assert_eq!(format_today_rest_duration(3600, Locale::En), "1h 0m");
        assert_eq!(format_today_rest_duration(3600, Locale::Vi), "1g 0p");
        assert_eq!(format_today_rest_duration(5400, Locale::En), "1h 30m");
        assert_eq!(format_today_rest_duration(5400, Locale::Vi), "1g 30p");
    }

    #[test]
    fn format_total_rest_duration_matches_spec() {
        assert_eq!(format_total_rest_duration(0, Locale::En), "0 min");
        assert_eq!(format_total_rest_duration(0, Locale::Vi), "0 phút");

        assert_eq!(format_total_rest_duration(1, Locale::En), "1 sec");
        assert_eq!(format_total_rest_duration(59, Locale::En), "59 sec");
        assert_eq!(format_total_rest_duration(59, Locale::Vi), "59 giây");

        assert_eq!(format_total_rest_duration(60, Locale::En), "1 min");
        assert_eq!(format_total_rest_duration(60, Locale::Vi), "1 phút");
        assert_eq!(format_total_rest_duration(3599, Locale::En), "59 min");
        assert_eq!(format_total_rest_duration(3599, Locale::Vi), "59 phút");

        assert_eq!(format_total_rest_duration(3600, Locale::En), "1.0 hrs");
        assert_eq!(format_total_rest_duration(3600, Locale::Vi), "1,0 giờ");
        assert_eq!(format_total_rest_duration(44_640, Locale::En), "12.4 hrs");
        assert_eq!(format_total_rest_duration(44_640, Locale::Vi), "12,4 giờ");
    }

    #[test]
    fn summary_and_weekday_formatters_cover_singular_plural_and_skipped_only() {
        let empty = InsightsSummary::default();
        assert_eq!(
            format_today_summary(&empty, Locale::En),
            "No breaks completed yet"
        );
        assert_eq!(
            format_today_summary(&empty, Locale::Vi),
            "Chưa có lần nghỉ nào"
        );
        assert_eq!(format_total_summary(&empty, Locale::En), "0 min · 0 breaks");
        assert_eq!(
            format_total_summary(&empty, Locale::Vi),
            "0 phút · 0 lần nghỉ"
        );

        let skipped_only = InsightsSummary {
            today_skipped: 1,
            ..InsightsSummary::default()
        };
        assert_eq!(
            format_today_summary(&skipped_only, Locale::En),
            "0 breaks · 1 skipped"
        );
        assert_eq!(
            format_today_summary(&skipped_only, Locale::Vi),
            "0 lần nghỉ · 1 bỏ qua"
        );

        let postponed_only = InsightsSummary {
            today_postponed: 2,
            ..InsightsSummary::default()
        };
        assert_eq!(
            format_today_summary(&postponed_only, Locale::En),
            "0 breaks · 2 postponed"
        );
        assert_eq!(
            format_today_summary(&postponed_only, Locale::Vi),
            "0 lần nghỉ · 2 hoãn"
        );

        let one_break = InsightsSummary {
            today_completed: 1,
            today_short_completed: 1,
            today_rest_secs: 20,
            total_rest_secs: 20,
            total_completed: 1,
            ..InsightsSummary::default()
        };
        assert_eq!(
            format_today_summary(&one_break, Locale::En),
            "1 break (1 short · 0 long) · 20s"
        );
        assert_eq!(
            format_total_summary(&one_break, Locale::En),
            "20 sec · 1 break"
        );

        let thursday = ymd(2026, 12, 3);
        assert_eq!(format_weekday_short(thursday, false, Locale::En), "Thu");
        assert_eq!(format_weekday_short(thursday, false, Locale::Vi), "T5");
        assert_eq!(format_weekday_short(thursday, true, Locale::En), "Today");
        assert_eq!(format_weekday_short(thursday, true, Locale::Vi), "Hôm nay");
    }

    #[test]
    fn nsh_headless_insights_direct_file_clear_and_tab_switch_resets_confirm()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = RepoTempDir::new("direct-clear")?;
        let cfg_path = dir.file("config.toml");
        let insights_path = dir.file("insights.toml");
        let today = ymd(2026, 12, 3);

        let mut store = InsightsStore::default();
        store.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Skipped,
                rest_secs: 0,
            },
        );
        store.save_to_path(&insights_path)?;

        static DIRECT_CFG: Mutex<Option<(PathBuf, PathBuf)>> = Mutex::new(None);
        {
            let mut g = DIRECT_CFG.lock().map_err(|e| e.to_string())?;
            *g = Some((cfg_path, insights_path.clone()));
        }

        #[component]
        fn TestDirectClearInsights() -> impl IntoElement {
            let Some((cfg_path, insights_path)) = DIRECT_CFG.lock().ok().and_then(|mut g| g.take())
            else {
                return view().into_element();
            };
            let vm = SettingsViewModel::load_with_locale(cfg_path, Locale::En);
            build_settings_view_with_insights(
                vm,
                Arc::new(Mutex::new(None)),
                false,
                SettingsStatusConfig::default(),
                SettingsInsightsConfig {
                    insights_path: Some(insights_path),
                    local_today: Some(Arc::new(|| ymd(2026, 12, 3))),
                    on_clear_insights: None,
                },
            )
            .into_element()
        }

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(920.0), Points(680.0)),
            ..EngineConfig::new(Root::of::<TestDirectClearInsights>())
        })
        .map_err(|e| e.to_string())?;

        app.wait_for("Insights")?;
        app.press("Insights")?;
        app.wait_for("0 breaks · 1 skipped")?;

        // Open confirm step, switch away and back -> confirm resets and file is reloaded
        app.press("Clear history")?;
        app.wait_for("Confirm clear?")?;
        app.press("Timing")?;
        app.wait_for("Break Schedule")?;

        let mut updated = InsightsStore::default();
        updated.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Completed,
                rest_secs: 20,
            },
        );
        updated.save_to_path(&insights_path)?;

        app.press("Insights")?;
        app.wait_for("1 break (1 short · 0 long) · 20s")?;
        app.wait_for("Clear history")?;
        assert!(!app.shows("Confirm clear?"));

        // Confirm clear directly writes empty InsightsStore to insights_path
        app.press("Clear history")?;
        app.press("Confirm clear?")?;
        app.wait_for("No breaks completed yet")?;
        assert!(
            InsightsStore::load_or_default(&insights_path)
                .0
                .days
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn nsh_headless_insights_empty_state_disables_clear_button()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = RepoTempDir::new("empty")?;
        let cfg_path = dir.file("config.toml");
        let insights_path = dir.file("insights.toml");

        static EMPTY_CFG: Mutex<Option<(PathBuf, PathBuf)>> = Mutex::new(None);
        {
            let mut g = EMPTY_CFG.lock().map_err(|e| e.to_string())?;
            *g = Some((cfg_path, insights_path));
        }

        #[component]
        fn TestEmptyInsights() -> impl IntoElement {
            let Some((cfg_path, insights_path)) = EMPTY_CFG.lock().ok().and_then(|mut g| g.take())
            else {
                return view().into_element();
            };
            let vm = SettingsViewModel::load_with_locale(cfg_path, Locale::En);
            build_settings_view_with_insights(
                vm,
                Arc::new(Mutex::new(None)),
                false,
                SettingsStatusConfig::default(),
                SettingsInsightsConfig {
                    insights_path: Some(insights_path),
                    local_today: Some(Arc::new(|| ymd(2026, 12, 3))),
                    on_clear_insights: None,
                },
            )
            .into_element()
        }

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(920.0), Points(680.0)),
            ..EngineConfig::new(Root::of::<TestEmptyInsights>())
        })
        .map_err(|e| e.to_string())?;

        app.wait_for("Insights")?;
        app.press("Insights")?;
        app.wait_for("No breaks completed yet")?;
        app.wait_for("0 min · 0 breaks")?;
        app.wait_for("No break history yet. Complete a break to start recording locally.")?;
        app.wait_for("Stored locally on this device only. Nothing is sent anywhere.")?;
        app.wait_for("Clear history")?;

        assert!(
            app.press("Clear history").is_err(),
            "Clear history button must be disabled when insights store is empty"
        );
        Ok(())
    }

    #[test]
    fn nsh_headless_insights_populated_7_days_and_no_extra_kpi_cards()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = RepoTempDir::new("populated")?;
        let cfg_path = dir.file("config.toml");
        let insights_path = dir.file("insights.toml");

        let today = ymd(2026, 12, 3); // Thursday
        let mut store = InsightsStore::default();
        for _ in 0..10 {
            store.record(
                ymd(2026, 11, 1),
                BreakInsightEvent {
                    break_type: BreakType::Long,
                    outcome: InsightOutcome::Completed,
                    rest_secs: 400,
                },
            );
        }
        for _ in 0..2 {
            store.record(
                ymd(2026, 11, 28),
                BreakInsightEvent {
                    break_type: BreakType::Short,
                    outcome: InsightOutcome::Completed,
                    rest_secs: 20,
                },
            );
        }
        for _ in 0..5 {
            store.record(
                today,
                BreakInsightEvent {
                    break_type: BreakType::Short,
                    outcome: InsightOutcome::Completed,
                    rest_secs: 20,
                },
            );
        }
        store.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Long,
                outcome: InsightOutcome::Completed,
                rest_secs: 35,
            },
        );
        for _ in 0..2 {
            store.record(
                today,
                BreakInsightEvent {
                    break_type: BreakType::Short,
                    outcome: InsightOutcome::Skipped,
                    rest_secs: 0,
                },
            );
        }
        store.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Postponed,
                rest_secs: 0,
            },
        );
        store.save_to_path(&insights_path)?;

        static POP_CFG: Mutex<Option<(PathBuf, PathBuf)>> = Mutex::new(None);
        {
            let mut g = POP_CFG.lock().map_err(|e| e.to_string())?;
            *g = Some((cfg_path, insights_path));
        }

        #[component]
        fn TestPopulatedInsights() -> impl IntoElement {
            let Some((cfg_path, insights_path)) = POP_CFG.lock().ok().and_then(|mut g| g.take())
            else {
                return view().into_element();
            };
            let vm = SettingsViewModel::load_with_locale(cfg_path, Locale::En);
            build_settings_view_with_insights(
                vm,
                Arc::new(Mutex::new(None)),
                false,
                SettingsStatusConfig::default(),
                SettingsInsightsConfig {
                    insights_path: Some(insights_path),
                    local_today: Some(Arc::new(|| ymd(2026, 12, 3))),
                    on_clear_insights: None,
                },
            )
            .into_element()
        }

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(920.0), Points(680.0)),
            ..EngineConfig::new(Root::of::<TestPopulatedInsights>())
        })
        .map_err(|e| e.to_string())?;

        app.wait_for("Insights")?;
        app.press("Insights")?;
        app.wait_for("Last 7 days")?;
        app.wait_for("6 breaks (5 short · 1 long) · 2m 15s · 2 skipped · 1 postponed")?;
        app.wait_for("1.2 hrs · 18 breaks")?;
        app.wait_for("8 breaks")?;
        app.wait_for("Today")?;
        app.wait_for("03/12")?;
        app.wait_for("27/11")?;
        app.wait_for("Fri")?;

        let kpi_short_count = app
            .screen()
            .layout_nodes()
            .iter()
            .filter(|n| {
                n.text
                    .as_ref()
                    .is_some_and(|t| t.text.visible_text() == "Short Break")
            })
            .count();
        assert_eq!(kpi_short_count, 1);

        app.press("Auto")?;
        app.press("EN")?;
        app.wait_for("Thống kê")?;
        app.wait_for("6 lần nghỉ (5 ngắn · 1 dài) · 2p 15g · 2 bỏ qua · 1 hoãn")?;
        app.wait_for("1,2 giờ · 18 lần nghỉ")?;
        app.wait_for("7 ngày gần nhất")?;
        app.wait_for("8 lần nghỉ")?;
        app.wait_for("Hôm nay")?;
        app.wait_for("T6")?;
        app.wait_for("Xóa lịch sử")?;
        Ok(())
    }

    #[test]
    fn nsh_headless_insights_two_step_clear_cancel_vs_confirm()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = RepoTempDir::new("clear-flow")?;
        let cfg_path = dir.file("config.toml");
        let insights_path = dir.file("insights.toml");
        let today = ymd(2026, 12, 3);

        let mut store = InsightsStore::default();
        store.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Completed,
                rest_secs: 20,
            },
        );
        store.save_to_path(&insights_path)?;

        let clear_calls = Arc::new(AtomicU64::new(0));
        let clear_calls_cb = Arc::clone(&clear_calls);
        let clear_path = insights_path.clone();

        static CLEAR_CFG: Mutex<Option<(PathBuf, PathBuf, ClearInsightsCallback)>> =
            Mutex::new(None);
        {
            let mut g = CLEAR_CFG.lock().map_err(|e| e.to_string())?;
            *g = Some((
                cfg_path,
                insights_path,
                Arc::new(move || {
                    clear_calls_cb.fetch_add(1, Ordering::SeqCst);
                    InsightsStore::default()
                        .save_to_path(&clear_path)
                        .map_err(|e| e.to_string())
                }),
            ));
        }

        #[component]
        fn TestClearFlowInsights() -> impl IntoElement {
            let Some((cfg_path, insights_path, on_clear)) =
                CLEAR_CFG.lock().ok().and_then(|mut g| g.take())
            else {
                return view().into_element();
            };
            let vm = SettingsViewModel::load_with_locale(cfg_path, Locale::En);
            build_settings_view_with_insights(
                vm,
                Arc::new(Mutex::new(None)),
                false,
                SettingsStatusConfig::default(),
                SettingsInsightsConfig {
                    insights_path: Some(insights_path),
                    local_today: Some(Arc::new(|| ymd(2026, 12, 3))),
                    on_clear_insights: Some(on_clear),
                },
            )
            .into_element()
        }

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(920.0), Points(680.0)),
            ..EngineConfig::new(Root::of::<TestClearFlowInsights>())
        })
        .map_err(|e| e.to_string())?;

        app.wait_for("Insights")?;
        app.press("Insights")?;
        app.wait_for("1 break (1 short · 0 long) · 20s")?;

        app.press("Clear history")?;
        app.wait_for("Cancel")?;
        app.wait_for("Confirm clear?")?;

        app.press("Cancel")?;
        app.wait_for("Clear history")?;
        assert!(!app.shows("Confirm clear?"));
        assert!(app.shows("1 break (1 short · 0 long) · 20s"));
        assert_eq!(clear_calls.load(Ordering::SeqCst), 0);

        app.press("Clear history")?;
        app.press("Confirm clear?")?;
        app.wait_for("No breaks completed yet")?;
        app.wait_for("0 min · 0 breaks")?;
        app.wait_for("Clear history")?;
        assert_eq!(clear_calls.load(Ordering::SeqCst), 1);
        assert!(
            app.press("Clear history").is_err(),
            "Clear history must become disabled after clearing all data"
        );
        Ok(())
    }

    #[test]
    fn nsh_headless_insights_clear_error_preserves_data_and_shows_banner()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = RepoTempDir::new("clear-err")?;
        let cfg_path = dir.file("config.toml");
        let insights_path = dir.file("insights.toml");
        let today = ymd(2026, 12, 3);

        let mut store = InsightsStore::default();
        store.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Completed,
                rest_secs: 20,
            },
        );
        store.save_to_path(&insights_path)?;

        static ERR_CFG: Mutex<Option<(PathBuf, PathBuf)>> = Mutex::new(None);
        {
            let mut g = ERR_CFG.lock().map_err(|e| e.to_string())?;
            *g = Some((cfg_path, insights_path));
        }

        #[component]
        fn TestClearErrInsights() -> impl IntoElement {
            let Some((cfg_path, insights_path)) = ERR_CFG.lock().ok().and_then(|mut g| g.take())
            else {
                return view().into_element();
            };
            let vm = SettingsViewModel::load_with_locale(cfg_path, Locale::En);
            build_settings_view_with_insights(
                vm,
                Arc::new(Mutex::new(None)),
                false,
                SettingsStatusConfig::default(),
                SettingsInsightsConfig {
                    insights_path: Some(insights_path),
                    local_today: Some(Arc::new(|| ymd(2026, 12, 3))),
                    on_clear_insights: Some(Arc::new(|| {
                        Err("daemon clear failed: disk full".to_owned())
                    })),
                },
            )
            .into_element()
        }

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(920.0), Points(680.0)),
            ..EngineConfig::new(Root::of::<TestClearErrInsights>())
        })
        .map_err(|e| e.to_string())?;

        app.wait_for("Insights")?;
        app.press("Insights")?;
        app.wait_for("1 break (1 short · 0 long) · 20s")?;
        app.press("Clear history")?;
        app.press("Confirm clear?")?;

        app.wait_for("daemon clear failed: disk full")?;
        app.wait_for("Clear history")?;
        assert!(!app.shows("Confirm clear?"));
        assert!(app.shows("1 break (1 short · 0 long) · 20s"));
        Ok(())
    }

    #[test]
    fn nsh_headless_insights_reloads_on_status_snapshot_change()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = RepoTempDir::new("live-reload")?;
        let cfg_path = dir.file("config.toml");
        let insights_path = dir.file("insights.toml");
        let today = ymd(2026, 12, 3);

        let initial_store = InsightsStore::default();
        initial_store.save_to_path(&insights_path)?;

        let initial_snap = StatusSnapshot {
            state: SchedulerState::Waiting,
            enabled: true,
            next_break_type: Some(BreakType::Short),
            next_break_name: None,
            seconds_until_next_break: 600,
            consecutive_skips: 0,
            daemon_version: None,
            insights: Some(initial_store.summary(today)),
        };

        let polled_snap = Arc::new(Mutex::new(Some(initial_snap.clone())));
        let polled_reader = Arc::clone(&polled_snap);

        struct LiveReloadFixture {
            cfg_path: PathBuf,
            insights_path: PathBuf,
            initial: StatusSnapshot,
            source: Arc<Mutex<Option<StatusSnapshot>>>,
        }

        static LIVE_CFG: Mutex<Option<LiveReloadFixture>> = Mutex::new(None);
        {
            let mut g = LIVE_CFG.lock().map_err(|e| e.to_string())?;
            *g = Some(LiveReloadFixture {
                cfg_path,
                insights_path: insights_path.clone(),
                initial: initial_snap,
                source: polled_reader,
            });
        }

        #[component]
        fn TestLiveReloadInsights() -> impl IntoElement {
            let Some(fixture) = LIVE_CFG.lock().ok().and_then(|mut g| g.take()) else {
                return view().into_element();
            };
            let vm = SettingsViewModel::load_with_locale(fixture.cfg_path, Locale::En);
            build_settings_view_with_insights(
                vm,
                Arc::new(Mutex::new(None)),
                false,
                SettingsStatusConfig {
                    initial_status: Some(fixture.initial),
                    daemon_expected: false,
                    on_poll_status: Some(Arc::new(move || {
                        fixture.source.lock().ok().and_then(|g| g.clone())
                    })),
                },
                SettingsInsightsConfig {
                    insights_path: Some(fixture.insights_path),
                    local_today: Some(Arc::new(|| ymd(2026, 12, 3))),
                    on_clear_insights: None,
                },
            )
            .into_element()
        }

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(920.0), Points(680.0)),
            ..EngineConfig::new(Root::of::<TestLiveReloadInsights>())
        })
        .map_err(|e| e.to_string())?;

        app.wait_for("Insights")?;
        app.press("Insights")?;
        app.wait_for("No breaks completed yet")?;

        let mut updated = InsightsStore::default();
        updated.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Completed,
                rest_secs: 20,
            },
        );
        updated.save_to_path(&insights_path)?;

        if let Ok(mut guard) = polled_snap.lock() {
            *guard = Some(StatusSnapshot {
                state: SchedulerState::Waiting,
                enabled: true,
                next_break_type: Some(BreakType::Short),
                next_break_name: None,
                seconds_until_next_break: 599,
                consecutive_skips: 0,
                daemon_version: None,
                insights: Some(updated.summary(today)),
            });
        }

        app.wait_for("1 break (1 short · 0 long) · 20s")?;
        Ok(())
    }

    #[test]
    fn nsh_headless_insights_rolls_over_midnight_when_yesterday_had_zero_breaks()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = RepoTempDir::new("midnight-rollover")?;
        let cfg_path = dir.file("config.toml");
        let insights_path = dir.file("insights.toml");
        let day1 = ymd(2026, 12, 3);
        let day2 = ymd(2026, 12, 4);

        let mut store = InsightsStore::default();
        store.record(
            ymd(2026, 12, 1),
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Completed,
                rest_secs: 20,
            },
        );
        store.save_to_path(&insights_path)?;

        let current_day = Arc::new(Mutex::new(day1));
        let day_reader = Arc::clone(&current_day);

        let steady_snap = StatusSnapshot {
            state: SchedulerState::Waiting,
            enabled: true,
            next_break_type: Some(BreakType::Short),
            next_break_name: None,
            seconds_until_next_break: 600,
            consecutive_skips: 0,
            daemon_version: None,
            insights: Some(store.summary(day1)),
        };

        struct MidnightFixture {
            cfg_path: PathBuf,
            insights_path: PathBuf,
            snap: StatusSnapshot,
            day_reader: Arc<Mutex<LocalDate>>,
        }

        static MIDNIGHT_CFG: Mutex<Option<MidnightFixture>> = Mutex::new(None);
        {
            let mut g = MIDNIGHT_CFG.lock().map_err(|e| e.to_string())?;
            *g = Some(MidnightFixture {
                cfg_path,
                insights_path,
                snap: steady_snap,
                day_reader,
            });
        }

        #[component]
        fn TestMidnightRolloverInsights() -> impl IntoElement {
            let Some(fixture) = MIDNIGHT_CFG.lock().ok().and_then(|mut g| g.take()) else {
                return view().into_element();
            };
            let vm = SettingsViewModel::load_with_locale(fixture.cfg_path, Locale::En);
            let snap_clone = fixture.snap.clone();
            let day_cb = fixture.day_reader;
            build_settings_view_with_insights(
                vm,
                Arc::new(Mutex::new(None)),
                false,
                SettingsStatusConfig {
                    initial_status: Some(fixture.snap),
                    daemon_expected: false,
                    on_poll_status: Some(Arc::new(move || Some(snap_clone.clone()))),
                },
                SettingsInsightsConfig {
                    insights_path: Some(fixture.insights_path),
                    local_today: Some(Arc::new(move || {
                        day_cb.lock().map_or_else(|_| ymd(2026, 12, 3), |g| *g)
                    })),
                    on_clear_insights: None,
                },
            )
            .into_element()
        }

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(920.0), Points(680.0)),
            ..EngineConfig::new(Root::of::<TestMidnightRolloverInsights>())
        })
        .map_err(|e| e.to_string())?;

        app.wait_for("Insights")?;
        app.press("Insights")?;
        app.wait_for("03/12")?;
        assert!(!app.shows("04/12"));

        // Flip date past midnight while the daemon snapshot itself remains identical.
        if let Ok(mut g) = current_day.lock() {
            *g = day2;
        }
        app.wait_for("04/12")?;
        Ok(())
    }

    #[test]
    fn nsh_headless_insights_unsupported_schema_shows_warning_and_allows_clear()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = RepoTempDir::new("unsupported-schema")?;
        let cfg_path = dir.file("config.toml");
        let insights_path = dir.file("insights.toml");
        fs::write(&insights_path, "schema_version = 99\n")?;

        static UNSUPPORTED_CFG: Mutex<Option<(PathBuf, PathBuf)>> = Mutex::new(None);
        {
            let mut g = UNSUPPORTED_CFG.lock().map_err(|e| e.to_string())?;
            *g = Some((cfg_path, insights_path.clone()));
        }

        #[component]
        fn TestUnsupportedSchemaInsights() -> impl IntoElement {
            let Some((cfg_path, insights_path)) =
                UNSUPPORTED_CFG.lock().ok().and_then(|mut g| g.take())
            else {
                return view().into_element();
            };
            let vm = SettingsViewModel::load_with_locale(cfg_path, Locale::En);
            build_settings_view_with_insights(
                vm,
                Arc::new(Mutex::new(None)),
                false,
                SettingsStatusConfig::default(),
                SettingsInsightsConfig {
                    insights_path: Some(insights_path),
                    local_today: Some(Arc::new(|| ymd(2026, 12, 3))),
                    on_clear_insights: None,
                },
            )
            .into_element()
        }

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(920.0), Points(680.0)),
            ..EngineConfig::new(Root::of::<TestUnsupportedSchemaInsights>())
        })
        .map_err(|e| e.to_string())?;

        app.wait_for("Insights")?;
        // Banner warning should only appear when viewing Insights tab if config itself is valid.
        assert!(!app.shows("unsupported insights schema_version 99"));

        app.press("Insights")?;
        app.wait_for("unsupported insights schema_version 99; expected 1")?;

        // Clear button must remain enabled so the user can reset the unreadable/newer file.
        app.press("Clear history")?;
        app.wait_for("Confirm clear?")?;
        app.press("Confirm clear?")?;

        app.wait_for("Clear history")?;
        assert!(!app.shows("unsupported insights schema_version 99; expected 1"));
        assert!(
            app.press("Clear history").is_err(),
            "Clear history must disable after file has been reset to schema_version 1"
        );
        let (reloaded, err) = InsightsStore::load_or_default(&insights_path);
        assert_eq!(err, None);
        assert_eq!(reloaded, InsightsStore::default());
        Ok(())
    }
}

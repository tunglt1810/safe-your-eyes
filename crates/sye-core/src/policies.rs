use std::time::Duration;

use crate::config::{DoNotDisturbConfig, SkipLimitConfig, SmartPauseConfig};
use crate::scheduler::SchedulerState;

pub const ACTIVE_POSTPONE_SECS: u64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartPauseDecision {
    None,
    PauseResting,
    ResumeCreditBack { credit: Duration },
    ResumeResetCycle,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SmartPausePolicy {
    idle_paused: bool,
    idle_origin: Option<Duration>,
}

impl SmartPausePolicy {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            idle_paused: false,
            idle_origin: None,
        }
    }

    pub const fn reset(&mut self) {
        self.idle_paused = false;
        self.idle_origin = None;
    }

    #[must_use]
    pub(crate) const fn is_idle_paused(&self) -> bool {
        self.idle_paused
    }

    #[must_use]
    pub fn evaluate_idle(
        &mut self,
        cfg: &SmartPauseConfig,
        state: SchedulerState,
        now: Duration,
        current_idle: Duration,
        short_break_interval_secs: u64,
    ) -> SmartPauseDecision {
        if !cfg.enabled {
            self.reset();
            return SmartPauseDecision::None;
        }

        let threshold = Duration::from_secs(cfg.idle_threshold_secs);

        if state == SchedulerState::Waiting && !self.idle_paused {
            if current_idle >= threshold {
                self.idle_paused = true;
                self.idle_origin = Some(now.saturating_sub(current_idle));
                return SmartPauseDecision::PauseResting;
            }
            return SmartPauseDecision::None;
        }

        if state == SchedulerState::Resting && self.idle_paused {
            if current_idle < threshold {
                let total_idle = self
                    .idle_origin
                    .map_or(Duration::ZERO, |origin| now.saturating_sub(origin));
                self.reset();
                if total_idle < Duration::from_secs(short_break_interval_secs) {
                    return SmartPauseDecision::ResumeCreditBack { credit: total_idle };
                }
                return SmartPauseDecision::ResumeResetCycle;
            }
            return SmartPauseDecision::None;
        }

        SmartPauseDecision::None
    }

    #[must_use]
    pub fn should_postpone_if_active(
        cfg: &SmartPauseConfig,
        current_idle: Duration,
    ) -> Option<Duration> {
        let limit = Duration::from_secs(ACTIVE_POSTPONE_SECS);
        if cfg.enabled && cfg.postpone_if_active && current_idle < limit {
            Some(limit)
        } else {
            None
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DndContext {
    pub is_fullscreen: bool,
    pub active_window_class: Option<String>,
    pub active_process_name: Option<String>,
    pub active_executable_path: Option<String>,
    pub on_battery: bool,
    pub system_inhibited: bool,
    pub game_detected: bool,
    pub meeting_detected: bool,
    pub meeting_app_names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DndReason {
    OnBattery,
    SkipWindow,
    Meeting,
    Fullscreen,
    Gaming,
    SystemInhibited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DndDecision {
    Allow,
    Suppress(DndReason),
}

impl DndDecision {
    #[must_use]
    pub const fn should_suppress(self) -> bool {
        matches!(self, Self::Suppress(_))
    }
}

const EXCLUDED_GAME_PROCESSES: &[&str] = &[
    "steam",
    "steam_osx",
    "steam helper",
    "steamwebhelper",
    "epicgameslauncher",
    "epicgameslauncher-mac-shipping",
    "epicwebhelper",
    "riotclientservices",
    "riotclientux",
    "riotclientcrashhandler",
    "battle.net",
    "goggalaxy",
    "gog galaxy",
    "galaxyclient",
    "upc",
    "ubisoftconnect",
    "eadesktop",
    "eaapp",
    "eabackgroundservice",
    "heroic",
    "lutris",
    "crashreportclient",
    "unity",
    "unity hub",
    "unrealeditor",
    "ue4editor",
    "ue5editor",
    "godot",
];

const EXCLUDED_GAME_PATH_SEGMENTS: &[&str] = &[
    "/epic games/launcher/",
    "/riot games/riot client/",
    "/battle.net/agent/",
];

const GAME_PATH_SEGMENTS: &[&str] = &[
    "/steamapps/common/",
    "/epic games/",
    "/riot games/",
    "/xboxgames/",
    "/gog galaxy/games/",
    "/gog games/",
    "/ubisoft game launcher/games/",
    "/ea games/",
    "/origin games/",
    "/heroic/games/",
    "/lutris/",
];

const GAME_WINDOW_CLASSES: &[&str] = &[
    "unrealwindow",
    "unitywndclass",
    "riotwindowclass",
    "valve001",
    "cryengine",
    "gamescope",
    "retroarch",
    "lwjgl",
];

const KNOWN_GAME_PROCESSES: &[&str] = &[
    "league of legends",
    "valorant-win64-shipping",
    "genshinimpact",
    "starrail",
    "zenlesszonezero",
    "cs2",
    "dota2",
    "overwatch",
    "r5apex",
    "fortniteclient-win64-shipping",
    "robloxplayerbeta",
    "eldenring",
    "baldursgate3",
    "bg3",
    "bg3_dx11",
    "cyberpunk2077",
    "gta5",
    "hl2",
    "wow",
    "wowclassic",
    "ffxiv_dx11",
    "hearthstone",
    "starcraft ii",
    "diablo iv",
    "minecraft.windows",
];

#[must_use]
pub fn is_gaming_candidate(
    window_class: Option<&str>,
    process_name: Option<&str>,
    executable_path: Option<&str>,
) -> bool {
    let process_stem = process_name
        .map(normalize_process_stem)
        .filter(|s| !s.is_empty());
    if process_stem
        .as_deref()
        .is_some_and(|stem| EXCLUDED_GAME_PROCESSES.contains(&stem))
    {
        return false;
    }

    if let Some(path) = executable_path {
        let normalized_path = path.trim().replace('\\', "/").to_lowercase();
        if EXCLUDED_GAME_PATH_SEGMENTS
            .iter()
            .any(|seg| normalized_path.contains(seg))
        {
            return false;
        }
        if GAME_PATH_SEGMENTS
            .iter()
            .any(|seg| normalized_path.contains(seg))
        {
            return true;
        }
    }

    if let Some(window_class) = window_class {
        let lower = window_class.trim().to_lowercase();
        if lower.starts_with("steam_app_") || GAME_WINDOW_CLASSES.contains(&lower.as_str()) {
            return true;
        }
    }

    process_stem
        .as_deref()
        .is_some_and(|stem| KNOWN_GAME_PROCESSES.contains(&stem))
}

#[must_use]
pub fn is_excluded_game_process(process_name: Option<&str>) -> bool {
    process_name
        .map(normalize_process_stem)
        .is_some_and(|stem| EXCLUDED_GAME_PROCESSES.contains(&stem.as_str()))
}

#[must_use]
pub fn is_gaming_context(ctx: &DndContext) -> bool {
    ctx.game_detected
        || is_gaming_candidate(
            ctx.active_window_class.as_deref(),
            ctx.active_process_name.as_deref(),
            ctx.active_executable_path.as_deref(),
        )
}

pub(crate) fn normalize_process_stem(name: &str) -> String {
    let trimmed = name.trim();
    let lower = trimmed.to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_owned()
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DoNotDisturbPolicy;

impl DoNotDisturbPolicy {
    #[must_use]
    pub fn evaluate(cfg: &DoNotDisturbConfig, ctx: &DndContext) -> DndDecision {
        if !cfg.needs_query() {
            return DndDecision::Allow;
        }
        if cfg.enabled && cfg.while_on_battery && ctx.on_battery {
            return DndDecision::Suppress(DndReason::OnBattery);
        }
        if cfg.enabled && matches_context_window(ctx, &cfg.skip_break_windows) {
            return DndDecision::Suppress(DndReason::SkipWindow);
        }
        if cfg.while_in_meeting
            && crate::meeting::is_meeting_context(ctx)
            && !is_meeting_allowed_by_windows(ctx, &cfg.take_break_windows)
        {
            return DndDecision::Suppress(DndReason::Meeting);
        }
        if matches_context_window(ctx, &cfg.take_break_windows) {
            return DndDecision::Allow;
        }
        if cfg.enabled && ctx.is_fullscreen {
            return DndDecision::Suppress(DndReason::Fullscreen);
        }
        if cfg.while_gaming && is_gaming_context(ctx) {
            return DndDecision::Suppress(DndReason::Gaming);
        }
        if cfg.enabled && ctx.system_inhibited {
            return DndDecision::Suppress(DndReason::SystemInhibited);
        }
        DndDecision::Allow
    }
}

fn app_matches_any_needle(app: &str, needles: &[String]) -> bool {
    let trimmed = app.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_lowercase();
    let owner = crate::meeting::call_helper_owner_app(Some(trimmed));
    needles
        .iter()
        .any(|needle| lower.contains(needle) || owner.is_some_and(|o| o.contains(needle)))
}

fn is_meeting_allowed_by_windows(ctx: &DndContext, take_break_windows: &[String]) -> bool {
    if take_break_windows.is_empty() {
        return false;
    }
    let needles: Vec<String> = take_break_windows
        .iter()
        .map(|pattern| pattern.trim())
        .filter(|pattern| !pattern.is_empty())
        .map(str::to_lowercase)
        .collect();
    if needles.is_empty() {
        return false;
    }

    let helper_active = ctx
        .active_process_name
        .as_deref()
        .filter(|name| crate::meeting::is_active_call_helper_process(Some(name)));

    if ctx.meeting_app_names.is_empty() {
        if ctx.meeting_detected {
            return false;
        }
        return helper_active.is_some_and(|name| app_matches_any_needle(name, &needles));
    }

    ctx.meeting_app_names
        .iter()
        .all(|app| app_matches_any_needle(app, &needles))
        && helper_active.is_none_or(|name| app_matches_any_needle(name, &needles))
}

fn matches_context_window(ctx: &DndContext, patterns: &[String]) -> bool {
    if patterns.is_empty() {
        return false;
    }
    let candidates: Vec<String> = [
        ctx.active_window_class.as_deref(),
        ctx.active_process_name.as_deref(),
        crate::meeting::call_helper_owner_app(ctx.active_process_name.as_deref()),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|candidate| !candidate.is_empty())
    .map(str::to_lowercase)
    .collect();
    if candidates.is_empty() {
        return false;
    }
    patterns.iter().any(|pattern| {
        let trimmed = pattern.trim();
        if trimmed.is_empty() {
            return false;
        }
        let needle = trimmed.to_lowercase();
        candidates
            .iter()
            .any(|candidate| candidate.contains(&needle))
    })
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SkipLimitPolicy {
    consecutive_skips: u32,
}

impl SkipLimitPolicy {
    #[must_use]
    pub const fn new(initial_count: u32) -> Self {
        Self {
            consecutive_skips: initial_count,
        }
    }

    #[must_use]
    pub const fn count(&self) -> u32 {
        self.consecutive_skips
    }

    pub const fn record_skip(&mut self) {
        self.consecutive_skips = self.consecutive_skips.saturating_add(1);
    }

    pub const fn record_postpone(&mut self) {
        self.consecutive_skips = self.consecutive_skips.saturating_add(1);
    }

    pub const fn record_completed_break(&mut self) {
        self.consecutive_skips = 0;
    }

    #[must_use]
    pub const fn controls_disabled(&self, cfg: &SkipLimitConfig) -> bool {
        cfg.enabled && self.consecutive_skips >= cfg.max_skips
    }

    #[must_use]
    pub fn status_label_localized(
        &self,
        cfg: &SkipLimitConfig,
        locale: crate::i18n::Locale,
    ) -> Option<String> {
        if !cfg.enabled {
            return None;
        }
        if self.consecutive_skips == 0 && cfg.max_skips > 0 {
            return None;
        }
        let text = match locale {
            crate::i18n::Locale::En => format!(
                "Skipped or postponed {}/{} breaks in a row",
                self.consecutive_skips, cfg.max_skips
            ),
            crate::i18n::Locale::Vi => format!(
                "Đã bỏ qua hoặc hoãn {}/{} lần nghỉ liên tiếp",
                self.consecutive_skips, cfg.max_skips
            ),
        };
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_pause_disabled_is_noop() {
        let mut policy = SmartPausePolicy::new();
        let cfg = SmartPauseConfig {
            enabled: false,
            idle_threshold_secs: 5,
            postpone_if_active: true,
        };
        assert_eq!(
            policy.evaluate_idle(
                &cfg,
                SchedulerState::Waiting,
                Duration::from_secs(100),
                Duration::from_secs(30),
                900,
            ),
            SmartPauseDecision::None
        );
        assert_eq!(
            SmartPausePolicy::should_postpone_if_active(&cfg, Duration::ZERO),
            None
        );
    }

    #[test]
    fn smart_pause_enters_resting_and_credits_or_resets() {
        let mut policy = SmartPausePolicy::new();
        assert_eq!(SmartPauseConfig::default().idle_threshold_secs, 300);
        let cfg = SmartPauseConfig {
            idle_threshold_secs: 5,
            ..SmartPauseConfig::default()
        };

        assert_eq!(
            policy.evaluate_idle(
                &cfg,
                SchedulerState::Waiting,
                Duration::from_secs(100),
                Duration::from_secs(4),
                900,
            ),
            SmartPauseDecision::None
        );
        assert_eq!(
            policy.evaluate_idle(
                &cfg,
                SchedulerState::Waiting,
                Duration::from_secs(105),
                Duration::from_secs(5),
                900,
            ),
            SmartPauseDecision::PauseResting
        );
        assert_eq!(
            policy.evaluate_idle(
                &cfg,
                SchedulerState::Resting,
                Duration::from_secs(220),
                Duration::from_secs(0),
                900,
            ),
            SmartPauseDecision::ResumeCreditBack {
                credit: Duration::from_secs(120),
            }
        );

        assert_eq!(
            policy.evaluate_idle(
                &cfg,
                SchedulerState::Waiting,
                Duration::from_secs(500),
                Duration::from_secs(5),
                900,
            ),
            SmartPauseDecision::PauseResting
        );
        assert_eq!(
            policy.evaluate_idle(
                &cfg,
                SchedulerState::Resting,
                Duration::from_secs(1395),
                Duration::from_secs(0),
                900,
            ),
            SmartPauseDecision::ResumeResetCycle
        );
    }

    #[test]
    fn smart_pause_does_not_resume_manual_stop_or_external_resting() {
        let mut policy = SmartPausePolicy::new();
        let cfg = SmartPauseConfig::default();

        assert_eq!(
            policy.evaluate_idle(
                &cfg,
                SchedulerState::Resting,
                Duration::from_secs(50),
                Duration::from_secs(0),
                900,
            ),
            SmartPauseDecision::None
        );
        assert_eq!(
            policy.evaluate_idle(
                &cfg,
                SchedulerState::Stopped,
                Duration::from_secs(50),
                Duration::from_secs(0),
                900,
            ),
            SmartPauseDecision::None
        );

        let _ = policy.evaluate_idle(
            &cfg,
            SchedulerState::Waiting,
            Duration::from_secs(100),
            Duration::from_secs(10),
            900,
        );
        policy.reset();
        assert_eq!(
            policy.evaluate_idle(
                &cfg,
                SchedulerState::Resting,
                Duration::from_secs(120),
                Duration::from_secs(0),
                900,
            ),
            SmartPauseDecision::None
        );
    }

    #[test]
    fn smart_pause_postpone_if_active_and_no_underflow() {
        let mut policy = SmartPausePolicy::new();
        let cfg = SmartPauseConfig {
            enabled: true,
            idle_threshold_secs: 5,
            postpone_if_active: true,
        };
        assert_eq!(
            SmartPausePolicy::should_postpone_if_active(&cfg, Duration::from_secs(0)),
            Some(Duration::from_secs(2))
        );
        assert_eq!(
            SmartPausePolicy::should_postpone_if_active(&cfg, Duration::from_secs(1)),
            Some(Duration::from_secs(2))
        );
        assert_eq!(
            SmartPausePolicy::should_postpone_if_active(&cfg, Duration::from_secs(2)),
            None
        );
        assert_eq!(
            policy.evaluate_idle(
                &cfg,
                SchedulerState::Waiting,
                Duration::ZERO,
                Duration::from_secs(10),
                900,
            ),
            SmartPauseDecision::PauseResting
        );
    }

    #[test]
    fn dnd_precedence_and_matching_rules() {
        let disabled = DoNotDisturbConfig {
            enabled: false,
            while_on_battery: true,
            while_gaming: false,
            while_in_meeting: false,
            skip_break_windows: vec!["vlc".to_owned()],
            take_break_windows: Vec::new(),
        };
        let full_ctx = DndContext {
            is_fullscreen: true,
            active_window_class: Some("VLC Media Player".to_owned()),
            on_battery: true,
            system_inhibited: true,
            game_detected: true,
            meeting_detected: true,
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&disabled, &full_ctx),
            DndDecision::Allow
        );

        let cfg = DoNotDisturbConfig {
            enabled: true,
            while_on_battery: true,
            while_gaming: true,
            while_in_meeting: true,
            skip_break_windows: vec!["vlc".to_owned(), String::new(), "   ".to_owned()],
            take_break_windows: vec!["vlc".to_owned(), "code".to_owned()],
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&cfg, &full_ctx),
            DndDecision::Suppress(DndReason::OnBattery)
        );

        let both_lists = DndContext {
            active_window_class: Some("VLC Media Player".to_owned()),
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&cfg, &both_lists),
            DndDecision::Suppress(DndReason::SkipWindow)
        );

        let allowed_fullscreen = DndContext {
            is_fullscreen: true,
            active_window_class: Some("Code-OSS".to_owned()),
            system_inhibited: true,
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&cfg, &allowed_fullscreen),
            DndDecision::Allow
        );

        let firefox_full = DndContext {
            is_fullscreen: true,
            active_window_class: Some("Firefox".to_owned()),
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&cfg, &firefox_full),
            DndDecision::Suppress(DndReason::Fullscreen)
        );

        let inhibited = DndContext {
            system_inhibited: true,
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&cfg, &inhibited),
            DndDecision::Suppress(DndReason::SystemInhibited)
        );
    }

    #[test]
    fn gaming_auto_detection_handles_os_signals_paths_classes_and_overrides() {
        let gaming_only = DoNotDisturbConfig {
            enabled: false,
            while_gaming: true,
            while_in_meeting: false,
            while_on_battery: true,
            skip_break_windows: Vec::new(),
            take_break_windows: vec!["allowedgame".to_owned()],
        };

        let os_signal = DndContext {
            game_detected: true,
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&gaming_only, &os_signal),
            DndDecision::Suppress(DndReason::Gaming)
        );

        let steam_windowed = DndContext {
            active_process_name: Some("Hades2.exe".to_owned()),
            active_executable_path: Some(
                r"C:\Program Files (x86)\Steam\steamapps\common\Hades II\Ship\Hades2.exe"
                    .to_owned(),
            ),
            ..DndContext::default()
        };
        assert!(is_gaming_context(&steam_windowed));
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&gaming_only, &steam_windowed),
            DndDecision::Suppress(DndReason::Gaming)
        );

        let steam_client = DndContext {
            active_process_name: Some("steamwebhelper.exe".to_owned()),
            active_executable_path: Some(
                r"C:\Program Files (x86)\Steam\steamapps\common\steamwebhelper.exe".to_owned(),
            ),
            ..DndContext::default()
        };
        assert!(!is_gaming_context(&steam_client));
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&gaming_only, &steam_client),
            DndDecision::Allow
        );

        let unity_editor = DndContext {
            active_process_name: Some("Unity.exe".to_owned()),
            active_window_class: Some("UnityWndClass".to_owned()),
            ..DndContext::default()
        };
        assert!(!is_gaming_context(&unity_editor));

        assert!(is_excluded_game_process(Some("steam_osx")));
        assert!(is_excluded_game_process(Some("EpicGamesLauncher.exe")));
        assert!(is_excluded_game_process(Some("GalaxyClient")));
        assert!(is_excluded_game_process(Some("Heroic")));
        assert!(!is_excluded_game_process(Some("Hades2.exe")));
        assert!(!is_excluded_game_process(None));

        assert!(!is_gaming_candidate(
            None,
            Some("SomeHelper.exe"),
            Some(
                r"C:\Program Files (x86)\Epic Games\Launcher\Engine\Binaries\Win64\SomeHelper.exe"
            ),
        ));
        assert!(!is_gaming_candidate(
            None,
            Some("RiotHelper.exe"),
            Some(r"C:\Riot Games\Riot Client\RiotHelper.exe"),
        ));
        assert!(!is_gaming_candidate(
            None,
            Some("Agent.exe"),
            Some(r"C:\ProgramData\Battle.net\Agent\Agent.exe"),
        ));
        assert!(is_gaming_candidate(
            None,
            Some("FortniteClient.exe"),
            Some(r"C:\Program Files\Epic Games\Fortnite\FortniteGame\Binaries\FortniteClient.exe"),
        ));

        let linux_steam_class = DndContext {
            active_window_class: Some("steam_app_1091500".to_owned()),
            ..DndContext::default()
        };
        assert!(is_gaming_context(&linux_steam_class));

        let known_exe = DndContext {
            active_process_name: Some("VALORANT-Win64-Shipping.exe".to_owned()),
            ..DndContext::default()
        };
        assert!(is_gaming_context(&known_exe));

        let non_game_fullscreen = DndContext {
            is_fullscreen: true,
            active_process_name: Some("firefox".to_owned()),
            on_battery: true,
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&gaming_only, &non_game_fullscreen),
            DndDecision::Allow
        );

        let overridden_game = DndContext {
            active_process_name: Some("AllowedGame.exe".to_owned()),
            game_detected: true,
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&gaming_only, &overridden_game),
            DndDecision::Allow
        );

        let gaming_disabled = DoNotDisturbConfig {
            enabled: false,
            while_gaming: false,
            while_in_meeting: false,
            ..DoNotDisturbConfig::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&gaming_disabled, &os_signal),
            DndDecision::Allow
        );
    }

    #[test]
    fn skip_limit_tracks_locks_and_resets() {
        let disabled = SkipLimitConfig {
            enabled: false,
            max_skips: 2,
        };
        let mut policy = SkipLimitPolicy::new(0);
        for _ in 0..5 {
            policy.record_skip();
        }
        assert!(!policy.controls_disabled(&disabled));
        assert_eq!(
            policy.status_label_localized(&disabled, crate::i18n::Locale::En),
            None
        );

        let enabled = SkipLimitConfig {
            enabled: true,
            max_skips: 2,
        };
        let mut policy = SkipLimitPolicy::new(0);
        assert!(!policy.controls_disabled(&enabled));
        assert_eq!(
            policy.status_label_localized(&enabled, crate::i18n::Locale::En),
            None
        );

        policy.record_skip();
        assert!(!policy.controls_disabled(&enabled));
        assert_eq!(
            policy
                .status_label_localized(&enabled, crate::i18n::Locale::En)
                .as_deref(),
            Some("Skipped or postponed 1/2 breaks in a row")
        );

        policy.record_postpone();
        assert!(policy.controls_disabled(&enabled));
        assert_eq!(
            policy
                .status_label_localized(&enabled, crate::i18n::Locale::En)
                .as_deref(),
            Some("Skipped or postponed 2/2 breaks in a row")
        );

        policy.record_completed_break();
        assert_eq!(policy.count(), 0);
        assert!(!policy.controls_disabled(&enabled));
        assert_eq!(
            policy.status_label_localized(&enabled, crate::i18n::Locale::En),
            None
        );

        let mut max_policy = SkipLimitPolicy::new(u32::MAX);
        max_policy.record_skip();
        assert_eq!(max_policy.count(), u32::MAX);

        let zero_cfg = SkipLimitConfig {
            enabled: true,
            max_skips: 0,
        };
        assert!(SkipLimitPolicy::new(0).controls_disabled(&zero_cfg));
    }

    #[test]
    fn meeting_dnd_precedence_and_take_break_exceptions() {
        let meeting_only = DoNotDisturbConfig {
            enabled: false,
            while_in_meeting: true,
            while_gaming: false,
            while_on_battery: true,
            skip_break_windows: Vec::new(),
            take_break_windows: vec!["code".to_owned()],
        };

        // Scenario 1: In Zoom meeting while focused on VS Code in take_break_windows -> still Suppress(Meeting).
        let zoom_while_coding = DndContext {
            active_window_class: Some("Code".to_owned()),
            active_process_name: Some("code".to_owned()),
            meeting_detected: true,
            meeting_app_names: vec!["zoom.us".to_owned()],
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&meeting_only, &zoom_while_coding),
            DndDecision::Suppress(DndReason::Meeting)
        );

        // Scenario 2: Every meeting app is in take_break_windows -> bypasses Step 4 to Step 5+.
        let allowed_meeting_cfg = DoNotDisturbConfig {
            enabled: true,
            while_in_meeting: true,
            while_gaming: true,
            while_on_battery: true,
            skip_break_windows: vec!["vlc".to_owned()],
            take_break_windows: vec!["zoom".to_owned()],
        };
        let zoom_allowed_ctx = DndContext {
            active_process_name: Some("firefox".to_owned()),
            meeting_detected: true,
            meeting_app_names: vec!["Zoom.exe".to_owned()],
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&allowed_meeting_cfg, &zoom_allowed_ctx),
            DndDecision::Allow
        );

        // When Step 4 allows through, Step 5 only allows if active window matches take_break_windows;
        // otherwise Step 6 (Fullscreen) still suppresses.
        let zoom_allowed_fullscreen_firefox = DndContext {
            is_fullscreen: true,
            active_process_name: Some("firefox".to_owned()),
            meeting_detected: true,
            meeting_app_names: vec!["Zoom.exe".to_owned()],
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&allowed_meeting_cfg, &zoom_allowed_fullscreen_firefox),
            DndDecision::Suppress(DndReason::Fullscreen)
        );

        let zoom_allowed_fullscreen_zoom = DndContext {
            is_fullscreen: true,
            active_process_name: Some("Zoom.exe".to_owned()),
            meeting_detected: true,
            meeting_app_names: vec!["Zoom.exe".to_owned()],
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&allowed_meeting_cfg, &zoom_allowed_fullscreen_zoom),
            DndDecision::Allow
        );

        let zoom_with_cpthost_ctx = DndContext {
            active_process_name: Some("firefox".to_owned()),
            meeting_detected: true,
            meeting_app_names: vec!["Zoom.exe".to_owned(), "CptHost.exe".to_owned()],
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&allowed_meeting_cfg, &zoom_with_cpthost_ctx),
            DndDecision::Allow
        );

        let zoom_fullscreen_cpthost = DndContext {
            is_fullscreen: true,
            active_process_name: Some("CptHost.exe".to_owned()),
            meeting_detected: true,
            meeting_app_names: vec!["Zoom.exe".to_owned(), "CptHost.exe".to_owned()],
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&allowed_meeting_cfg, &zoom_fullscreen_cpthost),
            DndDecision::Allow
        );

        // Scenario 3: Two meeting apps where only one is in take_break_windows -> Suppress(Meeting).
        let mixed_apps = DndContext {
            meeting_detected: true,
            meeting_app_names: vec!["Zoom.exe".to_owned(), "Slack".to_owned()],
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&allowed_meeting_cfg, &mixed_apps),
            DndDecision::Suppress(DndReason::Meeting)
        );

        // Scenario 4: Anonymous meeting signal (empty meeting_app_names) -> Suppress(Meeting).
        let anonymous_meeting = DndContext {
            active_process_name: Some("Zoom.exe".to_owned()),
            meeting_detected: true,
            meeting_app_names: Vec::new(),
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&allowed_meeting_cfg, &anonymous_meeting),
            DndDecision::Suppress(DndReason::Meeting)
        );

        // Helper process cpthost triggers meeting suppression unless its owner app is allowed.
        let helper_meeting = DndContext {
            active_process_name: Some("CptHost.exe".to_owned()),
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&meeting_only, &helper_meeting),
            DndDecision::Suppress(DndReason::Meeting)
        );
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&allowed_meeting_cfg, &helper_meeting),
            DndDecision::Allow
        );

        // Precedence: OnBattery (2) > SkipWindow (3) > Meeting (4) > Fullscreen/Gaming/SystemInhibited (6..8).
        let battery_over_meeting = DndContext {
            on_battery: true,
            active_window_class: Some("VLC".to_owned()),
            meeting_detected: true,
            is_fullscreen: true,
            game_detected: true,
            system_inhibited: true,
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&allowed_meeting_cfg, &battery_over_meeting),
            DndDecision::Suppress(DndReason::OnBattery)
        );

        let skip_over_meeting = DndContext {
            active_window_class: Some("VLC".to_owned()),
            meeting_detected: true,
            is_fullscreen: true,
            game_detected: true,
            system_inhibited: true,
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&allowed_meeting_cfg, &skip_over_meeting),
            DndDecision::Suppress(DndReason::SkipWindow)
        );

        let meeting_over_lower = DndContext {
            meeting_detected: true,
            is_fullscreen: true,
            game_detected: true,
            system_inhibited: true,
            ..DndContext::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&allowed_meeting_cfg, &meeting_over_lower),
            DndDecision::Suppress(DndReason::Meeting)
        );

        let meeting_disabled = DoNotDisturbConfig {
            enabled: false,
            while_in_meeting: false,
            while_gaming: false,
            ..DoNotDisturbConfig::default()
        };
        assert_eq!(
            DoNotDisturbPolicy::evaluate(&meeting_disabled, &anonymous_meeting),
            DndDecision::Allow
        );
    }

    #[test]
    fn dnd_policy_precedence_exhaustive_over_all_4096_states() {
        for mask in 0u32..(1 << 12) {
            let bit = |idx: u32| (mask & (1 << idx)) != 0;
            let enabled = bit(0);
            let while_on_battery = bit(1);
            let while_gaming = bit(2);
            let while_in_meeting = bit(3);
            let on_battery = bit(4);
            let skip_match = bit(5);
            let active_take_match = bit(6);
            let meeting_take_match = bit(7);
            let meeting_detected = bit(8);
            let is_fullscreen = bit(9);
            let game_detected = bit(10);
            let system_inhibited = bit(11);

            let mut take_break_windows = Vec::new();
            if active_take_match {
                take_break_windows.push("TakeApp".to_owned());
            }
            if meeting_take_match {
                take_break_windows.push("MeetApp".to_owned());
            }

            let cfg = DoNotDisturbConfig {
                enabled,
                skip_break_windows: if skip_match {
                    vec!["SkipApp".to_owned()]
                } else {
                    Vec::new()
                },
                take_break_windows,
                while_on_battery,
                while_gaming,
                while_in_meeting,
            };

            let active_process_name = match (skip_match, active_take_match) {
                (true, true) => Some("SkipApp TakeApp".to_owned()),
                (true, false) => Some("SkipApp".to_owned()),
                (false, true) => Some("TakeApp".to_owned()),
                (false, false) => None,
            };
            let ctx = DndContext {
                is_fullscreen,
                active_window_class: None,
                active_process_name,
                active_executable_path: None,
                on_battery,
                system_inhibited,
                game_detected,
                meeting_detected,
                // Always name the active meeting app when `meeting_detected` so `meeting_take_match`
                // independently controls whether Step 4 (`take_break_windows`) exempts the meeting.
                meeting_app_names: if meeting_detected {
                    vec!["MeetApp".to_owned()]
                } else {
                    Vec::new()
                },
            };

            let expected = if !(enabled || while_gaming || while_in_meeting) {
                DndDecision::Allow
            } else if enabled && while_on_battery && on_battery {
                DndDecision::Suppress(DndReason::OnBattery)
            } else if enabled && skip_match {
                DndDecision::Suppress(DndReason::SkipWindow)
            } else if while_in_meeting && meeting_detected && !meeting_take_match {
                DndDecision::Suppress(DndReason::Meeting)
            } else if active_take_match {
                DndDecision::Allow
            } else if enabled && is_fullscreen {
                DndDecision::Suppress(DndReason::Fullscreen)
            } else if while_gaming && game_detected {
                DndDecision::Suppress(DndReason::Gaming)
            } else if enabled && system_inhibited {
                DndDecision::Suppress(DndReason::SystemInhibited)
            } else {
                DndDecision::Allow
            };

            assert_eq!(
                DoNotDisturbPolicy::evaluate(&cfg, &ctx),
                expected,
                "mismatch at mask {mask:#05x}"
            );
        }
    }

    #[test]
    fn policy_edge_invariants_for_gaming_smart_pause_and_skip_limit() {
        // Gaming exclusion dominates path/window-class signals regardless of case/spaces/.exe/slashes.
        for excluded in EXCLUDED_GAME_PROCESSES {
            for variant in [
                (*excluded).to_owned(),
                format!("  {}.EXE  ", excluded.to_uppercase()),
            ] {
                assert!(is_excluded_game_process(Some(&variant)));
                assert!(!is_gaming_candidate(
                    Some("UnrealWindow"),
                    Some(&variant),
                    Some("C:\\Games\\SteamApps\\common\\App\\bin.exe")
                ));
            }
        }
        for seg in EXCLUDED_GAME_PATH_SEGMENTS {
            let win_path = format!("C:{}helper.exe", seg.replace('/', "\\"));
            assert!(!is_gaming_candidate(
                Some("steam_app_123"),
                Some("helper"),
                Some(&win_path)
            ));
        }

        // SmartPausePolicy: credit-back is strictly < short_break_interval_secs, and disabled resets.
        let mut rng = crate::rng::SplitMix64::new(0x51A7_9A05);
        for _ in 0..200 {
            let short_interval = 10 + (rng.next_u64() % 120);
            let threshold = 1 + (rng.next_u64() % 30);
            let cfg = SmartPauseConfig {
                enabled: true,
                idle_threshold_secs: threshold,
                postpone_if_active: true,
            };
            let mut sp = SmartPausePolicy::new();
            let now0 = Duration::from_secs(100 + (rng.next_u64() % 500));
            let initial_idle = Duration::from_secs(threshold + (rng.next_u64() % 40));
            assert_eq!(
                sp.evaluate_idle(
                    &cfg,
                    SchedulerState::Waiting,
                    now0,
                    initial_idle,
                    short_interval
                ),
                SmartPauseDecision::PauseResting
            );
            assert!(sp.is_idle_paused());

            let pause_elapsed = Duration::from_secs(rng.next_u64() % 180);
            let decision = sp.evaluate_idle(
                &cfg,
                SchedulerState::Resting,
                now0 + pause_elapsed,
                Duration::ZERO,
                short_interval,
            );
            assert!(!sp.is_idle_paused());
            match decision {
                SmartPauseDecision::ResumeCreditBack { credit } => {
                    assert!(credit < Duration::from_secs(short_interval));
                    assert_eq!(credit, initial_idle + pause_elapsed);
                }
                SmartPauseDecision::ResumeResetCycle => {
                    assert!(initial_idle + pause_elapsed >= Duration::from_secs(short_interval));
                }
                other => {
                    assert_eq!(other, SmartPauseDecision::ResumeResetCycle);
                }
            }

            // Disabled config always resets idle_paused.
            let _ = sp.evaluate_idle(
                &cfg,
                SchedulerState::Waiting,
                now0,
                initial_idle,
                short_interval,
            );
            let off = SmartPauseConfig {
                enabled: false,
                ..cfg
            };
            assert_eq!(
                sp.evaluate_idle(&off, SchedulerState::Resting, now0, Duration::ZERO, 900),
                SmartPauseDecision::None
            );
            assert!(!sp.is_idle_paused());
        }

        // SkipLimitPolicy saturates at u32::MAX and resets cleanly on completion.
        let mut limit = SkipLimitPolicy::new(u32::MAX - 1);
        limit.record_skip();
        assert_eq!(limit.count(), u32::MAX);
        limit.record_postpone();
        assert_eq!(limit.count(), u32::MAX);
        limit.record_completed_break();
        assert_eq!(limit.count(), 0);
    }
}

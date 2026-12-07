use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::chime::ChimeKind;
use crate::config::{BreakType, Config, SkipLimitConfig};
use crate::i18n::Locale;
use crate::insights::{BreakInsightEvent, InsightOutcome, InsightsSummary};
use crate::policies::{
    DndContext, DoNotDisturbPolicy, SkipLimitPolicy, SmartPauseDecision, SmartPausePolicy,
};
use crate::queue::{BreakQueue, ResolvedBreak};
use crate::session::{SESSION_SCHEMA_VERSION, SessionState};
use crate::traits::{Clock, duration_to_ms_u64};

// Startup grace prevents short breaks from expiring while Windows cold-starts the overlay process.
const OVERLAY_STARTUP_GRACE_MS: u64 = 10_000;
// Completion grace lets the overlay finish its own countdown and exit cleanly before fallback kill.
const OVERLAY_COMPLETION_GRACE_MS: u64 = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SchedulerState {
    Start,
    Waiting,
    PreBreak,
    Break,
    Stopped,
    Quit,
    Resting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayRequest {
    pub break_type: BreakType,
    pub title: String,
    pub duration_secs: u64,
    pub strict_break: bool,
    pub allow_postpone: bool,
    pub postpone_duration_secs: u64,
    pub shortcut_disable_secs: u64,
    pub fade_in_ms: u64,
    pub status_note: Option<String>,
    #[serde(default)]
    pub locale: Locale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum OverlayOutcome {
    Completed,
    Skipped,
    Postponed { duration_secs: u64 },
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusSnapshot {
    pub state: SchedulerState,
    pub enabled: bool,
    pub next_break_type: Option<BreakType>,
    pub next_break_name: Option<String>,
    pub seconds_until_next_break: u64,
    pub consecutive_skips: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daemon_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insights: Option<InsightsSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraySnapshot {
    pub state: SchedulerState,
    pub enabled: bool,
    pub has_breaks: bool,
    pub menu_locked: bool,
    pub next_break_type: Option<BreakType>,
    pub seconds_until_next_break: u64,
    pub disabled_until_unix_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchedulerEvent {
    Start,
    Enable,
    Disable { duration_secs: Option<u64> },
    EnterResting,
    ExitResting { credit_idle_secs: Option<u64> },
    IdleObserved(Duration),
    TakeBreak { kind: Option<BreakType> },
    OverlayLaunching,
    OverlayShown,
    OverlayFinished(OverlayOutcome),
    DeferBreak { delay_secs: u64 },
    CancelCurrentBreak,
    ReloadConfig(Config),
    PreBreakPostpone,
    PreBreakSkip,
    PreBreakPause { duration_secs: Option<u64> },
    PreBreakHold { held: bool },
    Quit,
}

pub const PRE_BREAK_HOLD_MAX_MS: u64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PreBreakHold {
    started_ms: u64,
    cap_ms: u64,
    remaining_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PreBreakControls {
    /// `None` hides the postpone button.
    pub postpone_secs: Option<u64>,
    pub can_skip: bool,
    pub can_pause: bool,
}

impl PreBreakControls {
    #[must_use]
    pub const fn any(&self) -> bool {
        self.postpone_secs.is_some() || self.can_skip || self.can_pause
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchedulerAction {
    NotifyPreBreak {
        break_spec: ResolvedBreak,
        warning_secs: u64,
        total_secs: u64,
        controls: PreBreakControls,
        held: bool,
    },
    DismissNotification,
    PlayChime {
        kind: ChimeKind,
        volume: u8,
    },
    ShowOverlay(OverlayRequest),
    CloseOverlay,
    UpdateTray(TraySnapshot),
    PersistSession(SessionState),
    RecordInsight(BreakInsightEvent),
}

#[derive(Debug)]
pub struct Scheduler<C: Clock> {
    config: Config,
    system_locale: Locale,
    clock: C,
    rng_seed: u64,
    queue: Option<BreakQueue>,
    state: SchedulerState,
    smart_pause: SmartPausePolicy,
    skip_limit: SkipLimitPolicy,
    pre_break_notification_active: bool,
    last_pre_break_notified_secs: Option<u64>,
    pre_break_total_secs: u64,
    pre_break_hold: Option<PreBreakHold>,
    pre_break_hold_used_ms: u64,

    pre_break_at_ms: u64,
    next_break_at_ms: u64,
    countdown_started_ms: u64,
    break_duration_ms: u64,
    overlay_shown: bool,
    break_started_ms: u64,
    break_ends_ms: u64,
    active_break_type: Option<BreakType>,
    active_break_duration_secs: u64,
    resume_at_ms: Option<u64>,
    disabled_until_unix_secs: Option<u64>,

    resting_since_mono_ms: u64,
    resting_since_wall_secs: u64,
    remaining_until_break_ms: u64,
    last_waiting_mono_ms: u64,
    last_waiting_wall_ms: u64,
}

impl<C: Clock> Scheduler<C> {
    #[must_use]
    pub fn new(config: Config, clock: C, rng_seed: u64) -> Self {
        let queue = BreakQueue::from_config(&config, rng_seed);
        Self {
            config,
            system_locale: Locale::En,
            clock,
            rng_seed,
            queue,
            state: SchedulerState::Start,
            smart_pause: SmartPausePolicy::new(),
            skip_limit: SkipLimitPolicy::new(0),
            pre_break_notification_active: false,
            last_pre_break_notified_secs: None,
            pre_break_total_secs: 0,
            pre_break_hold: None,
            pre_break_hold_used_ms: 0,
            pre_break_at_ms: 0,
            next_break_at_ms: 0,
            countdown_started_ms: 0,
            break_duration_ms: 0,
            overlay_shown: false,
            break_started_ms: 0,
            break_ends_ms: 0,
            active_break_type: None,
            active_break_duration_secs: 0,
            resume_at_ms: None,
            disabled_until_unix_secs: None,
            resting_since_mono_ms: 0,
            resting_since_wall_secs: 0,
            remaining_until_break_ms: 0,
            last_waiting_mono_ms: 0,
            last_waiting_wall_ms: 0,
        }
    }

    pub const fn set_system_locale(&mut self, locale: Locale) {
        self.system_locale = locale;
    }

    #[must_use]
    pub const fn active_locale(&self) -> Locale {
        self.config.language.resolve(self.system_locale)
    }

    pub fn restore_session(&mut self, session: &SessionState) {
        self.skip_limit = SkipLimitPolicy::new(session.consecutive_skips);
        if let Some(queue) = self.queue.as_mut() {
            queue.restore_progress(
                session.short_index,
                session.long_index,
                session.long_remaining_secs,
            );
        }
    }

    #[must_use]
    pub const fn state(&self) -> SchedulerState {
        self.state
    }

    #[must_use]
    pub const fn config(&self) -> &Config {
        &self.config
    }

    #[must_use]
    pub const fn next_deadline(&self) -> Option<Duration> {
        let ms = match self.state {
            SchedulerState::Waiting => Some(self.pre_break_at_ms),
            SchedulerState::PreBreak => match self.pre_break_hold {
                Some(hold) => Some(hold.cap_ms),
                None => Some(self.next_break_at_ms),
            },
            SchedulerState::Break => Some(self.break_ends_ms),
            SchedulerState::Stopped => self.resume_at_ms,
            SchedulerState::Start | SchedulerState::Resting | SchedulerState::Quit => None,
        };
        match ms {
            Some(v) => Some(Duration::from_millis(v)),
            None => None,
        }
    }

    #[must_use]
    pub fn is_shortcut_locked(&self) -> bool {
        if self.state != SchedulerState::Break {
            return false;
        }
        let lock_end = self
            .break_started_ms
            .saturating_add(self.config.shortcut_disable_secs.saturating_mul(1000));
        self.now_mono_ms() < lock_end
    }

    #[must_use]
    pub fn evaluate_pre_break_policies(
        &mut self,
        current_idle: Option<Duration>,
        dnd_ctx: Option<&DndContext>,
    ) -> Vec<SchedulerAction> {
        if self.state != SchedulerState::PreBreak {
            return Vec::new();
        }
        self.apply_pre_break_policies(current_idle, dnd_ctx)
            .unwrap_or_default()
    }

    fn apply_pre_break_policies(
        &mut self,
        current_idle: Option<Duration>,
        dnd_ctx: Option<&DndContext>,
    ) -> Option<Vec<SchedulerAction>> {
        if let Some(ctx) = dnd_ctx
            && DoNotDisturbPolicy::evaluate(&self.config.do_not_disturb, ctx).should_suppress()
        {
            return Some(self.handle_cancel_current_break());
        }
        if let Some(idle) = current_idle
            && let Some(delay) =
                SmartPausePolicy::should_postpone_if_active(&self.config.smart_pause, idle)
        {
            return Some(self.handle_defer_break(delay.as_secs().max(1)));
        }
        None
    }

    #[must_use]
    pub fn needs_policy_check(&self) -> bool {
        match self.state {
            SchedulerState::Waiting => self.now_mono_ms() >= self.pre_break_at_ms,
            SchedulerState::PreBreak => {
                let deadline = self
                    .pre_break_hold
                    .map_or(self.next_break_at_ms, |hold| hold.cap_ms);
                self.now_mono_ms() >= deadline
            }
            SchedulerState::Start
            | SchedulerState::Break
            | SchedulerState::Stopped
            | SchedulerState::Quit
            | SchedulerState::Resting => false,
        }
    }

    #[must_use]
    pub fn is_break_imminent(&self) -> bool {
        match self.state {
            SchedulerState::Break => true,
            SchedulerState::PreBreak => self.now_mono_ms() >= self.next_break_at_ms,
            SchedulerState::Waiting => {
                self.config.pre_break_warning_secs == 0
                    && self.now_mono_ms() >= self.next_break_at_ms
            }
            SchedulerState::Start
            | SchedulerState::Stopped
            | SchedulerState::Resting
            | SchedulerState::Quit => false,
        }
    }

    #[must_use]
    pub fn tick_with_policies(
        &mut self,
        current_idle: Option<Duration>,
        dnd_ctx: Option<&DndContext>,
    ) -> Vec<SchedulerAction> {
        let now = self.now_mono_ms();
        match self.state {
            SchedulerState::Waiting => self.tick_waiting(now, current_idle, dnd_ctx),
            SchedulerState::PreBreak => self.tick_pre_break(now, current_idle, dnd_ctx),
            SchedulerState::Break => {
                if now < self.break_ends_ms {
                    return Vec::new();
                }
                self.complete_break()
            }
            SchedulerState::Stopped => {
                if let Some(resume_at) = self.resume_at_ms
                    && now >= resume_at
                {
                    self.resume_at_ms = None;
                    self.disabled_until_unix_secs = None;
                    if self.queue.is_some() {
                        return self.enter_waiting_fresh();
                    }
                }
                Vec::new()
            }
            SchedulerState::Start | SchedulerState::Resting | SchedulerState::Quit => Vec::new(),
        }
    }

    #[must_use]
    pub fn tick(&mut self) -> Vec<SchedulerAction> {
        self.tick_with_policies(None, None)
    }

    #[must_use]
    pub fn handle_event(&mut self, event: SchedulerEvent) -> Vec<SchedulerAction> {
        if self.state == SchedulerState::Quit {
            return Vec::new();
        }

        match event {
            SchedulerEvent::Start | SchedulerEvent::Enable => self.handle_start_or_enable(),
            SchedulerEvent::Disable { duration_secs } => self.handle_disable(duration_secs),
            SchedulerEvent::EnterResting => self.handle_enter_resting(0),
            SchedulerEvent::ExitResting { credit_idle_secs } => {
                self.handle_exit_resting(credit_idle_secs)
            }
            SchedulerEvent::IdleObserved(idle) => self.handle_idle_observed(idle),
            SchedulerEvent::TakeBreak { kind } => self.handle_take_break(kind),
            SchedulerEvent::OverlayLaunching => self.handle_overlay_launching(),
            SchedulerEvent::OverlayShown => self.handle_overlay_shown(),
            SchedulerEvent::OverlayFinished(outcome) => self.handle_overlay_finished(outcome),
            SchedulerEvent::DeferBreak { delay_secs } => self.handle_defer_break(delay_secs),
            SchedulerEvent::CancelCurrentBreak => self.handle_cancel_current_break(),
            SchedulerEvent::ReloadConfig(new_cfg) => self.handle_reload_config(new_cfg),
            SchedulerEvent::PreBreakPostpone => self.handle_pre_break_postpone(),
            SchedulerEvent::PreBreakSkip => self.handle_pre_break_skip(),
            SchedulerEvent::PreBreakPause { duration_secs } => {
                self.handle_pre_break_pause(duration_secs)
            }
            SchedulerEvent::PreBreakHold { held } => self.handle_pre_break_hold(held),
            SchedulerEvent::Quit => self.handle_quit(),
        }
    }

    #[must_use]
    pub fn status_snapshot(&self) -> StatusSnapshot {
        let enabled = self.is_enabled();
        let (next_break_type, next_break_name) = self.queue.as_ref().map_or((None, None), |q| {
            (
                Some(q.current().spec.break_type),
                Some(q.current().spec.name.clone()),
            )
        });
        StatusSnapshot {
            state: self.state,
            enabled,
            next_break_type,
            next_break_name,
            seconds_until_next_break: self.seconds_until_next_break(),
            consecutive_skips: self.skip_limit.count(),
            daemon_version: None,
            insights: None,
        }
    }

    #[must_use]
    pub fn tray_snapshot(&self) -> TraySnapshot {
        let menu_locked = self.config.strict_break
            && matches!(self.state, SchedulerState::PreBreak | SchedulerState::Break);
        TraySnapshot {
            state: self.state,
            enabled: self.is_enabled(),
            has_breaks: self.queue.is_some(),
            menu_locked,
            next_break_type: self.queue.as_ref().map(|q| q.current().spec.break_type),
            seconds_until_next_break: self.seconds_until_next_break(),
            disabled_until_unix_secs: self.disabled_until_unix_secs,
        }
    }

    #[must_use]
    pub fn session_state(&self) -> SessionState {
        let (short_index, long_index, long_remaining_secs) =
            self.queue.as_ref().map_or((0, 0, None), |q| {
                (
                    q.persisted_short_index(),
                    q.persisted_long_index(),
                    q.long_remaining_secs(),
                )
            });
        SessionState {
            schema_version: SESSION_SCHEMA_VERSION,
            short_index,
            long_index,
            long_remaining_secs,
            consecutive_skips: self.skip_limit.count(),
            saved_at_unix_secs: Some(self.now_wall_secs()),
        }
    }

    fn handle_start_or_enable(&mut self) -> Vec<SchedulerAction> {
        match self.state {
            SchedulerState::Start | SchedulerState::Stopped => {
                self.resume_at_ms = None;
                self.disabled_until_unix_secs = None;
                self.smart_pause.reset();
                if self.queue.is_none() {
                    self.state = SchedulerState::Stopped;
                    return vec![SchedulerAction::UpdateTray(self.tray_snapshot())];
                }
                self.enter_waiting_fresh()
            }
            SchedulerState::Resting => self.handle_exit_resting(None),
            SchedulerState::Waiting
            | SchedulerState::PreBreak
            | SchedulerState::Break
            | SchedulerState::Quit => Vec::new(),
        }
    }

    fn reset_if_suspended_long(&mut self, now: u64) -> Option<Vec<SchedulerAction>> {
        let now_wall_ms = self.now_wall_ms();
        let mono_elapsed_ms = now.saturating_sub(self.last_waiting_mono_ms);
        let wall_elapsed_ms = now_wall_ms.saturating_sub(self.last_waiting_wall_ms);
        self.last_waiting_mono_ms = now;
        self.last_waiting_wall_ms = now_wall_ms;

        let suspend_gap_ms = wall_elapsed_ms.saturating_sub(mono_elapsed_ms);
        if let Some(long_dur) = self
            .queue
            .as_ref()
            .and_then(BreakQueue::next_long_duration_secs)
            && suspend_gap_ms > long_dur.saturating_mul(1000)
        {
            let mut actions = Vec::new();
            self.dismiss_pre_break_notification(&mut actions);
            if let Some(queue) = self.queue.as_mut() {
                queue.skip_long_break();
            }
            actions.extend(self.enter_waiting_fresh());
            return Some(actions);
        }
        None
    }

    fn tick_waiting(
        &mut self,
        now: u64,
        current_idle: Option<Duration>,
        dnd_ctx: Option<&DndContext>,
    ) -> Vec<SchedulerAction> {
        if let Some(actions) = self.reset_if_suspended_long(now) {
            return actions;
        }

        if now < self.pre_break_at_ms {
            return Vec::new();
        }
        let Some(queue) = self.queue.as_mut() else {
            self.state = SchedulerState::Stopped;
            return vec![SchedulerAction::UpdateTray(self.tray_snapshot())];
        };
        if let Some(ctx) = dnd_ctx
            && DoNotDisturbPolicy::evaluate(&self.config.do_not_disturb, ctx).should_suppress()
        {
            queue.advance();
            return self.enter_waiting_fresh();
        }
        let queued = queue.current().clone();
        let effective_warning_secs = self.config.pre_break_warning_secs.min(queued.wait_secs);
        self.pre_break_hold = None;
        self.pre_break_hold_used_ms = 0;
        if effective_warning_secs == 0 {
            if let Some(idle) = current_idle
                && let Some(delay) =
                    SmartPausePolicy::should_postpone_if_active(&self.config.smart_pause, idle)
            {
                self.state = SchedulerState::PreBreak;
                self.pre_break_notification_active = false;
                self.last_pre_break_notified_secs = None;
                let delay_ms = delay.as_secs().max(1).saturating_mul(1000);
                self.next_break_at_ms = now.saturating_add(delay_ms);
                return vec![SchedulerAction::UpdateTray(self.tray_snapshot())];
            }
            return self.enter_break(now, queued.spec);
        }
        self.state = SchedulerState::PreBreak;
        self.pre_break_notification_active = true;
        self.last_pre_break_notified_secs = Some(effective_warning_secs);
        self.pre_break_total_secs = effective_warning_secs;
        let warning_ms = effective_warning_secs.saturating_mul(1000);
        // Ensure the user still receives a warning window if tick() arrived late.
        self.next_break_at_ms = self.next_break_at_ms.max(now.saturating_add(warning_ms));
        let mut actions = vec![SchedulerAction::NotifyPreBreak {
            break_spec: queued.spec,
            warning_secs: effective_warning_secs,
            total_secs: effective_warning_secs,
            controls: self.pre_break_controls(),
            held: false,
        }];
        if self.config.audible_alert.pre_break {
            actions.push(SchedulerAction::PlayChime {
                kind: ChimeKind::PreBreak,
                volume: self.config.audible_alert.volume,
            });
        }
        actions.push(SchedulerAction::UpdateTray(self.tray_snapshot()));
        actions
    }

    fn tick_pre_break(
        &mut self,
        now: u64,
        current_idle: Option<Duration>,
        dnd_ctx: Option<&DndContext>,
    ) -> Vec<SchedulerAction> {
        if let Some(actions) = self.reset_if_suspended_long(now) {
            return actions;
        }
        if let Some(hold) = self.pre_break_hold {
            if now < hold.cap_ms {
                return Vec::new();
            }
            let actions = self.release_pre_break_hold(hold.cap_ms);
            if now < self.next_break_at_ms {
                return actions;
            }
        }
        if now < self.next_break_at_ms {
            if self.pre_break_notification_active {
                let remaining_secs = self.next_break_at_ms.saturating_sub(now).div_ceil(1000);
                if remaining_secs > 0
                    && self
                        .last_pre_break_notified_secs
                        .is_none_or(|prev| remaining_secs < prev)
                    && let Some(spec) = self.queue.as_ref().map(|q| q.current().spec.clone())
                {
                    self.last_pre_break_notified_secs = Some(remaining_secs);
                    return vec![SchedulerAction::NotifyPreBreak {
                        break_spec: spec,
                        warning_secs: remaining_secs,
                        total_secs: self.pre_break_total_secs,
                        controls: self.pre_break_controls(),
                        held: false,
                    }];
                }
            }
            return Vec::new();
        }
        if let Some(actions) = self.apply_pre_break_policies(current_idle, dnd_ctx) {
            return actions;
        }
        let dismiss_notification = std::mem::take(&mut self.pre_break_notification_active);
        self.last_pre_break_notified_secs = None;
        let Some(spec) = self.queue.as_ref().map(|q| q.current().spec.clone()) else {
            self.state = SchedulerState::Stopped;
            let mut actions = Vec::new();
            if dismiss_notification {
                actions.push(SchedulerAction::DismissNotification);
            }
            actions.push(SchedulerAction::UpdateTray(self.tray_snapshot()));
            return actions;
        };
        let mut actions = self.enter_break(now, spec);
        if dismiss_notification {
            actions.push(SchedulerAction::DismissNotification);
        }
        actions
    }

    fn handle_disable(&mut self, duration_secs: Option<u64>) -> Vec<SchedulerAction> {
        let mut actions = Vec::new();
        self.push_active_state_cleanup(&mut actions);
        self.clear_pre_break_hold();

        self.smart_pause.reset();
        self.state = SchedulerState::Stopped;

        match duration_secs {
            Some(secs) if secs > 0 && self.queue.is_some() => {
                let now_mono = self.now_mono_ms();
                let now_wall = self.now_wall_secs();
                self.resume_at_ms = Some(now_mono.saturating_add(secs.saturating_mul(1000)));
                self.disabled_until_unix_secs = Some(now_wall.saturating_add(secs));
            }
            _ => {
                self.resume_at_ms = None;
                self.disabled_until_unix_secs = None;
            }
        }

        actions.push(SchedulerAction::UpdateTray(self.tray_snapshot()));
        actions
    }

    fn handle_enter_resting(&mut self, credit_ms: u64) -> Vec<SchedulerAction> {
        match self.state {
            SchedulerState::Waiting | SchedulerState::PreBreak | SchedulerState::Break => {}
            SchedulerState::Start
            | SchedulerState::Stopped
            | SchedulerState::Resting
            | SchedulerState::Quit => return Vec::new(),
        }

        let mut actions = Vec::new();
        let now_mono = self.now_mono_ms();
        self.remaining_until_break_ms = if self.state == SchedulerState::Waiting {
            self.next_break_at_ms
                .saturating_sub(now_mono)
                .saturating_add(credit_ms)
        } else {
            0
        };

        self.push_active_state_cleanup(&mut actions);
        self.clear_pre_break_hold();

        self.resting_since_mono_ms = now_mono;
        self.resting_since_wall_secs = self.now_wall_secs();
        self.state = SchedulerState::Resting;
        actions.push(SchedulerAction::UpdateTray(self.tray_snapshot()));
        actions
    }

    fn handle_exit_resting(&mut self, credit_idle_secs: Option<u64>) -> Vec<SchedulerAction> {
        if self.state != SchedulerState::Resting {
            return Vec::new();
        }
        self.smart_pause.reset();
        if self.queue.is_none() {
            self.state = SchedulerState::Stopped;
            return vec![SchedulerAction::UpdateTray(self.tray_snapshot())];
        }

        let now_mono = self.now_mono_ms();
        let now_wall = self.now_wall_secs();
        let mono_elapsed_secs = now_mono.saturating_sub(self.resting_since_mono_ms) / 1000;
        let wall_elapsed_secs = now_wall.saturating_sub(self.resting_since_wall_secs);
        let paused_secs = wall_elapsed_secs.max(mono_elapsed_secs);

        let next_long_dur = self
            .queue
            .as_ref()
            .and_then(BreakQueue::next_long_duration_secs);

        if let Some(long_dur) = next_long_dur
            && paused_secs > long_dur
        {
            if let Some(queue) = self.queue.as_mut() {
                queue.skip_long_break();
            }
            return self.enter_waiting_fresh();
        }

        if let Some(idle_s) = credit_idle_secs
            && idle_s < self.config.short_break_interval_secs
            && self.remaining_until_break_ms > 0
        {
            let remaining_ms = self.remaining_until_break_ms;
            self.state = SchedulerState::Waiting;
            self.countdown_started_ms = now_mono;
            self.last_waiting_mono_ms = now_mono;
            self.last_waiting_wall_ms = self.now_wall_ms();
            self.next_break_at_ms = now_mono.saturating_add(remaining_ms);
            let warning_ms = self
                .config
                .pre_break_warning_secs
                .saturating_mul(1000)
                .min(remaining_ms);
            self.pre_break_at_ms = self.next_break_at_ms.saturating_sub(warning_ms);
            return vec![SchedulerAction::UpdateTray(self.tray_snapshot())];
        }

        self.enter_waiting_fresh()
    }

    fn handle_idle_observed(&mut self, current_idle: Duration) -> Vec<SchedulerAction> {
        if matches!(
            self.state,
            SchedulerState::Waiting | SchedulerState::PreBreak
        ) && let Some(actions) = self.reset_if_suspended_long(self.now_mono_ms())
        {
            return actions;
        }
        let now = self.clock.now_monotonic();
        let decision = self.smart_pause.evaluate_idle(
            &self.config.smart_pause,
            self.state,
            now,
            current_idle,
            self.config.short_break_interval_secs,
        );
        match decision {
            SmartPauseDecision::None => Vec::new(),
            SmartPauseDecision::PauseResting => {
                // The countdown ran while the user was idle before the threshold was reached.
                let counted_ms = self.now_mono_ms().saturating_sub(self.countdown_started_ms);
                self.handle_enter_resting(duration_to_ms_u64(current_idle).min(counted_ms))
            }
            SmartPauseDecision::ResumeCreditBack { credit } => {
                self.handle_exit_resting(Some(credit.as_secs()))
            }
            SmartPauseDecision::ResumeResetCycle => self.handle_exit_resting(None),
        }
    }

    fn handle_take_break(&mut self, kind: Option<BreakType>) -> Vec<SchedulerAction> {
        if self.state != SchedulerState::Waiting {
            return Vec::new();
        }
        let Some(queued) = self.queue.as_mut().and_then(|q| q.select_manual(kind)) else {
            return Vec::new();
        };
        let now = self.now_mono_ms();
        self.enter_break(now, queued.spec)
    }

    fn handle_overlay_finished(&mut self, outcome: OverlayOutcome) -> Vec<SchedulerAction> {
        if self.state != SchedulerState::Break {
            return Vec::new();
        }

        let skip_limit_cfg = self.effective_skip_limit();
        let limit_hit = self.skip_limit.controls_disabled(&skip_limit_cfg);

        match outcome {
            OverlayOutcome::Completed => self.complete_break(),
            OverlayOutcome::Skipped => {
                if self.config.strict_break || self.is_shortcut_locked() || limit_hit {
                    return Vec::new();
                }
                let break_type = self.take_active_break_type();
                self.skip_limit.record_skip();
                let mut actions = self.advance_after_skip_or_close(true);
                if let Some(break_type) = break_type {
                    actions.push(SchedulerAction::RecordInsight(BreakInsightEvent {
                        break_type,
                        outcome: InsightOutcome::Skipped,
                        rest_secs: 0,
                    }));
                }
                actions
            }
            OverlayOutcome::Postponed { duration_secs } => {
                if !self.config.allow_postpone || self.is_shortcut_locked() || limit_hit {
                    return Vec::new();
                }
                let break_type = self.take_active_break_type();
                self.skip_limit.record_postpone();
                let delay = if duration_secs == 0 {
                    self.config.postpone_duration_secs.max(1)
                } else {
                    duration_secs
                };
                let mut actions = vec![SchedulerAction::CloseOverlay];
                actions.extend(self.enter_waiting_with_wait_secs(delay));
                if let Some(break_type) = break_type {
                    actions.push(SchedulerAction::RecordInsight(BreakInsightEvent {
                        break_type,
                        outcome: InsightOutcome::Postponed,
                        rest_secs: 0,
                    }));
                }
                actions
            }
            OverlayOutcome::Closed => {
                self.clear_active_break();
                self.advance_after_skip_or_close(false)
            }
        }
    }

    fn pre_break_controls(&self) -> PreBreakControls {
        if self.config.strict_break {
            return PreBreakControls::default();
        }
        if self
            .skip_limit
            .controls_disabled(&self.effective_skip_limit())
        {
            return PreBreakControls {
                postpone_secs: None,
                can_skip: false,
                can_pause: true,
            };
        }
        PreBreakControls {
            postpone_secs: self
                .config
                .allow_postpone
                .then_some(self.config.postpone_duration_secs),
            can_skip: true,
            can_pause: true,
        }
    }

    fn handle_pre_break_postpone(&mut self) -> Vec<SchedulerAction> {
        if self.state != SchedulerState::PreBreak {
            return Vec::new();
        }
        let Some(delay) = self.pre_break_controls().postpone_secs else {
            return Vec::new();
        };
        let break_type = self.queue.as_ref().map(|q| q.current().spec.break_type);
        self.skip_limit.record_postpone();
        let mut actions = Vec::new();
        self.dismiss_pre_break_notification(&mut actions);
        actions.extend(self.enter_waiting_with_wait_secs(delay.max(1)));
        if let Some(break_type) = break_type {
            actions.push(SchedulerAction::RecordInsight(BreakInsightEvent {
                break_type,
                outcome: InsightOutcome::Postponed,
                rest_secs: 0,
            }));
        }
        actions
    }

    fn handle_pre_break_skip(&mut self) -> Vec<SchedulerAction> {
        if self.state != SchedulerState::PreBreak || !self.pre_break_controls().can_skip {
            return Vec::new();
        }
        let break_type = self.queue.as_ref().map(|q| q.current().spec.break_type);
        self.skip_limit.record_skip();
        let mut actions = Vec::new();
        self.dismiss_pre_break_notification(&mut actions);
        actions.extend(self.advance_after_skip_or_close(false));
        if let Some(break_type) = break_type {
            actions.push(SchedulerAction::RecordInsight(BreakInsightEvent {
                break_type,
                outcome: InsightOutcome::Skipped,
                rest_secs: 0,
            }));
        }
        actions
    }

    fn handle_pre_break_hold(&mut self, held: bool) -> Vec<SchedulerAction> {
        if self.state != SchedulerState::PreBreak {
            return Vec::new();
        }
        let now = self.now_mono_ms();
        if !held {
            return match self.pre_break_hold {
                Some(hold) => self.release_pre_break_hold(now.min(hold.cap_ms)),
                None => Vec::new(),
            };
        }
        let remaining_ms = self.next_break_at_ms.saturating_sub(now);
        let budget_ms = PRE_BREAK_HOLD_MAX_MS.saturating_sub(self.pre_break_hold_used_ms);
        if self.pre_break_hold.is_some()
            || remaining_ms == 0
            || budget_ms == 0
            || !self.pre_break_notification_active
            || !self.pre_break_controls().any()
        {
            return Vec::new();
        }
        let cap_ms = now.saturating_add(budget_ms);
        self.pre_break_hold = Some(PreBreakHold {
            started_ms: now,
            cap_ms,
            remaining_ms,
        });
        self.next_break_at_ms = cap_ms.saturating_add(remaining_ms);
        self.pre_break_notify_actions(remaining_ms, true)
    }

    fn release_pre_break_hold(&mut self, at_ms: u64) -> Vec<SchedulerAction> {
        let Some(hold) = self.pre_break_hold.take() else {
            return Vec::new();
        };
        self.pre_break_hold_used_ms = self
            .pre_break_hold_used_ms
            .saturating_add(at_ms.saturating_sub(hold.started_ms));
        self.next_break_at_ms = at_ms.saturating_add(hold.remaining_ms);
        let actual_remaining_ms = self.next_break_at_ms.saturating_sub(self.now_mono_ms());
        self.pre_break_notify_actions(actual_remaining_ms, false)
    }

    fn pre_break_notify_actions(&mut self, remaining_ms: u64, held: bool) -> Vec<SchedulerAction> {
        let remaining_secs = remaining_ms.div_ceil(1000);
        if !self.pre_break_notification_active || remaining_secs == 0 {
            return Vec::new();
        }
        let Some(spec) = self.queue.as_ref().map(|q| q.current().spec.clone()) else {
            return Vec::new();
        };
        self.last_pre_break_notified_secs = Some(remaining_secs);
        vec![SchedulerAction::NotifyPreBreak {
            break_spec: spec,
            warning_secs: remaining_secs,
            total_secs: self.pre_break_total_secs,
            controls: self.pre_break_controls(),
            held,
        }]
    }

    fn handle_pre_break_pause(&mut self, duration_secs: Option<u64>) -> Vec<SchedulerAction> {
        if self.state != SchedulerState::PreBreak || !self.pre_break_controls().can_pause {
            return Vec::new();
        }
        self.handle_disable(duration_secs)
    }

    fn handle_defer_break(&mut self, delay_secs: u64) -> Vec<SchedulerAction> {
        if self.state != SchedulerState::PreBreak {
            return Vec::new();
        }
        let delay_ms = delay_secs.max(1).saturating_mul(1000);
        self.next_break_at_ms = self.now_mono_ms().saturating_add(delay_ms);
        let mut actions = Vec::new();
        self.dismiss_pre_break_notification(&mut actions);
        actions.push(SchedulerAction::UpdateTray(self.tray_snapshot()));
        actions
    }

    fn handle_cancel_current_break(&mut self) -> Vec<SchedulerAction> {
        if self.state != SchedulerState::PreBreak {
            return Vec::new();
        }
        if let Some(queue) = self.queue.as_mut() {
            queue.advance();
        }
        let mut actions = Vec::new();
        self.dismiss_pre_break_notification(&mut actions);
        actions.extend(self.enter_waiting_fresh());
        actions
    }

    fn handle_reload_config(&mut self, new_cfg: Config) -> Vec<SchedulerAction> {
        let mut current_non_schedule = self.config.clone();
        current_non_schedule.autostart = new_cfg.autostart;
        current_non_schedule.theme = new_cfg.theme;
        current_non_schedule.language = new_cfg.language;
        current_non_schedule.check_for_updates = new_cfg.check_for_updates;
        if new_cfg == current_non_schedule {
            let banner_appearance_changed =
                self.config.theme != new_cfg.theme || self.config.language != new_cfg.language;
            self.config.autostart = new_cfg.autostart;
            self.config.theme = new_cfg.theme;
            self.config.language = new_cfg.language;
            self.config.check_for_updates = new_cfg.check_for_updates;
            if banner_appearance_changed
                && self.state == SchedulerState::PreBreak
                && self.pre_break_notification_active
            {
                let now = self.now_mono_ms();
                return match self.pre_break_hold {
                    Some(hold) if now < hold.cap_ms => {
                        self.pre_break_notify_actions(hold.remaining_ms, true)
                    }
                    Some(hold) => self.release_pre_break_hold(hold.cap_ms),
                    None => self
                        .pre_break_notify_actions(self.next_break_at_ms.saturating_sub(now), false),
                };
            }
            return Vec::new();
        }

        let mut actions = Vec::new();
        self.push_active_state_cleanup(&mut actions);
        self.clear_pre_break_hold();

        self.config = new_cfg;
        self.queue = BreakQueue::from_config(&self.config, self.rng_seed);

        match self.state {
            SchedulerState::Start => {
                self.smart_pause.reset();
                actions.push(SchedulerAction::UpdateTray(self.tray_snapshot()));
                actions
            }
            SchedulerState::Resting => {
                if self.queue.is_none() {
                    self.smart_pause.reset();
                    self.state = SchedulerState::Stopped;
                    self.resume_at_ms = None;
                    self.disabled_until_unix_secs = None;
                    actions.push(SchedulerAction::UpdateTray(self.tray_snapshot()));
                    return actions;
                }
                if self.smart_pause.is_idle_paused() && !self.config.smart_pause.enabled {
                    self.smart_pause.reset();
                    actions.extend(self.enter_waiting_fresh());
                    return actions;
                }
                self.remaining_until_break_ms = 0;
                actions.push(SchedulerAction::UpdateTray(self.tray_snapshot()));
                actions
            }
            SchedulerState::Stopped => {
                self.smart_pause.reset();
                if self.queue.is_none() {
                    self.resume_at_ms = None;
                    self.disabled_until_unix_secs = None;
                }
                actions.push(SchedulerAction::UpdateTray(self.tray_snapshot()));
                actions
            }
            SchedulerState::Waiting
            | SchedulerState::PreBreak
            | SchedulerState::Break
            | SchedulerState::Quit => {
                self.smart_pause.reset();
                if self.queue.is_none() {
                    self.state = SchedulerState::Stopped;
                    self.resume_at_ms = None;
                    self.disabled_until_unix_secs = None;
                    actions.push(SchedulerAction::UpdateTray(self.tray_snapshot()));
                    return actions;
                }
                actions.extend(self.enter_waiting_fresh());
                actions
            }
        }
    }

    fn handle_quit(&mut self) -> Vec<SchedulerAction> {
        let mut actions = Vec::new();
        self.push_active_state_cleanup(&mut actions);
        self.clear_pre_break_hold();
        self.smart_pause.reset();
        self.resume_at_ms = None;
        self.disabled_until_unix_secs = None;
        self.state = SchedulerState::Quit;
        if self.config.persist_state {
            actions.push(SchedulerAction::PersistSession(self.session_state()));
        }
        actions.push(SchedulerAction::UpdateTray(self.tray_snapshot()));
        actions
    }

    const fn clear_pre_break_hold(&mut self) {
        self.pre_break_hold = None;
        self.pre_break_hold_used_ms = 0;
    }

    fn dismiss_pre_break_notification(&mut self, actions: &mut Vec<SchedulerAction>) {
        self.pre_break_hold = None;
        self.last_pre_break_notified_secs = None;
        if std::mem::take(&mut self.pre_break_notification_active) {
            actions.push(SchedulerAction::DismissNotification);
        }
    }

    const fn clear_active_break(&mut self) {
        self.active_break_type = None;
        self.active_break_duration_secs = 0;
    }

    const fn take_active_break_type(&mut self) -> Option<BreakType> {
        let break_type = self.active_break_type.take();
        self.active_break_duration_secs = 0;
        break_type
    }

    fn push_active_state_cleanup(&mut self, actions: &mut Vec<SchedulerAction>) {
        match self.state {
            SchedulerState::PreBreak => self.dismiss_pre_break_notification(actions),
            SchedulerState::Break => {
                self.clear_active_break();
                actions.push(SchedulerAction::CloseOverlay);
            }
            SchedulerState::Start
            | SchedulerState::Waiting
            | SchedulerState::Stopped
            | SchedulerState::Quit
            | SchedulerState::Resting => {}
        }
    }

    const fn effective_skip_limit(&self) -> SkipLimitConfig {
        SkipLimitConfig {
            enabled: !self.config.strict_break && self.config.limit_consecutive_skips.enabled,
            max_skips: self.config.limit_consecutive_skips.max_skips,
        }
    }

    fn handle_overlay_launching(&mut self) -> Vec<SchedulerAction> {
        if self.state == SchedulerState::Break && !self.overlay_shown {
            let now = self.now_mono_ms();
            self.break_ends_ms = now
                .saturating_add(self.break_duration_ms)
                .saturating_add(OVERLAY_STARTUP_GRACE_MS);
        }
        Vec::new()
    }

    fn handle_overlay_shown(&mut self) -> Vec<SchedulerAction> {
        if self.state == SchedulerState::Break && !self.overlay_shown {
            let now = self.now_mono_ms();
            self.overlay_shown = true;
            // Keep `break_started_ms` from `enter_break` so daemon poll lag never rejects a Skip/Postpone
            // sent right after the overlay unlocks its own controls.
            self.break_ends_ms = now
                .saturating_add(self.break_duration_ms)
                .saturating_add(OVERLAY_COMPLETION_GRACE_MS);
        }
        Vec::new()
    }

    fn enter_break(&mut self, now_ms: u64, spec: ResolvedBreak) -> Vec<SchedulerAction> {
        self.state = SchedulerState::Break;
        self.pre_break_notification_active = false;
        self.last_pre_break_notified_secs = None;
        self.clear_pre_break_hold();
        self.break_duration_ms = spec.duration_secs.saturating_mul(1000);
        self.overlay_shown = false;
        self.break_started_ms = now_ms;
        self.break_ends_ms = now_ms.saturating_add(self.break_duration_ms);
        self.active_break_type = Some(spec.break_type);
        self.active_break_duration_secs = spec.duration_secs;

        let skip_limit_cfg = self.effective_skip_limit();
        let limit_hit = self.skip_limit.controls_disabled(&skip_limit_cfg);
        let locale = self.active_locale();
        let request = OverlayRequest {
            break_type: spec.break_type,
            title: spec.name,
            duration_secs: spec.duration_secs,
            strict_break: self.config.strict_break || limit_hit,
            allow_postpone: self.config.allow_postpone && !limit_hit,
            postpone_duration_secs: self.config.postpone_duration_secs,
            shortcut_disable_secs: self.config.shortcut_disable_secs,
            fade_in_ms: self.config.fade_in_ms,
            status_note: self
                .skip_limit
                .status_label_localized(&skip_limit_cfg, locale),
            locale,
        };
        vec![
            SchedulerAction::ShowOverlay(request),
            SchedulerAction::UpdateTray(self.tray_snapshot()),
        ]
    }

    fn complete_break(&mut self) -> Vec<SchedulerAction> {
        let rest_secs = self.active_break_duration_secs;
        let break_type = self.take_active_break_type();
        self.skip_limit.record_completed_break();
        if let Some(queue) = self.queue.as_mut() {
            queue.advance();
        }
        let mut actions = vec![SchedulerAction::CloseOverlay];
        if let Some(break_type) = break_type {
            actions.push(SchedulerAction::RecordInsight(BreakInsightEvent {
                break_type,
                outcome: InsightOutcome::Completed,
                rest_secs,
            }));
        }
        if self.config.audible_alert.post_break {
            actions.push(SchedulerAction::PlayChime {
                kind: ChimeKind::PostBreak,
                volume: self.config.audible_alert.volume,
            });
        }
        actions.extend(self.enter_waiting_fresh());
        actions
    }

    fn advance_after_skip_or_close(&mut self, emit_close: bool) -> Vec<SchedulerAction> {
        if let Some(queue) = self.queue.as_mut() {
            queue.advance();
        }
        let mut actions = Vec::new();
        if emit_close {
            actions.push(SchedulerAction::CloseOverlay);
        }
        actions.extend(self.enter_waiting_fresh());
        actions
    }

    fn enter_waiting_fresh(&mut self) -> Vec<SchedulerAction> {
        let Some(wait_secs) = self.queue.as_ref().map(|q| q.current().wait_secs) else {
            self.state = SchedulerState::Stopped;
            self.pre_break_notification_active = false;
            self.last_pre_break_notified_secs = None;
            self.clear_pre_break_hold();
            return vec![SchedulerAction::UpdateTray(self.tray_snapshot())];
        };
        self.enter_waiting_with_wait_secs(wait_secs)
    }

    fn enter_waiting_with_wait_secs(&mut self, wait_secs: u64) -> Vec<SchedulerAction> {
        let now = self.now_mono_ms();
        let wait_ms = wait_secs.saturating_mul(1000);
        let warning_secs = self.config.pre_break_warning_secs.min(wait_secs);
        let warning_ms = warning_secs.saturating_mul(1000);

        self.state = SchedulerState::Waiting;
        self.pre_break_notification_active = false;
        self.last_pre_break_notified_secs = None;
        self.clear_pre_break_hold();
        self.next_break_at_ms = now.saturating_add(wait_ms);
        self.pre_break_at_ms = self.next_break_at_ms.saturating_sub(warning_ms);
        self.countdown_started_ms = now;
        self.last_waiting_mono_ms = now;
        self.last_waiting_wall_ms = self.now_wall_ms();

        let mut actions = vec![SchedulerAction::UpdateTray(self.tray_snapshot())];
        if self.config.persist_state {
            actions.push(SchedulerAction::PersistSession(self.session_state()));
        }
        actions
    }

    const fn is_enabled(&self) -> bool {
        matches!(
            self.state,
            SchedulerState::Waiting
                | SchedulerState::PreBreak
                | SchedulerState::Break
                | SchedulerState::Resting
        )
    }

    fn seconds_until_next_break(&self) -> u64 {
        let now = self.now_mono_ms();
        match self.state {
            SchedulerState::PreBreak if self.pre_break_hold.is_some() => self
                .pre_break_hold
                .map_or(0, |hold| hold.remaining_ms.div_ceil(1000)),
            SchedulerState::Waiting | SchedulerState::PreBreak => {
                self.next_break_at_ms.saturating_sub(now).div_ceil(1000)
            }
            SchedulerState::Resting => self.remaining_until_break_ms.div_ceil(1000),
            SchedulerState::Start
            | SchedulerState::Break
            | SchedulerState::Stopped
            | SchedulerState::Quit => 0,
        }
    }

    fn now_mono_ms(&self) -> u64 {
        duration_to_ms_u64(self.clock.now_monotonic())
    }

    fn now_wall_ms(&self) -> u64 {
        duration_to_ms_u64(self.clock.now_wall_unix())
    }

    fn now_wall_secs(&self) -> u64 {
        self.clock.now_wall_unix().as_secs()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AudibleAlertConfig, DoNotDisturbConfig, SkipLimitConfig};
    use crate::traits::FakeClock;

    fn test_config() -> Config {
        Config {
            random_order: false,
            audible_alert: AudibleAlertConfig {
                pre_break: true,
                post_break: true,
                volume: 80,
            },
            ..Config::default()
        }
    }

    #[test]
    fn full_happy_path_cycle_start_waiting_prebreak_break_waiting() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 42);
        assert_eq!(sched.state(), SchedulerState::Start);
        assert_eq!(sched.next_deadline(), None);

        let actions = sched.handle_event(SchedulerEvent::Start);
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_eq!(sched.next_deadline(), Some(Duration::from_secs(890)));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::UpdateTray(_)))
        );

        clock.advance_secs(889);
        assert!(sched.tick().is_empty());
        assert_eq!(sched.state(), SchedulerState::Waiting);

        clock.advance_secs(1);
        let pre_actions = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert_eq!(sched.next_deadline(), Some(Duration::from_secs(900)));
        assert!(pre_actions.iter().any(|a| matches!(
            a,
            SchedulerAction::NotifyPreBreak {
                warning_secs: 10,
                ..
            }
        )));
        assert!(pre_actions.iter().any(|a| matches!(
            a,
            SchedulerAction::PlayChime {
                kind: ChimeKind::PreBreak,
                volume: 80
            }
        )));

        clock.advance_secs(10);
        let brk_actions = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Break);
        assert_eq!(sched.next_deadline(), Some(Duration::from_secs(915)));
        assert!(
            brk_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::DismissNotification))
        );
        assert!(
            brk_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );

        clock.advance_secs(15);
        let done_actions = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert!(
            done_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::CloseOverlay))
        );
        assert!(done_actions.iter().any(|a| matches!(
            a,
            SchedulerAction::PlayChime {
                kind: ChimeKind::PostBreak,
                volume: 80
            }
        )));
    }

    #[test]
    fn zero_pre_break_warning_jumps_directly_to_break() {
        let clock = FakeClock::default();
        let cfg = Config {
            pre_break_warning_secs: 0,
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(900);
        let actions = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Break);
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::NotifyPreBreak { .. }))
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );
    }

    #[test]
    fn empty_queue_refuses_to_start() {
        let clock = FakeClock::default();
        let cfg = Config {
            short_breaks: Vec::new(),
            long_breaks: Vec::new(),
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let actions = sched.handle_event(SchedulerEvent::Start);
        assert_eq!(sched.state(), SchedulerState::Stopped);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::UpdateTray(t) if !t.has_breaks))
        );
    }

    #[test]
    fn quit_is_strictly_terminal_and_cleans_up() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        clock.advance_secs(890);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);

        let quit_actions = sched.handle_event(SchedulerEvent::Quit);
        assert_eq!(sched.state(), SchedulerState::Quit);
        assert!(
            quit_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::DismissNotification))
        );
        assert_eq!(sched.next_deadline(), None);

        assert!(sched.handle_event(SchedulerEvent::Start).is_empty());
        assert!(sched.handle_event(SchedulerEvent::Enable).is_empty());
        assert!(sched.tick().is_empty());
        assert_eq!(sched.state(), SchedulerState::Quit);
    }

    #[test]
    fn shortcut_disable_time_locks_skip_and_postpone_for_2s() {
        let clock = FakeClock::default();
        let cfg = Config {
            allow_postpone: true,
            shortcut_disable_secs: 2,
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert_eq!(sched.state(), SchedulerState::Break);
        assert!(sched.is_shortcut_locked());

        assert!(
            sched
                .handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Skipped))
                .is_empty()
        );
        clock.advance(Duration::from_millis(1999));
        assert!(sched.is_shortcut_locked());
        assert!(
            sched
                .handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Postponed {
                    duration_secs: 60,
                }))
                .is_empty()
        );

        clock.advance(Duration::from_millis(1));
        assert!(!sched.is_shortcut_locked());
        let actions = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Skipped));
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::CloseOverlay))
        );
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::PlayChime { .. }))
        );
    }

    #[test]
    fn strict_break_rejects_skip_allows_postpone_and_locks_tray() {
        let clock = FakeClock::default();
        let cfg = Config {
            strict_break: true,
            allow_postpone: true,
            shortcut_disable_secs: 0,
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        assert!(!sched.tray_snapshot().menu_locked);

        let first_name = sched.status_snapshot().next_break_name;
        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert!(sched.tray_snapshot().menu_locked);

        assert!(
            sched
                .handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Skipped))
                .is_empty()
        );
        assert_eq!(sched.state(), SchedulerState::Break);

        let post_actions =
            sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Postponed {
                duration_secs: 0,
            }));
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_eq!(sched.status_snapshot().next_break_name, first_name);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 300);
        assert!(
            !post_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::PlayChime { .. }))
        );
    }

    #[test]
    fn take_break_and_timed_disable_behavior() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);

        assert!(
            sched
                .handle_event(SchedulerEvent::TakeBreak { kind: None })
                .is_empty()
        );
        let _ = sched.handle_event(SchedulerEvent::Start);

        let _ = sched.handle_event(SchedulerEvent::Disable {
            duration_secs: Some(1800),
        });
        assert_eq!(sched.state(), SchedulerState::Stopped);
        assert_eq!(sched.next_deadline(), Some(Duration::from_secs(1800)));

        clock.advance_secs(1799);
        assert!(sched.tick().is_empty());
        assert_eq!(sched.state(), SchedulerState::Stopped);

        clock.advance_secs(1);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Waiting);

        let _ = sched.handle_event(SchedulerEvent::Disable {
            duration_secs: None,
        });
        assert_eq!(sched.next_deadline(), None);
        clock.advance_secs(86_400);
        assert!(sched.tick().is_empty());
        assert_eq!(sched.state(), SchedulerState::Stopped);
    }

    #[test]
    fn disable_during_break_cleans_up_and_ignores_stale_overlay_finished() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        let _ = sched.handle_event(SchedulerEvent::TakeBreak {
            kind: Some(BreakType::Long),
        });
        assert_eq!(sched.state(), SchedulerState::Break);

        let actions = sched.handle_event(SchedulerEvent::Disable {
            duration_secs: None,
        });
        assert_eq!(sched.state(), SchedulerState::Stopped);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::CloseOverlay))
        );

        assert!(
            sched
                .handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Completed))
                .is_empty()
        );
        assert_eq!(sched.state(), SchedulerState::Stopped);
    }

    #[test]
    fn resting_longer_than_long_duration_resets_cycle_and_boundary_exact() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        for _ in 0..4 {
            let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
            let _ = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Completed));
        }
        assert_eq!(
            sched.status_snapshot().next_break_type,
            Some(BreakType::Long)
        );

        let _ = sched.handle_event(SchedulerEvent::EnterResting);
        clock.advance_wall_only(Duration::from_secs(60));
        let _ = sched.handle_event(SchedulerEvent::ExitResting {
            credit_idle_secs: None,
        });
        assert_eq!(
            sched.status_snapshot().next_break_type,
            Some(BreakType::Long)
        );

        let _ = sched.handle_event(SchedulerEvent::EnterResting);
        clock.advance_wall_only(Duration::from_secs(61));
        let _ = sched.handle_event(SchedulerEvent::ExitResting {
            credit_idle_secs: None,
        });
        assert_eq!(
            sched.status_snapshot().next_break_type,
            Some(BreakType::Short)
        );
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 900);
    }

    #[test]
    fn waiting_suspend_gap_longer_than_long_duration_resets_cycle() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        for _ in 0..4 {
            let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
            let _ = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Completed));
        }
        assert_eq!(
            sched.status_snapshot().next_break_type,
            Some(BreakType::Long)
        );

        clock.advance_secs(300);
        let _ = sched.tick();
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 600);

        // Simulate OS suspend while Waiting: wall clock advances 120s (> 60s long break) while monotonic pauses.
        clock.advance_wall_only(Duration::from_secs(120));
        let actions = sched.tick();
        assert!(!actions.is_empty());
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_eq!(
            sched.status_snapshot().next_break_type,
            Some(BreakType::Short)
        );
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 900);
    }

    #[test]
    fn pre_break_suspend_gap_longer_than_long_duration_resets_cycle() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        for _ in 0..4 {
            let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
            let _ = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Completed));
        }
        assert_eq!(
            sched.status_snapshot().next_break_type,
            Some(BreakType::Long)
        );

        clock.advance_secs(890);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);

        // Simulate OS suspend during PreBreak warning: wall clock advances > 60s while monotonic pauses.
        clock.advance_wall_only(Duration::from_secs(120));
        let actions = sched.tick();
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::DismissNotification))
        );
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_eq!(
            sched.status_snapshot().next_break_type,
            Some(BreakType::Short)
        );
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 900);
    }

    #[test]
    fn waiting_subsecond_clock_jitter_does_not_false_reset_one_second_long_break() {
        let mut cfg = test_config();
        cfg.long_break_duration_secs = 1;
        let clock = FakeClock::new(Duration::ZERO, Duration::from_millis(1_700_000_000_995));
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        for _ in 0..4 {
            let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
            let _ = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Completed));
        }
        assert_eq!(
            sched.status_snapshot().next_break_type,
            Some(BreakType::Long)
        );

        // Advance mono by 990ms and wall by 1006ms (crossing two whole-second boundaries):
        // sub-second gap is only 16ms, well below the 1000ms long-break threshold.
        clock.advance(Duration::from_millis(990));
        clock.advance_wall_only(Duration::from_millis(16));
        assert!(sched.tick().is_empty());
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_eq!(
            sched.status_snapshot().next_break_type,
            Some(BreakType::Long)
        );
    }

    #[test]
    fn idle_observed_before_tick_after_long_suspend_resets_cycle() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        for _ in 0..4 {
            let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
            let _ = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Completed));
        }
        assert_eq!(
            sched.status_snapshot().next_break_type,
            Some(BreakType::Long)
        );

        clock.advance_secs(300);
        let _ = sched.tick();

        // Simulate OS suspend longer than both idle_threshold (300s) and long_break (60s)
        // where daemon delivers IdleObserved before tick() on wake.
        clock.advance_wall_only(Duration::from_secs(600));
        let actions = sched.handle_event(SchedulerEvent::IdleObserved(Duration::from_secs(600)));
        assert!(!actions.is_empty());
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_eq!(
            sched.status_snapshot().next_break_type,
            Some(BreakType::Short)
        );
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 900);
    }

    #[test]
    fn resting_credit_back_and_backward_wall_clock_safety() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(300);
        let _ = sched.handle_event(SchedulerEvent::EnterResting);
        clock.advance_secs(120);
        clock.set_wall_unix(Duration::from_secs(100));

        let _ = sched.handle_event(SchedulerEvent::ExitResting {
            credit_idle_secs: Some(120),
        });
        assert_eq!(sched.state(), SchedulerState::Waiting);

        clock.advance_secs(300);
        let _ = sched.handle_event(SchedulerEvent::EnterResting);
        clock.advance_secs(30);
        let _ = sched.handle_event(SchedulerEvent::ExitResting {
            credit_idle_secs: Some(30),
        });
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 600);
    }

    #[test]
    fn skip_limit_enforced_in_scheduler_and_resets_on_completion() {
        let clock = FakeClock::default();
        let cfg = Config {
            allow_postpone: true,
            shortcut_disable_secs: 0,
            limit_consecutive_skips: SkipLimitConfig {
                enabled: true,
                max_skips: 2,
            },
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        let _ = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Skipped));
        assert_eq!(sched.status_snapshot().consecutive_skips, 1);

        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        let _ = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Postponed {
            duration_secs: 60,
        }));
        assert_eq!(sched.status_snapshot().consecutive_skips, 2);

        let actions = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        let has_locked_overlay = actions.iter().any(|a| {
            matches!(
                a,
                SchedulerAction::ShowOverlay(req)
                    if req.strict_break
                        && !req.allow_postpone
                        && req.status_note.as_deref()
                            == Some("Skipped or postponed 2/2 breaks in a row")
            )
        });
        assert!(has_locked_overlay);

        assert!(
            sched
                .handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Skipped))
                .is_empty()
        );
        assert!(
            sched
                .handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Postponed {
                    duration_secs: 60,
                }))
                .is_empty()
        );

        let _ = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Completed));
        assert_eq!(sched.status_snapshot().consecutive_skips, 0);
    }

    #[test]
    fn pre_break_policies_handle_dnd_and_active_postpone() {
        let clock = FakeClock::default();
        let mut cfg = test_config();
        cfg.smart_pause.postpone_if_active = true;
        cfg.do_not_disturb = DoNotDisturbConfig {
            enabled: true,
            skip_break_windows: vec!["vlc".to_owned()],
            take_break_windows: Vec::new(),
            while_on_battery: false,
            while_gaming: true,
            while_in_meeting: true,
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(890);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);

        let defer_actions = sched.evaluate_pre_break_policies(Some(Duration::ZERO), None);
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 2);
        assert!(
            defer_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::DismissNotification))
        );

        clock.advance_secs(2);
        let _ = sched.tick();
        let _ = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Completed));

        clock.advance_secs(890);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        let dnd = DndContext {
            is_fullscreen: true,
            active_window_class: Some("VLC".to_owned()),
            ..DndContext::default()
        };
        let cancel_actions = sched.evaluate_pre_break_policies(None, Some(&dnd));
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert!(
            cancel_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::DismissNotification))
        );
    }

    #[test]
    fn idle_observed_drives_smart_pause_credit_back_and_reset() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(300);
        let _ = sched.handle_event(SchedulerEvent::IdleObserved(Duration::from_secs(5)));
        assert_eq!(sched.state(), SchedulerState::Waiting);

        let _ = sched.handle_event(SchedulerEvent::IdleObserved(Duration::from_secs(300)));
        assert_eq!(sched.state(), SchedulerState::Resting);

        clock.advance_secs(20);
        let _ = sched.handle_event(SchedulerEvent::IdleObserved(Duration::ZERO));
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 900);
    }

    #[test]
    fn smart_pause_credits_idle_before_the_pause() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(400);
        let _ = sched.handle_event(SchedulerEvent::IdleObserved(Duration::from_secs(300)));
        assert_eq!(sched.state(), SchedulerState::Resting);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 800);

        clock.advance_secs(60);
        let _ = sched.handle_event(SchedulerEvent::IdleObserved(Duration::ZERO));
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 800);
    }

    #[test]
    fn smart_pause_credit_never_exceeds_the_countdown_elapsed() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(100);
        let _ = sched.handle_event(SchedulerEvent::IdleObserved(Duration::from_secs(300)));
        clock.advance_secs(30);
        let _ = sched.handle_event(SchedulerEvent::IdleObserved(Duration::ZERO));
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 900);
    }

    #[test]
    fn reload_config_cleans_up_active_break_and_rebuilds_queue() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert_eq!(sched.state(), SchedulerState::Break);

        let new_cfg = Config {
            short_break_interval_secs: 600,
            ..test_config()
        };
        let actions = sched.handle_event(SchedulerEvent::ReloadConfig(new_cfg));
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 600);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::CloseOverlay))
        );
    }

    #[test]
    fn persist_state_emits_session_and_restore_session_hydrates() {
        let clock = FakeClock::default();
        let cfg = Config {
            persist_state: true,
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg.clone(), &clock, 1);
        let actions = sched.handle_event(SchedulerEvent::Start);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::PersistSession(_)))
        );

        let saved = SessionState {
            short_index: 2,
            long_index: 1,
            long_remaining_secs: Some(900),
            consecutive_skips: 1,
            ..SessionState::default()
        };
        let mut restored = Scheduler::new(cfg, &clock, 1);
        restored.restore_session(&saved);
        assert_eq!(restored.status_snapshot().consecutive_skips, 1);
        assert_eq!(
            restored.status_snapshot().next_break_type,
            Some(BreakType::Long)
        );
    }

    #[test]
    fn clock_near_u64_max_does_not_overflow_or_panic() {
        let clock = FakeClock::new(
            Duration::from_millis(u64::MAX - 500),
            Duration::from_secs(u64::MAX / 1000),
        );
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        assert_eq!(sched.state(), SchedulerState::Waiting);
        let _ = sched.status_snapshot();
        let _ = sched.tick();
    }

    fn has_pre_break_chime(actions: &[SchedulerAction]) -> bool {
        actions.iter().any(|a| {
            matches!(
                a,
                SchedulerAction::PlayChime {
                    kind: ChimeKind::PreBreak,
                    ..
                }
            )
        })
    }

    #[test]
    fn needs_policy_check_tracks_waiting_and_pre_break_deadlines() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        assert!(!sched.needs_policy_check());

        let _ = sched.handle_event(SchedulerEvent::Start);
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert!(!sched.needs_policy_check());

        clock.advance_secs(889);
        assert!(!sched.needs_policy_check());

        clock.advance_secs(1);
        assert!(sched.needs_policy_check());

        let _ = sched.tick_with_policies(None, None);
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert!(!sched.needs_policy_check());

        clock.advance_secs(9);
        assert!(!sched.needs_policy_check());

        clock.advance_secs(1);
        assert!(sched.needs_policy_check());

        let _ = sched.tick_with_policies(None, None);
        assert_eq!(sched.state(), SchedulerState::Break);
        assert!(!sched.needs_policy_check());
    }

    #[test]
    fn tick_with_policies_dnd_at_waiting_suppresses_pre_break_and_advances_queue() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        let first_name = sched.status_snapshot().next_break_name;

        clock.advance_secs(890);
        let dnd = DndContext {
            is_fullscreen: true,
            ..DndContext::default()
        };
        let actions = sched.tick_with_policies(None, Some(&dnd));
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_ne!(sched.status_snapshot().next_break_name, first_name);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 900);
        assert_eq!(sched.next_deadline(), Some(Duration::from_secs(1780)));
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::NotifyPreBreak { .. }))
        );
        assert!(!has_pre_break_chime(&actions));
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::DismissNotification))
        );
    }

    #[test]
    fn tick_with_policies_gaming_suppresses_break_even_when_fullscreen_dnd_disabled() {
        let clock = FakeClock::default();
        let mut cfg = test_config();
        cfg.do_not_disturb.enabled = false;
        cfg.do_not_disturb.while_gaming = true;
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(890);
        let gaming_ctx = DndContext {
            game_detected: true,
            ..DndContext::default()
        };
        let actions = sched.tick_with_policies(None, Some(&gaming_ctx));
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::NotifyPreBreak { .. }))
        );
    }

    #[test]
    fn tick_with_policies_meeting_suppresses_at_pre_break_and_break_even_when_dnd_disabled() {
        let clock = FakeClock::default();
        let mut cfg = test_config();
        cfg.do_not_disturb.enabled = false;
        cfg.do_not_disturb.while_gaming = false;
        cfg.do_not_disturb.while_in_meeting = true;
        let mut sched = Scheduler::new(cfg.clone(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        let first_break = sched.status_snapshot().next_break_name;

        let meeting_ctx = DndContext {
            meeting_detected: true,
            meeting_app_names: vec!["zoom.us".to_owned()],
            ..DndContext::default()
        };

        // Suppressed before entering PreBreak.
        clock.advance_secs(890);
        let waiting_actions = sched.tick_with_policies(None, Some(&meeting_ctx));
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_ne!(sched.status_snapshot().next_break_name, first_break);
        assert!(
            !waiting_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::NotifyPreBreak { .. }))
        );
        assert!(
            !waiting_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );

        // Suppressed at PreBreak -> Break transition, dismissing the pre-break notification.
        clock.advance_secs(890);
        let pre_actions = sched.tick_with_policies(None, None);
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert!(
            pre_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::NotifyPreBreak { .. }))
        );

        let second_break = sched.status_snapshot().next_break_name;
        clock.advance_secs(10);
        let break_actions = sched.tick_with_policies(None, Some(&meeting_ctx));
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_ne!(sched.status_snapshot().next_break_name, second_break);
        assert!(
            break_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::DismissNotification))
        );
        assert!(
            !break_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );

        // When while_in_meeting = false, breaks proceed normally even with meeting_detected = true.
        cfg.do_not_disturb.while_in_meeting = false;
        let mut disabled_sched = Scheduler::new(cfg, &clock, 1);
        let _ = disabled_sched.handle_event(SchedulerEvent::Start);
        clock.advance_secs(890);
        let _ = disabled_sched.tick_with_policies(None, Some(&meeting_ctx));
        assert_eq!(disabled_sched.state(), SchedulerState::PreBreak);
        clock.advance_secs(10);
        let shown = disabled_sched.tick_with_policies(None, Some(&meeting_ctx));
        assert_eq!(disabled_sched.state(), SchedulerState::Break);
        assert!(
            shown
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );
    }

    #[test]
    fn tick_with_policies_postpone_if_active_defers_in_pre_break_without_spam() {
        let clock = FakeClock::default();
        let mut cfg = test_config();
        cfg.smart_pause.postpone_if_active = true;
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(890);
        let pre_actions = sched.tick_with_policies(Some(Duration::ZERO), None);
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert!(
            pre_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::NotifyPreBreak { .. }))
        );
        assert!(has_pre_break_chime(&pre_actions));

        clock.advance_secs(10);
        let defer_1 = sched.tick_with_policies(Some(Duration::from_secs(1)), None);
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 2);
        assert_eq!(sched.next_deadline(), Some(Duration::from_secs(902)));
        let dismiss_count_1 = defer_1
            .iter()
            .filter(|a| matches!(a, SchedulerAction::DismissNotification))
            .count();
        assert_eq!(dismiss_count_1, 1);
        assert!(
            !defer_1
                .iter()
                .any(|a| matches!(a, SchedulerAction::NotifyPreBreak { .. }))
        );
        assert!(!has_pre_break_chime(&defer_1));
        assert!(
            !defer_1
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );

        clock.advance_secs(2);
        let defer_2 = sched.tick_with_policies(Some(Duration::ZERO), None);
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 2);
        assert!(
            !defer_2
                .iter()
                .any(|a| matches!(a, SchedulerAction::DismissNotification))
        );
        assert!(
            !defer_2
                .iter()
                .any(|a| matches!(a, SchedulerAction::NotifyPreBreak { .. }))
        );
        assert!(!has_pre_break_chime(&defer_2));
        assert!(
            !defer_2
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );

        clock.advance_secs(2);
        let brk_actions = sched.tick_with_policies(Some(Duration::from_secs(2)), None);
        assert_eq!(sched.state(), SchedulerState::Break);
        assert!(
            brk_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );
        assert!(
            !brk_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::DismissNotification))
        );
        assert!(
            !brk_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::NotifyPreBreak { .. }))
        );
        assert!(!has_pre_break_chime(&brk_actions));
    }

    #[test]
    fn zero_warning_postpone_if_active_defers_silently_until_idle() {
        let clock = FakeClock::default();
        let mut cfg = test_config();
        cfg.pre_break_warning_secs = 0;
        cfg.smart_pause.postpone_if_active = true;
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(900);
        let defer_actions = sched.tick_with_policies(Some(Duration::ZERO), None);
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 2);
        assert!(
            !defer_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::NotifyPreBreak { .. }))
        );
        assert!(
            !defer_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::DismissNotification))
        );
        assert!(
            !defer_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );

        clock.advance_secs(2);
        let brk_actions = sched.tick_with_policies(Some(Duration::from_secs(2)), None);
        assert_eq!(sched.state(), SchedulerState::Break);
        assert!(
            brk_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );
        assert!(
            !brk_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::DismissNotification))
        );
    }

    #[test]
    fn reload_config_theme_only_preserves_countdown() {
        let clock = FakeClock::default();
        let cfg = test_config();
        let mut sched = Scheduler::new(cfg.clone(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        clock.advance_secs(120);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 780);

        let mut theme_only = cfg;
        theme_only.theme = crate::config::ThemeMode::Dark;
        let actions = sched.handle_event(SchedulerEvent::ReloadConfig(theme_only));
        assert!(actions.is_empty());
        assert_eq!(sched.config().theme, crate::config::ThemeMode::Dark);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 780);
    }

    #[test]
    fn reload_config_language_only_preserves_countdown_and_updates_locale() {
        let clock = FakeClock::default();
        let cfg = test_config();
        let mut sched = Scheduler::new(cfg.clone(), &clock, 1);
        sched.set_system_locale(Locale::En);
        let _ = sched.handle_event(SchedulerEvent::Start);
        clock.advance_secs(120);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 780);
        assert_eq!(sched.active_locale(), Locale::En);

        let mut lang_only = cfg;
        lang_only.language = crate::i18n::LanguageMode::Vi;
        let actions = sched.handle_event(SchedulerEvent::ReloadConfig(lang_only));
        assert!(actions.is_empty());
        assert_eq!(sched.config().language, crate::i18n::LanguageMode::Vi);
        assert_eq!(sched.active_locale(), Locale::Vi);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 780);
    }

    #[test]
    fn overlay_request_uses_active_locale_for_skip_note() {
        let clock = FakeClock::default();
        let cfg = Config {
            language: crate::i18n::LanguageMode::Vi,
            limit_consecutive_skips: SkipLimitConfig {
                enabled: true,
                max_skips: 2,
            },
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        clock.advance_secs(3);
        let _ = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Skipped));

        let actions = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        let req = actions.into_iter().find_map(|a| match a {
            SchedulerAction::ShowOverlay(r) => Some(r),
            _ => None,
        });
        assert_eq!(req.as_ref().map(|r| r.locale), Some(Locale::Vi));
        assert_eq!(
            req.as_ref().and_then(|r| r.status_note.as_deref()),
            Some("Đã bỏ qua hoặc hoãn 1/2 lần nghỉ liên tiếp")
        );
    }

    #[test]
    fn strict_break_overrides_skip_limit_for_postpone_and_status_note() {
        let clock = FakeClock::default();
        let cfg = Config {
            strict_break: true,
            allow_postpone: true,
            postpone_duration_secs: 60,
            limit_consecutive_skips: SkipLimitConfig {
                enabled: true,
                max_skips: 1,
            },
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        let first = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert!(first.iter().any(|a| matches!(
            a,
            SchedulerAction::ShowOverlay(req)
                if req.strict_break && req.allow_postpone && req.status_note.is_none()
        )));
        clock.advance_secs(3);
        let _ = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Postponed {
            duration_secs: 60,
        }));
        assert_eq!(sched.state(), SchedulerState::Waiting);

        let second = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert!(second.iter().any(|a| matches!(
            a,
            SchedulerAction::ShowOverlay(req)
                if req.strict_break && req.allow_postpone && req.status_note.is_none()
        )));
    }

    #[test]
    fn pre_break_notification_counts_down_each_second_and_dismisses_after_overlay() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 42);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(890);
        let entry_actions = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert!(entry_actions.iter().any(|a| matches!(
            a,
            SchedulerAction::NotifyPreBreak {
                warning_secs: 10,
                ..
            }
        )));
        assert!(has_pre_break_chime(&entry_actions));

        let mut notified_secs = vec![10_u64];
        for expected in (1_u64..=9).rev() {
            clock.advance(Duration::from_millis(250));
            assert!(sched.tick().is_empty());
            clock.advance(Duration::from_millis(750));
            let actions = sched.tick();
            assert!(!has_pre_break_chime(&actions));
            assert_eq!(actions.len(), 1);
            assert!(matches!(
                actions.first(),
                Some(SchedulerAction::NotifyPreBreak { warning_secs, total_secs: 10, .. }) if *warning_secs == expected
            ));
            notified_secs.push(expected);
        }
        assert_eq!(notified_secs, vec![10, 9, 8, 7, 6, 5, 4, 3, 2, 1]);

        clock.advance(Duration::from_millis(500));
        assert!(sched.tick().is_empty());

        clock.advance(Duration::from_millis(500));
        let brk_actions = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Break);
        let overlay_idx = brk_actions
            .iter()
            .position(|a| matches!(a, SchedulerAction::ShowOverlay(_)));
        let dismiss_idx = brk_actions
            .iter()
            .position(|a| matches!(a, SchedulerAction::DismissNotification));
        assert!(overlay_idx.is_some());
        assert!(dismiss_idx.is_some());
        assert!(overlay_idx < dismiss_idx);
    }

    #[test]
    fn deferred_pre_break_does_not_restart_countdown_notifications() {
        let clock = FakeClock::default();
        let mut cfg = test_config();
        cfg.smart_pause.postpone_if_active = true;
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(890);
        let _ = sched.tick_with_policies(Some(Duration::ZERO), None);
        assert_eq!(sched.state(), SchedulerState::PreBreak);

        clock.advance_secs(10);
        let defer_actions = sched.tick_with_policies(Some(Duration::ZERO), None);
        assert!(
            defer_actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::DismissNotification))
        );

        clock.advance_secs(1);
        assert!(sched.tick().is_empty());
    }

    #[test]
    fn seconds_until_next_break_ceils_subsecond_remaining_to_match_pre_break() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(890);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 10);

        clock.advance(Duration::from_millis(9_001));
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 1);
        let warn_actions = sched.tick();
        assert!(matches!(
            warn_actions.as_slice(),
            [SchedulerAction::NotifyPreBreak {
                warning_secs: 1,
                ..
            }]
        ));
        clock.advance(Duration::from_millis(998));
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 1);
        assert!(sched.tick().is_empty());

        clock.advance(Duration::from_millis(1));
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 0);
        let actions = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Break);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );
    }

    #[test]
    fn overlay_launching_and_shown_sync_break_deadline() {
        let clock = FakeClock::default();
        let cfg = Config {
            short_break_duration_secs: 5,
            shortcut_disable_secs: 2,
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert_eq!(sched.state(), SchedulerState::Break);

        // Subprocess startup takes 3s on Windows; OverlayLaunching prevents early expiration.
        assert!(
            sched
                .handle_event(SchedulerEvent::OverlayLaunching)
                .is_empty()
        );
        clock.advance_secs(3);
        assert!(sched.tick().is_empty());
        assert_eq!(sched.state(), SchedulerState::Break);

        // Overlay becomes visible at t=3s: full 5s deadline starts now, without re-locking shortcuts.
        assert!(sched.handle_event(SchedulerEvent::OverlayShown).is_empty());
        assert!(!sched.is_shortcut_locked());

        // Duplicate OverlayShown or late OverlayLaunching must not extend the deadline again.
        clock.advance_secs(1);
        assert!(sched.handle_event(SchedulerEvent::OverlayShown).is_empty());
        assert!(
            sched
                .handle_event(SchedulerEvent::OverlayLaunching)
                .is_empty()
        );

        // At t=5s (original launch + 5s), the overlay is still at 00:03 and must NOT be killed.
        clock.advance_secs(1);
        assert!(sched.tick().is_empty());
        assert_eq!(sched.state(), SchedulerState::Break);

        // At t=8s (shown + 5s), completion grace keeps the break alive so the overlay can exit cleanly.
        clock.advance_secs(3);
        assert!(sched.tick().is_empty());
        assert_eq!(sched.state(), SchedulerState::Break);

        // If the overlay hangs past completion grace (t=10s), fallback tick still recovers.
        clock.advance_secs(2);
        let done = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert!(
            done.iter()
                .any(|a| matches!(a, SchedulerAction::CloseOverlay))
        );
    }

    #[test]
    fn overlay_launching_timeout_recovers_without_shown_and_events_ignored_outside_break() {
        let clock = FakeClock::default();
        let cfg = Config {
            short_break_duration_secs: 4,
            shortcut_disable_secs: 2,
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        assert!(
            sched
                .handle_event(SchedulerEvent::OverlayLaunching)
                .is_empty()
        );
        assert!(sched.handle_event(SchedulerEvent::OverlayShown).is_empty());

        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert!(
            sched
                .handle_event(SchedulerEvent::OverlayLaunching)
                .is_empty()
        );

        clock.advance_secs(13);
        assert!(sched.tick().is_empty());
        assert_eq!(sched.state(), SchedulerState::Break);

        clock.advance_secs(1);
        let done = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert!(
            done.iter()
                .any(|a| matches!(a, SchedulerAction::CloseOverlay))
        );

        // Fast startup (< shortcut_disable_secs) still accepts Skip once shortcut lock expires.
        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert!(
            sched
                .handle_event(SchedulerEvent::OverlayLaunching)
                .is_empty()
        );
        clock.advance(Duration::from_millis(500));
        assert!(sched.handle_event(SchedulerEvent::OverlayShown).is_empty());
        assert!(sched.is_shortcut_locked());
        clock.advance(Duration::from_millis(1500));
        assert!(!sched.is_shortcut_locked());
        let skipped = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Skipped));
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert!(
            skipped
                .iter()
                .any(|a| matches!(a, SchedulerAction::CloseOverlay))
        );
    }

    #[test]
    fn reload_config_autostart_only_preserves_countdown_and_active_break() {
        let clock = FakeClock::default();
        let cfg = test_config();
        let mut sched = Scheduler::new(cfg.clone(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);

        clock.advance_secs(12);
        let before = sched.status_snapshot().seconds_until_next_break;

        let mut updated = cfg.clone();
        updated.autostart = !cfg.autostart;
        let actions = sched.handle_event(SchedulerEvent::ReloadConfig(updated.clone()));
        assert!(actions.is_empty());
        assert_eq!(sched.config().autostart, updated.autostart);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, before);

        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert_eq!(sched.state(), SchedulerState::Break);

        let mut toggled_back = updated;
        toggled_back.autostart = cfg.autostart;
        let break_actions = sched.handle_event(SchedulerEvent::ReloadConfig(toggled_back));
        assert!(break_actions.is_empty());
        assert_eq!(sched.state(), SchedulerState::Break);
        assert_eq!(sched.config().autostart, cfg.autostart);
    }

    fn into_pre_break<C: Clock>(
        sched: &mut Scheduler<C>,
        clock: &FakeClock,
    ) -> Vec<SchedulerAction> {
        let _ = sched.handle_event(SchedulerEvent::Start);
        clock.advance_secs(890);
        let actions = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        actions
    }

    fn notify_controls(actions: &[SchedulerAction]) -> Option<(PreBreakControls, bool)> {
        actions.iter().find_map(|a| match a {
            SchedulerAction::NotifyPreBreak { controls, held, .. } => Some((*controls, *held)),
            _ => None,
        })
    }

    fn has_dismiss(actions: &[SchedulerAction]) -> bool {
        actions
            .iter()
            .any(|a| matches!(a, SchedulerAction::DismissNotification))
    }

    #[test]
    fn pre_break_notify_carries_controls() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let actions = into_pre_break(&mut sched, &clock);
        assert_eq!(
            notify_controls(&actions),
            Some((
                PreBreakControls {
                    postpone_secs: Some(300),
                    can_skip: true,
                    can_pause: true,
                },
                false
            ))
        );
    }

    #[test]
    fn pre_break_controls_hidden_under_strict_break() {
        let clock = FakeClock::default();
        let cfg = Config {
            strict_break: true,
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let actions = into_pre_break(&mut sched, &clock);
        assert_eq!(
            notify_controls(&actions),
            Some((PreBreakControls::default(), false))
        );
    }

    #[test]
    fn pre_break_controls_limit_hit_keeps_only_pause() {
        let clock = FakeClock::default();
        let cfg = Config {
            limit_consecutive_skips: SkipLimitConfig {
                enabled: true,
                max_skips: 1,
            },
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        let _ = sched.handle_event(SchedulerEvent::PreBreakSkip);
        assert_eq!(sched.state(), SchedulerState::Waiting);
        clock.advance_secs(890);
        let actions = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert_eq!(
            notify_controls(&actions),
            Some((
                PreBreakControls {
                    postpone_secs: None,
                    can_skip: false,
                    can_pause: true,
                },
                false
            ))
        );
    }

    #[test]
    fn pre_break_postpone_keeps_same_break_and_counts_skip() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        let name = sched.status_snapshot().next_break_name;
        let actions = sched.handle_event(SchedulerEvent::PreBreakPostpone);
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_eq!(sched.status_snapshot().next_break_name, name);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 300);
        assert_eq!(sched.status_snapshot().consecutive_skips, 1);
        assert!(has_dismiss(&actions));
    }

    #[test]
    fn pre_break_skip_advances_queue_without_chime() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        let name = sched.status_snapshot().next_break_name;
        let actions = sched.handle_event(SchedulerEvent::PreBreakSkip);
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert_ne!(sched.status_snapshot().next_break_name, name);
        assert_eq!(sched.status_snapshot().consecutive_skips, 1);
        assert!(has_dismiss(&actions));
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, SchedulerAction::PlayChime { .. }))
        );
    }

    #[test]
    fn pre_break_pause_disables_without_counting_skip() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        let actions = sched.handle_event(SchedulerEvent::PreBreakPause {
            duration_secs: Some(1800),
        });
        assert_eq!(sched.state(), SchedulerState::Stopped);
        assert_eq!(sched.status_snapshot().consecutive_skips, 0);
        assert!(has_dismiss(&actions));
    }

    #[test]
    fn pre_break_postpone_rejected_when_allow_postpone_false() {
        let clock = FakeClock::default();
        let cfg = Config {
            allow_postpone: false,
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        assert!(
            sched
                .handle_event(SchedulerEvent::PreBreakPostpone)
                .is_empty()
        );
        assert_eq!(sched.state(), SchedulerState::PreBreak);
    }

    #[test]
    fn pre_break_commands_are_ignored_outside_pre_break() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert_eq!(sched.state(), SchedulerState::Break);
        for event in [
            SchedulerEvent::PreBreakPostpone,
            SchedulerEvent::PreBreakSkip,
            SchedulerEvent::PreBreakPause {
                duration_secs: Some(1800),
            },
        ] {
            assert!(sched.handle_event(event).is_empty());
            assert_eq!(sched.state(), SchedulerState::Break);
        }
    }

    #[test]
    fn pre_break_skip_rejected_after_strict_enabled_mid_pre_break() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        let strict = Config {
            strict_break: true,
            ..test_config()
        };
        let reload = sched.handle_event(SchedulerEvent::ReloadConfig(strict));
        assert!(has_dismiss(&reload));
        assert_eq!(sched.state(), SchedulerState::Waiting);
        assert!(sched.handle_event(SchedulerEvent::PreBreakSkip).is_empty());
        clock.advance_secs(890);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert!(sched.handle_event(SchedulerEvent::PreBreakSkip).is_empty());
        assert_eq!(sched.state(), SchedulerState::PreBreak);
    }

    fn notify_secs_held(actions: &[SchedulerAction]) -> Option<(u64, bool)> {
        actions.iter().find_map(|a| match a {
            SchedulerAction::NotifyPreBreak {
                warning_secs, held, ..
            } => Some((*warning_secs, *held)),
            _ => None,
        })
    }

    #[test]
    fn hold_freezes_countdown_and_release_resumes() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        clock.advance_secs(3);
        let _ = sched.tick();
        let hold = sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        assert_eq!(notify_secs_held(&hold), Some((7, true)));
        clock.advance_secs(20);
        let during = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert_eq!(notify_secs_held(&during), None);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 7);
        let release = sched.handle_event(SchedulerEvent::PreBreakHold { held: false });
        assert_eq!(notify_secs_held(&release), Some((7, false)));
        clock.advance_secs(6);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        clock.advance_secs(1);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Break);
    }

    fn zero_warning_smart_pause_config() -> Config {
        let mut cfg = test_config();
        cfg.pre_break_warning_secs = 0;
        cfg.smart_pause.postpone_if_active = true;
        cfg
    }

    #[test]
    fn stale_hold_does_not_cut_a_later_smart_pause_delay() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        let _ = sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        let _ = sched.handle_event(SchedulerEvent::ReloadConfig(
            zero_warning_smart_pause_config(),
        ));
        clock.advance_secs(900);
        let _ = sched.tick_with_policies(Some(Duration::ZERO), None);
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 2);
        clock.advance_secs(1);
        let _ = sched.tick_with_policies(Some(Duration::ZERO), None);
        assert_eq!(sched.state(), SchedulerState::PreBreak);
    }

    #[test]
    fn hold_is_ignored_without_a_visible_pre_break_banner() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(zero_warning_smart_pause_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        clock.advance_secs(900);
        let _ = sched.tick_with_policies(Some(Duration::ZERO), None);
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert!(
            sched
                .handle_event(SchedulerEvent::PreBreakHold { held: true })
                .is_empty()
        );
        clock.advance_secs(2);
        let _ = sched.tick_with_policies(Some(Duration::from_secs(2)), None);
        assert_eq!(sched.state(), SchedulerState::Break);
    }

    #[test]
    fn hold_is_capped_at_60s_per_pre_break() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        let _ = sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        clock.advance_secs(59);
        assert_eq!(notify_secs_held(&sched.tick()), None);
        clock.advance_secs(1);
        assert_eq!(notify_secs_held(&sched.tick()), Some((10, false)));
        assert!(
            sched
                .handle_event(SchedulerEvent::PreBreakHold { held: true })
                .is_empty()
        );
        clock.advance_secs(10);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Break);
    }

    #[test]
    fn hold_budget_is_shared_across_repeated_hovers() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        let _ = sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        clock.advance_secs(40);
        let _ = sched.handle_event(SchedulerEvent::PreBreakHold { held: false });
        let _ = sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        clock.advance_secs(19);
        assert_eq!(notify_secs_held(&sched.tick()), None);
        clock.advance_secs(1);
        assert_eq!(notify_secs_held(&sched.tick()), Some((10, false)));
    }

    #[test]
    fn hold_budget_resets_on_next_pre_break() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        let _ = sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        clock.advance_secs(60);
        let _ = sched.tick();
        let _ = sched.handle_event(SchedulerEvent::PreBreakSkip);
        clock.advance_secs(890);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        let hold = sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        assert_eq!(notify_secs_held(&hold), Some((10, true)));
    }

    #[test]
    fn hold_ignored_when_no_controls() {
        let clock = FakeClock::default();
        let cfg = Config {
            strict_break: true,
            ..test_config()
        };
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        assert!(
            sched
                .handle_event(SchedulerEvent::PreBreakHold { held: true })
                .is_empty()
        );
        clock.advance_secs(10);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Break);
    }

    fn recorded_insights(actions: &[SchedulerAction]) -> Vec<crate::insights::BreakInsightEvent> {
        actions
            .iter()
            .filter_map(|a| match a {
                SchedulerAction::RecordInsight(event) => Some(*event),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn record_insight_on_break_completion_and_manual_long_break() {
        use crate::insights::{BreakInsightEvent, InsightOutcome};

        let clock = FakeClock::default();
        let cfg = test_config();
        let short_dur = cfg.short_break_duration_secs;
        let long_dur = cfg.long_break_duration_secs;
        let mut sched = Scheduler::new(cfg, &clock, 1);

        let _ = into_pre_break(&mut sched, &clock);
        clock.advance_secs(10);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Break);

        clock.advance_secs(short_dur);
        let done_actions = sched.tick();
        assert_eq!(
            recorded_insights(&done_actions),
            vec![BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Completed,
                rest_secs: short_dur,
            }]
        );
        assert_eq!(sched.state(), SchedulerState::Waiting);

        let manual_actions = sched.handle_event(SchedulerEvent::TakeBreak {
            kind: Some(BreakType::Long),
        });
        assert!(recorded_insights(&manual_actions).is_empty());
        assert_eq!(sched.state(), SchedulerState::Break);

        let manual_done =
            sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Completed));
        assert_eq!(
            recorded_insights(&manual_done),
            vec![BreakInsightEvent {
                break_type: BreakType::Long,
                outcome: InsightOutcome::Completed,
                rest_secs: long_dur,
            }]
        );
        assert_eq!(sched.state(), SchedulerState::Waiting);
    }

    #[test]
    fn record_insight_on_skip_from_overlay_and_pre_break() {
        use crate::insights::{BreakInsightEvent, InsightOutcome};

        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);

        let _ = into_pre_break(&mut sched, &clock);
        let pre_skip = sched.handle_event(SchedulerEvent::PreBreakSkip);
        assert_eq!(
            recorded_insights(&pre_skip),
            vec![BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Skipped,
                rest_secs: 0,
            }]
        );
        assert_eq!(sched.state(), SchedulerState::Waiting);

        let _ = sched.handle_event(SchedulerEvent::TakeBreak {
            kind: Some(BreakType::Long),
        });
        assert_eq!(sched.state(), SchedulerState::Break);
        clock.advance_secs(3);
        let overlay_skip =
            sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Skipped));
        assert_eq!(
            recorded_insights(&overlay_skip),
            vec![BreakInsightEvent {
                break_type: BreakType::Long,
                outcome: InsightOutcome::Skipped,
                rest_secs: 0,
            }]
        );
        assert_eq!(sched.state(), SchedulerState::Waiting);

        let strict_cfg = Config {
            strict_break: true,
            ..test_config()
        };
        let mut strict_sched = Scheduler::new(strict_cfg, &clock, 1);
        let _ = strict_sched.handle_event(SchedulerEvent::Start);
        let _ = strict_sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        clock.advance_secs(3);
        let rejected =
            strict_sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Skipped));
        assert!(rejected.is_empty());
        assert!(recorded_insights(&rejected).is_empty());
    }

    #[test]
    fn record_insight_on_postpone_from_overlay_and_pre_break() {
        use crate::insights::{BreakInsightEvent, InsightOutcome};

        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);

        let _ = into_pre_break(&mut sched, &clock);
        let pre_postpone = sched.handle_event(SchedulerEvent::PreBreakPostpone);
        assert_eq!(
            recorded_insights(&pre_postpone),
            vec![BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Postponed,
                rest_secs: 0,
            }]
        );
        assert_eq!(sched.state(), SchedulerState::Waiting);

        let _ = sched.handle_event(SchedulerEvent::TakeBreak {
            kind: Some(BreakType::Long),
        });
        assert_eq!(sched.state(), SchedulerState::Break);
        clock.advance_secs(3);
        let overlay_postpone =
            sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Postponed {
                duration_secs: 120,
            }));
        assert_eq!(
            recorded_insights(&overlay_postpone),
            vec![BreakInsightEvent {
                break_type: BreakType::Long,
                outcome: InsightOutcome::Postponed,
                rest_secs: 0,
            }]
        );
        assert_eq!(sched.state(), SchedulerState::Waiting);
    }

    #[test]
    fn overlay_closed_and_disable_do_not_record_insight() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);

        let _ = sched.handle_event(SchedulerEvent::Start);
        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert_eq!(sched.state(), SchedulerState::Break);
        let closed = sched.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Closed));
        assert!(recorded_insights(&closed).is_empty());
        assert_eq!(sched.state(), SchedulerState::Waiting);

        let _ = sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert_eq!(sched.state(), SchedulerState::Break);
        let disabled = sched.handle_event(SchedulerEvent::Disable {
            duration_secs: None,
        });
        assert!(recorded_insights(&disabled).is_empty());
        assert_eq!(sched.state(), SchedulerState::Stopped);
    }

    impl<C: Clock> Scheduler<C> {
        fn assert_invariants(&self) {
            assert!(
                !self.smart_pause.is_idle_paused() || self.state == SchedulerState::Resting,
                "INV-S2 violated: smart_pause.idle_paused while in {:?}",
                self.state
            );
            assert!(
                self.pre_break_hold_used_ms <= PRE_BREAK_HOLD_MAX_MS,
                "INV-S3 violated: hold budget exceeded ({})",
                self.pre_break_hold_used_ms
            );
            if let Some(hold) = self.pre_break_hold {
                assert_eq!(self.state, SchedulerState::PreBreak, "INV-S3 state");
                assert!(self.pre_break_notification_active, "INV-S3 banner");
                assert!(hold.remaining_ms > 0, "INV-S3 zero remaining");
                assert!(hold.started_ms <= hold.cap_ms, "INV-S3 inverted cap");
                assert!(
                    hold.cap_ms - hold.started_ms
                        <= PRE_BREAK_HOLD_MAX_MS - self.pre_break_hold_used_ms,
                    "INV-S3 cap exceeds remaining budget"
                );
            }
            assert!(
                !self.pre_break_notification_active || self.state == SchedulerState::PreBreak,
                "INV-S6 violated: banner active in {:?}",
                self.state
            );
            assert!(
                self.queue.is_some()
                    || matches!(
                        self.state,
                        SchedulerState::Start | SchedulerState::Stopped | SchedulerState::Quit
                    ),
                "INV-S8 violated: empty queue in {:?}",
                self.state
            );
            assert_eq!(
                self.resume_at_ms.is_some(),
                self.disabled_until_unix_secs.is_some(),
                "INV-S9 violated: resume_at_ms / disabled_until_unix_secs mismatch"
            );
            assert!(
                self.resume_at_ms.is_none()
                    || (self.state == SchedulerState::Stopped && self.queue.is_some()),
                "INV-S9 violated: timed disable set outside Stopped-with-queue ({:?})",
                self.state
            );
            if matches!(
                self.state,
                SchedulerState::Waiting | SchedulerState::PreBreak | SchedulerState::Break
            ) {
                assert!(self.next_deadline().is_some(), "INV-S10 missing deadline");
            }
            if self.state == SchedulerState::Waiting {
                assert!(
                    self.pre_break_at_ms <= self.next_break_at_ms,
                    "INV-S10 violated: pre_break_at_ms > next_break_at_ms"
                );
            }
            assert_eq!(
                self.active_break_type.is_some(),
                self.state == SchedulerState::Break,
                "active_break_type must be populated iff state is Break"
            );
            assert!(
                self.state == SchedulerState::Break || self.active_break_duration_secs == 0,
                "active_break_duration_secs must be 0 outside Break"
            );
            let status = self.status_snapshot();
            let tray = self.tray_snapshot();
            assert_eq!(status.enabled, tray.enabled);
            assert_eq!(
                tray.menu_locked,
                self.config.strict_break
                    && matches!(self.state, SchedulerState::PreBreak | SchedulerState::Break)
            );
        }
    }

    #[test]
    fn smart_pause_resets_when_exit_resting_or_enable_interrupts_rest() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        clock.advance_secs(300);
        let _ = sched.handle_event(SchedulerEvent::IdleObserved(Duration::from_secs(300)));
        assert_eq!(sched.state(), SchedulerState::Resting);
        assert!(sched.smart_pause.is_idle_paused());

        let _ = sched.handle_event(SchedulerEvent::Enable);
        assert_eq!(sched.state(), SchedulerState::Waiting);
        sched.assert_invariants();

        // Subsequent idle below threshold must not think we are still idle-paused.
        let actions = sched.handle_event(SchedulerEvent::IdleObserved(Duration::from_secs(10)));
        assert!(actions.is_empty());
        assert_eq!(sched.state(), SchedulerState::Waiting);
        sched.assert_invariants();
    }

    #[test]
    fn defer_break_clears_active_pre_break_hold() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        let _ = sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        assert!(sched.pre_break_hold.is_some());

        let actions = sched.handle_event(SchedulerEvent::DeferBreak { delay_secs: 2 });
        assert!(has_dismiss(&actions));
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert!(sched.pre_break_hold.is_none());
        sched.assert_invariants();

        clock.advance_secs(2);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Break);
        sched.assert_invariants();
    }

    #[test]
    fn pre_break_hold_rejected_when_countdown_already_expired() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        clock.advance_secs(10);

        let actions = sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        assert!(actions.is_empty());
        assert!(sched.pre_break_hold.is_none());
        sched.assert_invariants();

        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::Break);
        sched.assert_invariants();
    }

    #[test]
    fn disable_with_empty_queue_and_reload_to_empty_clears_timed_resume() {
        let clock = FakeClock::default();
        let empty_cfg = Config {
            short_breaks: Vec::new(),
            long_breaks: Vec::new(),
            ..test_config()
        };
        let mut empty_sched = Scheduler::new(empty_cfg.clone(), &clock, 1);
        let _ = empty_sched.handle_event(SchedulerEvent::Start);
        let _ = empty_sched.handle_event(SchedulerEvent::Disable {
            duration_secs: Some(60),
        });
        assert_eq!(empty_sched.state(), SchedulerState::Stopped);
        assert_eq!(empty_sched.next_deadline(), None);
        assert_eq!(empty_sched.tray_snapshot().disabled_until_unix_secs, None);
        empty_sched.assert_invariants();

        let mut sched = Scheduler::new(test_config(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        let _ = sched.handle_event(SchedulerEvent::Disable {
            duration_secs: Some(60),
        });
        assert!(sched.next_deadline().is_some());
        assert!(sched.tray_snapshot().disabled_until_unix_secs.is_some());

        let _ = sched.handle_event(SchedulerEvent::ReloadConfig(empty_cfg));
        assert_eq!(sched.state(), SchedulerState::Stopped);
        assert_eq!(sched.next_deadline(), None);
        assert_eq!(sched.tray_snapshot().disabled_until_unix_secs, None);
        sched.assert_invariants();
    }

    #[test]
    fn pre_break_hold_late_tick_past_cap_plus_remaining_enters_break() {
        // Case A: hold.cap_ms < now < hold.cap_ms + hold.remaining_ms -> releases hold with updated remaining secs.
        let clock_a = FakeClock::default();
        let mut sched_a = Scheduler::new(test_config(), &clock_a, 1);
        let _ = into_pre_break(&mut sched_a, &clock_a);
        let _ = sched_a.handle_event(SchedulerEvent::PreBreakHold { held: true });
        clock_a.advance_secs(63);
        let actions_a = sched_a.tick();
        assert_eq!(sched_a.state(), SchedulerState::PreBreak);
        assert_eq!(notify_secs_held(&actions_a), Some((7, false)));
        sched_a.assert_invariants();

        // Case B: now >= hold.cap_ms + hold.remaining_ms -> falls through and enters Break in the same tick.
        let clock_b = FakeClock::default();
        let mut sched_b = Scheduler::new(test_config(), &clock_b, 1);
        let _ = into_pre_break(&mut sched_b, &clock_b);
        let _ = sched_b.handle_event(SchedulerEvent::PreBreakHold { held: true });
        clock_b.advance_secs(70);
        let actions_b = sched_b.tick();
        assert_eq!(sched_b.state(), SchedulerState::Break);
        assert!(
            actions_b
                .iter()
                .any(|a| matches!(a, SchedulerAction::ShowOverlay(_)))
        );
        assert!(has_dismiss(&actions_b));
        sched_b.assert_invariants();
    }

    #[test]
    fn reload_config_preserves_start_and_resting_states() {
        let clock = FakeClock::default();
        let mut start_sched = Scheduler::new(test_config(), &clock, 1);
        let updated = Config {
            short_break_interval_secs: 600,
            ..test_config()
        };
        let _ = start_sched.handle_event(SchedulerEvent::ReloadConfig(updated.clone()));
        assert_eq!(start_sched.state(), SchedulerState::Start);
        start_sched.assert_invariants();

        let mut rest_sched = Scheduler::new(test_config(), &clock, 1);
        let _ = rest_sched.handle_event(SchedulerEvent::Start);
        clock.advance_secs(300);
        let _ = rest_sched.handle_event(SchedulerEvent::IdleObserved(Duration::from_secs(300)));
        assert_eq!(rest_sched.state(), SchedulerState::Resting);
        let _ = rest_sched.handle_event(SchedulerEvent::ReloadConfig(updated));
        assert_eq!(rest_sched.state(), SchedulerState::Resting);
        rest_sched.assert_invariants();

        // Resuming from idle after config reload still works.
        clock.advance_secs(5);
        let _ = rest_sched.handle_event(SchedulerEvent::IdleObserved(Duration::ZERO));
        assert_eq!(rest_sched.state(), SchedulerState::Waiting);
        rest_sched.assert_invariants();

        // Disabling smart_pause while idle-paused must exit Resting cleanly so we don't deadlock.
        clock.advance_secs(300);
        let _ = rest_sched.handle_event(SchedulerEvent::IdleObserved(Duration::from_secs(300)));
        assert_eq!(rest_sched.state(), SchedulerState::Resting);
        let mut no_smart_pause = test_config();
        no_smart_pause.smart_pause.enabled = false;
        let _ = rest_sched.handle_event(SchedulerEvent::ReloadConfig(no_smart_pause));
        assert_eq!(rest_sched.state(), SchedulerState::Waiting);
        rest_sched.assert_invariants();
    }

    fn random_fuzzer_config(rng: &mut crate::rng::SplitMix64) -> Config {
        let short_interval = 10 + (rng.next_u64() % 50);
        let short_dur = 2 + (rng.next_u64() % 10);
        let long_interval = short_interval * (2 + (rng.next_u64() % 3));
        let long_dur = 5 + (rng.next_u64() % 15);
        let warning = if rng.next_u64().is_multiple_of(5) {
            0
        } else {
            1 + (rng.next_u64() % (short_interval - 1).min(15))
        };
        let list_mode = rng.next_u64() % 4;
        let (short_breaks, long_breaks) = match list_mode {
            0 => (Vec::new(), Vec::new()),
            1 => (
                vec![
                    crate::config::BreakSpec::new("S1"),
                    crate::config::BreakSpec::new("S2"),
                ],
                Vec::new(),
            ),
            2 => (Vec::new(), vec![crate::config::BreakSpec::new("L1")]),
            _ => (
                vec![
                    crate::config::BreakSpec::new("S1"),
                    crate::config::BreakSpec::new("S2"),
                    crate::config::BreakSpec::new("S3"),
                ],
                vec![
                    crate::config::BreakSpec::new("L1"),
                    crate::config::BreakSpec::new("L2"),
                ],
            ),
        };
        Config {
            short_break_interval_secs: short_interval,
            short_break_duration_secs: short_dur,
            long_break_interval_secs: long_interval,
            long_break_duration_secs: long_dur,
            pre_break_warning_secs: warning,
            strict_break: rng.next_u64().is_multiple_of(4),
            allow_postpone: !rng.next_u64().is_multiple_of(5),
            postpone_duration_secs: 2 + (rng.next_u64() % 20),
            random_order: rng.next_u64().is_multiple_of(2),
            shortcut_disable_secs: rng.next_u64() % 4,
            fade_in_ms: 0,
            persist_state: rng.next_u64().is_multiple_of(2),
            smart_pause: crate::config::SmartPauseConfig {
                enabled: !rng.next_u64().is_multiple_of(5),
                idle_threshold_secs: 5 + (rng.next_u64() % 20),
                postpone_if_active: rng.next_u64().is_multiple_of(3),
            },
            do_not_disturb: DoNotDisturbConfig {
                enabled: rng.next_u64().is_multiple_of(2),
                skip_break_windows: Vec::new(),
                take_break_windows: Vec::new(),
                while_on_battery: rng.next_u64().is_multiple_of(5),
                while_gaming: rng.next_u64().is_multiple_of(4),
                while_in_meeting: rng.next_u64().is_multiple_of(4),
            },
            audible_alert: AudibleAlertConfig {
                pre_break: rng.next_u64().is_multiple_of(2),
                post_break: rng.next_u64().is_multiple_of(2),
                volume: 50,
            },
            limit_consecutive_skips: SkipLimitConfig {
                enabled: rng.next_u64().is_multiple_of(2),
                max_skips: 1 + u32::try_from(rng.next_u64() % 3).unwrap_or(0),
            },
            short_breaks,
            long_breaks,
            ..Config::default()
        }
    }

    #[test]
    fn stateful_scheduler_invariants_across_random_sequences() {
        for seed in 1u64..=200 {
            let mut rng = crate::rng::SplitMix64::new(seed ^ 0xA5A5_5A5A_1234_5678);
            let clock = FakeClock::default();
            let mut sched = Scheduler::new(random_fuzzer_config(&mut rng), &clock, seed);
            let mut banner_open = false;
            let mut overlay_open = false;
            let mut seen_quit = false;

            sched.assert_invariants();

            for _step in 0..250 {
                let dt_ms = match rng.next_u64() % 6 {
                    0 => 0,
                    1 => 250,
                    2 => 1000,
                    3 => 5000,
                    4 => 25_000,
                    _ => 90_000,
                };
                clock.advance(Duration::from_millis(dt_ms));
                if rng.next_u64().is_multiple_of(12) {
                    // Exercise backward and forward wall-clock jumps.
                    let jump_secs = rng.next_u64() % 200;
                    clock.set_wall_unix(Duration::from_secs(1_700_000_000 + jump_secs));
                }

                let prev_state = sched.state();
                let prev_cfg = sched.config().clone();
                let prev_locked = sched.is_shortcut_locked();
                let prev_limit_hit = sched
                    .skip_limit
                    .controls_disabled(&sched.effective_skip_limit());
                let prev_skips = sched.skip_limit.count();
                let prev_spec = sched.queue.as_ref().map(|q| q.current().spec.clone());

                enum Op {
                    Event(SchedulerEvent),
                    Tick,
                    TickWithPolicies(Option<Duration>, DndContext),
                    EvalPreBreak(Option<Duration>, DndContext),
                }

                let op = match rng.next_u64() % 22 {
                    0 => Op::Event(SchedulerEvent::Start),
                    1 => Op::Event(SchedulerEvent::Enable),
                    2 => {
                        let dur = match rng.next_u64() % 3 {
                            0 => None,
                            1 => Some(0),
                            _ => Some(1 + (rng.next_u64() % 30)),
                        };
                        Op::Event(SchedulerEvent::Disable { duration_secs: dur })
                    }
                    3 => Op::Event(SchedulerEvent::EnterResting),
                    4 => {
                        let credit = if rng.next_u64().is_multiple_of(2) {
                            None
                        } else {
                            Some(rng.next_u64() % 60)
                        };
                        Op::Event(SchedulerEvent::ExitResting {
                            credit_idle_secs: credit,
                        })
                    }
                    5 => Op::Event(SchedulerEvent::IdleObserved(Duration::from_secs(
                        rng.next_u64() % 45,
                    ))),
                    6 => {
                        let kind = match rng.next_u64() % 3 {
                            0 => None,
                            1 => Some(BreakType::Short),
                            _ => Some(BreakType::Long),
                        };
                        Op::Event(SchedulerEvent::TakeBreak { kind })
                    }
                    7 => Op::Event(SchedulerEvent::OverlayLaunching),
                    8 => Op::Event(SchedulerEvent::OverlayShown),
                    9 => {
                        let outcome = match rng.next_u64() % 4 {
                            0 => OverlayOutcome::Completed,
                            1 => OverlayOutcome::Skipped,
                            2 => OverlayOutcome::Postponed {
                                duration_secs: rng.next_u64() % 15,
                            },
                            _ => OverlayOutcome::Closed,
                        };
                        Op::Event(SchedulerEvent::OverlayFinished(outcome))
                    }
                    10 => Op::Event(SchedulerEvent::DeferBreak {
                        delay_secs: rng.next_u64() % 10,
                    }),
                    11 => Op::Event(SchedulerEvent::CancelCurrentBreak),
                    12 => Op::Event(SchedulerEvent::ReloadConfig(random_fuzzer_config(&mut rng))),
                    13 => Op::Event(SchedulerEvent::PreBreakPostpone),
                    14 => Op::Event(SchedulerEvent::PreBreakSkip),
                    15 => Op::Event(SchedulerEvent::PreBreakPause {
                        duration_secs: if rng.next_u64().is_multiple_of(2) {
                            None
                        } else {
                            Some(1 + (rng.next_u64() % 30))
                        },
                    }),
                    16 => Op::Event(SchedulerEvent::PreBreakHold {
                        held: rng.next_u64().is_multiple_of(2),
                    }),
                    17 => {
                        if rng.next_u64().is_multiple_of(25) {
                            Op::Event(SchedulerEvent::Quit)
                        } else {
                            Op::Tick
                        }
                    }
                    18 | 19 => Op::Tick,
                    20 => {
                        let idle = Some(Duration::from_secs(rng.next_u64() % 5));
                        let ctx = DndContext {
                            is_fullscreen: rng.next_u64().is_multiple_of(6),
                            on_battery: rng.next_u64().is_multiple_of(6),
                            game_detected: rng.next_u64().is_multiple_of(6),
                            meeting_detected: rng.next_u64().is_multiple_of(6),
                            ..DndContext::default()
                        };
                        Op::TickWithPolicies(idle, ctx)
                    }
                    _ => {
                        let idle = Some(Duration::from_secs(rng.next_u64() % 5));
                        let ctx = DndContext {
                            is_fullscreen: rng.next_u64().is_multiple_of(6),
                            on_battery: rng.next_u64().is_multiple_of(6),
                            game_detected: rng.next_u64().is_multiple_of(6),
                            meeting_detected: rng.next_u64().is_multiple_of(6),
                            ..DndContext::default()
                        };
                        Op::EvalPreBreak(idle, ctx)
                    }
                };

                let actions = match &op {
                    Op::Event(ev) => sched.handle_event(ev.clone()),
                    Op::Tick => sched.tick(),
                    Op::TickWithPolicies(idle, ctx) => sched.tick_with_policies(*idle, Some(ctx)),
                    Op::EvalPreBreak(idle, ctx) => {
                        sched.evaluate_pre_break_policies(*idle, Some(ctx))
                    }
                };

                sched.assert_invariants();

                // INV-S1: Quit is terminal.
                if seen_quit {
                    assert_eq!(sched.state(), SchedulerState::Quit);
                    assert!(actions.is_empty(), "Quit must ignore all subsequent inputs");
                }
                if sched.state() == SchedulerState::Quit {
                    seen_quit = true;
                }

                // Track banner & overlay host invariants (INV-S6, INV-S7).
                if matches!(
                    op,
                    Op::Event(SchedulerEvent::OverlayFinished(OverlayOutcome::Closed))
                ) && prev_state == SchedulerState::Break
                {
                    overlay_open = false;
                }
                for action in &actions {
                    match action {
                        SchedulerAction::NotifyPreBreak { .. } => banner_open = true,
                        SchedulerAction::DismissNotification => {
                            assert!(
                                banner_open,
                                "INV-S6 violated on seed {seed}: DismissNotification emitted without active banner"
                            );
                            banner_open = false;
                        }
                        SchedulerAction::ShowOverlay(_) => {
                            assert!(
                                !overlay_open,
                                "INV-S7 violated on seed {seed}: ShowOverlay emitted while overlay already open"
                            );
                            overlay_open = true;
                        }
                        SchedulerAction::CloseOverlay => {
                            assert!(
                                overlay_open,
                                "INV-S7 violated on seed {seed}: CloseOverlay emitted without active overlay"
                            );
                            overlay_open = false;
                        }
                        _ => {}
                    }
                }
                assert_eq!(
                    banner_open, sched.pre_break_notification_active,
                    "INV-S6 violated on seed {seed}: host banner_open={banner_open} != scheduler={}",
                    sched.pre_break_notification_active
                );
                if sched.state() != SchedulerState::Break {
                    assert!(
                        !overlay_open,
                        "INV-S7 violated on seed {seed}: overlay left open in {:?}",
                        sched.state()
                    );
                }

                // INV-S5 & INV-Q5 checks on discrete events before Quit.
                if !seen_quit && let Op::Event(ev) = &op {
                    match ev {
                        SchedulerEvent::OverlayFinished(OverlayOutcome::Skipped)
                            if prev_state == SchedulerState::Break
                                && (prev_cfg.strict_break || prev_locked || prev_limit_hit) =>
                        {
                            assert!(actions.is_empty());
                            assert_eq!(sched.state(), SchedulerState::Break);
                            assert_eq!(sched.skip_limit.count(), prev_skips);
                        }
                        SchedulerEvent::OverlayFinished(OverlayOutcome::Skipped)
                            if prev_state == SchedulerState::Break
                                && !prev_cfg.strict_break
                                && !prev_locked
                                && !prev_limit_hit =>
                        {
                            assert_eq!(sched.skip_limit.count(), prev_skips.saturating_add(1));
                            assert!(
                                !actions.iter().any(|a| matches!(
                                    a,
                                    SchedulerAction::PlayChime {
                                        kind: ChimeKind::PostBreak,
                                        ..
                                    }
                                )),
                                "accepted Skipped must not play PostBreak chime"
                            );
                        }
                        SchedulerEvent::OverlayFinished(OverlayOutcome::Postponed { .. })
                            if prev_state == SchedulerState::Break
                                && (!prev_cfg.allow_postpone || prev_locked || prev_limit_hit) =>
                        {
                            assert!(actions.is_empty());
                            assert_eq!(sched.state(), SchedulerState::Break);
                            assert_eq!(sched.skip_limit.count(), prev_skips);
                        }
                        SchedulerEvent::OverlayFinished(OverlayOutcome::Postponed { .. })
                            if prev_state == SchedulerState::Break
                                && prev_cfg.allow_postpone
                                && !prev_locked
                                && !prev_limit_hit =>
                        {
                            assert_eq!(sched.state(), SchedulerState::Waiting);
                            assert_eq!(sched.skip_limit.count(), prev_skips.saturating_add(1));
                            assert_eq!(
                                sched.queue.as_ref().map(|q| q.current().spec.clone()),
                                prev_spec,
                                "INV-Q5 violated on overlay Postponed"
                            );
                        }
                        SchedulerEvent::OverlayFinished(OverlayOutcome::Completed)
                            if prev_state == SchedulerState::Break =>
                        {
                            assert_eq!(sched.skip_limit.count(), 0);
                        }
                        SchedulerEvent::PreBreakSkip
                            if prev_state == SchedulerState::PreBreak
                                && (prev_cfg.strict_break || prev_limit_hit) =>
                        {
                            assert!(actions.is_empty());
                            assert_eq!(sched.state(), SchedulerState::PreBreak);
                        }
                        SchedulerEvent::PreBreakSkip
                            if prev_state == SchedulerState::PreBreak
                                && !prev_cfg.strict_break
                                && !prev_limit_hit =>
                        {
                            assert_eq!(sched.state(), SchedulerState::Waiting);
                            assert_eq!(sched.skip_limit.count(), prev_skips.saturating_add(1));
                            assert!(
                                !actions.iter().any(|a| matches!(
                                    a,
                                    SchedulerAction::PlayChime {
                                        kind: ChimeKind::PostBreak,
                                        ..
                                    }
                                )),
                                "accepted PreBreakSkip must not play PostBreak chime"
                            );
                        }
                        SchedulerEvent::PreBreakPostpone
                            if prev_state == SchedulerState::PreBreak
                                && (prev_cfg.strict_break
                                    || !prev_cfg.allow_postpone
                                    || prev_limit_hit) =>
                        {
                            assert!(actions.is_empty());
                            assert_eq!(sched.state(), SchedulerState::PreBreak);
                        }
                        SchedulerEvent::PreBreakPostpone
                            if prev_state == SchedulerState::PreBreak
                                && !prev_cfg.strict_break
                                && prev_cfg.allow_postpone
                                && !prev_limit_hit =>
                        {
                            assert_eq!(sched.state(), SchedulerState::Waiting);
                            assert_eq!(sched.skip_limit.count(), prev_skips.saturating_add(1));
                            assert_eq!(
                                sched.queue.as_ref().map(|q| q.current().spec.clone()),
                                prev_spec,
                                "INV-Q5 violated on PreBreakPostpone"
                            );
                        }
                        SchedulerEvent::PreBreakPause { .. }
                            if prev_state == SchedulerState::PreBreak && prev_cfg.strict_break =>
                        {
                            assert!(actions.is_empty());
                            assert_eq!(sched.state(), SchedulerState::PreBreak);
                        }
                        SchedulerEvent::PreBreakPause { .. }
                            if prev_state == SchedulerState::PreBreak && !prev_cfg.strict_break =>
                        {
                            assert_eq!(sched.state(), SchedulerState::Stopped);
                            assert_eq!(sched.skip_limit.count(), prev_skips);
                        }
                        SchedulerEvent::PreBreakHold { held: true }
                            if prev_state == SchedulerState::PreBreak && prev_cfg.strict_break =>
                        {
                            assert!(actions.is_empty());
                        }
                        _ => {}
                    }
                }
            }

            // INV-S10 liveness: advancing to next_deadline() always produces a transition or action.
            if let Some(deadline) = sched.next_deadline() {
                let now = clock.now_monotonic();
                if deadline > now {
                    clock.advance(deadline - now);
                }
                let before = sched.state();
                let actions = sched.tick();
                sched.assert_invariants();
                assert!(
                    !actions.is_empty() || sched.state() != before,
                    "INV-S10 liveness violated at deadline in state {before:?}"
                );
            }
        }
    }

    #[test]
    fn is_break_imminent_tracks_break_expired_pre_break_held_cap_and_zero_warning_waiting() {
        let clock = FakeClock::default();
        let mut sched = Scheduler::new(test_config(), &clock, 1);
        assert!(!sched.is_break_imminent());

        let _ = sched.handle_event(SchedulerEvent::Start);
        assert_eq!(sched.state(), SchedulerState::Waiting);
        clock.advance_secs(900);
        // Warning > 0 enters PreBreak before Break, so Waiting is never break-imminent.
        assert!(!sched.is_break_imminent());

        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert!(!sched.is_break_imminent());

        clock.advance_secs(9);
        assert!(!sched.is_break_imminent());

        clock.advance_secs(1);
        assert!(sched.is_break_imminent());

        // Held PreBreak stays non-imminent across the hold cap until cap + remaining elapses.
        let held_clock = FakeClock::default();
        let mut held_sched = Scheduler::new(test_config(), &held_clock, 1);
        let _ = into_pre_break(&mut held_sched, &held_clock);
        let _ = held_sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        held_clock.advance_secs(30);
        assert!(!held_sched.is_break_imminent());
        held_clock.advance_secs(33);
        let _ = held_sched.tick();
        assert_eq!(held_sched.state(), SchedulerState::PreBreak);
        assert!(!held_sched.is_break_imminent());
        held_clock.advance_secs(7);
        assert!(held_sched.is_break_imminent());

        // Break is always imminent; Stopped, Resting, and Quit are never imminent.
        let _ = held_sched.tick();
        assert_eq!(held_sched.state(), SchedulerState::Break);
        assert!(held_sched.is_break_imminent());

        let _ = held_sched.handle_event(SchedulerEvent::Disable {
            duration_secs: None,
        });
        assert_eq!(held_sched.state(), SchedulerState::Stopped);
        assert!(!held_sched.is_break_imminent());

        let _ = held_sched.handle_event(SchedulerEvent::Enable);
        let _ = held_sched.handle_event(SchedulerEvent::EnterResting);
        assert_eq!(held_sched.state(), SchedulerState::Resting);
        assert!(!held_sched.is_break_imminent());

        let _ = held_sched.handle_event(SchedulerEvent::Quit);
        assert_eq!(held_sched.state(), SchedulerState::Quit);
        assert!(!held_sched.is_break_imminent());

        // Waiting with pre_break_warning_secs == 0 jumps straight to Break at next_break_at_ms.
        let zero_clock = FakeClock::default();
        let mut zero_cfg = test_config();
        zero_cfg.pre_break_warning_secs = 0;
        let mut zero_sched = Scheduler::new(zero_cfg, &zero_clock, 1);
        let _ = zero_sched.handle_event(SchedulerEvent::Start);
        zero_clock.advance_secs(899);
        assert!(!zero_sched.is_break_imminent());
        zero_clock.advance_secs(1);
        assert!(zero_sched.is_break_imminent());
    }

    #[test]
    fn reload_config_theme_and_language_refresh_active_and_held_pre_break_banner() {
        let clock = FakeClock::default();
        let base_cfg = test_config();
        let mut sched = Scheduler::new(base_cfg.clone(), &clock, 1);
        let _ = into_pre_break(&mut sched, &clock);
        clock.advance_secs(2);

        let mut dark_cfg = base_cfg;
        dark_cfg.theme = crate::config::ThemeMode::Dark;
        let theme_actions = sched.handle_event(SchedulerEvent::ReloadConfig(dark_cfg.clone()));
        assert_eq!(notify_secs_held(&theme_actions), Some((8, false)));
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 8);
        sched.assert_invariants();

        // Autostart-only change does not re-emit NotifyPreBreak.
        let mut autostart_cfg = dark_cfg.clone();
        autostart_cfg.autostart = !dark_cfg.autostart;
        assert!(
            sched
                .handle_event(SchedulerEvent::ReloadConfig(autostart_cfg.clone()))
                .is_empty()
        );
        sched.assert_invariants();

        // Held PreBreak preserves hold state and remaining seconds on language change.
        let _ = sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        clock.advance_secs(5);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 8);

        let mut vi_cfg = autostart_cfg;
        vi_cfg.language = crate::i18n::LanguageMode::Vi;
        let lang_actions = sched.handle_event(SchedulerEvent::ReloadConfig(vi_cfg.clone()));
        assert_eq!(notify_secs_held(&lang_actions), Some((8, true)));
        assert_eq!(sched.active_locale(), Locale::Vi);
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 8);
        sched.assert_invariants();

        // Held PreBreak whose 60s cap elapsed before tick() releases hold cleanly without duplicate notifications.
        clock.advance_secs(57);
        let mut system_cfg = vi_cfg;
        system_cfg.theme = crate::config::ThemeMode::System;
        let expired_cap_actions =
            sched.handle_event(SchedulerEvent::ReloadConfig(system_cfg.clone()));
        assert_eq!(notify_secs_held(&expired_cap_actions), Some((6, false)));
        assert_eq!(sched.status_snapshot().seconds_until_next_break, 6);
        assert!(sched.tick().is_empty());
        sched.assert_invariants();

        // Held PreBreak whose cap + remaining both elapsed emits no stale banner on theme change.
        let _ = sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        clock.advance_secs(6);
        let mut light_cfg = system_cfg;
        light_cfg.theme = crate::config::ThemeMode::Light;
        assert!(
            sched
                .handle_event(SchedulerEvent::ReloadConfig(light_cfg))
                .is_empty()
        );
        sched.assert_invariants();

        // Silent PreBreak (pre_break_notification_active == false) does not show a banner on theme change.
        let silent_clock = FakeClock::default();
        let silent_cfg = zero_warning_smart_pause_config();
        let mut silent_sched = Scheduler::new(silent_cfg.clone(), &silent_clock, 1);
        let _ = silent_sched.handle_event(SchedulerEvent::Start);
        silent_clock.advance_secs(900);
        let _ = silent_sched.tick_with_policies(Some(Duration::ZERO), None);
        assert_eq!(silent_sched.state(), SchedulerState::PreBreak);
        assert!(!silent_sched.pre_break_notification_active);

        let mut silent_dark = silent_cfg;
        silent_dark.theme = crate::config::ThemeMode::Dark;
        assert!(
            silent_sched
                .handle_event(SchedulerEvent::ReloadConfig(silent_dark))
                .is_empty()
        );
        assert!(!silent_sched.pre_break_notification_active);
        silent_sched.assert_invariants();
    }
}

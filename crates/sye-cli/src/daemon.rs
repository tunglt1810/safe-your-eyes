use std::fmt::Write as _;
use std::path::Path;
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sye_core::config::{BreakType, Config};
use sye_core::ipc::{IpcCommand, IpcErrorCode, IpcResponse};
use sye_core::scheduler::{
    OverlayOutcome, Scheduler, SchedulerAction, SchedulerEvent, SchedulerState,
};
use sye_core::session::SessionState;
use sye_core::traits::DndQueryOptions;
use sye_core::{BreakInsightEvent, InsightsError, InsightsStore, LocalDate, Locale};
#[cfg(not(feature = "msstore"))]
use sye_core::{
    HOMEBREW_UPGRADE_COMMAND, PUBLIC_DOWNLOAD_URL, UPDATE_CHECK_INTERVAL_SECS,
    UPDATE_INITIAL_DELAY_SECS, UpdateCacheState, UpdateInfo, UpdateStrategy,
};
use sye_platform::{
    AppPaths, BannerCommand, DEFAULT_IPC_TIMEOUT, IpcClient, IpcError, IpcServer, OsAudioPlayer,
    OsNotifier, PlatformEventLoop, SubprocessOverlayLauncher, SystemClock, SystemDndProvider,
    SystemIdleProvider, TrayEvent, TrayHandle,
};

const POLL_INTERVAL: Duration = Duration::from_millis(25);
const IPC_WORKER_POLL_INTERVAL: Duration = Duration::from_millis(10);
// Shorter than the client's DEFAULT_IPC_TIMEOUT so the timeout error reaches the client before it
// gives up on the read.
const IPC_WORKER_REPLY_TIMEOUT: Duration = Duration::from_secs(1);
const CONFIG_POLL_INTERVAL_ACTIVE: Duration = Duration::from_millis(500);
const CONFIG_POLL_INTERVAL_IDLE: Duration = Duration::from_secs(1);
const DAEMON_HANDOFF_TIMEOUT: Duration = Duration::from_millis(2500);
const DAEMON_HANDOFF_POLL_INTERVAL: Duration = Duration::from_millis(50);
const DAEMON_HANDOFF_IPC_TIMEOUT: Duration = Duration::from_millis(250);
pub(crate) const HANDOFF_ENV_VAR: &str = "SYE_HANDOFF_IN_PROGRESS";
pub(crate) const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
#[cfg(not(feature = "msstore"))]
const UPDATE_CACHE_POLL_INTERVAL: Duration = Duration::from_millis(500);
// The macOS and Windows banners have no auto-hide, so the daemon closes update notices itself.
#[cfg(not(feature = "msstore"))]
const UPDATE_NOTICE_DURATION: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopControl {
    Continue,
    Quit,
    Restart,
}

struct DaemonHost<'a> {
    headless: bool,
    locale: Locale,
    config_file: &'a Path,
    session_file: &'a Path,
    insights_file: &'a Path,
    socket_path: &'a Path,
    insights: InsightsStore,
    insights_persist_enabled: bool,
    event_loop: Option<&'a PlatformEventLoop>,
    notifier: OsNotifier,
    audio: OsAudioPlayer,
    overlay_launcher: Option<SubprocessOverlayLauncher>,
    overlay_launched: bool,
    overlay_launch_failed: bool,
    overlay_awaiting_shown: bool,
    pending_notification_dismiss: bool,
    settings_child: Option<Child>,
    settings_exited: bool,
    tray: Option<TrayHandle>,
    #[cfg(not(feature = "msstore"))]
    available_update: Option<UpdateInfo>,
    #[cfg(not(feature = "msstore"))]
    update_in_progress: bool,
    #[cfg(not(feature = "msstore"))]
    update_apply_rx: Option<mpsc::Receiver<Result<(), String>>>,
    headless_break_deadline: Option<Instant>,
    #[cfg(not(feature = "msstore"))]
    update_notice_dismiss_at: Option<Instant>,
    #[cfg(test)]
    settings_open_requests: usize,
    #[cfg(all(test, not(feature = "msstore")))]
    update_trigger_requests: usize,
}

impl DaemonHost<'_> {
    fn execute(&mut self, actions: Vec<SchedulerAction>) {
        for action in actions {
            match action {
                SchedulerAction::NotifyPreBreak {
                    break_spec,
                    warning_secs,
                    total_secs,
                    controls,
                    held,
                } => {
                    if !self.headless {
                        self.pending_notification_dismiss = false;
                        let _ = self.notifier.show_pre_break(
                            break_spec.break_type,
                            &break_spec.name,
                            warning_secs,
                            total_secs,
                            controls,
                            held,
                        );
                    }
                }
                SchedulerAction::DismissNotification => {
                    if !self.headless {
                        if self.overlay_awaiting_shown {
                            self.pending_notification_dismiss = true;
                        } else {
                            self.pending_notification_dismiss = false;
                            let _ = self.notifier.dismiss();
                        }
                    }
                }
                SchedulerAction::PlayChime { kind, volume } => {
                    if !self.headless {
                        let _ = self.audio.play_chime(kind, volume);
                    }
                }
                SchedulerAction::ShowOverlay(req) => {
                    if self.headless {
                        self.headless_break_deadline =
                            Instant::now().checked_add(Duration::from_secs(req.duration_secs));
                    } else if let Some(launcher) = self.overlay_launcher.as_mut() {
                        if let Some(el) = self.event_loop {
                            el.prepare_child_activation();
                        }
                        match launcher.launch(&req) {
                            Ok(()) => {
                                self.overlay_launched = true;
                                self.overlay_launch_failed = false;
                                self.overlay_awaiting_shown = true;
                            }
                            Err(err) => {
                                self.mark_overlay_launch_failed();
                                eprintln!("Warning: failed to launch break overlay: {err}");
                            }
                        }
                    } else {
                        self.mark_overlay_launch_failed();
                        eprintln!("Warning: break overlay launcher is unavailable");
                    }
                }
                SchedulerAction::CloseOverlay => {
                    self.headless_break_deadline = None;
                    if let Err(err) = self.close_overlay_inner() {
                        eprintln!("Warning: failed to close break overlay: {err}");
                    }
                }
                SchedulerAction::UpdateTray(snapshot) => {
                    self.refresh_tray(&snapshot);
                }
                SchedulerAction::PersistSession(session) => {
                    if let Err(err) = session.save_to_path(self.session_file) {
                        eprintln!("Warning: failed to persist session state: {err}");
                    }
                }
                SchedulerAction::RecordInsight(event) => {
                    record_daemon_insight(
                        &mut self.insights,
                        self.insights_persist_enabled,
                        self.insights_file,
                        sye_platform::local_today(),
                        event,
                    );
                }
            }
        }
    }

    fn refresh_tray(&mut self, snapshot: &sye_core::scheduler::TraySnapshot) {
        if let Some(handle) = self.tray.as_mut() {
            let _ = handle.update(snapshot);
        }
    }

    #[cfg(not(feature = "msstore"))]
    fn sync_tray_update(&mut self) {
        if let Some(handle) = self.tray.as_mut() {
            handle.set_available_update(
                self.available_update
                    .as_ref()
                    .map(|info| info.latest_version.as_str()),
                self.update_in_progress,
            );
        }
    }

    fn set_locale(&mut self, locale: Locale) {
        if self.locale == locale {
            return;
        }
        self.locale = locale;
        self.notifier.set_locale(locale);
        if let Some(handle) = self.tray.as_mut() {
            handle.set_locale(locale);
        }
    }

    #[cfg(not(feature = "msstore"))]
    fn show_update_notice(&mut self, summary: &str, body: &str) {
        if self.notifier.show_notice(summary, body).is_ok() {
            self.update_notice_dismiss_at = Some(Instant::now() + UPDATE_NOTICE_DURATION);
        }
    }

    #[cfg(not(feature = "msstore"))]
    fn expire_update_notice(&mut self, state: SchedulerState) {
        let Some(deadline) = self.update_notice_dismiss_at else {
            return;
        };
        if state == SchedulerState::PreBreak {
            self.update_notice_dismiss_at = None;
        } else if !self.update_in_progress && Instant::now() >= deadline {
            self.update_notice_dismiss_at = None;
            let _ = self.notifier.dismiss();
        }
    }

    #[cfg(not(feature = "msstore"))]
    fn apply_cached_update(&mut self, cache: &UpdateCacheState) {
        self.available_update = cache.available_update(CURRENT_VERSION);
        self.sync_tray_update();
    }

    #[cfg(not(feature = "msstore"))]
    fn trigger_tray_update(&mut self) {
        if self.update_in_progress {
            return;
        }
        #[cfg(test)]
        {
            self.update_trigger_requests += 1;
        }
        if self.headless {
            return;
        }
        let Some(info) = self.available_update.clone() else {
            return;
        };

        match sye_platform::detect_current_update_strategy() {
            UpdateStrategy::SelfUpdate { asset_name } => {
                self.update_in_progress = true;
                self.sync_tray_update();
                let (summary, body) = match self.locale {
                    Locale::En => (
                        "Safe Your Eyes — Updating",
                        format!("Downloading and verifying v{}...", info.latest_version),
                    ),
                    Locale::Vi => (
                        "Safe Your Eyes — Đang cập nhật",
                        format!("Đang tải và xác minh v{}...", info.latest_version),
                    ),
                };
                self.show_update_notice(summary, &body);
                let (tx, rx) = mpsc::channel();
                let version = info.latest_version;
                let spawned = std::thread::Builder::new()
                    .name("sye-self-update".to_owned())
                    .spawn(move || {
                        let res =
                            sye_platform::apply_self_update(&version, asset_name, CURRENT_VERSION)
                                .map_err(|err| err.to_string());
                        let _ = tx.send(res);
                    });
                match spawned {
                    Ok(_) => self.update_apply_rx = Some(rx),
                    Err(err) => {
                        self.update_in_progress = false;
                        self.sync_tray_update();
                        eprintln!("Warning: failed to spawn self-update thread: {err}");
                        let _ = sye_platform::open_url(&info.download_url);
                    }
                }
            }
            UpdateStrategy::HomebrewCask => {
                let (summary, body) = match self.locale {
                    Locale::En => (
                        format!("Safe Your Eyes v{} available", info.latest_version),
                        format!("Run: {HOMEBREW_UPGRADE_COMMAND}"),
                    ),
                    Locale::Vi => (
                        format!("Đã có Safe Your Eyes v{}", info.latest_version),
                        format!("Chạy: {HOMEBREW_UPGRADE_COMMAND}"),
                    ),
                };
                self.show_update_notice(&summary, &body);
                if let Err(err) = sye_platform::open_url(&info.download_url) {
                    eprintln!("Warning: failed to open download page: {err}");
                }
            }
            UpdateStrategy::ManualDownload => {
                if let Err(err) = sye_platform::open_url(&info.download_url) {
                    eprintln!("Warning: failed to open download page: {err}");
                }
            }
        }
    }

    #[cfg(not(feature = "msstore"))]
    fn poll_update_apply(&mut self) -> bool {
        let Some(rx) = self.update_apply_rx.as_ref() else {
            return false;
        };
        match rx.try_recv() {
            Ok(Ok(())) => {
                self.update_apply_rx = None;
                self.update_in_progress = false;
                true
            }
            Ok(Err(err)) => {
                self.update_apply_rx = None;
                self.update_in_progress = false;
                self.sync_tray_update();
                eprintln!("Warning: self-update failed: {err}");
                let (summary, body) = match self.locale {
                    Locale::En => (
                        "Safe Your Eyes — Update failed",
                        "Opening the download page instead.",
                    ),
                    Locale::Vi => (
                        "Safe Your Eyes — Cập nhật thất bại",
                        "Đang mở trang tải xuống thay thế.",
                    ),
                };
                self.show_update_notice(summary, body);
                let url = self
                    .available_update
                    .as_ref()
                    .map_or(PUBLIC_DOWNLOAD_URL, |info| info.download_url.as_str());
                let _ = sye_platform::open_url(url);
                false
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.update_apply_rx = None;
                self.update_in_progress = false;
                self.sync_tray_update();
                false
            }
        }
    }

    fn dismiss_pending_notification(&mut self) {
        if std::mem::take(&mut self.pending_notification_dismiss) && !self.headless {
            let _ = self.notifier.dismiss();
        }
    }

    fn take_overlay_launched(&mut self) -> bool {
        std::mem::take(&mut self.overlay_launched)
    }

    fn take_overlay_launch_failed(&mut self) -> bool {
        std::mem::take(&mut self.overlay_launch_failed)
    }

    fn poll_overlay_shown(&mut self) -> bool {
        if self.headless {
            return false;
        }
        let shown = self
            .overlay_launcher
            .as_mut()
            .is_some_and(SubprocessOverlayLauncher::poll_shown);
        if shown {
            self.overlay_awaiting_shown = false;
            self.dismiss_pending_notification();
        }
        shown
    }

    fn poll_overlay_outcome(&mut self) -> Option<OverlayOutcome> {
        if self.headless {
            if let Some(deadline) = self.headless_break_deadline
                && Instant::now() >= deadline
            {
                self.headless_break_deadline = None;
                return Some(OverlayOutcome::Completed);
            }
            None
        } else {
            let launcher = self.overlay_launcher.as_mut()?;
            match launcher.poll_outcome() {
                Ok(outcome) => {
                    if outcome.is_some() {
                        self.overlay_awaiting_shown = false;
                        self.dismiss_pending_notification();
                    }
                    outcome
                }
                Err(err) => {
                    eprintln!("Warning: failed to poll overlay subprocess: {err}");
                    None
                }
            }
        }
    }

    fn open_settings(&mut self) {
        #[cfg(test)]
        {
            self.settings_open_requests += 1;
        }
        if self.headless {
            return;
        }
        self.reap_settings_child();
        if let Some(ref child) = self.settings_child {
            if let Some(el) = self.event_loop {
                el.activate_child(child.id());
            }
            return;
        }
        if let Some(el) = self.event_loop {
            el.prepare_child_activation();
        }
        match spawn_settings_subprocess(self.config_file, self.socket_path) {
            Ok(child) => self.settings_child = Some(child),
            Err(err) => eprintln!("Warning: failed to open settings window: {err}"),
        }
    }

    fn reap_settings_child(&mut self) {
        if let Some(child) = self.settings_child.as_mut()
            && matches!(child.try_wait(), Ok(Some(_)) | Err(_))
        {
            self.settings_child = None;
            self.settings_exited = true;
        }
    }

    fn take_settings_exited(&mut self) -> bool {
        self.reap_settings_child();
        std::mem::take(&mut self.settings_exited)
    }

    fn close_settings(&mut self) {
        if let Some(mut child) = self.settings_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn mark_overlay_launch_failed(&mut self) {
        self.overlay_launched = false;
        self.overlay_launch_failed = true;
        self.overlay_awaiting_shown = false;
        self.dismiss_pending_notification();
    }

    fn close_overlay_inner(&mut self) -> Result<(), sye_core::traits::PlatformError> {
        self.overlay_launched = false;
        self.overlay_launch_failed = false;
        self.overlay_awaiting_shown = false;
        self.dismiss_pending_notification();
        if let Some(launcher) = self.overlay_launcher.as_mut() {
            launcher.close()?;
        }
        Ok(())
    }

    fn close_overlay(&mut self) {
        let _ = self.close_overlay_inner();
    }
}

fn sync_overlay_launch_status(host: &mut DaemonHost<'_>, scheduler: &mut Scheduler<SystemClock>) {
    if host.take_overlay_launched() {
        host.execute(scheduler.handle_event(SchedulerEvent::OverlayLaunching));
    }
    if host.take_overlay_launch_failed() {
        host.execute(
            scheduler.handle_event(SchedulerEvent::OverlayFinished(OverlayOutcome::Closed)),
        );
    }
}

fn file_fingerprint(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn poll_config_change(
    path: &Path,
    force_read: bool,
    last_fingerprint: &mut Option<(SystemTime, u64)>,
    current_config: &Config,
) -> Option<Config> {
    let fingerprint = file_fingerprint(path);
    if !force_read && fingerprint == *last_fingerprint {
        return None;
    }
    let changed = fingerprint != *last_fingerprint;
    *last_fingerprint = fingerprint;
    match Config::load_from_path(path) {
        Ok(updated) => (updated != *current_config).then_some(updated),
        Err(err) => {
            if changed {
                eprintln!(
                    "Warning: ignoring invalid config file {}: {err}",
                    path.display()
                );
            }
            None
        }
    }
}

#[cfg(not(feature = "msstore"))]
fn poll_update_cache_change(
    path: &Path,
    force_read: bool,
    last_fingerprint: &mut Option<(SystemTime, u64)>,
    last_cache: &mut UpdateCacheState,
) -> Option<UpdateCacheState> {
    let fingerprint = file_fingerprint(path);
    if !force_read && fingerprint == *last_fingerprint {
        return None;
    }
    let (cache, err) = UpdateCacheState::load_or_default(path);
    if err.is_some() {
        return None;
    }
    *last_fingerprint = fingerprint;
    if cache == *last_cache {
        return None;
    }
    *last_cache = cache.clone();
    Some(cache)
}

pub(crate) fn should_replace_running_daemon(
    snapshot: &sye_core::scheduler::StatusSnapshot,
    current_version: &str,
) -> bool {
    snapshot.daemon_version.as_deref() != Some(current_version)
        && !matches!(
            snapshot.state,
            SchedulerState::PreBreak | SchedulerState::Break
        )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DaemonStatusQuery {
    Running(sye_core::scheduler::StatusSnapshot),
    NotRunning,
    Unavailable,
}

pub(crate) fn probe_running_daemon_status(socket_path: &Path) -> DaemonStatusQuery {
    match IpcClient::send_command_with_timeout(
        socket_path,
        &IpcCommand::Status,
        DAEMON_HANDOFF_IPC_TIMEOUT,
    ) {
        Ok(IpcResponse::Status(snapshot)) => DaemonStatusQuery::Running(snapshot),
        Err(IpcError::NotRunning) => DaemonStatusQuery::NotRunning,
        _ => DaemonStatusQuery::Unavailable,
    }
}

pub(crate) fn query_running_daemon_status(
    socket_path: &Path,
) -> Option<sye_core::scheduler::StatusSnapshot> {
    match probe_running_daemon_status(socket_path) {
        DaemonStatusQuery::Running(snapshot) => Some(snapshot),
        DaemonStatusQuery::NotRunning | DaemonStatusQuery::Unavailable => None,
    }
}

pub(crate) fn sync_autostart_warn(enabled: bool, config_file: &Path) {
    if let Err(err) = sye_platform::sync_system_autostart(enabled, Some(config_file)) {
        eprintln!("Warning: failed to synchronize autostart entry: {err}");
    }
}

fn bind_or_replace_daemon(
    socket_path: &Path,
    headless: bool,
    current_version: &str,
) -> Result<IpcServer, IpcError> {
    match IpcServer::bind(socket_path) {
        Ok(srv) => Ok(srv),
        Err(IpcError::AlreadyRunning) if !headless => {
            let Some(snapshot) = query_running_daemon_status(socket_path) else {
                return Err(IpcError::AlreadyRunning);
            };
            if !should_replace_running_daemon(&snapshot, current_version) {
                return Err(IpcError::AlreadyRunning);
            }
            if !matches!(
                IpcClient::send_command_with_timeout(
                    socket_path,
                    &IpcCommand::Quit,
                    DAEMON_HANDOFF_IPC_TIMEOUT,
                ),
                Ok(IpcResponse::Ok { .. })
            ) {
                return Err(IpcError::AlreadyRunning);
            }
            let deadline = Instant::now() + DAEMON_HANDOFF_TIMEOUT;
            loop {
                match IpcServer::bind(socket_path) {
                    Ok(srv) => return Ok(srv),
                    Err(IpcError::AlreadyRunning) => {
                        if Instant::now() >= deadline {
                            return Err(IpcError::AlreadyRunning);
                        }
                        std::thread::sleep(DAEMON_HANDOFF_POLL_INTERVAL);
                    }
                    Err(err) => return Err(err),
                }
            }
        }
        Err(err) => Err(err),
    }
}

fn banner_command_event(cmd: BannerCommand) -> SchedulerEvent {
    match cmd {
        BannerCommand::Postpone => SchedulerEvent::PreBreakPostpone,
        BannerCommand::Skip => SchedulerEvent::PreBreakSkip,
        BannerCommand::Pause { minutes } => SchedulerEvent::PreBreakPause {
            duration_secs: disable_minutes_to_secs(minutes),
        },
        BannerCommand::Hold(held) => SchedulerEvent::PreBreakHold { held },
    }
}

fn drain_banner_commands(scheduler: &mut Scheduler<SystemClock>, host: &mut DaemonHost<'_>) {
    for cmd in host.notifier.take_commands() {
        let actions = scheduler.handle_event(banner_command_event(cmd));
        host.execute(actions);
    }
}

fn disable_minutes_to_secs(minutes: Option<u64>) -> Option<u64> {
    minutes.filter(|&m| m > 0).map(|m| m.saturating_mul(60))
}

fn rng_seed_from_clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0x5EED_CAFE, |d| {
            let nanos = d.as_nanos();
            let low = u64::try_from(nanos & u128::from(u64::MAX)).unwrap_or(0);
            let high = u64::try_from(nanos >> 64).unwrap_or(0);
            low ^ high
        })
}

pub(crate) fn run_daemon(paths: &AppPaths, headless: bool, background: bool) -> ExitCode {
    let server = match bind_or_replace_daemon(&paths.socket_path, headless, CURRENT_VERSION) {
        Ok(srv) => srv,
        Err(IpcError::AlreadyRunning) => {
            if std::env::var_os(HANDOFF_ENV_VAR).is_some() {
                return ExitCode::FAILURE;
            }
            if !headless && !background {
                let _ = IpcClient::send_command(&paths.socket_path, &IpcCommand::OpenSettings);
            }
            println!("Safe Your Eyes is already running");
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            eprintln!("Failed to bind IPC socket: {err}");
            return ExitCode::FAILURE;
        }
    };
    if !headless {
        sye_platform::detach_console();
    }

    if let Err(err) = Config::migrate_file(&paths.config_file) {
        eprintln!("Warning: failed to migrate config: {err}");
    }
    let is_first_run = !paths.config_file.exists();
    let (mut config, load_err) = Config::load_or_default(&paths.config_file);
    let config_loaded = load_err.is_none();
    if let Some(err) = load_err {
        eprintln!("Warning: falling back to default config ({err})");
    }
    if !headless {
        let sys_autostart = (!is_first_run)
            .then(|| sye_platform::query_system_autostart(Some(&paths.config_file)))
            .flatten();
        match plan_startup_autostart(is_first_run, config_loaded, config.autostart, sys_autostart) {
            StartupAutostartPlan::RegisterAndPersist(enabled) => {
                sync_autostart_warn(enabled, &paths.config_file);
                if let Err(err) = config.save_to_path(&paths.config_file) {
                    eprintln!("Warning: failed to write initial config: {err}");
                }
            }
            StartupAutostartPlan::AdoptSystem(sys) => {
                config.autostart = sys;
            }
            StartupAutostartPlan::SyncFromConfig(enabled) => {
                sync_autostart_warn(enabled, &paths.config_file);
            }
            StartupAutostartPlan::KeepSystem => {}
        }
    }

    let persist_state = config.persist_state;
    let system_locale = sye_platform::detect_system_locale();
    let mut scheduler = Scheduler::new(config, SystemClock::new(), rng_seed_from_clock());
    scheduler.set_system_locale(system_locale);
    let active_locale = scheduler.active_locale();
    if persist_state {
        let (session, session_err) = SessionState::load_or_default(&paths.session_file);
        if let Some(err) = session_err {
            eprintln!("Warning: ignoring unreadable session file ({err})");
        } else {
            scheduler.restore_session(&session);
        }
    }

    let idle_provider = SystemIdleProvider::new();
    let dnd_provider = SystemDndProvider::new();
    let (tray_tx, tray_rx) = mpsc::channel::<TrayEvent>();
    let app_loop = (!headless).then(|| PlatformEventLoop::new(tray_tx.clone()));
    let tray = if headless {
        None
    } else {
        match TrayHandle::try_new_with_locale(&scheduler.tray_snapshot(), active_locale, tray_tx) {
            Ok(handle) => Some(handle),
            Err(err) => {
                eprintln!("Warning: system tray unavailable: {err}");
                None
            }
        }
    };
    let notifier = if headless {
        OsNotifier::noop()
    } else {
        let notifier = OsNotifier::with_locale(active_locale);
        notifier.set_theme_mode(scheduler.config().theme);
        notifier
    };
    #[cfg(not(feature = "msstore"))]
    if !headless {
        sye_platform::cleanup_current_stale_old_executable();
    }

    #[cfg(not(feature = "msstore"))]
    let initial_update_cache_fingerprint = (!headless)
        .then(|| file_fingerprint(&paths.update_cache_file))
        .flatten();
    #[cfg(not(feature = "msstore"))]
    let (cached_update, _) = if headless {
        (UpdateCacheState::default(), None)
    } else {
        UpdateCacheState::load_or_default(&paths.update_cache_file)
    };
    #[cfg(not(feature = "msstore"))]
    let initial_available_update = cached_update.available_update(CURRENT_VERSION);

    let (insights, insights_persist_enabled) = load_daemon_insights(&paths.insights_file);

    let mut host = DaemonHost {
        headless,
        locale: active_locale,
        config_file: &paths.config_file,
        session_file: &paths.session_file,
        insights_file: &paths.insights_file,
        socket_path: &paths.socket_path,
        insights,
        insights_persist_enabled,
        event_loop: app_loop.as_ref(),
        notifier,
        audio: OsAudioPlayer::new(),
        overlay_launcher: (!headless)
            .then(|| SubprocessOverlayLauncher::current_exe().ok())
            .flatten(),
        overlay_launched: false,
        overlay_launch_failed: false,
        overlay_awaiting_shown: false,
        pending_notification_dismiss: false,
        settings_child: None,
        settings_exited: false,
        tray,
        #[cfg(not(feature = "msstore"))]
        available_update: initial_available_update,
        #[cfg(not(feature = "msstore"))]
        update_in_progress: false,
        #[cfg(not(feature = "msstore"))]
        update_apply_rx: None,
        headless_break_deadline: None,
        #[cfg(not(feature = "msstore"))]
        update_notice_dismiss_at: None,
        #[cfg(test)]
        settings_open_requests: 0,
        #[cfg(all(test, not(feature = "msstore")))]
        update_trigger_requests: 0,
    };
    #[cfg(not(feature = "msstore"))]
    host.sync_tray_update();

    let mut last_policy_check = Instant::now();
    let mut last_config_poll = Instant::now();
    #[cfg(not(feature = "msstore"))]
    let mut last_update_cache_poll = Instant::now();
    let mut config_fingerprint = file_fingerprint(&paths.config_file);
    #[cfg(not(feature = "msstore"))]
    let mut update_cache_fingerprint = initial_update_cache_fingerprint;
    #[cfg(not(feature = "msstore"))]
    let mut last_update_cache = cached_update;
    #[cfg(not(feature = "msstore"))]
    let mut update_check_rx: Option<mpsc::Receiver<Option<UpdateInfo>>> = None;
    #[cfg(not(feature = "msstore"))]
    let mut next_update_check_at = compute_next_update_check(&last_update_cache);
    let mut restart_after_exit = false;

    let ipc_worker = match IpcWorker::spawn(server) {
        Ok(worker) => worker,
        Err(err) => {
            eprintln!("Failed to start IPC worker: {err}");
            return ExitCode::FAILURE;
        }
    };

    host.execute(scheduler.handle_event(SchedulerEvent::Start));
    let launched_at_login = app_loop
        .as_ref()
        .is_some_and(PlatformEventLoop::was_launched_as_login_item);
    if should_open_settings_on_startup(headless, background, launched_at_login) {
        host.open_settings();
    }

    let mut ipc_worker = Some(ipc_worker);

    loop {
        let ipc_control = ipc_worker.as_ref().map_or(LoopControl::Quit, |worker| {
            drain_ipc_requests(worker, &mut scheduler, &mut host)
        });
        match ipc_control {
            LoopControl::Continue => {}
            LoopControl::Quit => break,
            LoopControl::Restart => {
                restart_after_exit = true;
                break;
            }
        }
        if !drain_tray_events(&tray_rx, &mut scheduler, &mut host) {
            break;
        }
        drain_banner_commands(&mut scheduler, &mut host);

        let settings_exited = host.take_settings_exited();
        let config_poll_interval = if host.settings_child.is_some() {
            CONFIG_POLL_INTERVAL_ACTIVE
        } else {
            CONFIG_POLL_INTERVAL_IDLE
        };
        // An outside edit must not close an active break overlay. The fingerprint stays
        // unchanged, so the edit is applied after the break.
        let defer_idle_reload = host.settings_child.is_none()
            && matches!(
                scheduler.state(),
                SchedulerState::PreBreak | SchedulerState::Break
            );
        if settings_exited
            || (!defer_idle_reload && last_config_poll.elapsed() >= config_poll_interval)
        {
            last_config_poll = Instant::now();
            let force_read = settings_exited || host.settings_child.is_some();
            if let Some(updated_cfg) = poll_config_change(
                &paths.config_file,
                force_read,
                &mut config_fingerprint,
                scheduler.config(),
            ) {
                if !headless && updated_cfg.autostart != scheduler.config().autostart {
                    sync_autostart_warn(updated_cfg.autostart, &paths.config_file);
                }
                let actions = scheduler.handle_event(SchedulerEvent::ReloadConfig(updated_cfg));
                host.set_locale(scheduler.active_locale());
                host.notifier.set_theme_mode(scheduler.config().theme);
                host.execute(actions);
            }
        }

        #[cfg(not(feature = "msstore"))]
        if !headless {
            if settings_exited || last_update_cache_poll.elapsed() >= UPDATE_CACHE_POLL_INTERVAL {
                last_update_cache_poll = Instant::now();
                let force_read = settings_exited || host.settings_child.is_some();
                if let Some(cache) = poll_update_cache_change(
                    &paths.update_cache_file,
                    force_read,
                    &mut update_cache_fingerprint,
                    &mut last_update_cache,
                ) {
                    host.apply_cached_update(&cache);
                    next_update_check_at = compute_next_update_check(&cache);
                }
            }

            if let Some(rx) = update_check_rx.as_ref() {
                match rx.try_recv() {
                    Ok(found) => {
                        update_check_rx = None;
                        host.available_update = found;
                        host.sync_tray_update();
                        update_cache_fingerprint = file_fingerprint(&paths.update_cache_file);
                        if let (cache, None) =
                            UpdateCacheState::load_or_default(&paths.update_cache_file)
                        {
                            last_update_cache = cache;
                        }
                        next_update_check_at =
                            Instant::now() + Duration::from_secs(UPDATE_CHECK_INTERVAL_SECS);
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => {
                        update_check_rx = None;
                        next_update_check_at =
                            Instant::now() + Duration::from_secs(UPDATE_CHECK_INTERVAL_SECS);
                    }
                }
            } else if scheduler.config().check_for_updates && Instant::now() >= next_update_check_at
            {
                let (tx, rx) = mpsc::channel();
                let cache_path = paths.update_cache_file.clone();
                if std::thread::Builder::new()
                    .name("sye-update-check".to_owned())
                    .spawn(move || {
                        if let Ok(found) = sye_platform::check_and_cache_update(
                            &cache_path,
                            CURRENT_VERSION,
                            sye_platform::now_unix_secs(),
                        ) {
                            let _ = tx.send(found);
                        }
                    })
                    .is_ok()
                {
                    update_check_rx = Some(rx);
                } else {
                    next_update_check_at =
                        Instant::now() + Duration::from_secs(UPDATE_CHECK_INTERVAL_SECS);
                }
            }

            host.expire_update_notice(scheduler.state());
            if host.poll_update_apply() {
                host.execute(scheduler.handle_event(SchedulerEvent::Quit));
                restart_after_exit = true;
                break;
            }
        }

        sync_overlay_launch_status(&mut host, &mut scheduler);
        if host.poll_overlay_shown() {
            host.execute(scheduler.handle_event(SchedulerEvent::OverlayShown));
        }
        if let Some(outcome) = host.poll_overlay_outcome() {
            host.execute(scheduler.handle_event(SchedulerEvent::OverlayFinished(outcome)));
        }

        if !headless && last_policy_check.elapsed() >= Duration::from_secs(1) {
            last_policy_check = Instant::now();
            if let Ok(idle) = idle_provider.idle_duration() {
                host.execute(scheduler.handle_event(SchedulerEvent::IdleObserved(idle)));
            }
        }

        let tick_actions = if !headless && scheduler.needs_policy_check() {
            let current_idle = idle_provider.idle_duration().ok();
            let dnd_cfg = &scheduler.config().do_not_disturb;
            let dnd_ctx = if dnd_cfg.needs_query() {
                dnd_provider
                    .query_dnd_context_with(DndQueryOptions {
                        check_fullscreen: dnd_cfg.enabled,
                        check_gaming: dnd_cfg.while_gaming,
                        check_meeting: dnd_cfg.while_in_meeting,
                        check_battery: dnd_cfg.enabled && dnd_cfg.while_on_battery,
                    })
                    .ok()
            } else {
                None
            };
            scheduler.tick_with_policies(current_idle, dnd_ctx.as_ref())
        } else {
            scheduler.tick()
        };
        if !tick_actions.is_empty() {
            host.execute(tick_actions);
            sync_overlay_launch_status(&mut host, &mut scheduler);
        }
        host.refresh_tray(&scheduler.tray_snapshot());

        if let Some(ref event_loop) = app_loop {
            event_loop.pump_events(POLL_INTERVAL, || {
                if let Some(ref worker) = ipc_worker {
                    worker.request_stop();
                }
                let actions = scheduler.handle_event(SchedulerEvent::Quit);
                host.execute(actions);
                host.close_overlay();
                host.close_settings();
                ipc_worker = None;
            });
            if scheduler.state() == SchedulerState::Quit {
                break;
            }
        } else {
            std::thread::sleep(POLL_INTERVAL);
        }
    }

    if let Some(ref worker) = ipc_worker {
        worker.request_stop();
    }
    host.close_overlay();
    host.close_settings();
    drop(host);
    drop(ipc_worker);
    if restart_after_exit && let Err(err) = spawn_restarted_daemon(paths, headless) {
        eprintln!("Warning: failed to restart updated daemon: {err}");
    }

    ExitCode::SUCCESS
}

#[cfg(not(feature = "msstore"))]
fn compute_next_update_check(cached: &UpdateCacheState) -> Instant {
    let now = sye_platform::now_unix_secs();
    if cached.is_check_due(now) {
        Instant::now() + Duration::from_secs(UPDATE_INITIAL_DELAY_SECS)
    } else {
        let elapsed = now.saturating_sub(cached.checked_at_unix_secs);
        let remaining = UPDATE_CHECK_INTERVAL_SECS
            .saturating_sub(elapsed)
            .max(UPDATE_INITIAL_DELAY_SECS);
        Instant::now() + Duration::from_secs(remaining)
    }
}

struct PendingIpcRequest {
    command: IpcCommand,
    reply_tx: mpsc::SyncSender<IpcResponse>,
    // Set by whichever side acts first: the main thread before it runs the command, or the worker
    // when it gives up waiting. The loser skips its action.
    claimed: Arc<AtomicBool>,
}

struct IpcWorker {
    rx: Option<mpsc::Receiver<PendingIpcRequest>>,
    stop: Arc<AtomicBool>,
    // Keep the IpcServer owned by the JoinHandle until drop() so the single-instance lock stays
    // held across host teardown.
    handle: Option<std::thread::JoinHandle<IpcServer>>,
}

impl IpcWorker {
    fn spawn(server: IpcServer) -> Result<Self, IpcError> {
        server.set_accept_nonblocking()?;
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let handle = std::thread::Builder::new()
            .name("sye-ipc".to_owned())
            .spawn(move || run_ipc_worker(server, &tx, &stop_flag))
            .map_err(|err| IpcError::Io(err.to_string()))?;
        Ok(Self {
            rx: Some(rx),
            stop,
            handle: Some(handle),
        })
    }

    fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    fn try_recv(&self) -> Result<PendingIpcRequest, mpsc::TryRecvError> {
        self.rx.as_ref().map_or(
            Err(mpsc::TryRecvError::Disconnected),
            mpsc::Receiver::try_recv,
        )
    }
}

impl Drop for IpcWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Drop the receiver before joining so any in-flight request wakes immediately instead of
        // waiting out the full IPC reply timeout.
        self.rx.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run_ipc_worker(
    server: IpcServer,
    tx: &mpsc::Sender<PendingIpcRequest>,
    stop: &AtomicBool,
) -> IpcServer {
    while !stop.load(Ordering::Acquire) {
        let accepted = server.accept_once(DEFAULT_IPC_TIMEOUT, |command| {
            let shutting_down = || IpcResponse::Error {
                code: IpcErrorCode::InternalError,
                message: "daemon is shutting down".to_owned(),
            };
            let (reply_tx, reply_rx) = mpsc::sync_channel(1);
            let claimed = Arc::new(AtomicBool::new(false));
            let request = PendingIpcRequest {
                command,
                reply_tx,
                claimed: Arc::clone(&claimed),
            };
            if tx.send(request).is_err() {
                return shutting_down();
            }
            match reply_rx.recv_timeout(IPC_WORKER_REPLY_TIMEOUT) {
                Ok(resp) => resp,
                Err(mpsc::RecvTimeoutError::Disconnected) => shutting_down(),
                // The main thread already started this command, so its reply is imminent and
                // reporting a timeout would hide a command that did run.
                Err(mpsc::RecvTimeoutError::Timeout) if claimed.swap(true, Ordering::AcqRel) => {
                    reply_rx.recv().unwrap_or_else(|_| shutting_down())
                }
                Err(mpsc::RecvTimeoutError::Timeout) => IpcResponse::Error {
                    code: IpcErrorCode::InternalError,
                    message: "daemon timed out handling IPC request".to_owned(),
                },
            }
        });
        match accepted {
            Ok(true) => {}
            Ok(false) => std::thread::sleep(IPC_WORKER_POLL_INTERVAL),
            Err(err) => {
                if !stop.load(Ordering::Acquire) {
                    eprintln!("Warning: IPC accept error: {err}");
                }
                std::thread::sleep(IPC_WORKER_POLL_INTERVAL);
            }
        }
    }
    server
}

fn drain_ipc_requests<C: sye_core::Clock>(
    ipc: &IpcWorker,
    scheduler: &mut Scheduler<C>,
    host: &mut DaemonHost<'_>,
) -> LoopControl {
    loop {
        let req = match ipc.try_recv() {
            Ok(req) => req,
            Err(mpsc::TryRecvError::Empty) => return LoopControl::Continue,
            Err(mpsc::TryRecvError::Disconnected) => {
                eprintln!("Warning: IPC worker thread stopped unexpectedly");
                return LoopControl::Quit;
            }
        };
        if req.claimed.swap(true, Ordering::AcqRel) {
            continue;
        }
        let mut loop_control = LoopControl::Continue;
        let mut open_settings = false;
        let mut deferred_actions: Vec<SchedulerAction> = Vec::new();

        let response = match req.command {
            IpcCommand::Status => {
                let mut snapshot = scheduler.status_snapshot();
                snapshot.daemon_version = Some(CURRENT_VERSION.to_owned());
                snapshot.insights = Some(host.insights.summary(sye_platform::local_today()));
                IpcResponse::Status(snapshot)
            }
            IpcCommand::Enable => {
                deferred_actions.extend(scheduler.handle_event(SchedulerEvent::Enable));
                IpcResponse::Ok {
                    message: Some("Enabled".to_owned()),
                }
            }
            IpcCommand::Disable { minutes } => {
                let duration_secs = disable_minutes_to_secs(minutes);
                deferred_actions
                    .extend(scheduler.handle_event(SchedulerEvent::Disable { duration_secs }));
                IpcResponse::Ok {
                    message: Some("Disabled".to_owned()),
                }
            }
            IpcCommand::TakeBreak { kind } => {
                deferred_actions.extend(scheduler.handle_event(SchedulerEvent::TakeBreak { kind }));
                IpcResponse::Ok {
                    message: Some("Break triggered".to_owned()),
                }
            }
            IpcCommand::OpenSettings => {
                if can_open_settings(
                    scheduler.state(),
                    scheduler.tray_snapshot().menu_locked,
                    scheduler.is_break_imminent(),
                ) {
                    open_settings = true;
                    IpcResponse::Ok {
                        message: Some("Opening settings".to_owned()),
                    }
                } else {
                    IpcResponse::Ok { message: None }
                }
            }
            IpcCommand::Restart => {
                loop_control = LoopControl::Restart;
                deferred_actions.extend(scheduler.handle_event(SchedulerEvent::Quit));
                IpcResponse::Ok {
                    message: Some("Restarting".to_owned()),
                }
            }
            IpcCommand::Quit => {
                loop_control = LoopControl::Quit;
                deferred_actions.extend(scheduler.handle_event(SchedulerEvent::Quit));
                IpcResponse::Ok {
                    message: Some("Quitting".to_owned()),
                }
            }
            IpcCommand::ClearInsights => clear_daemon_insights(
                &mut host.insights,
                &mut host.insights_persist_enabled,
                host.insights_file,
            ),
        };

        if loop_control != LoopControl::Continue {
            // Stop the worker before releasing the reply so it exits after flushing instead of
            // looping back to accept more connections during teardown.
            ipc.request_stop();
        }
        let _ = req.reply_tx.send(response);

        if !deferred_actions.is_empty() {
            host.execute(deferred_actions);
        }
        if open_settings {
            host.open_settings();
        }
        if loop_control != LoopControl::Continue {
            return loop_control;
        }
    }
}

fn drain_tray_events<C: sye_core::Clock>(
    tray_rx: &mpsc::Receiver<TrayEvent>,
    scheduler: &mut Scheduler<C>,
    host: &mut DaemonHost<'_>,
) -> bool {
    let mut keep_running = true;
    while let Ok(event) = tray_rx.try_recv() {
        let actions = match event {
            TrayEvent::Enable => scheduler.handle_event(SchedulerEvent::Enable),
            TrayEvent::Disable { minutes } => scheduler.handle_event(SchedulerEvent::Disable {
                duration_secs: disable_minutes_to_secs(minutes),
            }),
            TrayEvent::TakeBreak { kind } => {
                scheduler.handle_event(SchedulerEvent::TakeBreak { kind })
            }
            TrayEvent::OpenSettings | TrayEvent::Reopen => {
                if can_open_settings(
                    scheduler.state(),
                    scheduler.tray_snapshot().menu_locked,
                    scheduler.is_break_imminent(),
                ) {
                    host.open_settings();
                }
                Vec::new()
            }
            #[cfg(not(feature = "msstore"))]
            TrayEvent::UpdateApp => {
                if can_trigger_update(
                    scheduler.state(),
                    scheduler.tray_snapshot().menu_locked,
                    scheduler.is_break_imminent(),
                ) {
                    host.trigger_tray_update();
                }
                Vec::new()
            }
            TrayEvent::Quit => {
                keep_running = false;
                let actions = scheduler.handle_event(SchedulerEvent::Quit);
                host.execute(actions);
                break;
            }
        };
        host.execute(actions);
    }
    keep_running
}

const fn should_open_settings_on_startup(
    headless: bool,
    background: bool,
    launched_at_login: bool,
) -> bool {
    !headless && !background && !launched_at_login
}

const fn can_open_settings(state: SchedulerState, menu_locked: bool, break_imminent: bool) -> bool {
    !menu_locked
        && !break_imminent
        && !matches!(state, SchedulerState::Break | SchedulerState::Quit)
}

#[cfg(not(feature = "msstore"))]
const fn can_trigger_update(
    state: SchedulerState,
    menu_locked: bool,
    break_imminent: bool,
) -> bool {
    !menu_locked
        && !break_imminent
        && !matches!(
            state,
            SchedulerState::PreBreak | SchedulerState::Break | SchedulerState::Quit
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupAutostartPlan {
    RegisterAndPersist(bool),
    AdoptSystem(bool),
    SyncFromConfig(bool),
    KeepSystem,
}

const fn plan_startup_autostart(
    is_first_run: bool,
    config_loaded: bool,
    config_autostart: bool,
    system_autostart: Option<bool>,
) -> StartupAutostartPlan {
    if is_first_run {
        StartupAutostartPlan::RegisterAndPersist(config_autostart)
    } else if let Some(sys) = system_autostart {
        StartupAutostartPlan::AdoptSystem(sys)
    } else if config_loaded {
        StartupAutostartPlan::SyncFromConfig(config_autostart)
    } else {
        // A broken `config.toml` falls back to defaults, which must not overwrite the login item.
        StartupAutostartPlan::KeepSystem
    }
}

fn spawn_self_detached(
    config_file: &Path,
    socket_path: &Path,
    strip_deleted: bool,
    configure: impl FnOnce(&mut Command),
) -> std::io::Result<Child> {
    #[cfg(target_os = "linux")]
    let resolved = if strip_deleted {
        let exe = strip_linux_deleted_exe_suffix(std::env::current_exe()?);
        exe.canonicalize().unwrap_or(exe)
    } else {
        sye_platform::resolve_current_exe()?
    };
    #[cfg(not(target_os = "linux"))]
    let resolved = {
        let _ = strip_deleted;
        sye_platform::resolve_current_exe()?
    };
    let mut cmd = Command::new(resolved);
    configure(&mut cmd);
    cmd.arg("--config")
        .arg(config_file)
        .arg("--socket")
        .arg(socket_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    sye_platform::hide_child_console(&mut cmd).spawn()
}

fn spawn_settings_subprocess(config_file: &Path, socket_path: &Path) -> std::io::Result<Child> {
    spawn_self_detached(config_file, socket_path, false, |cmd| {
        cmd.arg("--internal-settings").env_remove(HANDOFF_ENV_VAR);
    })
}

pub(crate) fn hand_off_to_new_daemon(paths: &AppPaths) -> bool {
    let Ok(mut child) = spawn_daemon_for_handoff(paths) else {
        return false;
    };
    // The new daemon exits when the old daemon does not quit. The caller then opens Settings
    // itself, so that the user's request is not lost.
    let deadline = Instant::now() + DAEMON_HANDOFF_TIMEOUT + 2 * DAEMON_HANDOFF_IPC_TIMEOUT;
    while Instant::now() < deadline {
        if !matches!(child.try_wait(), Ok(None)) {
            return false;
        }
        if query_running_daemon_status(&paths.socket_path)
            .is_some_and(|s| s.daemon_version.as_deref() == Some(CURRENT_VERSION))
        {
            return true;
        }
        std::thread::sleep(DAEMON_HANDOFF_POLL_INTERVAL);
    }
    true
}

fn spawn_daemon_for_handoff(paths: &AppPaths) -> std::io::Result<Child> {
    spawn_self_detached(&paths.config_file, &paths.socket_path, false, |cmd| {
        cmd.env(HANDOFF_ENV_VAR, "1");
    })
}

#[cfg(any(target_os = "linux", test))]
fn strip_linux_deleted_exe_suffix(exe: std::path::PathBuf) -> std::path::PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        if let Some(stripped) = exe.as_os_str().as_bytes().strip_suffix(b" (deleted)") {
            return std::path::PathBuf::from(std::ffi::OsStr::from_bytes(stripped));
        }
        exe
    }
    #[cfg(not(unix))]
    {
        if let Some(stripped) = exe.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
            return std::path::PathBuf::from(stripped);
        }
        exe
    }
}

fn spawn_restarted_daemon(paths: &AppPaths, headless: bool) -> std::io::Result<Child> {
    spawn_self_detached(&paths.config_file, &paths.socket_path, true, |cmd| {
        cmd.arg("--background").env_remove(HANDOFF_ENV_VAR);
        if headless {
            cmd.arg("--headless");
        }
    })
}

fn load_daemon_insights(path: &Path) -> (InsightsStore, bool) {
    let (store, err) = InsightsStore::load_or_default(path);
    match err {
        None => (store, true),
        Some(InsightsError::Parse { message }) => {
            if path.exists() {
                let mut bak_name = path.as_os_str().to_owned();
                bak_name.push(".bak");
                let bak_path = std::path::PathBuf::from(bak_name);
                match std::fs::copy(path, &bak_path) {
                    Ok(_) => eprintln!(
                        "Warning: ignoring corrupted insights file ({message}); backed up to {}",
                        bak_path.display()
                    ),
                    Err(copy_err) => eprintln!(
                        "Warning: ignoring corrupted insights file ({message}); backup failed ({copy_err})"
                    ),
                }
            }
            (store, true)
        }
        Some(InsightsError::UnsupportedSchemaVersion { found, supported }) => {
            eprintln!(
                "Warning: insights file uses unsupported schema_version {found} (supported {supported}); preserving file without overwriting"
            );
            (store, false)
        }
        Some(other) => {
            eprintln!("Warning: ignoring unreadable insights file ({other})");
            (store, true)
        }
    }
}

fn record_daemon_insight(
    store: &mut InsightsStore,
    persist_enabled: bool,
    path: &Path,
    today: LocalDate,
    event: BreakInsightEvent,
) {
    store.record(today, event);
    if persist_enabled && let Err(err) = store.save_to_path(path) {
        eprintln!("Warning: failed to persist insights: {err}");
    }
}

fn clear_daemon_insights(
    store: &mut InsightsStore,
    persist_enabled: &mut bool,
    path: &Path,
) -> IpcResponse {
    let backup = store.clone();
    store.clear();
    match store.save_to_path(path) {
        Ok(()) => {
            *persist_enabled = true;
            IpcResponse::Ok {
                message: Some("Insights cleared".to_owned()),
            }
        }
        Err(err) => {
            *store = backup;
            IpcResponse::Error {
                code: IpcErrorCode::InternalError,
                message: err.to_string(),
            }
        }
    }
}

pub(crate) fn clear_insights(socket_path: &Path, insights_file: &Path) -> Result<(), String> {
    match IpcClient::send_command(socket_path, &IpcCommand::ClearInsights) {
        Ok(IpcResponse::Ok { .. }) => Ok(()),
        Ok(IpcResponse::Error { message, .. }) => Err(message),
        Ok(other) => Err(format!("unexpected IPC response: {other:?}")),
        Err(IpcError::NotRunning) => InsightsStore::default()
            .save_to_path(insights_file)
            .map_err(|err| err.to_string()),
        Err(other) => Err(other.to_string()),
    }
}

fn format_cli_today_duration(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    }
}

fn format_cli_total_duration(secs: u64) -> String {
    if secs == 0 {
        "0m".to_owned()
    } else if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        let tenths = secs.saturating_add(180) / 360;
        format!("{}.{}h", tenths / 10, tenths % 10)
    }
}

#[must_use]
pub(crate) fn format_human_status(snapshot: &sye_core::scheduler::StatusSnapshot) -> String {
    let state_label = match snapshot.state {
        SchedulerState::Start => "Start",
        SchedulerState::Waiting => "Waiting",
        SchedulerState::PreBreak => "PreBreak",
        SchedulerState::Break => "Break",
        SchedulerState::Stopped => "Stopped",
        SchedulerState::Quit => "Quit",
        SchedulerState::Resting => "Resting",
    };
    let enabled_label = if snapshot.enabled {
        "enabled"
    } else {
        "disabled"
    };
    let mut out = String::with_capacity(96);
    let _ = write!(
        out,
        "Safe Your Eyes: {state_label} ({enabled_label}) | Next break: "
    );
    match (&snapshot.next_break_type, &snapshot.next_break_name) {
        (Some(kind), Some(name)) => {
            let tier = match kind {
                BreakType::Short => "short",
                BreakType::Long => "long",
            };
            let _ = write!(
                out,
                "{tier} ({name}) in {}s",
                snapshot.seconds_until_next_break
            );
        }
        _ => out.push_str("none"),
    }
    let _ = write!(out, " | Consecutive skips: {}", snapshot.consecutive_skips);
    if let Some(ref summary) = snapshot.insights {
        let word = if summary.today_completed == 1 {
            "break"
        } else {
            "breaks"
        };
        let today_dur = format_cli_today_duration(summary.today_rest_secs);
        let total_dur = format_cli_total_duration(summary.total_rest_secs);
        let _ = write!(
            out,
            " | Today: {} {word} ({today_dur}) | Total rest: {total_dur}",
            summary.today_completed
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_settings_suppressed_for_headless_background_or_login_item() {
        assert!(should_open_settings_on_startup(false, false, false));
        assert!(!should_open_settings_on_startup(true, false, false));
        assert!(!should_open_settings_on_startup(false, true, false));
        assert!(!should_open_settings_on_startup(false, false, true));
    }

    #[test]
    fn settings_guards_allow_unlocked_pre_break_and_block_break_or_locked_menu() {
        assert!(can_open_settings(SchedulerState::Waiting, false, false));
        assert!(can_open_settings(SchedulerState::Stopped, false, false));
        assert!(can_open_settings(SchedulerState::Resting, false, false));
        assert!(can_open_settings(SchedulerState::PreBreak, false, false));
        assert!(!can_open_settings(SchedulerState::PreBreak, false, true));
        assert!(!can_open_settings(SchedulerState::PreBreak, true, false));
        assert!(!can_open_settings(SchedulerState::Break, false, false));
        assert!(!can_open_settings(SchedulerState::Break, true, true));
        assert!(!can_open_settings(SchedulerState::Quit, false, false));
        assert!(!can_open_settings(SchedulerState::Waiting, true, false));
        assert!(!can_open_settings(SchedulerState::Waiting, false, true));

        #[cfg(not(feature = "msstore"))]
        {
            assert!(can_trigger_update(SchedulerState::Waiting, false, false));
            assert!(!can_trigger_update(SchedulerState::Waiting, false, true));
            assert!(can_trigger_update(SchedulerState::Stopped, false, false));
            assert!(can_trigger_update(SchedulerState::Resting, false, false));
            assert!(!can_trigger_update(SchedulerState::PreBreak, false, false));
            assert!(!can_trigger_update(SchedulerState::Break, false, false));
            assert!(!can_trigger_update(SchedulerState::Quit, false, false));
            assert!(!can_trigger_update(SchedulerState::Waiting, true, false));
        }
    }

    #[test]
    fn startup_autostart_plan_registers_first_run_and_respects_os_thereafter() {
        assert_eq!(
            plan_startup_autostart(true, true, true, Some(false)),
            StartupAutostartPlan::RegisterAndPersist(true)
        );
        assert_eq!(
            plan_startup_autostart(true, true, true, None),
            StartupAutostartPlan::RegisterAndPersist(true)
        );
        assert_eq!(
            plan_startup_autostart(false, true, true, Some(false)),
            StartupAutostartPlan::AdoptSystem(false)
        );
        assert_eq!(
            plan_startup_autostart(false, true, false, Some(true)),
            StartupAutostartPlan::AdoptSystem(true)
        );
        assert_eq!(
            plan_startup_autostart(false, true, true, None),
            StartupAutostartPlan::SyncFromConfig(true)
        );
        assert_eq!(
            plan_startup_autostart(false, true, false, None),
            StartupAutostartPlan::SyncFromConfig(false)
        );
        assert_eq!(
            plan_startup_autostart(false, false, true, None),
            StartupAutostartPlan::KeepSystem
        );
    }

    #[cfg(not(feature = "msstore"))]
    #[test]
    fn poll_update_cache_change_detects_live_updates_and_skips_partial_writes()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join(".tmp")
            .join(format!("sye-cli-update-poll-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let cache_path = dir.join("update.toml");

        let mut fingerprint = file_fingerprint(&cache_path);
        let mut last_cache = UpdateCacheState::default();
        assert_eq!(
            poll_update_cache_change(&cache_path, true, &mut fingerprint, &mut last_cache),
            None
        );

        let initial = UpdateCacheState {
            checked_at_unix_secs: 1_700_000_000,
            latest_version: Some("0.2.0".to_owned()),
            ..UpdateCacheState::default()
        };
        initial.save_to_path(&cache_path)?;
        assert_eq!(
            poll_update_cache_change(&cache_path, false, &mut fingerprint, &mut last_cache),
            Some(initial.clone())
        );
        assert_eq!(
            poll_update_cache_change(&cache_path, true, &mut fingerprint, &mut last_cache),
            None
        );

        std::fs::write(&cache_path, "schema_version = [broken")?;
        assert_eq!(
            poll_update_cache_change(&cache_path, true, &mut fingerprint, &mut last_cache),
            None
        );
        assert_eq!(last_cache, initial);

        let newer = UpdateCacheState {
            checked_at_unix_secs: 1_700_000_001,
            latest_version: Some("0.2.1".to_owned()),
            ..UpdateCacheState::default()
        };
        newer.save_to_path(&cache_path)?;
        assert_eq!(
            poll_update_cache_change(&cache_path, true, &mut fingerprint, &mut last_cache),
            Some(newer)
        );

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn strip_linux_deleted_exe_suffix_handles_replaced_and_normal_paths() {
        assert_eq!(
            strip_linux_deleted_exe_suffix(std::path::PathBuf::from(
                "/usr/local/bin/safe-your-eyes (deleted)"
            )),
            std::path::PathBuf::from("/usr/local/bin/safe-your-eyes")
        );
        assert_eq!(
            strip_linux_deleted_exe_suffix(std::path::PathBuf::from(
                "/usr/local/bin/safe-your-eyes"
            )),
            std::path::PathBuf::from("/usr/local/bin/safe-your-eyes")
        );
    }

    #[test]
    fn should_replace_running_daemon_checks_version_and_break_state() {
        let base = sye_core::scheduler::StatusSnapshot {
            state: SchedulerState::Waiting,
            enabled: true,
            next_break_type: Some(BreakType::Short),
            next_break_name: Some("Blink".to_owned()),
            seconds_until_next_break: 60,
            consecutive_skips: 0,
            daemon_version: None,
            insights: None,
        };
        assert!(should_replace_running_daemon(&base, "0.5.0"));
        assert!(should_replace_running_daemon(
            &sye_core::scheduler::StatusSnapshot {
                daemon_version: Some("0.4.0".to_owned()),
                ..base.clone()
            },
            "0.5.0"
        ));
        assert!(!should_replace_running_daemon(
            &sye_core::scheduler::StatusSnapshot {
                daemon_version: Some("0.5.0".to_owned()),
                ..base.clone()
            },
            "0.5.0"
        ));
        assert!(!should_replace_running_daemon(
            &sye_core::scheduler::StatusSnapshot {
                state: SchedulerState::PreBreak,
                ..base.clone()
            },
            "0.5.0"
        ));
        assert!(!should_replace_running_daemon(
            &sye_core::scheduler::StatusSnapshot {
                state: SchedulerState::Break,
                ..base
            },
            "0.5.0"
        ));
    }

    #[test]
    fn poll_config_change_detects_same_length_language_toggle_and_skips_partial_writes()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join(".tmp")
            .join(format!("sye-cli-cfg-poll-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let cfg_path = dir.join("config.toml");

        let mut current = Config {
            language: sye_core::LanguageMode::En,
            ..Config::default()
        };
        current.save_to_path(&cfg_path)?;
        let mut fingerprint = file_fingerprint(&cfg_path);
        assert_eq!(
            poll_config_change(&cfg_path, false, &mut fingerprint, &current),
            None
        );

        std::fs::write(&cfg_path, "schema_version = [broken")?;
        assert_eq!(
            poll_config_change(&cfg_path, true, &mut fingerprint, &current),
            None
        );
        assert_eq!(fingerprint, file_fingerprint(&cfg_path));

        let next = Config {
            language: sye_core::LanguageMode::Vi,
            ..current.clone()
        };
        next.save_to_path(&cfg_path)?;
        let reloaded = poll_config_change(&cfg_path, true, &mut fingerprint, &current);
        assert_eq!(reloaded, Some(next.clone()));
        current = next;
        assert_eq!(
            poll_config_change(&cfg_path, true, &mut fingerprint, &current),
            None
        );

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn bind_or_replace_daemon_hands_off_from_older_daemon_and_keeps_same_version()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join(".tmp")
            .join(format!("sye-ho-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;

        let old_sock = dir.join("old.sock");
        let old_server = IpcServer::bind(&old_sock)?;
        let old_thread = std::thread::spawn(move || -> bool {
            let mut saw_quit = false;
            let deadline = Instant::now() + Duration::from_secs(3);
            while !saw_quit && Instant::now() < deadline {
                let _ = old_server.accept_once(Duration::from_millis(200), |cmd| match cmd {
                    IpcCommand::Status => {
                        IpcResponse::Status(sye_core::scheduler::StatusSnapshot {
                            state: SchedulerState::Waiting,
                            enabled: true,
                            next_break_type: Some(BreakType::Short),
                            next_break_name: Some("Blink".to_owned()),
                            seconds_until_next_break: 60,
                            consecutive_skips: 0,
                            daemon_version: None,
                            insights: None,
                        })
                    }
                    IpcCommand::Quit => {
                        saw_quit = true;
                        IpcResponse::Ok {
                            message: Some("Quitting".to_owned()),
                        }
                    }
                    _ => IpcResponse::Ok { message: None },
                });
            }
            drop(old_server);
            saw_quit
        });

        let replaced = bind_or_replace_daemon(&old_sock, false, "0.5.0")?;
        drop(replaced);
        let Ok(saw_quit) = old_thread.join() else {
            return Err("old daemon thread panicked".into());
        };
        assert!(saw_quit);

        let same_sock = dir.join("same.sock");
        let same_server = IpcServer::bind(&same_sock)?;
        let same_thread = std::thread::spawn(move || -> bool {
            let mut saw_status = false;
            let deadline = Instant::now() + Duration::from_secs(3);
            while !saw_status && Instant::now() < deadline {
                let _ = same_server.accept_once(Duration::from_millis(200), |cmd| match cmd {
                    IpcCommand::Status => {
                        saw_status = true;
                        IpcResponse::Status(sye_core::scheduler::StatusSnapshot {
                            state: SchedulerState::Waiting,
                            enabled: true,
                            next_break_type: Some(BreakType::Short),
                            next_break_name: Some("Blink".to_owned()),
                            seconds_until_next_break: 60,
                            consecutive_skips: 0,
                            daemon_version: Some("0.5.0".to_owned()),
                            insights: None,
                        })
                    }
                    _ => IpcResponse::Ok { message: None },
                });
            }
            saw_status
        });

        let err = bind_or_replace_daemon(&same_sock, false, "0.5.0").err();
        assert_eq!(err, Some(IpcError::AlreadyRunning));
        let Ok(saw_status) = same_thread.join() else {
            return Err("same daemon thread panicked".into());
        };
        assert!(saw_status);

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn banner_commands_map_to_scheduler_events() {
        assert_eq!(
            banner_command_event(BannerCommand::Postpone),
            SchedulerEvent::PreBreakPostpone
        );
        assert_eq!(
            banner_command_event(BannerCommand::Skip),
            SchedulerEvent::PreBreakSkip
        );
        assert_eq!(
            banner_command_event(BannerCommand::Pause { minutes: Some(30) }),
            SchedulerEvent::PreBreakPause {
                duration_secs: Some(1800)
            }
        );
        assert_eq!(
            banner_command_event(BannerCommand::Pause { minutes: None }),
            SchedulerEvent::PreBreakPause {
                duration_secs: None
            }
        );
        assert_eq!(
            banner_command_event(BannerCommand::Hold(true)),
            SchedulerEvent::PreBreakHold { held: true }
        );
    }

    struct WorkerTestDir(std::path::PathBuf);

    impl WorkerTestDir {
        fn new(tag: &str) -> std::io::Result<Self> {
            let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
            let repo_root = manifest_dir
                .parent()
                .and_then(Path::parent)
                .unwrap_or(manifest_dir);
            let rel = Path::new(".tmp").join(format!("sye-{tag}-{}", std::process::id()));
            // cargo test runs from the crate dir. A cwd-relative path keeps the Unix socket path
            // under the 104-byte sun_path limit on macOS.
            let dir = if repo_root != manifest_dir
                && std::env::current_dir().is_ok_and(|cwd| cwd == manifest_dir)
            {
                Path::new("..").join("..").join(rel)
            } else {
                repo_root.join(rel)
            };
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir)?;
            Ok(Self(dir))
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for WorkerTestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn ipc_worker_forwards_commands_and_releases_socket_on_drop()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = WorkerTestDir::new("iw1")?;
        let sock = dir.path().join("s.sock");
        let server = IpcServer::bind(&sock)?;
        let worker = IpcWorker::spawn(server)?;

        let client_sock = sock.clone();
        let client_thread = std::thread::spawn(move || -> Result<(), IpcError> {
            let resp1 = IpcClient::send_command(&client_sock, &IpcCommand::Status)?;
            assert!(
                matches!(resp1, IpcResponse::Ok { ref message } if message.as_deref() == Some("status-ok"))
            );
            let resp2 = IpcClient::send_command(&client_sock, &IpcCommand::Quit)?;
            assert!(
                matches!(resp2, IpcResponse::Ok { ref message } if message.as_deref() == Some("bye"))
            );
            Ok(())
        });

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut handled = 0;
        while handled < 2 && Instant::now() < deadline {
            match worker.try_recv() {
                Ok(req) => {
                    let msg = match req.command {
                        IpcCommand::Status => "status-ok",
                        IpcCommand::Quit => {
                            worker.request_stop();
                            "bye"
                        }
                        other => return Err(format!("unexpected IPC command: {other:?}").into()),
                    };
                    let _ = req.reply_tx.send(IpcResponse::Ok {
                        message: Some(msg.to_owned()),
                    });
                    handled += 1;
                }
                Err(mpsc::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(5)),
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        assert_eq!(handled, 2);

        match client_thread.join() {
            Ok(res) => res?,
            Err(_) => return Err("client thread panicked".into()),
        }

        let stop_deadline = Instant::now() + Duration::from_secs(1);
        while !worker
            .handle
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
            && Instant::now() < stop_deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            worker
                .handle
                .as_ref()
                .is_some_and(std::thread::JoinHandle::is_finished),
            "worker thread did not exit loop after request_stop"
        );
        assert_eq!(
            IpcServer::bind(&sock).err(),
            Some(IpcError::AlreadyRunning),
            "single-instance lock must remain held until IpcWorker drops"
        );

        drop(worker);
        let rebound = IpcServer::bind(&sock)?;
        drop(rebound);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn ipc_worker_tolerates_delayed_client_write() -> Result<(), Box<dyn std::error::Error>> {
        use std::io::{BufRead as _, BufReader, Write as _};
        use std::os::unix::net::UnixStream;

        let dir = WorkerTestDir::new("iw2")?;
        let sock = dir.path().join("s.sock");
        let server = IpcServer::bind(&sock)?;
        let worker = IpcWorker::spawn(server)?;

        let client_thread = std::thread::spawn(move || -> std::io::Result<String> {
            let mut stream = UnixStream::connect(&sock)?;
            std::thread::sleep(Duration::from_millis(50));
            stream.write_all(b"{\"cmd\":\"status\"}\n")?;
            stream.flush()?;
            let mut line = String::new();
            BufReader::new(stream).read_line(&mut line)?;
            Ok(line)
        });

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut handled = false;
        while !handled && Instant::now() < deadline {
            match worker.try_recv() {
                Ok(req) => {
                    assert_eq!(req.command, IpcCommand::Status);
                    let _ = req.reply_tx.send(IpcResponse::Ok {
                        message: Some("alive".to_owned()),
                    });
                    handled = true;
                }
                Err(mpsc::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(5)),
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        assert!(handled, "worker did not forward delayed IPC request");

        let resp_line = match client_thread.join() {
            Ok(res) => res?,
            Err(_) => return Err("delayed client thread panicked".into()),
        };
        let resp = sye_core::ipc::decode_response(&resp_line)?;
        assert_eq!(
            resp,
            IpcResponse::Ok {
                message: Some("alive".to_owned()),
            }
        );

        drop(worker);
        Ok(())
    }

    #[test]
    fn daemon_decision_functions_exhaustive_and_boundary_proofs() {
        // Spec invariants over all 2 * 2 * 2 * 3 = 24 combinations of plan_startup_autostart:
        // 1) first run registers config_autostart regardless of system_autostart / config_loaded
        // 2) non-first run with system_autostart adopts OS state even on broken config
        // 3) non-first run without system_autostart syncs valid config or preserves system on broken config
        for is_first_run in [false, true] {
            for config_loaded in [false, true] {
                for config_autostart in [false, true] {
                    for system_autostart in [None, Some(false), Some(true)] {
                        let plan = plan_startup_autostart(
                            is_first_run,
                            config_loaded,
                            config_autostart,
                            system_autostart,
                        );
                        assert!(
                            !is_first_run
                                || plan
                                    == StartupAutostartPlan::RegisterAndPersist(config_autostart)
                        );
                        if !is_first_run && let Some(sys) = system_autostart {
                            assert_eq!(plan, StartupAutostartPlan::AdoptSystem(sys));
                        }
                        if !is_first_run && system_autostart.is_none() && !config_loaded {
                            assert_eq!(plan, StartupAutostartPlan::KeepSystem);
                        }
                        if !is_first_run && system_autostart.is_none() && config_loaded {
                            assert_eq!(
                                plan,
                                StartupAutostartPlan::SyncFromConfig(config_autostart)
                            );
                        }
                    }
                }
            }
        }

        // Exhaustive over all 7 SchedulerState variants for can_open_settings, can_trigger_update & should_replace_running_daemon.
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
                for break_imminent in [false, true] {
                    assert_eq!(
                        can_open_settings(state, menu_locked, break_imminent),
                        !menu_locked
                            && !break_imminent
                            && !matches!(state, SchedulerState::Break | SchedulerState::Quit)
                    );

                    #[cfg(not(feature = "msstore"))]
                    assert_eq!(
                        can_trigger_update(state, menu_locked, break_imminent),
                        !menu_locked
                            && !break_imminent
                            && !matches!(
                                state,
                                SchedulerState::PreBreak
                                    | SchedulerState::Break
                                    | SchedulerState::Quit
                            )
                    );
                }
            }

            let blocked = matches!(state, SchedulerState::PreBreak | SchedulerState::Break);

            let same_ver = sye_core::scheduler::StatusSnapshot {
                state,
                enabled: true,
                next_break_type: None,
                next_break_name: None,
                seconds_until_next_break: 0,
                consecutive_skips: 0,
                daemon_version: Some(CURRENT_VERSION.to_owned()),
                insights: None,
            };
            assert!(!should_replace_running_daemon(&same_ver, CURRENT_VERSION));

            let old_ver = sye_core::scheduler::StatusSnapshot {
                daemon_version: Some("0.0.1".to_owned()),
                ..same_ver.clone()
            };
            assert_eq!(
                should_replace_running_daemon(&old_ver, CURRENT_VERSION),
                !blocked
            );

            let missing_ver = sye_core::scheduler::StatusSnapshot {
                daemon_version: None,
                ..same_ver
            };
            assert_eq!(
                should_replace_running_daemon(&missing_ver, CURRENT_VERSION),
                !blocked
            );
        }

        // disable_minutes_to_secs boundary and saturation checks.
        assert_eq!(disable_minutes_to_secs(None), None);
        assert_eq!(disable_minutes_to_secs(Some(0)), None);
        assert_eq!(disable_minutes_to_secs(Some(1)), Some(60));
        assert_eq!(disable_minutes_to_secs(Some(u64::MAX)), Some(u64::MAX));

        // strip_linux_deleted_exe_suffix idempotence.
        let deleted = std::path::PathBuf::from("/usr/bin/safe-your-eyes (deleted)");
        let stripped = strip_linux_deleted_exe_suffix(deleted);
        assert_eq!(
            stripped,
            std::path::PathBuf::from("/usr/bin/safe-your-eyes")
        );
        assert_eq!(strip_linux_deleted_exe_suffix(stripped.clone()), stripped);
    }

    #[test]
    fn format_human_status_omits_insights_when_none() {
        let snapshot = sye_core::scheduler::StatusSnapshot {
            state: SchedulerState::Waiting,
            enabled: true,
            next_break_type: Some(BreakType::Short),
            next_break_name: Some("Blink".to_owned()),
            seconds_until_next_break: 42,
            consecutive_skips: 1,
            daemon_version: None,
            insights: None,
        };
        assert_eq!(
            format_human_status(&snapshot),
            "Safe Your Eyes: Waiting (enabled) | Next break: short (Blink) in 42s | Consecutive skips: 1"
        );
    }

    #[test]
    fn format_human_status_formats_insights_singular_plural_and_duration_thresholds() {
        let base = sye_core::scheduler::StatusSnapshot {
            state: SchedulerState::Waiting,
            enabled: true,
            next_break_type: None,
            next_break_name: None,
            seconds_until_next_break: 0,
            consecutive_skips: 0,
            daemon_version: None,
            insights: None,
        };

        let zero = sye_core::scheduler::StatusSnapshot {
            insights: Some(sye_core::InsightsSummary::default()),
            ..base.clone()
        };
        assert_eq!(
            format_human_status(&zero),
            "Safe Your Eyes: Waiting (enabled) | Next break: none | Consecutive skips: 0 | Today: 0 breaks (0s) | Total rest: 0m"
        );

        let singular = sye_core::scheduler::StatusSnapshot {
            insights: Some(sye_core::InsightsSummary {
                today_completed: 1,
                today_rest_secs: 45,
                total_rest_secs: 45,
                ..sye_core::InsightsSummary::default()
            }),
            ..base.clone()
        };
        assert_eq!(
            format_human_status(&singular),
            "Safe Your Eyes: Waiting (enabled) | Next break: none | Consecutive skips: 0 | Today: 1 break (45s) | Total rest: 45s"
        );

        let plural_hours = sye_core::scheduler::StatusSnapshot {
            insights: Some(sye_core::InsightsSummary {
                today_completed: 6,
                today_rest_secs: 135,
                total_rest_secs: 44_640,
                ..sye_core::InsightsSummary::default()
            }),
            ..base.clone()
        };
        assert_eq!(
            format_human_status(&plural_hours),
            "Safe Your Eyes: Waiting (enabled) | Next break: none | Consecutive skips: 0 | Today: 6 breaks (2m 15s) | Total rest: 12.4h"
        );

        let boundary_min = sye_core::scheduler::StatusSnapshot {
            insights: Some(sye_core::InsightsSummary {
                today_completed: 2,
                today_rest_secs: 3_599,
                total_rest_secs: 3_599,
                ..sye_core::InsightsSummary::default()
            }),
            ..base.clone()
        };
        assert!(
            format_human_status(&boundary_min)
                .ends_with("| Today: 2 breaks (59m 59s) | Total rest: 59m")
        );

        let boundary_hour = sye_core::scheduler::StatusSnapshot {
            insights: Some(sye_core::InsightsSummary {
                today_completed: 2,
                today_rest_secs: 3_600,
                total_rest_secs: 3_600,
                ..sye_core::InsightsSummary::default()
            }),
            ..base
        };
        assert!(
            format_human_status(&boundary_hour)
                .ends_with("| Today: 2 breaks (1h 0m) | Total rest: 1.0h")
        );
    }

    #[test]
    fn clear_insights_falls_back_to_direct_file_reset_when_daemon_not_running()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = WorkerTestDir::new("ci-fallback")?;
        let sock = dir.path().join("missing.sock");
        let insights_file = dir.path().join("insights.toml");

        let mut store = sye_core::InsightsStore::default();
        store.record(
            sye_core::LocalDate {
                year: 2026,
                month: 12,
                day: 3,
            },
            sye_core::BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: sye_core::InsightOutcome::Completed,
                rest_secs: 20,
            },
        );
        store.save_to_path(&insights_file)?;

        clear_insights(&sock, &insights_file)?;

        let (reloaded, err) = sye_core::InsightsStore::load_or_default(&insights_file);
        assert_eq!(err, None);
        assert_eq!(reloaded, sye_core::InsightsStore::default());
        Ok(())
    }

    #[test]
    fn clear_daemon_insights_clears_and_persists_or_rolls_back_on_write_error()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = WorkerTestDir::new("ci-daemon")?;
        let insights_file = dir.path().join("insights.toml");
        let date = sye_core::LocalDate {
            year: 2026,
            month: 12,
            day: 3,
        };
        let event = sye_core::BreakInsightEvent {
            break_type: BreakType::Long,
            outcome: sye_core::InsightOutcome::Completed,
            rest_secs: 300,
        };

        let mut store = sye_core::InsightsStore::default();
        store.record(date, event);
        store.save_to_path(&insights_file)?;
        let mut persist_enabled = false;

        let ok_resp = clear_daemon_insights(&mut store, &mut persist_enabled, &insights_file);
        assert!(matches!(ok_resp, IpcResponse::Ok { .. }));
        assert!(persist_enabled);
        assert!(store.days.is_empty());
        let (reloaded, err) = sye_core::InsightsStore::load_or_default(&insights_file);
        assert_eq!(err, None);
        assert!(reloaded.days.is_empty());

        let mut rollback_store = sye_core::InsightsStore::default();
        rollback_store.record(date, event);
        let expected_before = rollback_store.clone();
        let blocked_dir = dir.path().join("blocked-insights");
        std::fs::create_dir_all(&blocked_dir)?;
        let mut blocked_persist = true;

        let err_resp =
            clear_daemon_insights(&mut rollback_store, &mut blocked_persist, &blocked_dir);
        assert!(matches!(
            err_resp,
            IpcResponse::Error {
                code: IpcErrorCode::InternalError,
                ..
            }
        ));
        assert_eq!(rollback_store, expected_before);
        Ok(())
    }

    #[test]
    fn record_daemon_insight_updates_store_for_date_and_persists_to_disk()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = WorkerTestDir::new("rec-insight")?;
        let insights_file = dir.path().join("insights.toml");
        let date = sye_core::LocalDate {
            year: 2026,
            month: 12,
            day: 3,
        };
        let mut store = sye_core::InsightsStore::default();

        record_daemon_insight(
            &mut store,
            true,
            &insights_file,
            date,
            sye_core::BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: sye_core::InsightOutcome::Completed,
                rest_secs: 20,
            },
        );
        record_daemon_insight(
            &mut store,
            true,
            &insights_file,
            date,
            sye_core::BreakInsightEvent {
                break_type: BreakType::Long,
                outcome: sye_core::InsightOutcome::Skipped,
                rest_secs: 0,
            },
        );

        let summary = store.summary(date);
        assert_eq!(summary.today_completed, 1);
        assert_eq!(summary.today_short_completed, 1);
        assert_eq!(summary.today_skipped, 1);
        assert_eq!(summary.today_rest_secs, 20);

        let (reloaded, err) = sye_core::InsightsStore::load_or_default(&insights_file);
        assert_eq!(err, None);
        assert_eq!(reloaded, store);
        Ok(())
    }

    #[test]
    fn load_daemon_insights_backs_up_corrupt_file_and_protects_future_schema()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = WorkerTestDir::new("load-guard")?;
        let corrupt_file = dir.path().join("corrupt.toml");
        let corrupt_raw = "schema_version = \"broken\"\n";
        std::fs::write(&corrupt_file, corrupt_raw)?;

        let (corrupt_store, corrupt_persist) = load_daemon_insights(&corrupt_file);
        assert!(corrupt_persist);
        assert!(corrupt_store.days.is_empty());
        let bak_file = dir.path().join("corrupt.toml.bak");
        assert_eq!(std::fs::read_to_string(&bak_file)?, corrupt_raw);

        let future_file = dir.path().join("future.toml");
        let future_raw = "schema_version = 99\nfuture_field = true\n";
        std::fs::write(&future_file, future_raw)?;

        let (mut future_store, mut future_persist) = load_daemon_insights(&future_file);
        assert!(!future_persist);
        assert!(future_store.days.is_empty());

        record_daemon_insight(
            &mut future_store,
            future_persist,
            &future_file,
            sye_core::LocalDate {
                year: 2026,
                month: 12,
                day: 3,
            },
            sye_core::BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: sye_core::InsightOutcome::Completed,
                rest_secs: 15,
            },
        );
        assert_eq!(
            future_store
                .summary(sye_core::LocalDate {
                    year: 2026,
                    month: 12,
                    day: 3,
                })
                .today_completed,
            1
        );
        assert_eq!(std::fs::read_to_string(&future_file)?, future_raw);

        let resp = clear_daemon_insights(&mut future_store, &mut future_persist, &future_file);
        assert!(matches!(resp, IpcResponse::Ok { .. }));
        assert!(future_persist);
        let (reset_store, err) = sye_core::InsightsStore::load_or_default(&future_file);
        assert_eq!(err, None);
        assert_eq!(reset_store, sye_core::InsightsStore::default());
        Ok(())
    }

    #[test]
    fn clear_insights_ipc_round_trip_success_and_error_does_not_overwrite()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = WorkerTestDir::new("ci-ipc")?;
        let insights_file = dir.path().join("insights.toml");
        let date = sye_core::LocalDate {
            year: 2026,
            month: 12,
            day: 3,
        };
        let mut original = sye_core::InsightsStore::default();
        original.record(
            date,
            sye_core::BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: sye_core::InsightOutcome::Completed,
                rest_secs: 25,
            },
        );
        original.save_to_path(&insights_file)?;

        let err_sock = dir.path().join("err.sock");
        let err_server = IpcServer::bind(&err_sock)?;
        let err_handle = std::thread::spawn(move || {
            let _ = err_server.accept_once(Duration::from_secs(2), |cmd| match cmd {
                IpcCommand::ClearInsights => IpcResponse::Error {
                    code: IpcErrorCode::InternalError,
                    message: "simulated write failure".to_owned(),
                },
                _ => IpcResponse::Ok { message: None },
            });
        });

        let err_res = clear_insights(&err_sock, &insights_file);
        assert_eq!(err_res, Err("simulated write failure".to_owned()));
        let _ = err_handle.join();
        assert_eq!(
            sye_core::InsightsStore::load_or_default(&insights_file).0,
            original
        );

        let ok_sock = dir.path().join("ok.sock");
        let ok_server = IpcServer::bind(&ok_sock)?;
        let ok_handle = std::thread::spawn(move || {
            let _ = ok_server.accept_once(Duration::from_secs(2), |cmd| match cmd {
                IpcCommand::ClearInsights => IpcResponse::Ok {
                    message: Some("Insights cleared".to_owned()),
                },
                _ => IpcResponse::Error {
                    code: IpcErrorCode::InvalidRequest,
                    message: "unexpected".to_owned(),
                },
            });
        });

        clear_insights(&ok_sock, &insights_file)?;
        let _ = ok_handle.join();
        Ok(())
    }

    fn make_headless_host<'a>(
        cfg_path: &'a Path,
        session_path: &'a Path,
        insights_path: &'a Path,
        sock: &'a Path,
    ) -> DaemonHost<'a> {
        DaemonHost {
            headless: true,
            locale: Locale::En,
            config_file: cfg_path,
            session_file: session_path,
            insights_file: insights_path,
            socket_path: sock,
            insights: InsightsStore::default(),
            insights_persist_enabled: false,
            event_loop: None,
            notifier: OsNotifier::noop(),
            audio: OsAudioPlayer::new(),
            overlay_launcher: None,
            overlay_launched: false,
            overlay_launch_failed: false,
            overlay_awaiting_shown: false,
            pending_notification_dismiss: false,
            settings_child: None,
            settings_exited: false,
            tray: None,
            #[cfg(not(feature = "msstore"))]
            available_update: None,
            #[cfg(not(feature = "msstore"))]
            update_in_progress: false,
            #[cfg(not(feature = "msstore"))]
            update_apply_rx: None,
            headless_break_deadline: None,
            #[cfg(not(feature = "msstore"))]
            update_notice_dismiss_at: None,
            settings_open_requests: 0,
            #[cfg(not(feature = "msstore"))]
            update_trigger_requests: 0,
        }
    }

    #[test]
    fn open_settings_ipc_allowed_in_unlocked_pre_break_and_blocked_in_strict_stale_or_break()
    -> Result<(), Box<dyn std::error::Error>> {
        fn send_open_settings<C: sye_core::Clock>(
            sock: &Path,
            scheduler: &mut Scheduler<C>,
            host: &mut DaemonHost<'_>,
            worker: &IpcWorker,
        ) -> Result<IpcResponse, Box<dyn std::error::Error>> {
            let client_sock = sock.to_path_buf();
            let client_handle = std::thread::spawn(move || {
                IpcClient::send_command(&client_sock, &IpcCommand::OpenSettings)
            });
            let deadline = Instant::now() + Duration::from_secs(3);
            while !client_handle.is_finished() && Instant::now() < deadline {
                assert_eq!(
                    drain_ipc_requests(worker, scheduler, host),
                    LoopControl::Continue
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            let Ok(res) = client_handle.join() else {
                return Err("OpenSettings client thread panicked".into());
            };
            Ok(res?)
        }

        let dir = WorkerTestDir::new("os-ipc")?;
        let cfg_path = dir.path().join("config.toml");
        let session_path = dir.path().join("session.toml");
        let insights_path = dir.path().join("insights.toml");
        let sock = dir.path().join("s.sock");
        let server = IpcServer::bind(&sock)?;
        let worker = IpcWorker::spawn(server)?;
        let mut host = make_headless_host(&cfg_path, &session_path, &insights_path, &sock);

        let non_strict_cfg = Config {
            short_break_interval_secs: 60,
            pre_break_warning_secs: 10,
            strict_break: false,
            ..Config::default()
        };
        assert!(non_strict_cfg.validate().is_ok());
        let clock = sye_core::FakeClock::default();
        let mut sched = Scheduler::new(non_strict_cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        clock.advance_secs(50);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        assert!(!sched.tray_snapshot().menu_locked);
        assert_eq!(
            send_open_settings(&sock, &mut sched, &mut host, &worker)?,
            IpcResponse::Ok {
                message: Some("Opening settings".to_owned()),
            }
        );
        assert_eq!(host.settings_open_requests, 1);

        // Stale PreBreak past next_break_at_ms before tick() must reject OpenSettings.
        clock.advance_secs(10);
        assert!(sched.is_break_imminent());
        assert_eq!(
            send_open_settings(&sock, &mut sched, &mut host, &worker)?,
            IpcResponse::Ok { message: None }
        );
        assert_eq!(host.settings_open_requests, 1);

        let strict_cfg = Config {
            short_break_interval_secs: 60,
            pre_break_warning_secs: 10,
            strict_break: true,
            ..Config::default()
        };
        assert!(strict_cfg.validate().is_ok());
        let strict_clock = sye_core::FakeClock::default();
        let mut strict_sched = Scheduler::new(strict_cfg, &strict_clock, 1);
        let _ = strict_sched.handle_event(SchedulerEvent::Start);
        strict_clock.advance_secs(50);
        let _ = strict_sched.tick();
        assert_eq!(strict_sched.state(), SchedulerState::PreBreak);
        assert!(strict_sched.tray_snapshot().menu_locked);
        assert_eq!(
            send_open_settings(&sock, &mut strict_sched, &mut host, &worker)?,
            IpcResponse::Ok { message: None }
        );
        assert_eq!(host.settings_open_requests, 1);

        let break_cfg = Config {
            short_break_interval_secs: 60,
            pre_break_warning_secs: 10,
            strict_break: false,
            ..Config::default()
        };
        assert!(break_cfg.validate().is_ok());
        let break_clock = sye_core::FakeClock::default();
        let mut break_sched = Scheduler::new(break_cfg, &break_clock, 1);
        let _ = break_sched.handle_event(SchedulerEvent::Start);
        let _ = break_sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert_eq!(break_sched.state(), SchedulerState::Break);
        assert_eq!(
            send_open_settings(&sock, &mut break_sched, &mut host, &worker)?,
            IpcResponse::Ok { message: None }
        );
        assert_eq!(host.settings_open_requests, 1);

        let zero_cfg = Config {
            short_break_interval_secs: 60,
            pre_break_warning_secs: 0,
            strict_break: false,
            ..Config::default()
        };
        assert!(zero_cfg.validate().is_ok());
        let zero_clock = sye_core::FakeClock::default();
        let mut zero_sched = Scheduler::new(zero_cfg, &zero_clock, 1);
        let _ = zero_sched.handle_event(SchedulerEvent::Start);
        zero_clock.advance_secs(60);
        assert!(zero_sched.is_break_imminent());
        assert_eq!(
            send_open_settings(&sock, &mut zero_sched, &mut host, &worker)?,
            IpcResponse::Ok { message: None }
        );
        assert_eq!(host.settings_open_requests, 1);

        drop(worker);
        Ok(())
    }

    #[test]
    fn probe_running_daemon_status_distinguishes_running_not_running_and_unavailable()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = WorkerTestDir::new("probe-status")?;
        let missing_sock = dir.path().join("missing.sock");
        assert_eq!(
            probe_running_daemon_status(&missing_sock),
            DaemonStatusQuery::NotRunning
        );

        let stalled_sock = dir.path().join("stalled.sock");
        let _stalled = IpcServer::bind(&stalled_sock)?;
        assert_eq!(
            probe_running_daemon_status(&stalled_sock),
            DaemonStatusQuery::Unavailable
        );

        let cfg_path = dir.path().join("config.toml");
        let session_path = dir.path().join("session.toml");
        let insights_path = dir.path().join("insights.toml");
        let live_sock = dir.path().join("live.sock");
        let server = IpcServer::bind(&live_sock)?;
        let worker = IpcWorker::spawn(server)?;
        let mut host = make_headless_host(&cfg_path, &session_path, &insights_path, &live_sock);

        let cfg = Config {
            short_break_interval_secs: 60,
            pre_break_warning_secs: 10,
            strict_break: false,
            ..Config::default()
        };
        assert!(cfg.validate().is_ok());
        let clock = sye_core::FakeClock::default();
        let mut sched = Scheduler::new(cfg, &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        clock.advance_secs(50);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);

        let probe_sock = live_sock.clone();
        let handle = std::thread::spawn(move || probe_running_daemon_status(&probe_sock));
        let deadline = Instant::now() + Duration::from_secs(2);
        while !handle.is_finished() && Instant::now() < deadline {
            assert_eq!(
                drain_ipc_requests(&worker, &mut sched, &mut host),
                LoopControl::Continue
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(handle.is_finished(), "probe thread timed out");
        let Ok(res) = handle.join() else {
            return Err("probe_running_daemon_status thread panicked".into());
        };
        assert!(matches!(
            res,
            DaemonStatusQuery::Running(snap) if snap.state == SchedulerState::PreBreak
        ));

        drop(worker);
        Ok(())
    }

    #[test]
    fn tray_events_gate_settings_reopen_update_and_stop_on_quit()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = WorkerTestDir::new("tray-gates")?;
        let cfg_path = dir.path().join("config.toml");
        let session_path = dir.path().join("session.toml");
        let insights_path = dir.path().join("insights.toml");
        let sock = dir.path().join("s.sock");
        let mut host = make_headless_host(&cfg_path, &session_path, &insights_path, &sock);
        let (tray_tx, tray_rx) = mpsc::channel();

        let valid_cfg = Config {
            short_break_interval_secs: 60,
            pre_break_warning_secs: 10,
            strict_break: false,
            ..Config::default()
        };
        assert!(valid_cfg.validate().is_ok());

        // 1. Waiting allows OpenSettings, Reopen, and UpdateApp.
        let clock = sye_core::FakeClock::default();
        let mut sched = Scheduler::new(valid_cfg.clone(), &clock, 1);
        let _ = sched.handle_event(SchedulerEvent::Start);
        tray_tx.send(TrayEvent::OpenSettings)?;
        tray_tx.send(TrayEvent::Reopen)?;
        #[cfg(not(feature = "msstore"))]
        tray_tx.send(TrayEvent::UpdateApp)?;
        assert!(drain_tray_events(&tray_rx, &mut sched, &mut host));
        assert_eq!(host.settings_open_requests, 2);
        #[cfg(not(feature = "msstore"))]
        assert_eq!(host.update_trigger_requests, 1);

        // 2. Waiting with pre_break_warning_secs == 0 past deadline blocks OpenSettings & Reopen.
        let zero_cfg = Config {
            pre_break_warning_secs: 0,
            ..valid_cfg.clone()
        };
        assert!(zero_cfg.validate().is_ok());
        let zero_clock = sye_core::FakeClock::default();
        let mut zero_sched = Scheduler::new(zero_cfg, &zero_clock, 1);
        let _ = zero_sched.handle_event(SchedulerEvent::Start);
        zero_clock.advance_secs(60);
        assert!(zero_sched.is_break_imminent());
        tray_tx.send(TrayEvent::OpenSettings)?;
        tray_tx.send(TrayEvent::Reopen)?;
        #[cfg(not(feature = "msstore"))]
        tray_tx.send(TrayEvent::UpdateApp)?;
        assert!(drain_tray_events(&tray_rx, &mut zero_sched, &mut host));
        assert_eq!(host.settings_open_requests, 2);
        #[cfg(not(feature = "msstore"))]
        assert_eq!(host.update_trigger_requests, 1);

        // 3. Unlocked PreBreak allows OpenSettings & Reopen while blocking UpdateApp.
        clock.advance_secs(50);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        tray_tx.send(TrayEvent::OpenSettings)?;
        tray_tx.send(TrayEvent::Reopen)?;
        #[cfg(not(feature = "msstore"))]
        tray_tx.send(TrayEvent::UpdateApp)?;
        assert!(drain_tray_events(&tray_rx, &mut sched, &mut host));
        assert_eq!(host.settings_open_requests, 4);
        #[cfg(not(feature = "msstore"))]
        assert_eq!(host.update_trigger_requests, 1);

        // 4. Held PreBreak stays allowed across the hold cap until remaining time expires.
        let _ = sched.handle_event(SchedulerEvent::PreBreakHold { held: true });
        clock.advance_secs(30);
        tray_tx.send(TrayEvent::OpenSettings)?;
        assert!(drain_tray_events(&tray_rx, &mut sched, &mut host));
        assert_eq!(host.settings_open_requests, 5);

        clock.advance_secs(33);
        let _ = sched.tick();
        assert_eq!(sched.state(), SchedulerState::PreBreak);
        tray_tx.send(TrayEvent::Reopen)?;
        assert!(drain_tray_events(&tray_rx, &mut sched, &mut host));
        assert_eq!(host.settings_open_requests, 6);

        // 5. Stale PreBreak past cap + remaining before tick() blocks OpenSettings & Reopen.
        clock.advance_secs(7);
        assert!(sched.is_break_imminent());
        tray_tx.send(TrayEvent::OpenSettings)?;
        tray_tx.send(TrayEvent::Reopen)?;
        assert!(drain_tray_events(&tray_rx, &mut sched, &mut host));
        assert_eq!(host.settings_open_requests, 6);

        // 6. Strict PreBreak blocks OpenSettings, Reopen, and UpdateApp.
        let strict_cfg = Config {
            strict_break: true,
            ..valid_cfg.clone()
        };
        assert!(strict_cfg.validate().is_ok());
        let strict_clock = sye_core::FakeClock::default();
        let mut strict_sched = Scheduler::new(strict_cfg, &strict_clock, 1);
        let _ = strict_sched.handle_event(SchedulerEvent::Start);
        strict_clock.advance_secs(50);
        let _ = strict_sched.tick();
        assert_eq!(strict_sched.state(), SchedulerState::PreBreak);
        assert!(strict_sched.tray_snapshot().menu_locked);
        tray_tx.send(TrayEvent::OpenSettings)?;
        tray_tx.send(TrayEvent::Reopen)?;
        #[cfg(not(feature = "msstore"))]
        tray_tx.send(TrayEvent::UpdateApp)?;
        assert!(drain_tray_events(&tray_rx, &mut strict_sched, &mut host));
        assert_eq!(host.settings_open_requests, 6);
        #[cfg(not(feature = "msstore"))]
        assert_eq!(host.update_trigger_requests, 1);

        // 7. Break blocks OpenSettings, Reopen, and UpdateApp.
        let break_clock = sye_core::FakeClock::default();
        let mut break_sched = Scheduler::new(valid_cfg, &break_clock, 1);
        let _ = break_sched.handle_event(SchedulerEvent::Start);
        let _ = break_sched.handle_event(SchedulerEvent::TakeBreak { kind: None });
        assert_eq!(break_sched.state(), SchedulerState::Break);
        tray_tx.send(TrayEvent::OpenSettings)?;
        tray_tx.send(TrayEvent::Reopen)?;
        #[cfg(not(feature = "msstore"))]
        tray_tx.send(TrayEvent::UpdateApp)?;
        assert!(drain_tray_events(&tray_rx, &mut break_sched, &mut host));
        assert_eq!(host.settings_open_requests, 6);
        #[cfg(not(feature = "msstore"))]
        assert_eq!(host.update_trigger_requests, 1);

        // 8. Quit stops draining immediately so trailing OpenSettings/Reopen in the same batch do not run.
        tray_tx.send(TrayEvent::Quit)?;
        tray_tx.send(TrayEvent::OpenSettings)?;
        tray_tx.send(TrayEvent::Reopen)?;
        assert!(!drain_tray_events(&tray_rx, &mut sched, &mut host));
        assert_eq!(sched.state(), SchedulerState::Quit);
        assert_eq!(host.settings_open_requests, 6);

        Ok(())
    }
}

# Safe Your Eyes Specification

## 1. Purpose and Scope

Safe Your Eyes is a desktop application that protects your eyes during computer use.
The application runs on macOS, Windows, and Linux.
The codebase uses Rust under the GPL-2.0-only license.
The break behavior follows SafeEyes.

## 2. Architecture

The Cargo workspace contains four crates and compiles into one binary named `safe-your-eyes`.

- `sye-core`: Pure Rust library with `BreakQueue`, `Scheduler`, automatic policies, `Config`, `SessionState`, a PCM WAV chime synthesizer, and the local IPC protocol.
- `sye-platform`: Operating system adapters for the system tray, idle time, `DoNotDisturb`, desktop notifications, audio playback, local IPC, and autostart.
- `sye-ui`: On-demand native graphical interface built with Native Shell (`longbridge/nsh` v0.8.1) for the break overlay and the Settings window.
- `sye-cli`: Single binary entry point that runs the background daemon, CLI commands, and internal UI subprocesses.

### 2.1 Process and Memory Design

1. The daemon runs on `std::thread` and `std::sync::mpsc` without `tokio`.
2. In the `Waiting` state, the daemon creates no graphics context and uses 0% GPU.
3. On macOS and Windows, `PlatformEventLoop` pumps main-thread operating system events without a window or GPU context.
4. On macOS, `PlatformEventLoop` forwards application reopen requests as `TrayEvent::Reopen`.
5. On macOS, `PlatformEventLoop` detects Login Item launches (`keyAELaunchedAsLogInItem`).
6. On macOS and Windows, `PlatformEventLoop` yields foreground activation rights to the break overlay and Settings child processes and brings an open Settings window to the foreground.
7. The daemon updates `TrayHandle` on each loop iteration when the tray snapshot changes.
8. On Linux and Windows, `TrayHandle` updates the native tray hover tooltip with the break countdown; on macOS, `TrayHandle` leaves `NSStatusBarButton.toolTip` unset and shows a lazy icon-anchored tooltip window only while the pointer hovers over the status item for at least 500ms, destroying that window as soon as hover ends or the menu opens.
9. On macOS, `TrayHandle` runs a timer in `NSEventTrackingRunLoopMode` to update the countdown while the menu stays open.
10. When the daemon needs to show a break overlay or the Settings window, the daemon resolves the executable symlink and starts a child process of `safe-your-eyes` with `--internal-overlay` or `--internal-settings`.
11. The daemon does not open the Settings window during `Break`, during `Quit`, or when `strict_break` locks tray controls. The daemon also ignores `IpcCommand::OpenSettings`, `TrayEvent::OpenSettings`, and `TrayEvent::Reopen` when `Scheduler::is_break_imminent()` is `true`.
12. When the child process exits, the operating system releases all graphics memory.

### 2.2 Safety and Build Rules

- The workspace forbids `unsafe` code by default (`unsafe_code = "forbid"`).
- Platform FFI code isolates required `unsafe` blocks inside `sye-platform` on Windows and macOS.
- Clippy denies `unwrap_used`, `expect_used`, `panic`, `todo`, and `unimplemented`.
- The release profile sets `opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, and `strip = "symbols"`.
- Linux builds require `libgtk-4-dev` and `pkg-config` for `nsh-platform-linux`.
- Linux tray and notification adapters use pure Rust `ksni` and `zbus`.

## 3. Terminology

Each concept uses one name across this specification and the source code.

| Concept | Rust Identifier | Definition |
|---|---|---|
| Break tier | `BreakType` | `Short` break or `Long` break. |
| Exercise entry | `BreakSpec` | Configuration entry with a name and optional interval or duration override. |
| Resolved break | `ResolvedBreak` | Break with final positive interval and duration values. |
| Staged break | `QueuedBreak` | Next break in the queue together with its wait time `wait_secs`. |
| Break queue | `BreakQueue` | Dual-tier queue with a 4:1 short-to-long ratio and random or sequential order. |
| Scheduler | `Scheduler` | Pure state machine that controls break cycles and policies. |
| Scheduler state | `SchedulerState` | One of seven states: `Start`, `Waiting`, `PreBreak`, `Break`, `Stopped`, `Quit`, `Resting`. |
| Scheduler event | `SchedulerEvent` | Discrete input passed to `Scheduler::handle_event`. |
| Scheduler action | `SchedulerAction` | Pure side-effect command returned by `Scheduler`. |
| Overlay request | `OverlayRequest` | Data sent to `sye-ui` to show a break overlay. |
| Overlay outcome | `OverlayOutcome` | Terminal result from the break overlay: `Completed`, `Skipped`, `Postponed`, `Closed`. |
| Strict break | `strict_break` | Option that hides the Skip control and locks tray controls during breaks. |
| Postpone | `Postpone` | Action that delays the current break by `postpone_duration_secs` without advancing `BreakQueue`. |
| Skip | `Skip` | Action that ends the current break early, advances `BreakQueue`, and omits the post-break chime. |
| Shortcut lock | `shortcut_disable_secs` | Initial seconds of a break that block `Skip` and `Postpone`. |
| Smart Pause | `SmartPausePolicy` | Policy that enters `Resting` on idle, credits short idle time back, or resets the cycle. |
| Do Not Disturb | `DoNotDisturbPolicy` | Policy that blocks breaks on battery, during meetings or games, in fullscreen windows, or on excluded window titles. |
| Skip limit | `SkipLimitPolicy` | Policy that counts consecutive skips or postpones and locks both actions at `max_skips`. |
| Theme mode | `ThemeMode` | Persisted Settings window theme: `System`, `Light`, or `Dark`. |
| Language mode | `LanguageMode` | Persisted interface language preference: `System`, `En`, or `Vi`. |
| Locale | `Locale` | Resolved active display language: `En` or `Vi`. |
| Configuration | `Config` | TOML configuration structure with `schema_version` and validation. |
| Session state | `SessionState` | Saved queue progress stored in `session.toml`. |
| Insights store | `InsightsStore` | Local daily break history stored in `insights.toml` with `INSIGHTS_SCHEMA_VERSION`. |
| Insights summary | `InsightsSummary` | Today and lifetime totals returned in `StatusSnapshot`. |
| Chime kind | `ChimeKind` | Synthesized WAV chime type: `PreBreak` or `PostBreak`. |
| IPC message | `IpcCommand`, `IpcResponse` | Single-line JSON messages exchanged between the CLI and the daemon. |
| Status snapshot | `StatusSnapshot` | Status payload for `--status --json` and the system tray. |
| Clock | `Clock` | Trait that supplies monotonic and Unix wall time to `Scheduler`. |
| Platform event loop | `PlatformEventLoop` | Main-thread operating system event loop adapter for the system tray and reopen events. |

## 4. Break Queue (`BreakQueue`)

`BreakQueue` manages two break tiers: `Short` and `Long`.

- `Short` breaks default to a 900-second (15-minute) interval, a 15-second duration, and 13 exercises.
- `Long` breaks default to a 4500-second (75-minute) interval, a 60-second duration, and 6 exercises.
- The default cadence runs four `Short` breaks before one `Long` break.

`BreakQueue` supports two ordering modes:

1. When `random_order` is `true`, `BreakQueue` shuffles each cycle with Fisher-Yates using an internal `SplitMix64` generator.
2. When `random_order` is `false`, `BreakQueue` steps through each list in configuration order and wraps at the end.

Each `BreakSpec` can override `interval_secs` or `duration_secs` for that exercise.
`BreakQueue` ignores any `BreakSpec` with an empty name or a zero resolved value.
When both `short_breaks` and `long_breaks` are empty, `BreakQueue::from_config` returns `None` and `Scheduler` stays in `Stopped`.

## 5. Scheduler State Machine (`Scheduler`)

`Scheduler` operates across seven states:

- `Start`: Initial state before the first timer starts.
- `Waiting`: Daemon counts down to the pre-break warning time. `Scheduler` rounds remaining countdown seconds up so the tray matches the pre-break banner.
- `PreBreak`: Daemon shows a pre-break notification that counts down each second for `pre_break_warning_secs` (default 10 seconds), then launches the break overlay and dismisses the notification. `NotifyPreBreak` carries `PreBreakControls` and `held`. `Scheduler` accepts `PreBreakPostpone`, `PreBreakSkip`, `PreBreakPause`, and `PreBreakHold` only in `PreBreak`, re-checks protection rules on arrival, and ignores banner commands in any other state. `PreBreakHold` pauses the countdown for up to `PRE_BREAK_HOLD_MAX_MS` (`60_000` ms) shared across pointer holds in one `PreBreak` cycle, and is ignored when `PreBreakControls` hides all buttons.
- `Break`: Daemon shows the break overlay for the exercise duration. The overlay subprocess reports when its window becomes visible and starts its countdown and animations together. `Scheduler` extends the fallback deadline during overlay startup and aligns it when the overlay becomes visible. This grace period prevents the daemon from closing the overlay before its countdown ends.
- `Stopped`: Daemon pauses by user request or because no valid exercises exist.
- `Resting`: Daemon pauses because the user is idle or the computer suspended.
- `Quit`: Terminal state that ignores all subsequent events.

`Scheduler` reads time through the `Clock` trait (`now_monotonic` and `now_wall_unix`).
Every event handler runs synchronously and returns a list of `SchedulerAction` values for the host loop.

### 5.1 Manual Breaks (`TakeBreak`)

1. `TakeBreak` runs only when `Scheduler` is in `Waiting`.
2. `TakeBreak` skips `PreBreak` and enters `Break` directly.
3. The user can request the next scheduled break (`None`), a `Short` break, or a `Long` break.

### 5.2 Timed and Indefinite Pause (`Disable` and `Enable`)

1. `Disable` with a positive duration moves `Scheduler` to `Stopped` and resumes `Waiting` when the timer expires.
2. `Disable` with no duration or `0` keeps `Scheduler` in `Stopped` until `Enable` or a daemon restart.
3. When `Scheduler` is in `PreBreak` or `Break`, `Disable` emits `DismissNotification` or `CloseOverlay` before entering `Stopped`.

### 5.3 Natural Rest and Suspend Reset (`Resting`)

1. On entry to `Resting`, `Scheduler` records monotonic time, wall time, and remaining countdown seconds.
2. On exit from `Resting`, `Scheduler` computes elapsed rest as the larger of wall delta and monotonic delta.
3. When elapsed rest exceeds the next `Long` break duration, `Scheduler` calls `BreakQueue::skip_long_break()` and starts a new wait cycle.
4. Otherwise, `Scheduler` resumes the saved countdown.

## 6. Break Protections

- `strict_break`: When `true`, `Scheduler` rejects `Skipped` and all pre-break banner commands, the overlay hides the Skip button, the pre-break banner hides all three action buttons, and the tray locks controls during `PreBreak` and `Break`.
- `allow_postpone`: Defaults to `true`. When `true`, the user can delay the break by `postpone_duration_secs` (default 300 seconds) from either the pre-break banner or the overlay without advancing `BreakQueue`. When `false`, both surfaces hide Postpone and `Scheduler` rejects `Postponed` and `PreBreakPostpone`.
- `Skip`: When permitted, `Scheduler` advances `BreakQueue`, closes the overlay or dismisses the pre-break banner, and skips the post-break chime.
- `shortcut_disable_secs`: During the first seconds of `Break` (default 2 seconds), `Scheduler` and the overlay reject `Skipped` and `Postponed` to prevent accidental key presses. On the pre-break banner, buttons accept clicks only after the 320ms entrance animation plus a 500ms arming delay (`820ms` total).

## 7. Automatic Policies

### 7.1 `SmartPause`

1. In `Waiting`, when OS idle time reaches `idle_threshold_secs` (default 300 seconds), `SmartPausePolicy` returns `PauseResting`.
2. When user activity resumes during `Resting`, the policy calculates total idle duration.
3. When idle duration is less than `short_break_interval_secs`, the policy returns `ResumeCreditBack` to shift the next break forward. The shift includes the idle time before `Resting` started, up to the time the current countdown ran.
4. When idle duration is greater than or equal to `short_break_interval_secs`, the policy returns `ResumeResetCycle`.
5. When `postpone_if_active` is `true` and the user acts during the final 2 seconds before `Break`, `Scheduler` stays in `PreBreak`, dismisses any active pre-break banner once, and defers `Break` by 2 seconds without repeating the pre-break notification or chime.

### 7.2 `DoNotDisturb`

`Scheduler` evaluates `DoNotDisturbPolicy` before entering `PreBreak` and again before entering `Break`.
When `DoNotDisturbPolicy` blocks a break, `Scheduler` skips the current break, dismisses any active pre-break notification, advances `BreakQueue`, and starts the next wait cycle.
`do_not_disturb.while_gaming` and `do_not_disturb.while_in_meeting` both default to `true` and remain active even when `do_not_disturb.enabled` is `false`.

`DoNotDisturbPolicy` evaluates rules in fixed priority order:

1. If `enabled`, `while_gaming`, and `while_in_meeting` are all `false`, return `Allow`.
2. If `enabled` is `true`, `while_on_battery` is `true`, and the battery is discharging, block with `OnBattery`.
3. If `enabled` is `true` and the active window class or process name matches `skip_break_windows` (case-insensitive), block with `SkipWindow`.
4. If `while_in_meeting` is `true` and meeting detection matches (`is_meeting_context`), block with `Meeting` unless every identified meeting app (mapping active call helpers such as `cpthost` to their parent app) matches `take_break_windows` (case-insensitive).
5. If the active window class or process name (or active call helper parent app) matches `take_break_windows` (case-insensitive), return `Allow` even in fullscreen or gaming mode.
6. If `enabled` is `true` and the active window is fullscreen, block with `Fullscreen`.
7. If `while_gaming` is `true` and gaming detection matches (`is_gaming_context`), block with `Gaming`.
8. If `enabled` is `true` and the operating system reports Do Not Disturb (`system_inhibited`), block with `SystemInhibited`.
9. Otherwise, return `Allow`.

Gaming detection (`is_gaming_context`) combines zero-permission operating system signals with foreground and background process checks while excluding game launchers and game editors:

- On Windows, `SystemDndProvider` checks `SHQueryUserNotificationState` (`QUNS_RUNNING_D3D_FULL_SCREEN` sets `game_detected` and `is_fullscreen`, `QUNS_BUSY` sets `is_fullscreen`, `QUNS_PRESENTATION_MODE` sets `system_inhibited`), reads the foreground executable path with `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` and `QueryFullProcessImageNameW`, and scans visible windows with `EnumWindows` for background games.
- On macOS, `SystemDndProvider` reads `NSWorkspace.sharedWorkspace.frontmostApplication` and `runningApplications` metadata (`localizedName`, `executableURL`, and `Info.plist` `LSApplicationCategoryType` for game categories) and checks `CGDisplayIsCaptured(CGMainDisplayID())` without Accessibility or Automation permissions. System Events AppleScript runs only when fullscreen DND (`do_not_disturb.enabled`) is enabled.
- On Linux, `SystemDndProvider` checks Feral GameMode (`com.feralinteractive.GameMode.ClientCount > 0` over session D-Bus for both X11 and Wayland), reads `_NET_WM_PID` `/proc/<pid>/{exe,comm,environ}`, and scans user processes in `/proc` for Steam, Proton, Lutris, Heroic, or known game executables.
- `sye-core` (`is_gaming_candidate`) matches common game library executable paths, game engine window classes (`steam_app_*`, `UnrealWindow`, `UnityWndClass`, `RiotWindowClass`, `Valve001`, `CryENGINE`, `gamescope`, `retroarch`, `lwjgl`), and known standalone game executable names.

Meeting and call detection (`is_meeting_context`) combines zero-permission operating system signals with active call helper process checks and excludes recording tools, speech services, DSP effects, and virtual devices:

- On Windows, `SystemDndProvider` reads `CapabilityAccessManager\ConsentStore` (`microphone` and `webcam` for UWP and `NonPackaged` entries started during the current boot session), queries WASAPI `IAudioSessionManager2` (`eCapture` active sessions plus `eRender` `eCommunications` sessions when a distinct communication endpoint is active or a known communication app owns the session), and scans visible windows with `EnumWindows` for active call helpers or meeting titles.
- On macOS, `SystemDndProvider` uses `CoreAudio` to find microphone input:
  - It reads the input devices from `kAudioHardwarePropertyDevices`. It ignores virtual devices (`kAudioDeviceTransportTypeVirtual`).
  - It reads `kAudioAggregateDevicePropertyActiveSubDeviceList` for each aggregate device (`kAudioDeviceTransportTypeAggregate` or `kAudioDeviceTransportTypeAutoAggregate`). It ignores an aggregate device that has no physical input sub-device.
  - It keeps an aggregate device when it cannot read the sub-device list. Private aggregate devices of VoiceProcessingIO can have a sub-device list that it cannot read.
  - It reads `kAudioDevicePropertyDeviceIsRunningSomewhere` for each physical input device. When no physical microphone operates, it does not examine the processes. Thus, system audio taps cannot start meeting detection.
  - On macOS 14.2 and later, it reads the processes from `kAudioHardwarePropertyProcessObjectList`. For each process with input, it reads `kAudioProcessPropertyDevices` in the input scope.
  - It ignores a process that has no input device. This rule prevents a false detection when a duplex headset or audio interface plays audio.
  - It ignores a process that uses only virtual input devices when no process uses a physical input device. Thus, a virtual microphone on a physical microphone (for example, Krisp with Zoom) starts meeting detection.
  - On macOS before 14.2, the process list is not available. Then, an operating physical microphone starts meeting detection.
- On macOS, `SystemDndProvider` also queries `CoreMediaIO` (`kCMIOHardwarePropertyDevices`) for active non-virtual cameras and checks `NSWorkspace.sharedWorkspace.runningApplications` for active call helper processes without Microphone, Camera, Accessibility, or Screen Recording permissions.
- On Linux, `SystemDndProvider` queries `pactl list source-outputs` (ignoring monitor meters and DSP filter streams, falling back to `/proc/asound/card*/pcm*c/sub*/status` when `pactl` is unavailable) and `pactl list sink-inputs` (`phone` or `communication` media roles), scans `/proc/<pid>/fd` for user processes holding `/dev/video*`, and inspects X11 window titles and `_NET_WM_PID` processes without `unsafe` code.
- `sye-core` (`is_meeting_context`, `is_excluded_meeting_process`, `is_excluded_virtual_device`, `call_helper_owner_app`, `is_active_call_helper_process`, and `is_meeting_window_title`) filters non-call audio tools and virtual devices, maps active call helpers such as `cpthost` to `zoom`, and matches active meeting titles in supported browsers and communication apps while ignoring idle chat views, landing pages, documentation, and pricing pages.

### 7.3 `LimitConsecutiveSkipping`

1. `limit_consecutive_skips.enabled` defaults to `false` and `max_skips` defaults to `2`.
2. Each accepted `Skip`, `Postpone`, `PreBreakSkip`, or `PreBreakPostpone` increments `consecutive_skips` by 1. `PreBreakPause` does not increment `consecutive_skips`.
3. When `enabled` is `true` and `consecutive_skips >= max_skips`, `Scheduler` disables `Skip` and `Postpone` on the next break across both the overlay and the pre-break banner, while keeping the pre-break `Pause` button available.
4. Completing a break resets `consecutive_skips` to 0.
5. When `enabled` is `true` and `consecutive_skips > 0`, the overlay shows a status note with the skip count.

## 8. Configuration and Session Persistence

The application stores configuration in `config.toml` with `schema_version = 2`.
`Config::validate` validates:

- `schema_version` equals 2.
- Break intervals, break durations, `postpone_duration_secs`, and `smart_pause.idle_threshold_secs` are at least 1.
- `pre_break_warning_secs` is less than `short_break_interval_secs`.
- `fade_in_ms` allows `0` to disable the overlay fade-in animation.
- `audible_alert.volume` is between 0 and 100 (`audible_alert.pre_break` defaults to `false` and `audible_alert.post_break` defaults to `true`).
- `limit_consecutive_skips.max_skips` is at least 1 when enabled.
- Every `BreakSpec` has a non-empty name and positive overrides.

When `config.toml` is missing or invalid, `Config::load_or_default` returns `Config::default()` so the daemon still starts.
When `Config::from_toml_str` reads a `schema_version = 1` configuration, it sets `allow_postpone = true` and upgrades `schema_version` to `2` in memory. On startup, the daemon calls `Config::migrate_file` to rewrite `schema_version = 1` files to `schema_version = 2` once. If that file write fails, the daemon logs a warning to stderr and continues with the in-memory migrated configuration.
`Config` stores `theme` (`system`, `light`, or `dark`) with default `system`.
When `config.toml` omits `theme`, `Config` defaults `theme` to `system` without increasing `schema_version`.
`Config` stores `language` (`system`, `en`, or `vi`, with `auto` accepted as an alias for `system`) with default `system`.
When `config.toml` omits `language`, `Config` defaults `language` to `system` without increasing `schema_version`.
When `language` is `system`, `sye-platform` detects the operating system locale (`AppleLanguages` on macOS, `GetUserPreferredUILanguages` and `GetUserDefaultLocaleName` on Windows, and `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, and `LANG` on Linux with gettext precedence, where a `C` or `POSIX` message locale ignores `LANGUAGE`) and falls back to `En` for unsupported locales.
`sye-core` translates the 13 default short exercise names and 6 default long exercise names dynamically according to the active `Locale` while keeping custom or edited exercise names unchanged.
CLI output remains in English to preserve script and E2E compatibility.
The Settings window shows `ConfigError` messages in the active `Locale`.
When `persist_state` is `true`, the daemon writes `SessionState` to `session.toml` using `BreakQueue::persisted_short_index()` and `BreakQueue::persisted_long_index()` so restarts resume at the staged break.
The daemon records completed, skipped, and postponed breaks in `insights.toml` (`InsightsStore` with `INSIGHTS_SCHEMA_VERSION = 1`) in the same directory as `session.toml` and `update.toml`.
`InsightsStore` keeps all `YYYY-MM-DD` local-date entries without a 90-day retention cap and sends no data over the network.
When `insights.toml` is missing or unreadable, `InsightsStore::load_or_default` returns an empty store so the daemon keeps running. When `insights.toml` has a TOML syntax error, the daemon copies it to `insights.toml.bak` before persisting new records. When `insights.toml` has an unsupported `schema_version`, the daemon skips disk writes to preserve the file until the user upgrades or clears insights.
`Config.autostart` defaults to `true`.
On the first non-headless launch (when `config.toml` does not exist yet), the daemon registers the login item with `sync_system_autostart` and saves the initial `config.toml` so later launches keep respecting operating system startup changes.
When `autostart` is `true`, `sye-platform` registers a per-user operating system login item:

- On macOS `.app` bundles with the default configuration path, `sye-platform` registers `SMAppService.mainApp` (`ServiceManagement.framework`). In this mode, `sye-platform` also deletes any legacy `~/Library/LaunchAgents/io.github.safeyoureyes.SafeYourEyes.plist` file.
- On macOS with a custom `--config` path, `sye-platform` writes `~/Library/LaunchAgents/io.github.safeyoureyes.SafeYourEyes.plist` with `--background` and `AssociatedBundleIdentifiers`.
- On Linux, `sye-platform` writes `~/.config/autostart/safe-your-eyes.desktop` with `--background`.
- On Windows, `sye-platform` writes the `"Safe Your Eyes"` `REG_SZ` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` with `--background` (and strips any `\\?\` verbatim path prefix), clears any disabled entry in `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run`, and deletes any legacy `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup\safe-your-eyes.cmd` file.

When `autostart` is `false`, `sye-platform` unregisters or deletes that login item.
On macOS `.app` bundles and on Windows with the default configuration path, `query_system_autostart` reads the operating system startup state (`SMAppService` on macOS, `Run` and `Explorer\StartupApproved\Run` on Windows).
When the user changes `Launch at login (startup)`, the Settings window saves `config.toml` and updates the login item immediately.

## 9. Audio Chime, Notifications, and Local IPC

### 9.1 WAV Chime Synthesizer and Pre-Break Notifications

`sye-core` synthesizes 16-bit mono PCM RIFF/WAVE bytes at 22050 Hz for `PreBreak` and `PostBreak`.
Each chime uses a smooth attack and exponential decay envelope to prevent clicks.
Volume clamps to 0 through 100, and volume 0 produces a valid silent WAV buffer.
`sye-platform` plays the buffer without blocking via `pw-play`, `paplay`, or `aplay` on Linux, `afplay` on macOS, and `PlaySoundW` on Windows.
On macOS, `OsNotifier` shows a lazy non-activating Cozy `NSPanel` banner centered horizontally on the active display's full frame, clamped inside its `visibleFrame`, at the top of the `visibleFrame` (`16px` margin, `16px` circular corner radius) with a 320ms Cozy ease-out (`cubic-bezier(0.22, 1, 0.36, 1)`) slide-and-fade entrance and a 220ms Cozy ease-in (`cubic-bezier(0.4, 0, 1, 1)`) slide-and-fade exit, and destroys the panel after dismissal.
On Windows, `OsNotifier` shows a lazy per-monitor-DPI-aware, topmost, non-activating Win32 layered popup banner at the top-center of the work area on the display under the cursor (`16px` margin, DWM rounded corners with `DWMWA_BORDER_COLOR` disabled during active countdowns on Windows 11 and square corners on Windows 10) with the same 320ms entrance and 220ms exit slide-and-fade animations, and destroys the window on dismissal.
On macOS and Windows, the banner selects the display under the pointer when it opens. It stays anchored to that display until dismissal instead of moving across displays with the pointer.
Both platforms slide the banner by a fixed `24px` offset.
When the operating system enables Reduce Motion, both platforms animate opacity only without sliding.
On macOS and Windows, the pre-break banner applies the complete Cozy Design System (`bg-surface`, `bg-muted`, `border-emphasized`, `text-primary`, `text-secondary`, 4px spacing grid, zero pure `#FFFFFF` or `#000000`), follows `Config.theme` (`System`, `Light`, or `Dark`), and uses a two-tier layout when action buttons are enabled: the top row shows the app icon, break type, exercise name, and a Cozy countdown pill badge (`<N>s` under 1 minute, `M:SS` from 1 minute to under 100 minutes, `<N>m` at 100 minutes or more, prefixed with a vector pause icon while held), and the bottom row shows up to three equal-width action buttons (`Postpone <N> min/s` in borderless accent style, `Skip`, and `Pause ▾` in `bg-muted` bordered style, all with hover/pressed states and pointing-hand cursor).
Clicking `Pause ▾` expands a three-item inline row (`30 minutes`, `1 hour`, `Until I resume`) below a `1px` divider inside the banner window rather than opening an OS modal menu that would block the daemon loop.
Hovering the banner card or keeping the inline `Pause` menu open sends `BannerCommand::Hold(true)` to pause the countdown up to the 60-second `PreBreak` hold cap, and sends `BannerCommand::Hold(false)` when the pointer leaves.
A banner that appears under a still pointer does not hold until the pointer moves.
A banner that is sliding out never holds.
The scheduler ignores a hold while no pre-break banner is visible.
A notice that turns into a pre-break banner in place re-arms its buttons with the same delay as a new banner.
A 3px rounded perimeter stroke sits directly on the card border path over a `1px` `border-emphasized` outline, starting full at the top-center and draining clockwise to `0%` over the remaining warning window (double-width `CAShapeLayer` `strokeStart` animation clipped inside `card_view` and `stroke_view` over an inset surface view with Retina `contentsScale` on macOS, and a 60fps `WM_TIMER` with double-buffered outer-perimeter GDI `ExtCreatePen` + `Polyline` over an inset surface fill on Windows), steps once per second when Reduce Motion is enabled, and freezes while held.
The countdown pill badge uses the Cozy yellow badge palette above 3 seconds and transitions to the Cozy accent palette (`ACCENT`, `FOCUS_RING`, and `ON_ACCENT`) at 3 seconds or less (`160ms` Cozy ease-out on macOS when Reduce Motion is off), while the progress stroke switches from `accent` to `focus-ring`.
The banner sets a spoken accessibility label without a static countdown number when it opens or changes title or exercise, avoiding repeated screen reader announcements every second.
On macOS and Windows, clicking the body of a pre-break banner does not dismiss it; only transient `show_notice` banners close on click.
On Linux, `OsNotifier` updates the active `notify-rust` notification in place each second with a freedesktop `value` progress hint (0 to 100), attaches up to three freedesktop actions (`postpone`, `skip`, `pause_30m`) according to §6 and §7.3 without a dropdown menu, top-center placement, slide animation, or border progress stroke, and stops countdown updates for that cycle if the user dismisses the notification without choosing an action.

### 9.2 Local IPC Protocol

The CLI and the daemon communicate over a local socket (Unix domain socket on Linux and macOS, named pipe on Windows).
Each message is one JSON line ended by `\n` (NDJSON) with a 16384-byte maximum length.
Supported commands are `Status`, `Enable`, `Disable`, `TakeBreak`, `ClearInsights`, `OpenSettings`, and `Quit`.
`IpcCommand::ClearInsights` clears all entries in `InsightsStore` and writes the empty store to `insights.toml`, rolling back in memory if the file write fails.
The daemon accepts connections in non-blocking mode so `Scheduler::tick()` never stalls behind IPC polling.

## 10. Cozy Design System and Native UI (`sye-ui`)

`sye-ui` renders native desktop controls through `longbridge/nsh` (AppKit on macOS, Win32 and Direct2D on Windows, GTK 4 on Linux).
The visual tokens, contrast pairs, component patterns, and motion presets follow the [Cozy Design System](https://github.com/tunglt1810/cozy) (`v0.2.0`: `tokens/cozy.tokens.json`, `css/effects.css`, `docs/motion.md`, `docs/patterns.md`) together with Astryx layout rules (`meta/astryx`).
Border radii deviate from `tokens/cozy.tokens.json` to align with the native macOS window frame (§10.2).
All visual tokens and motion presets live in `crates/sye-ui/src/theme.rs` using `AdaptiveColor` for Light, Dark, and System modes.
All reusable controls live in `crates/sye-ui/src/ui.rs`.

### 10.1 Cozy Color Tokens

The palette avoids pure `#FFFFFF` and `#000000` to reduce eye strain.
Primary coral buttons pair with dark espresso text to keep WCAG AAA contrast (7.55:1 to 7.64:1).
All four status colors (including v0.2.0 light `warning` `#B87A12`) reach at least 3:1 on `bg-body` and `bg-surface`.
Status banners and destructive buttons pair `warning-muted` / `error-muted` fills with `on-warning-muted` / `on-error-muted` text from `tunglt1810/cozy`.

| Token | Light Mode | Dark Mode | Role |
|---|---|---|---|
| `BACKGROUND_BODY` | `#FAEBDA` | `#18140E` | Main canvas (`bg-body`) |
| `BACKGROUND_SURFACE` | `#FBF1E1` | `#231D16` | Unified Form Card, inputs, secondary buttons, and sticky toolbar (`bg-surface`) |
| `BACKGROUND_MUTED` | `#F3DFC8` | `#30261D` | Quiet emphasis surface (`bg-muted`) |
| `TRACK` | `#E6D2BC` | `#30271E` | Switch and progress tracks (`track`) |
| `SIDEBAR_BG` / `SIDEBAR_ACTIVE` | `#C3CBB9` / `#F8E8D3` | `#29332A` / `#404A41` | Floating Sage Sidebar and active indicator pill (`nav-bg`, `nav-active`) |
| `SIDEBAR_TEXT` / `SIDEBAR_TEXT_MUTED` | `#403B26` / `#55503A` | `#FFFEF7` / `#B8C4B6` | Sidebar labels and version caption (`nav-text`, `nav-text-muted`) |
| `ACCENT` / `ON_ACCENT` | `#EF8F63` / `#261101` | `#EE8F64` / `#18140E` | Primary CTA fill and WCAG AAA text (`accent`, `on-accent`) |
| `FOCUS_RING` | `#A84A24` | `#F2A57E` | Input focus outline (`focus-ring`) |
| `TEXT_PRIMARY` / `TEXT_SECONDARY` | `#261101` / `#5B4C3B` | `#FFFEF7` / `#C2B7B1` | Primary headings, labels, and supporting text |
| `TEXT_DISABLED` | `#968574` | `#70655C` | Placeholders, input hover border, and disabled controls |
| `WARNING` / `ERROR` | `#B87A12` / `#C8433B` | `#F5C156` / `#F27B70` | Status accents and banner outlines (v0.2.0, >= 3:1 contrast) |
| `WARNING_SOFT` / `ON_WARNING_MUTED` | `#FAE1B5` / `#6B4408` | `#443A26` / `#FCE09B` | Warning status banners |
| `ERROR_SOFT` / `ON_ERROR_MUTED` | `#F9CFC8` / `#7E211C` | `#472826` / `#F9BEB8` | Error banners and destructive actions |
| `HEADING_HIGHLIGHT` | `#FAD3B9` | `#7D4737` | Heading highlighter stroke (`mark-peach`) |
| `KPI_SAGE` | `#E2DEC4` / `#7EAB9A` | `#31392C` / `#5E8C7A` | Short Break summary card |
| `KPI_PEACH` | `#FBCBB4` / `#F48A65` | `#432F28` / `#E5866B` | Long Break summary card |
| `KPI_BUTTER` | `#FAE1B5` / `#FAC76A` | `#443A26` / `#D9A74E` | Exercises summary card |
| `KPI_MIST` | `#D2D7DA` / `#A2B3C1` | `#2B333D` / `#6D8296` | Skip Limit summary card |

### 10.2 Shape, Motion, and Screens

- Concentric Cozy border radii align with the 16pt native macOS window frame and 8pt outer Settings padding: `8px` (elements and sidebar navigation items), `10px` (Form Card, QR container, Pastel KPI cards, and Floating Sage Sidebar), `28px` (overlay card), and `9999px` (pill controls).
- Motion follows `tunglt1810/cozy` v0.2.0.
- `COZY_SPRING` (`stiffness: 420`, `damping: 32`, `mass: 0.9`) moves the sliding sidebar indicator and the centered switch knob (`3pt` symmetrical inset, `18pt` horizontal travel).
- `COZY_EASE` (`cubic-bezier(0.22, 1, 0.36, 1)`) drives staggered list-item entrances on tab switch (`10px` rise, `260ms`, `28ms` step capped at row 12), overlay dialog scale-in (`0.98 -> 1.0`, `200ms`), and highlighter sweeps (`380ms`).
- The Settings window skips staggered list-item entrances on initial window load and during in-place exercise edits.
- Cozy Circular Theme Reveal expands a circle from the theme toggle button to the farthest window corner (`480ms`, `cubic-bezier(0.4, 0, 0.2, 1)`) whenever the resolved Light or Dark appearance changes and `reduce_motion()` is `false`.
- On macOS, the reveal pins a snapshot `CALayer` of the previous theme above the live view tree and animates an even-odd `CAShapeLayer` mask so the window switches with zero blank-frame flash.
- On Linux and Windows, the reveal wraps the Settings content root in `nsh`'s `shader_transition()` WGSL shader (`THEME_REVEAL_WGSL`).
- Toggling the theme writes `Config.theme` to `config.toml` immediately without saving unsaved form edits.
- Toggling the language writes `Config.language` to `config.toml` immediately and updates the Settings window, system tray, desktop notifications, and subsequent break overlays in place.
- A theme-only or language-only configuration reload keeps the daemon's active break countdown unchanged.
- Pressable pills scale to `0.97` on press.
- All animations stop when the operating system enables Reduce Motion (`reduce_motion()`).
- The break overlay opens a borderless `WindowFrameStyle::None` window at `WindowLevel::AboveDock` across `Workspaces::All`.
- On macOS, the break overlay uses `ActivationPolicy::Accessory`.
- On macOS and Windows, the break overlay covers the full bounds of the primary display.
- On Linux, the break overlay uses `WindowMode::FullScreen` on the primary display.
- On additional displays, the break overlay opens secondary `WindowKind::Popup` windows that display the same Cozy break card and `Postpone (Space)` / `Skip (Esc)` controls.
- The break overlay focuses the primary window on launch.
- The break overlay uses dark-roast colors (`#18140E` canvas and `#231D16` card).
- The break overlay fades in over `fade_in_ms` with a `0.98 -> 1.0` scale-in.
- The break overlay shows the embedded app icon, exercise title, tabular-numeral `MM:SS` countdown, remaining-time progress bar, shortcut lock notice, and secondary `Postpone (Space)` and `Skip (Esc)` pills.
- The break overlay progress bar shrinks symmetrically toward the center from `100%` to `0%`, exposes `AccessibilityRole::Progressbar`, and steps once per second when the operating system enables Reduce Motion.
- The Settings window uses `TitleBarStyle::Hidden` (`36pt` height) so the titlebar matches the active Cozy theme.
- On macOS, the Floating Sage Sidebar places the window traffic lights inside its top-left area.
- On Windows and Linux, the Settings window reserves reactive top-right clearance for native window controls.
- The Settings window takes focus on launch to appear in front of the active application. It does not activate or take focus during `Break`, during the last second of `PreBreak`, or when the running daemon does not reply.
- The Settings window opens directly in the saved `Config.theme` mode with zero flash.
- The Floating Sage Sidebar has a matching `1px` border and switches between `Timing`, `Policies`, `Exercises`, `Insights`, and `About & Support`.
- Switching Settings tabs resets the Form Card scroll offset to the top.
- When `strict_break` is `true`, the `Policies` screen sets `limit_consecutive_skips.enabled` to `false` and disables `Limit consecutive skips` and `Max consecutive skips`.
- When `strict_break` is `true`, the `Skip Limit` KPI card shows `Strict`.
- The fixed page header shows the active screen title (`Timing`, `Policies`, `Exercises`, `Insights`, or `About & Support`) with the animated highlighter bar on the left, a live daemon countdown badge, a Cozy language toggle pill (`Auto`/`Tự động`, `EN`, `VI` with globe SVG icon), and the Cozy theme toggle pill (`Theme: System`, `Theme: Light`, `Theme: Dark` with vector SVG icon) on the right, and four Pastel KPI summary cards below.
- The live daemon countdown badge uses Cozy v0.2.0 category badge tokens (`green`, `yellow`, `orange`, `blue`, and `gray`), pairs each scheduler state with a vector SVG icon, separates the status label from the bold tabular-numeral `MM:SS` countdown chip, and exposes `AccessibilityRole::Timer` with a spoken label in whole minutes ("less than a minute" under 1 minute, "Break starting soon" during the pre-break warning), so the label changes at most once per minute.
- The unified rounded Form Card contains the scrollable form and the clipped sticky toolbar with automatic save status and a `Reset to defaults` button.
- Every valid change in the Settings window saves `config.toml` immediately. Invalid input shows a validation banner and keeps the last valid `config.toml` on disk. While the Settings window is open, the daemon checks the `config.toml` modification time every second and applies a changed configuration.
- The `Reset to defaults` button is disabled while the configuration matches `Config::reset_to_default()` and activates with the accent style when any setting differs from default. Pressing `Reset to defaults` restores defaults and saves immediately.
- The Floating Sage Sidebar shows the installed version (`v<version>`) at the bottom. When a newer stable release is available, the sidebar shows a clickable pill badge with a download icon and `v<latest>`. Clicking the badge opens `About & Support` and starts the platform update action (self-update on writable Linux and Windows installations, or opening the download page on macOS and read-only installations).
- The About & Support tab shows the **Updates** section above the **Buy Me a Coffee** link and QR code for `https://buymeacoffee.com/bbeeezzzzz`. The **Updates** section provides the `Check automatically` switch (`Config.check_for_updates`), `Check for Updates`, and either `Update & Restart` or a link to `https://tunglt1810.github.io/safe-your-eyes/`.
- The `Insights` tab sits fourth in `SettingsTab::ALL` without adding KPI cards below the shared header. It shows a two-row summary card (`Today` and `Total eye rest time`), a 7-day completed-breaks bar chart (or an empty-history state when all seven days equal zero), and a local-only privacy note. Its `Clear history` button uses two-step inline confirmation (`Cancel` and `Confirm clear?`) and sends `IpcCommand::ClearInsights` to a running daemon, or writes an empty `InsightsStore` directly to `insights.toml` when the daemon is not running.
- Headless UI tests validate both screens in CI using `nsh_testing::Headless`.

### 10.3 Update Detection and Hybrid Updates

1. When `Config.check_for_updates` is `true` and `--headless` is not set, the daemon checks for a newer stable GitHub Release on a background thread. The first check runs 15 seconds after startup if the cached check is due, and subsequent checks run every 12 hours. The daemon saves the result in `update.toml` next to `session.toml`.
2. Update checks query the GitHub Releases API and fall back to the `releases/latest` redirect URL if the API fails. Draft releases and pre-release tags that contain `-` are ignored.
3. When a newer stable release exists, `TrayHandle` inserts an `Update available (v<latest>)` item into the tray menu. The daemon polls `update.toml` every 500ms so a manual check in the Settings window updates the tray menu while the Settings window stays open. `TrayHandle` disables the item during `PreBreak`, `Break`, or `Quit`, when `strict_break` locks tray controls, or during an update. The daemon ignores `TrayEvent::UpdateApp` in those states or when `Scheduler::is_break_imminent()` is `true`.
4. On Windows and Linux with a writable executable directory, triggering an update downloads the platform binary and `SHA256SUMS.txt` and verifies the SHA-256 checksum. After verification, the app replaces the executable atomically and restarts the daemon after it releases the IPC socket. On Windows, the app keeps the previous executable as a `.old` backup. The new daemon starts before the previous process stops, so the new daemon cannot delete the backup at that start. The app deletes the backup at the subsequent start.
5. On macOS, on read-only installations, or after a self-update error, the app opens the public GitHub Pages download URL (`https://tunglt1810.github.io/safe-your-eyes/`). When Homebrew Cask is detected on macOS, the app also shows the `brew upgrade --cask safe-your-eyes` command.
6. Building with the `msstore` Cargo feature (`--features msstore`) disables all in-app update behavior for Microsoft Store MSIX packages: the daemon does not run background update checks or binary replacement, `TrayHandle` omits the update menu item, the sidebar omits the update badge, and the `About & Support` tab shows `"Updates are managed by Microsoft Store."` while keeping the `Support Safe Your Eyes` section.

### 10.4 Feedback

1. The About & Support tab shows the **Feedback** section on all builds, including builds with the `msstore` feature.
2. The section has a message field (1 to 2000 characters) and an optional contact field (maximum 200 characters).
3. `Send Feedback` is disabled while the input is not valid and while the app sends feedback.
4. The app sends feedback only when the user presses `Send Feedback`.
5. The app sends an HTTPS `POST` request with JSON to `FEEDBACK_URL`. The JSON fields are `message`, `contact`, `app_version`, `os`, `arch`, and `locale`.
6. After a successful request, the app clears the message field. After a failed request, the app keeps the input and shows an error banner.
7. The Worker in `workers/feedback` validates each request and writes the fields to a Cloudflare D1 database.
8. The Worker limits each IP address to 3 requests in 60 seconds. Cloudflare applies the limit separately in each location. The Worker does not save the IP address.
9. Each day, the Worker deletes feedback that is older than 12 months.
10. Each day, if there is new feedback, the Worker sends one email to the maintainer through Resend. The email contains only the number of new messages. If the email request fails, the Worker tries again the next day.

## 11. CLI Contract (`safe-your-eyes`)

Global options:

- `--config <PATH>`: Override the TOML configuration file path.
- `--socket <PATH>`: Override the local IPC socket or pipe name.
- `--headless`: Run the daemon without the system tray or GUI subprocesses.
- `--background`: Start the daemon silently in the system tray without opening the Settings window.
- The argument parser ignores macOS LaunchServices `-psn_*` arguments with a non-empty suffix.

Modes and control flags:

- No control flag: Start the single-instance daemon. When the user omits `--headless` and `--background` and macOS did not launch the process as a Login Item (`keyAELaunchedAsLogInItem`), the daemon opens the Settings window after startup and keeps the system tray active. The daemon reloads `config.toml` when the Settings window saves changes or closes. While the Settings window is closed, the daemon checks `config.toml` every second and applies outside edits. During `PreBreak` or `Break`, the daemon applies outside edits after the break ends. The daemon ignores an invalid `config.toml` and prints one warning to stderr for each change of the file. If a daemon already listens on `--socket` with a different version (or omits `daemon_version`) and is not in `PreBreak` or `Break`, a non-headless launch stops the older daemon cleanly and takes over the socket. A Settings subprocess started by an older daemon triggers this handoff automatically. Otherwise, the CLI sends `IpcCommand::OpenSettings` (unless `--headless` or `--background` is present), prints `Safe Your Eyes is already running` to stdout, and exits with code 0.
- `--status`: Print human-readable daemon status to stdout (appending ` | Today: <N> break(s) (<today_dur>) | Total rest: <total_dur>` when `insights` is present) and exit with code 0. If no daemon is running, print `Safe Your Eyes is not running` to stderr and exit with code 1.
- `--status --json`: Print JSON with `state`, `enabled`, `next_break_type`, `next_break_name`, `seconds_until_next_break`, `consecutive_skips`, optional `daemon_version`, and optional `insights` (`InsightsSummary` with `today_completed`, `today_short_completed`, `today_long_completed`, `today_skipped`, `today_postponed`, `today_rest_secs`, `total_rest_secs`, and `total_completed`).
- `-e`, `--enable`: Resume the running daemon.
- `-d`, `--disable [MINUTES]`: Pause the running daemon for `MINUTES`, or until restart if omitted or `0`.
- `-t`, `--take-break`: Start the next scheduled break immediately.
- `-b`, `--short-break`: Start an immediate `Short` break. Combining `-b` with `-l` prints `Cannot combine -b/--short-break with -l/--long-break` to stderr and exits with code 1.
- `-l`, `--long-break`: Start an immediate `Long` break.
- `-s`, `--settings`: Open the Settings window.
- `-q`, `--quit`: Stop the running daemon cleanly.
- `-V`, `--version`: Print `safe-your-eyes <version>` and exit with code 0.
- `-h`, `--help`: Print usage information and exit with code 0.
- `--print-default-config`: Print the default TOML configuration to stdout and exit with code 0.
- `--validate-config`: Validate `--config <PATH>` and exit with code 0 when valid or code 1 on error.
- `--internal-overlay <JSON_PAYLOAD>` and `--internal-settings --config <PATH> --socket <PATH>`: Internal subprocess entry points started by the daemon.

## 12. Platform Constraints

This section lists the operating system and framework limits that the code works around. Each item gives the limit and the required behavior.

### 12.1 macOS

1. LaunchServices passes a `-psn_*` argument when it starts an `.app` bundle. The CLI parser ignores it.
2. `tray-icon` needs an active `NSApplication` event loop on the main thread. The daemon creates `PlatformEventLoop` before `TrayHandle`.
3. At launch, AppKit sends the `'aevt'/'oapp'` AppleEvent and calls `applicationDidFinishLaunching:` only while the event loop runs. `PlatformEventLoop::new` pumps events until this occurs.
4. A quit request from macOS or Homebrew calls `applicationShouldTerminate:` during event pumping. If the delegate returns `TerminateLater`, `terminate:` enters `NSModalPanelRunLoopMode` and stops the manual daemon loop. The delegate runs the daemon cleanup callback immediately and returns `TerminateNow`.
5. AppKit can keep a reference to a delegate that is gone. `PlatformEventLoop` removes the delegate from `NSApplication` before it releases the delegate.
6. While the status bar menu is open, AppKit runs `NSEventTrackingRunLoopMode` and the daemon loop stops. `TrayHandle` updates the countdown from a timer in that mode.
7. Menu tracking blocks the daemon loop, so `poll` does not see the click that opened the menu. `TrayHandle` records the menu open from the `NSMenuDidBeginTrackingNotification` observer.
8. The break overlay covers the menu bar at a lower window level than the tray tooltip window. `TrayHandle` does not show the tooltip during `Break`.
9. On macOS 26 and later, borderless windows with the `Default` animation behavior bounce when they appear. The tooltip window uses `NSWindowAnimationBehavior::None`.
10. On macOS 27, `NSToolTipManager` can leave the `NSStatusItem` tooltip on screen after sleep and wake or after a fast pointer pass. It also moves the tooltip to the pointer on `setToolTip:`. `TrayHandle` does not set a native tooltip on macOS.
11. `UNUserNotificationCenter` shows a new animated banner for each countdown update, and temporary banners hide after about 5 seconds. `OsNotifier` uses its own `NSPanel` banner instead.
12. A panel that is released inside its own `mouseDown:` handler frees the object that runs the handler. The banner hides first and releases the panel later. The banner accepts the first mouse click, so one click activates a pre-break action button (or dismisses a transient notice) while another app is active.
13. `NSApplication::activate()` has no effect after the tray menu closes. The Settings window requests `Activation::Take` at first display and again after AppKit ends menu tracking, unless a `Break` is active, `PreBreak` is in its last second, or the running daemon does not reply.
14. The Settings window passes the saved theme to `Root` and `AppOptions` to avoid a first-frame flash, and resets the `NSApplication` and `NSWindow` appearance to `None` when switching back to `System` so the window follows the operating system color scheme.
15. A native titled window without `NSToolbar` has a 16pt corner radius. The Cozy radius scale and the 8pt outer Settings padding use this value.
16. `launchd` can stop the process when `launchctl` removes a running job. `sye-platform` deletes the legacy plist before it runs `launchctl`.
17. A LaunchAgent plist without `AssociatedBundleIdentifiers` shows no app icon in System Settings. The fallback plist sets this key to the bundle identifier.
18. `SMAppService` reports `RequiresApproval` and `NotFound` while the user has not approved the Login Item. For these states, the daemon uses `config.toml` and does not unregister the item.
19. Homebrew Cask installs a symbolic link to the executable. The overlay launcher resolves the link so that macOS starts the executable inside the `.app` bundle.
20. `UnixListener::bind` sets `FD_CLOEXEC` after `socket()`. A child process that starts at the same time can keep the socket open. The IPC tests retry the bind.

### 12.2 Windows

1. The daemon detaches from its console with `FreeConsole`. After that, the inherited standard handles are not valid, and `spawn` fails with them. The daemon starts child processes with null standard input and output.
2. nsh ends the process inside `run_app`, so `run_overlay_with_hook` does not return. The overlay writes its outcome from the outcome hook.
3. Explorer moves the taskbar below a window only when the window is full screen, is in the foreground, and has a taskbar button. The overlay window has a taskbar button, and the overlay marks its visible windows full screen with `ITaskbarList2::MarkFullscreenWindow`.
4. Named pipes return `ErrorKind::Unsupported` for stream timeouts. The IPC code ignores this error.
5. `GetSysColor` does not follow app dark mode and uses pure `#FFFFFF`/`#000000`. The Windows banner paints the Cozy Design System palette directly and follows `Config.theme` (reading `AppsUseLightTheme` when `Config.theme` is `System`).
6. The banner uses per-thread DPI awareness for its Win32 calls. The tray icon keeps the process DPI awareness.
7. `sye-cli/build.rs` embeds the app icon with resource ID 1 (`winresource::set_icon`). The banner loads the icon with this ID.
8. Windows 10 does not support rounded window corners from DWM. The banner keeps square corners there and draws a 1px Cozy `border-emphasized` GDI frame instead of `DWMWA_BORDER_COLOR`.
9. Native caption buttons occupy the top-right corner on Windows and Linux. The Settings window keeps clear space at the top for window drag.
10. Windows blocks `SetForegroundWindow` when the daemon does not hold the foreground lock, and UIPI blocks `AttachThreadInput` against elevated windows. `PlatformEventLoop::activate_child` restores a minimized child window, attaches thread input when `SetForegroundWindow` fails, and toggles `HWND_TOPMOST` briefly if focus still fails.
11. `Path::canonicalize` returns a `\\?\` verbatim prefix on Windows. `sye-platform` strips that prefix before it writes the Windows startup command.
12. The Start menu and other shell surfaces hold the foreground lock, so `SetForegroundWindow` from the overlay fails and the taskbar stays above the overlay. Windows lets the process that sent the last input event take the foreground. When another process owns the foreground, the overlay sends a zero mouse move with `SendInput` and then activates its primary window, before it marks its windows full screen. A key press is not used because `Esc` is the overlay Skip key.

### 12.3 Linux

1. `org.gnome.SessionManager.IsInhibited` uses flag 8 for an idle inhibit.
2. The GNOME Mutter `IdleMonitor` returns idle time in milliseconds as `u64`. The Freedesktop `ScreenSaver` fallback returns idle time in milliseconds as `u32`.
3. The notification server can give a new id to a notification that replaces an expired one. `OsNotifier` stores the id that the server returns.
4. `handle_action` blocks until the server reports `ActionInvoked` or `NotificationClosed`. `OsNotifier` calls it on a separate thread.
5. After an atomic binary replacement on Linux, `std::env::current_exe` returns `<path> (deleted)`. The daemon strips that suffix before it starts the replacement binary.

### 12.4 Native Shell (`nsh`)

1. An opaque window fades from its clear color (white, or near black in dark mode), not from the desktop. The overlay windows are transparent.
2. The engine animates per surface. Each overlay window has its own animated values.
3. The engine starts the clock of an animation at its first frame. Frames before the window is shown and sized are lost. The overlay starts its animations after its window is shown.
4. A width change does not animate per frame. The progress bar scales its fill from the center with one `ScaleX` animation for the whole break.
5. `set_interval` skips late runs. The overlay calculates the countdown from the clock, not from the number of ticks.
6. In `nsh` 0.7 window model v2, the app root is a hidden host and `main_window().focus()` does nothing. Both Settings and the primary break overlay open an explicit `desktop::window()` with `QuitMode::LastWindowClosed`. On Linux and Windows, Settings uses `shader_transition()` instead of `screen_transition()` because `screen_transition()` binds to the hidden host root.
7. In `nsh-core` 0.7.1, `retag()` drops `node.shader` when a component returns a shader as its root element. Settings nests `shader_transition()` under a `view()` so `create()` allocates its shader state.

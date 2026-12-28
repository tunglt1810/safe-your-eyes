# Changelog

All notable changes to Safe Your Eyes are recorded in this file.

## [0.9.1] - 2026-12-28

### Changed

- Upgrade Native Shell (`nsh`) to `0.8.1` (#62).

### Fixed

- macOS smart meeting detection: gate CoreAudio per-process input checks on active non-virtual physical microphones, filter per-process input bindings via `kAudioProcessPropertyDevices` (preventing false positives on duplex headsets/DACs and system audio taps), and exclude macOS system audio/capture UI daemons (such as `MediaRemoteUIService`, `screencaptureui`, and `replayd`) (#66).
- Settings: allow opening Settings during an unlocked pre-break banner (#63).
- Settings: open the About & Support tab without a delay by rendering the support QR code as one image instead of one view per module (#62).

## [0.9.0] - 2026-12-04

### Added

- Offline Daily Insights: record completed, skipped, and postponed breaks locally in `insights.toml` (keeping all `YYYY-MM-DD` entries with no network telemetry), surface today's and cumulative eye rest summaries in `--status` / `--status --json`, and add a Settings **Insights** tab (`Thống kê`) with a 2-row summary, 7-day bar chart, and 2-step inline Clear history confirmation (`IpcCommand::ClearInsights`).

### Fixed

- Core & platform invariants: resolve state-machine and platform invariant counterexamples and add property-based test coverage across `sye-core`, `sye-platform`, and `sye-cli` (#60).

## [0.8.1] - 2026-12-02

### Fixed

- Pre-break banner (macOS and Windows): eliminate the outer-edge gap around the clockwise border progress ring (most visible in Light theme) by clipping double-width perimeter strokes flush over an inset card surface, and hide zero-progress endcap artifacts.

## [0.8.0] - 2026-12-02

### Added

- Do Not Disturb: add zero-permission smart meeting and call detection (`do_not_disturb.while_in_meeting`, enabled by default) across macOS, Windows, and Linux, with an independent Settings toggle and priority ahead of `take_break_windows` unless the meeting app itself is allowed.

### Changed

- Pre-break banner & UI: polish pre-break banner visuals and clockwise border progress ring, and upgrade Native Shell (`nsh`) to `0.8.0`.

## [0.7.1] - 2026-12-02

### Added

- Add a Microsoft Store download link to the README and the website.

### Fixed

- macOS pre-break banner: animate the slide-in correctly and anchor the banner to the right display.

## [0.7.0] - 2026-12-01

### Added

- Pre-break banner actions: add **Postpone**, **Skip**, and **Pause** (`30 minutes`, `1 hour`, or `Until I resume` inline menu on macOS and Windows; **Pause 30 minutes** freedesktop action on Linux), enforcing `strict_break`, `allow_postpone`, and `limit_consecutive_skips`.
- Pre-break hover hold: hovering the macOS or Windows banner (or keeping the Pause menu open) pauses the countdown for up to 60 seconds per break warning.

### Changed

- Pre-break banner (macOS and Windows): move to top-center with slide-and-fade entrance and exit animations (fade-only when Reduce Motion is enabled), replace the bottom progress bar with a 3px clockwise rounded-border progress ring that shifts to `focus-ring` in the final 3 seconds, and disable click-to-dismiss on the card body.
- Config schema v2: enable `allow_postpone = true` by default and migrate existing `schema_version = 1` configuration files automatically.

## [0.6.1] - 2026-11-30

### Added

- About & Support settings: add a Feedback form that sends feedback to a Cloudflare Worker.

### Changed

- About & Support settings: use a compact layout.

### Fixed

- Update checks and downloads: use the OS certificate store so that they work behind a TLS inspection proxy that the OS trusts.

## [0.6.0] - 2026-11-29

### Added

- Policies settings: add the `smart_pause.postpone_if_active` toggle and the `skip_break_windows` and `take_break_windows` rule lists with full English and Vietnamese labels.
- Add Vietnamese resource declaration to the Windows Microsoft Store (MSIX) manifest.

### Changed

- macOS idle detection: use in-process `CGEventSource::seconds_since_last_event_type` instead of spawning `ioreg` every second.
- Linux Wayland idle detection: check the Wayland session D-Bus idle monitor before X11 and reuse a cached D-Bus connection.
- Windows audio: play notification chimes directly from memory with Win32 `PlaySoundW` instead of spawning `powershell.exe`.
- macOS Do Not Disturb: run `pmset -g batt` only when `while_on_battery` is enabled.
- Reset the break cycle when the system resumes from suspend after more than `long_break_duration` while waiting for the next break.
- Add accessibility labels to the Settings theme toggle button.

### Fixed

- macOS: prevent a quit deadlock on Apple Events (`NSApplication.terminate:`), Homebrew upgrades, and OS logout/shutdown by running daemon cleanup synchronously before returning `TerminateNow`.
- Settings UI: fix duplicate reconciler keys when two break exercises share the same name.

## [0.5.2] - 2026-11-28

### Fixed

- Toggling `autostart` in `config.toml` no longer resets the active countdown or interrupts an ongoing break.
- Atomic writes for `config.toml`, `session.toml`, and `update.toml` now use unique per-process temporary filenames and remove temporary files on error.

### Changed

- Consolidate shared Cozy tokens, RLE icon decoding, executable path resolution, and cross-platform helper code across crates, release automation, and E2E scripts.

## [0.5.1] - 2026-11-27

### Changed

- Pre-break banner: apply the Cozy Design System palette, spacing, rounded shadow, and `Config.theme` (`system`, `light`, or `dark`) on macOS and Windows.
- Pre-break banner: animate the progress bar continuously instead of stepping once per second, and step once per second when Reduce Motion is on.

### Fixed

- Daemon upgrades: hand off a stale daemon cleanly, wait for the new daemon before opening Settings, and defer idle config reloads during active breaks.
- Reload `config.toml` locale changes reliably across the tray menu and desktop notifications.
- macOS: remove faint rectangular corner halos around the rounded pre-break banner.
- Windows: repaint only the progress bar track when its fill width changes.

## [0.5.0] - 2026-11-27

### Added

- Multi-language support: the app now supports English and Vietnamese (`language` setting: `system`, `en`, or `vi`) across the Settings window, break overlay, pre-break banner, and system tray menu.
- Microsoft Store build (`--features msstore`): Windows MSIX Store packages disable in-app update checks and binary replacement so Microsoft Store manages updates.

## [0.4.0] - 2026-11-27

### Added

- Windows: release builds now make a Microsoft Store (MSIX) bundle for x64 and ARM64. The Store build uses the Windows Startup Apps setting for autostart. The Store build needs Windows 10 version 2004 or later.
- Do Not Disturb: the app detects game sessions and does not show breaks while you play. The `do_not_disturb.while_gaming` setting controls this and is on by default.
- The pre-break banner shows a progress bar and a remaining-time badge. The banner color changes when the break is near.

### Changed

- Autostart is on by default for new installs.
- Screen readers announce the countdown in whole minutes, so the label does not change every second.

### Fixed

- macOS: dragging the Settings window no longer makes the window jump.
- Linux: the app restarts correctly after a self-update.
- A broken `config.toml` no longer changes the system autostart setting.

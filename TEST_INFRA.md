# Test Infrastructure: `safe-your-eyes` Opaque-Box E2E Suite

## 1. Test Philosophy

The `crates/sye-e2e/` test suite is an **opaque-box, requirement-driven** end-to-end verification suite derived strictly from `PROJECT.md` (`§ Feature Inventory` F1–F21 and `§ Interface Contracts § 1–2`).

- **Zero Rust internals coupling**: `sye-e2e` never depends on `sye-core`, `sye-platform`, or `sye-ui`. Every assertion observes only external process behavior: CLI flags, exit codes, `stdout`/`stderr`, TOML configs (`--config`), Unix domain sockets / pipes (`--socket`), `--status --json` responses, and OS window server probes (`desktop.rs`).
- **Workspace-isolated execution**: `sye-e2e` gates its tests behind opt-in Cargo features (`e2e` and `gui-smoke` via `required-features`) so `cargo test --workspace` stays fast without launching daemons or desktop windows.
- **Deterministic & fast**: Timing-sensitive scheduler tests use compressed intervals (2–3s intervals, 1s durations, 1s pre-break warnings) and monotonic polling (`wait_until`) instead of brittle fixed sleeps. Running Tiers 1–4 with `--test-threads=4` completes in ~40 seconds.
- **Strict workspace & process hygiene**: All temporary configs, daemon logs, isolated `HOME`/`XDG_*`/`TMPDIR` directories, and IPC sockets live strictly under `<repo>/.tmp/e2e/` (never OS temp directories). Rust `Drop` handlers execute 3-stage daemon teardown (`--quit` → `SIGTERM`/`killpg` → `SIGKILL`) to guarantee zero leaked processes or artifacts on pass or panic.

---

## 2. Feature Inventory Mapped to `PROJECT.md` (F1–F21)

| # | Feature | Milestone | E2E Coverage | Covered in `crates/sye-e2e/` (Opaque-Box) | Covered in Unit / Integration / GUI / CI |
|---|---|---|---|---|---|
| **F1** | Project Specs, ADRs, Glossary & Hygiene | M1 | Non-E2E | — | Repo docs, `.gitignore`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`. |
| **F2** | Dual-Tier Break Queue | M1 | **Full E2E** | Default 13 short + 6 long exercises via `--print-default-config` (T1); compressed short→short→long cycle (T1, T3, T4); `random_order = false` sequential wrap-around (T1, T3); per-break override config (T2). | `sye-core` unit tests for exact 4:1 math, random shuffle distribution, empty-queue guards. |
| **F3** | 7-State Scheduler State Machine | M1 | **Full E2E** (5/7 states) | `Waiting → PreBreak → Break → Waiting`, `Stopped`, `Quit` via `--status --json` & `--headless` (T1–T4). | `sye-core` unit tests with mock `Clock` for `Start`, `Resting`, and reentrancy guards. |
| **F4** | Strict Break, Postpone, Skip & Anti-Accidental Lock | M1 | **Partial E2E** | Config fields (`strict_break`, `allow_postpone`, `postpone_duration_secs`, `shortcut_disable_secs`) validation & `strict_break = true` headless lifecycle (T1, T3). | `sye-core` & `sye-ui` tests for interactive Skip/Postpone actions, queue preservation on postpone, 2s shortcut lock. |
| **F5** | Manual Break & Timed Pause/Disable | M1 | **Full E2E** | `-t`, `-b`, `-l`, `-b -l` conflict guard, `--disable [MIN]`, `--disable 0`, `--enable`, short aliases `-d`/`-e`/`-q` (T1–T4). | `sye-core` unit tests for exact minute auto-resume with mock `Clock`. |
| **F6** | Natural Rest / Suspend Cycle Reset | M1 | Non-E2E | — | `sye-core` unit tests (`is_resting` + `skip_long_break()` via mock `Clock`). |
| **F7** | Smart Pause Policy | M1 | **Partial E2E** | `[smart_pause]` schema validation, startup with `enabled = true`, headless graceful degrade (T1, T3). | `sye-core` unit tests with mock `IdleProvider` for idle credit-back, full reset, `postpone_if_active`. |
| **F8** | Do Not Disturb Policy | M1 | **Partial E2E** | `[do_not_disturb]` schema validation, startup with `enabled = true`, headless graceful degrade (T1, T3). | `sye-core` unit tests with mock `DndProvider` for fullscreen, window precedence, battery check. |
| **F9** | Limit Consecutive Skipping Policy | M1 | **Partial E2E** | `[limit_consecutive_skips]` schema validation, `consecutive_skips` field in `--status --json` (T1, T3). | `sye-core` unit tests for skip/postpone counter increment, limit enforcement, reset on break completion. |
| **F10** | TOML Config, Validation & Session Persistence | M1 | **Full E2E** | `--print-default-config`, `--validate-config` (valid/invalid/missing/malformed), corrupted-config fallback, `persist_state = true/false` across restart (T1–T4). | `sye-core` unit tests for schema migration and fallback internals. |
| **F11** | Pure-Rust WAV Chime Synthesizer & IPC Protocol | M1 | **Partial E2E** | JSON-line IPC (`Status`, `Enable`, `Disable`, `TakeBreak`, `Quit`) across all tiers; `[audible_alert]` config validation & headless fallback (T1, T3). | `sye-core` unit tests for PCM WAV header & sine-wave chime synthesis. |
| **F12** | Cross-Platform System Tray | M2 | **Partial E2E** | Graceful headless degradation (`--headless`, T1–T4). | Platform tests for `tray-icon`/`ksni` menu items, tooltips, and icons. |
| **F13** | Cross-Platform Idle & DND Providers | M2 | **Partial E2E** | Graceful fallback when OS idle/DND providers are unavailable in headless CI (T3). | `sye-platform` tests for X11/Wayland/macOS/Windows idle, fullscreen, battery probes. |
| **F14** | Cross-Platform Notifications & Audio Playback | M2 | **Partial E2E** | Graceful fallback with `audible_alert` enabled in headless CI without audio/D-Bus (T3). | `sye-platform` tests for volume clamp & OS command/notifier adapters. |
| **F15** | Single-Instance Local IPC & Autostart | M2 | **Full E2E** (IPC) | Single-instance guard (`"Safe Your Eyes is already running"`), `--socket` isolation, concurrent clients, `SIGKILL` & dead-UDS stale-socket recovery (T1–T4). | `sye-platform` unit tests for OS autostart entry generation. |
| **F16** | Multi-Monitor Fullscreen Break Overlay UI | M3 | Non-E2E (GUI) | — (`--headless` skips GUI overlay subprocesses). | `sye-ui` unit & display-server verification for fade-in, countdown, `Esc`/`Space`, multi-monitor layout. |
| **F17** | Compact Settings UI | M3 | Non-E2E (GUI) | CLI help presence check (T1). | `sye-ui` unit & display-server verification for Settings window Save/Cancel/Reset. |
| **F18** | Single-Binary CLI, Daemon & Subprocess Orchestration | M4 | **Full E2E** | All CLI flags, exit codes, exact stdout/stderr contracts, daemon lifecycle, `SIGTERM`/`SIGKILL` handling (T1–T4). | Release binary size check & subprocess launcher unit tests. |
| **F19** | Cross-Platform CI Matrix | M4 | Non-E2E | — | `.github/workflows/ci.yml` on Linux, macOS, Windows. |
| **F20** | Opaque-Box E2E Test Suite (Tiers 1–4) | E2E Track | **This Deliverable** | `TEST_INFRA.md`, `crates/sye-e2e/src/{lib,process,desktop}.rs`, `crates/sye-e2e/tests/{tier1_features,tier2_boundaries,tier3_combinations,tier4_scenarios,gui_smoke}.rs`. | — |
| **F21** | Final Verification & Tier 5 Hardening | M5 | **Gate + Hardening** | 100% pass of Tiers 1–4 required before M5 Phase 2. | M5 Phase 2 adds Tier 5 white-box adversarial tests. |

---

## 3. Test Architecture

```
crates/sye-e2e/
├── Cargo.toml                        # Features: e2e, gui-smoke (required-features)
├── src/
│   ├── lib.rs                        # SyeTestEnv, DaemonHandle, TOML merge & wait_until
│   ├── process.rs                    # Process group & 3-stage shutdown helpers
│   └── desktop.rs                    # OS window server probes (Linux/macOS/Windows)
└── tests/
    ├── tier1_features.rs             # Tier 1: Core Feature Coverage (28 tests across 5 areas)
    ├── tier2_boundaries.rs           # Tier 2: Boundary & Corner Cases (30 tests across 5 areas)
    ├── tier3_combinations.rs         # Tier 3: Pairwise Cross-Feature Combinations (8 tests)
    ├── tier4_scenarios.rs            # Tier 4: Real-World End-User Scenarios (6 scenarios)
    └── gui_smoke.rs                  # Real-OS GUI window smoke checks
```

### 3.1 Workspace Isolation (`<repo>/.tmp/e2e/`)
- Each test creates a `SyeTestEnv` pointing to `<repo>/.tmp/e2e/run_<pid>/<test_id>/` containing dedicated `home/`, `tmp/`, `xdg_config/`, `xdg_data/`, `xdg_state/`, `xdg_cache/`, and `xdg_runtime/` (`0o700`).
- Every subprocess receives a sanitized environment with `HOME`, `TMPDIR`, `TEMP`, `TMP`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`, `XDG_CACHE_HOME`, and `XDG_RUNTIME_DIR` pointing inside that test's isolated directory.
- Config builders bootstrap from `safe-your-eyes --print-default-config` (parsed via `toml::Table`), deep-merge only test overrides, and serialize via `toml::to_string_pretty`. This preserves schema version fields and any forward-compatible defaults.

### 3.2 Flat UDS Socket Path Strategy
- Linux (`sun_path = 108` bytes) and macOS (`sun_path = 104` bytes) enforce strict Unix domain socket path limits.
- Instead of nesting sockets under per-test directories, `alloc_flat_socket()` allocates short flat socket paths directly under `<repo>/.tmp/e2e/s_<pid4><seq3>.sock` and asserts `encoded_len <= 103` before launching any daemon.
- On Windows, named pipe identifiers (`sye_e2e_<pid4><seq3>`) are allocated instead.

### 3.3 Daemon Lifecycle & 3-Stage Cleanup
- `DaemonHandle` spawns daemons in their own process group (`process_group(0)` on Unix) and **file-backed** `stdout`/`stderr` logs inside the test directory (eliminating 64 KB pipe-buffer deadlocks).
- `stop()` executes a 3-stage guaranteed teardown on `Drop`:
  1. **Graceful IPC**: `<bin> --socket <sock> --quit` + wait.
  2. **`SIGTERM`**: `killpg(pid, SIGTERM)` + wait.
  3. **`SIGKILL`**: `killpg(pid, SIGKILL)` + wait.
- Dropping `SyeTestEnv` stops all tracked daemons and deletes `<repo>/.tmp/e2e/run_<pid>/` and allocated sockets (unless `SYE_E2E_KEEP_TMP=1` is set).

---

## 4. Tier 4 Real-World Application Scenarios Catalog

| ID | Scenario | Summary |
|---|---|---|
| `T4_01` | **Full Workday Short → Short → Long Cycle** | Continuous work session verifying natural timer transitions (`Waiting → PreBreak → Break → Waiting`), exercise rotation (`Short 1 → Short 2 → Long 1 → Short 3`), cycle reset, and clean `--quit`. |
| `T4_02` | **Meeting Pause & Resume Workflow** | User pauses for a 30-minute call (`--disable 30`), inspects JSON and human-readable `--status`, confirms no breaks fire while paused, resumes early (`--enable`), takes a manual break (`-b`), and quits cleanly. |
| `T4_03` | **Ad-Hoc Manual Break Triggers & Conflict Guard** | User triggers `-b`, `-l`, and `-t` sequentially, hits the `-b -l` conflict guard (exit `1` without disrupting the running daemon), quits (`--quit`), and verifies post-quit `--status` reports not running. |
| `T4_04` | **Config Customization, Validation, Bad-Edit Rejection & Recovery** | Power user exports defaults via `--print-default-config`, writes custom exercises, validates and runs, catches syntax and semantic errors via `--validate-config`, fixes config, restarts, and verifies recovery. |
| `T4_05` | **Crash (`SIGKILL`) & Stale-Socket Recovery** | Daemon is abruptly killed with `SIGKILL` leaving a dead UDS file on disk; `--status` reports not running; relaunching on the same `--socket` recovers cleanly and restores full IPC. |
| `T4_06` | **Multi-Client Status-Bar Polling + Control Commands** | Two background status-bar poller threads continuously query `--status --json` while the user executes `--disable 10`, `--enable`, `-b`, a duplicate daemon launch, and `--quit`, verifying zero poll failures and full state observability. |

---

## 5. Coverage Thresholds & Gate Policy

| Tier | Requirement | Implemented |
|---|---|---|
| **Tier 1** (`tier1_features.rs`) | >= 5 tests per major feature area (5 areas) | **28 tests** (6 + 5 + 6 + 6 + 5) |
| **Tier 2** (`tier2_boundaries.rs`) | >= 5 boundary/corner tests per feature area (5 areas) | **30 tests** (6 + 6 + 6 + 6 + 6) |
| **Tier 3** (`tier3_combinations.rs`) | Pairwise cross-feature combinations | **8 tests** |
| **Tier 4** (`tier4_scenarios.rs`) | >= 5 realistic end-user scenarios | **6 scenarios** |
| **Total** | **100% pass required** (`exit 0` only when `failed == 0`) | **72 tests** |

---

## 6. How to Run

```bash
# Run all 4 tiers against the debug binary
cargo build --bin safe-your-eyes
SYE_E2E_BIN=target/debug/safe-your-eyes cargo test -p sye-e2e --features e2e -- --test-threads=4

# Run a single tier
SYE_E2E_BIN=target/debug/safe-your-eyes cargo test -p sye-e2e --features e2e --test tier1_features

# Run against the release binary
SYE_E2E_BIN=target/release/safe-your-eyes cargo test -p sye-e2e --features e2e -- --test-threads=4

# Run desktop GUI smoke tests (must run sequentially)
SYE_E2E_BIN=target/debug/safe-your-eyes cargo test -p sye-e2e --features gui-smoke --test gui_smoke -- --test-threads=1

# Retain <repo>/.tmp/e2e/run_<pid>/ logs and configs for post-mortem debugging
SYE_E2E_KEEP_TMP=1 SYE_E2E_BIN=target/debug/safe-your-eyes cargo test -p sye-e2e --features e2e --test tier4_scenarios
```

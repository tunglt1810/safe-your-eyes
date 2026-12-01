# Banner pre-break có nút Hoãn, Bỏ qua, Tạm dừng — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Banner pre-break có 3 nút (Hoãn, Bỏ qua, Tạm dừng), nằm ở top center, trượt khi mở và đóng, và có progress chạy quanh viền.

**Architecture:** `Scheduler` nhận 4 sự kiện mới từ banner và tự kiểm tra quy tắc bảo vệ. `SchedulerAction::NotifyPreBreak` mang thêm trạng thái nút và trạng thái giữ đếm ngược. `OsNotifier` gom lệnh từ banner vào một hàng đợi. Daemon lấy lệnh ra mỗi vòng lặp và chuyển thành `SchedulerEvent`.

**Tech Stack:** Rust 2024 (MSRV 1.97), objc2 + AppKit + QuartzCore (macOS), Win32 + GDI (Windows), notify-rust (Linux), toml + serde.

**Spec:** [docs/specs/2026-12-01-pre-break-actions-design.md](../specs/2026-12-01-pre-break-actions-design.md). Spec gốc: [docs/specs/SPEC.md](../specs/SPEC.md).

## Global Constraints

- `unsafe_code` bị `forbid` ở workspace. Chỉ module nền tảng đã có `#[expect(unsafe_code, ...)]` được dùng `unsafe`.
- Màu chỉ lấy từ `BannerPalette` (Cozy). Không dùng `#FFFFFF` hoặc `#000000`.
- Khoảng cách và kích thước theo lưới 4px của Cozy.
- Mọi chuỗi hiển thị có bản `Locale::En` và `Locale::Vi`.
- Comment theo quy tắc của repo: chỉ viết lý do mà code và spec không thể hiện.
- Lệnh kiểm tra chung trước mỗi commit: `cargo clippy --workspace --all-targets -- -D warnings` và `cargo test --workspace`.

## Review Focus

1. Rê chuột vào banner rồi để yên: break phải đến sau tối đa 60 giây giữ thêm. Test: `hold_is_capped_at_60s_per_pre_break` (Task 3).
2. Bấm nút khi `Scheduler` đã sang `Break` (lệnh đến trễ một vòng lặp): lệnh phải bị bỏ qua, overlay không bị đóng. Test: `pre_break_commands_are_ignored_outside_pre_break` (Task 2).
3. Đổi config qua Settings trong lúc `PreBreak` (`strict_break` bật giữa chừng): lệnh Skip sau đó phải bị từ chối. Test: `pre_break_skip_rejected_after_strict_enabled_mid_pre_break` (Task 2).
4. File config v1 hỏng hoặc thiếu quyền ghi: daemon vẫn chạy với config đã migrate trong bộ nhớ. Test: `migrate_file_reports_io_error_without_panicking` (Task 1).
5. `postpone_duration_secs` không chia hết cho 60 (ví dụ 90): nhãn nút không được ghi sai thời lượng. Test: `postpone_label_uses_seconds_when_not_whole_minutes` (Task 4).

---

### Task 1: Config schema v2 và migrate `allow_postpone`

**Files:**
- Modify: `crates/sye-core/src/config.rs` (`CONFIG_SCHEMA_VERSION`, `Default for Config`, `from_toml_str`, thêm `migrate_file`)
- Modify: `crates/sye-cli/src/daemon.rs` (gọi `migrate_file` trước `Config::load_or_default`, khoảng dòng 617)
- Test: `crates/sye-core/src/config.rs` `mod tests`

**Interfaces:**
- Produces:
  - `pub const CONFIG_SCHEMA_VERSION: u32 = 2;`
  - `Config::default().allow_postpone == true`
  - `impl Config { pub fn migrate_file(path: &Path) -> Result<bool, ConfigError> }`. Trả `Ok(true)` khi đã ghi lại file. Trả `Ok(false)` khi file không tồn tại hoặc đã là v2.
  - `Config::from_toml_str` chấp nhận `schema_version = 1` và trả config v2 trong bộ nhớ.

- [ ] **Step 1: Viết test thất bại**

```rust
#[test]
fn v1_config_migrates_allow_postpone_to_true() -> Result<(), ConfigError> {
    let cfg = Config::from_toml_str("schema_version = 1\nallow_postpone = false\n")?;
    assert_eq!(cfg.schema_version, 2);
    assert!(cfg.allow_postpone);
    Ok(())
}

#[test]
fn v2_config_keeps_allow_postpone_false() -> Result<(), ConfigError> {
    let cfg = Config::from_toml_str("schema_version = 2\nallow_postpone = false\n")?;
    assert!(!cfg.allow_postpone);
    Ok(())
}

#[test]
fn default_config_allows_postpone() {
    assert!(Config::default().allow_postpone);
    assert_eq!(Config::default().schema_version, 2);
}

#[test]
fn migrate_file_rewrites_v1_once() -> Result<(), Box<dyn std::error::Error>> {
    // Dùng thư mục tạm theo cách test hiện có trong file (load_or_default_handles_missing_and_corrupted_files).
    // Ghi "schema_version = 1\nallow_postpone = false\n".
    // assert_eq!(Config::migrate_file(&path)?, true);
    // assert_eq!(Config::load_from_path(&path)?.schema_version, 2);
    // assert!(Config::load_from_path(&path)?.allow_postpone);
    // assert_eq!(Config::migrate_file(&path)?, false);
    Ok(())
}

#[test]
fn migrate_file_reports_io_error_without_panicking() {
    // Đường dẫn trỏ vào một thư mục (không phải file): migrate_file trả Err(ConfigError::Io { .. }).
}
```

Sửa test cũ có `schema_version = 1` trong chuỗi (dòng 461, 490) chỉ khi chúng kiểm tra version. Test `validation_rejects_invalid_fields_and_schema_version` giữ `schema_version: 99`.

- [ ] **Step 2: Chạy test, xác nhận thất bại**

Run: `cargo test -p sye-core config::tests`
Expected: FAIL ở 5 test mới.

- [ ] **Step 3: Cài đặt**

- Trong `from_toml_str`, sau `toml::from_str` và trước `validate`: nếu `schema_version == 1` thì đặt `allow_postpone = true` và `schema_version = 2`.
- `migrate_file`: đọc file. Nếu file không tồn tại thì trả `Ok(false)`. Parse bằng `toml::from_str::<toml::Table>` để đọc `schema_version` gốc. Nếu giá trị là 1 thì gọi `from_toml_str` rồi `save_to_path`, và trả `Ok(true)`.
- Daemon: gọi `Config::migrate_file(&paths.config_file)` ngay trước `let is_first_run`. Khi lỗi, in `eprintln!("Warning: failed to migrate config: {err}")` và chạy tiếp.

- [ ] **Step 4: Chạy test, xác nhận thành công**

Run: `cargo test -p sye-core config::tests && cargo test -p sye-cli`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sye-core/src/config.rs crates/sye-cli/src/daemon.rs
git commit -m "feat(config): schema v2 enables allow_postpone by default and migrates v1 files"
```

---

### Task 2: `Scheduler` nhận lệnh Hoãn, Bỏ qua, Tạm dừng trong `PreBreak`

**Files:**
- Modify: `crates/sye-core/src/scheduler.rs` (`SchedulerEvent`, `SchedulerAction::NotifyPreBreak`, `handle_event`, thêm `pre_break_controls`, handler mới)
- Modify: `crates/sye-core/src/lib.rs` (re-export `PreBreakControls`)
- Modify: `crates/sye-cli/src/daemon.rs` (pattern `NotifyPreBreak` thêm field; tạm thời bỏ qua bằng `..`)
- Test: `crates/sye-core/src/scheduler.rs` `mod tests`

**Interfaces:**
- Produces:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PreBreakControls {
    /// `None` khi ẩn nút Hoãn.
    pub postpone_secs: Option<u64>,
    pub can_skip: bool,
    pub can_pause: bool,
}

impl PreBreakControls {
    pub const fn any(&self) -> bool;
}

// Thêm vào SchedulerEvent:
PreBreakPostpone,
PreBreakSkip,
PreBreakPause { duration_secs: Option<u64> },
PreBreakHold { held: bool }, // Task 3 cài đặt; Task 2 chỉ thêm variant và trả Vec::new().

// NotifyPreBreak thêm 2 field:
NotifyPreBreak { break_spec, warning_secs, total_secs, controls: PreBreakControls, held: bool }
```

- Quy tắc của `fn pre_break_controls(&self) -> PreBreakControls`:
  - `strict_break` bật: `PreBreakControls::default()` (ẩn hết).
  - Giới hạn skip đạt (`skip_limit.controls_disabled(&effective_skip_limit())`): `postpone_secs = None`, `can_skip = false`, `can_pause = true`.
  - `allow_postpone` tắt: `postpone_secs = None`.
  - Còn lại: `postpone_secs = Some(postpone_duration_secs)`, `can_skip = true`, `can_pause = true`.
- Mỗi handler mới tính lại `pre_break_controls()` lúc nhận lệnh. Handler trả `Vec::new()` khi state khác `PreBreak` hoặc nút tương ứng đang ẩn.
- `PreBreakPostpone`: `skip_limit.record_postpone()`, dismiss notification, `enter_waiting_with_wait_secs(postpone_duration_secs.max(1))`. Queue không tiến.
- `PreBreakSkip`: `skip_limit.record_skip()`, dismiss notification, `advance_after_skip_or_close(false)`. Không phát chime.
- `PreBreakPause`: gọi `handle_disable(duration_secs)`. Không tính skip.

- [ ] **Step 1: Viết test thất bại**

Helper trong `mod tests`: `fn into_pre_break(sched: &mut Scheduler<&FakeClock>, clock: &FakeClock)` (dùng đúng kiểu `Scheduler` mà các test hiện có đang dùng) gọi `Start`, `clock.advance_secs(890)`, `tick()`, rồi assert state là `PreBreak`.

```rust
#[test]
fn pre_break_notify_carries_controls() {
    // cfg mặc định: NotifyPreBreak có controls == PreBreakControls { postpone_secs: Some(300), can_skip: true, can_pause: true }, held == false.
}

#[test]
fn pre_break_controls_hidden_under_strict_break() {
    // strict_break = true: controls == PreBreakControls::default().
}

#[test]
fn pre_break_controls_limit_hit_keeps_only_pause() {
    // limit_consecutive_skips { enabled: true, max_skips: 1 }, một lần PreBreakSkip trước đó.
    // Lần PreBreak sau: controls == PreBreakControls { postpone_secs: None, can_skip: false, can_pause: true }.
}

#[test]
fn pre_break_postpone_keeps_same_break_and_counts_skip() {
    // Tên break trước == sau; state Waiting; seconds_until_next_break == 300;
    // actions chứa DismissNotification; consecutive_skips == 1.
}

#[test]
fn pre_break_skip_advances_queue_without_chime() {
    // Tên break đổi; state Waiting; không có PlayChime; có DismissNotification; consecutive_skips == 1.
}

#[test]
fn pre_break_pause_disables_without_counting_skip() {
    // PreBreakPause { duration_secs: Some(1800) }: state Stopped; consecutive_skips == 0; có DismissNotification.
}

#[test]
fn pre_break_postpone_rejected_when_allow_postpone_false() {
    // allow_postpone = false: actions rỗng; state vẫn PreBreak.
}

#[test]
fn pre_break_commands_are_ignored_outside_pre_break() {
    // TakeBreak -> Break; cả 3 lệnh trả Vec rỗng; state vẫn Break.
}

#[test]
fn pre_break_skip_rejected_after_strict_enabled_mid_pre_break() {
    // Vào PreBreak; ReloadConfig với strict_break = true; PreBreakSkip trả rỗng.
}
```

- [ ] **Step 2: Chạy test, xác nhận thất bại**

Run: `cargo test -p sye-core scheduler::tests::pre_break`
Expected: FAIL (lỗi biên dịch: chưa có `PreBreakControls` và các variant mới).

- [ ] **Step 3: Cài đặt** theo Interfaces ở trên. Cả 2 chỗ tạo `NotifyPreBreak` (khoảng dòng 488 và 522) điền `controls: self.pre_break_controls()` và `held: false`.

- [ ] **Step 4: Chạy test, xác nhận thành công**

Run: `cargo test -p sye-core && cargo build --workspace`
Expected: PASS và build sạch.

- [ ] **Step 5: Commit**

```bash
git add crates/sye-core crates/sye-cli/src/daemon.rs
git commit -m "feat(scheduler): accept postpone, skip, and pause from the pre-break banner"
```

---

### Task 3: Giữ đếm ngược khi rê chuột (tối đa 60 giây)

**Files:**
- Modify: `crates/sye-core/src/scheduler.rs`
- Test: `crates/sye-core/src/scheduler.rs` `mod tests`

**Interfaces:**
- Consumes: `SchedulerEvent::PreBreakHold { held }`, field `held` của `NotifyPreBreak` (Task 2).
- Produces: `pub const PRE_BREAK_HOLD_MAX_MS: u64 = 60_000;`

Hành vi:
- `held = true` trong `PreBreak` và `pre_break_controls().any()`: ghi thời điểm bắt đầu giữ. Phát một `NotifyPreBreak` với `held: true` và số giây còn lại hiện tại.
- `held = false`: cộng thời gian đã giữ vào `next_break_at_ms`, trừ vào ngân sách 60 giây của lần pre-break này. Phát `NotifyPreBreak` với `held: false`.
- Trong `tick_pre_break`, khi đang giữ: không phát cập nhật đếm ngược. Khi ngân sách hết, tự thả giữ như `held = false`.
- `needs_policy_check` và `next_deadline` tính theo deadline đã cộng thời gian giữ.
- Ngân sách đặt lại khi vào `PreBreak` mới.

- [ ] **Step 1: Viết test thất bại**

```rust
#[test]
fn hold_freezes_countdown_and_release_resumes() {
    // Vào PreBreak (10s). advance 3s, tick. Hold(true). advance 20s, tick: state vẫn PreBreak, không có NotifyPreBreak.
    // Hold(false): NotifyPreBreak { warning_secs: 7, held: false, .. }. advance 7s, tick: state Break.
}

#[test]
fn hold_is_capped_at_60s_per_pre_break() {
    // Vào PreBreak. Hold(true). advance 60s, tick: có NotifyPreBreak { held: false, .. }.
    // advance 10s, tick: state Break.
}

#[test]
fn hold_budget_is_shared_across_repeated_hovers() {
    // Hold 40s, thả; Hold lại 40s: sau tổng 60s giữ thì tự thả.
}

#[test]
fn hold_ignored_when_no_controls() {
    // strict_break = true: PreBreakHold { held: true } trả rỗng; sau 10s state Break.
}
```

- [ ] **Step 2: Chạy test, xác nhận thất bại**

Run: `cargo test -p sye-core scheduler::tests::hold`
Expected: FAIL.

- [ ] **Step 3: Cài đặt** theo hành vi ở trên.

- [ ] **Step 4: Chạy test, xác nhận thành công**

Run: `cargo test -p sye-core`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sye-core/src/scheduler.rs
git commit -m "feat(scheduler): hold the pre-break countdown while the pointer rests on the banner"
```

---

### Task 4: Hàng đợi lệnh banner, nhãn nút và helper hình học dùng chung

**Files:**
- Modify: `crates/sye-platform/src/notify.rs` (phần chung ngoài các `mod *_impl`)
- Modify: `crates/sye-platform/src/lib.rs` (re-export `BannerCommand`)
- Modify: `crates/sye-cli/src/daemon.rs` (truyền `controls`, `held` vào `show_pre_break`; thêm `drain_banner_commands`)
- Test: `crates/sye-platform/src/notify.rs` `mod tests`, `crates/sye-cli/src/daemon.rs` `mod tests`

**Interfaces:**
- Consumes: `PreBreakControls`, các `SchedulerEvent::PreBreak*` (Task 2, 3).
- Produces:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerCommand {
    Postpone,
    Skip,
    Pause { minutes: Option<u64> }, // Some(30), Some(60), None = đến khi bật lại
    Hold(bool),
}

// Hàng đợi static dùng chung cho 3 nền tảng (Mutex<Vec<BannerCommand>>).
pub(crate) fn push_banner_command(cmd: BannerCommand);

impl OsNotifier {
    pub fn show_pre_break(&self, break_type: BreakType, title: &str, warning_secs: u64,
        total_secs: u64, controls: PreBreakControls, held: bool) -> Result<(), PlatformError>;
    pub fn take_commands(&self) -> Vec<BannerCommand>;
}

pub(crate) struct PreBreakButtonLabels {
    pub(crate) postpone: Option<String>,
    pub(crate) skip: &'static str,
    pub(crate) pause: &'static str,
    pub(crate) pause_30m: &'static str,
    pub(crate) pause_1h: &'static str,
    pub(crate) pause_until_enabled: &'static str,
}
pub(crate) fn pre_break_button_labels(locale: Locale, postpone_secs: Option<u64>) -> PreBreakButtonLabels;

// Hình học. Toạ độ y theo hệ của từng nền tảng.
pub(crate) fn compute_macos_banner_origin(visible_frame: ScreenRect, banner_size: (f64, f64)) -> (f64, f64); // đổi sang top center
pub(crate) const fn compute_windows_banner_origin(work: (i32, i32, i32, i32), size: (i32, i32), margin: i32) -> (i32, i32); // đổi sang top center
/// Điểm trên viền bo góc, đi theo chiều kim đồng hồ từ giữa cạnh trên.
/// Trả đoạn còn lại trong khoảng [1 - remaining, 1] của chu vi.
pub(crate) fn border_progress_polyline(w: f64, h: f64, radius: f64, remaining: f64) -> Vec<(f64, f64)>;

pub(crate) const BANNER_SLIDE_IN_SECS: f64 = 0.32;
pub(crate) const BANNER_SLIDE_OUT_SECS: f64 = 0.22;
pub(crate) const BUTTON_ARM_DELAY_MS: u64 = 500;
pub(crate) const fn buttons_armed(ms_since_show: u64) -> bool; // >= 320 + 500
```

- Daemon: `fn drain_banner_commands(scheduler, host)` đặt cạnh `drain_tray_events` và gọi ngay sau nó. Ánh xạ:
  - `Postpone` → `PreBreakPostpone`.
  - `Skip` → `PreBreakSkip`.
  - `Pause { minutes }` → `PreBreakPause { duration_secs: disable_minutes_to_secs(minutes) }`.
  - `Hold(b)` → `PreBreakHold { held: b }`.

- [ ] **Step 1: Viết test thất bại**

```rust
#[test]
fn postpone_label_whole_minutes() {
    assert_eq!(pre_break_button_labels(Locale::Vi, Some(300)).postpone.as_deref(), Some("Hoãn 5 phút"));
    assert_eq!(pre_break_button_labels(Locale::En, Some(300)).postpone.as_deref(), Some("Postpone 5 min"));
}

#[test]
fn postpone_label_uses_seconds_when_not_whole_minutes() {
    assert_eq!(pre_break_button_labels(Locale::Vi, Some(90)).postpone.as_deref(), Some("Hoãn 90 giây"));
    assert_eq!(pre_break_button_labels(Locale::En, Some(90)).postpone.as_deref(), Some("Postpone 90 s"));
}

#[test]
fn postpone_label_absent_when_hidden() {
    assert!(pre_break_button_labels(Locale::Vi, None).postpone.is_none());
}

#[test]
fn other_labels_localized() {
    let vi = pre_break_button_labels(Locale::Vi, None);
    assert_eq!((vi.skip, vi.pause, vi.pause_30m, vi.pause_1h, vi.pause_until_enabled),
        ("Bỏ qua", "Tạm dừng", "30 phút", "1 giờ", "Đến khi bật lại"));
    let en = pre_break_button_labels(Locale::En, None);
    assert_eq!((en.skip, en.pause, en.pause_30m, en.pause_1h, en.pause_until_enabled),
        ("Skip", "Pause", "30 minutes", "1 hour", "Until I resume"));
}

#[test]
fn banner_origins_are_top_center() {
    // Windows: compute_windows_banner_origin((0, 0, 1920, 1032), (400, 120), 16) == (760, 16).
    // macOS (gốc toạ độ ở dưới): visible_frame { x: 0, y: 0, width: 1440, height: 875 }, size (432, 152)
    //   -> (504.0, 875.0 - 152.0 - 16.0) == (504.0, 707.0).
}

#[test]
fn border_polyline_starts_top_center_and_shrinks() {
    // remaining = 1.0: điểm đầu == (w/2, 0.0); tổng độ dài ≈ chu vi (2*(w+h) - 8r + 2πr), sai số < 1.0.
    // remaining = 0.25: tổng độ dài ≈ 0.25 * chu vi; điểm cuối == (w/2, 0.0).
    // remaining = 0.0: Vec rỗng.
}

#[test]
fn buttons_arm_after_slide_in_plus_delay() {
    assert!(!buttons_armed(819));
    assert!(buttons_armed(820));
}

#[test]
fn take_commands_drains_queue_in_order() {
    // push Hold(true), Postpone -> take_commands() == [Hold(true), Postpone]; lần gọi sau trả rỗng.
}
```

Test daemon: `banner_commands_map_to_scheduler_events` kiểm tra từng nhánh ánh xạ ở trên, gồm `Pause { minutes: Some(30) }` → `duration_secs: Some(1800)`.

- [ ] **Step 2: Chạy test, xác nhận thất bại**

Run: `cargo test -p sye-platform notify::tests && cargo test -p sye-cli`
Expected: FAIL.

- [ ] **Step 3: Cài đặt** theo Interfaces. Cập nhật test cũ của `compute_*_banner_origin` (khoảng dòng 2622) sang toạ độ top center. Banner macOS và Windows lúc này vẫn vẽ giao diện cũ, chỉ nhận thêm tham số.

- [ ] **Step 4: Chạy test, xác nhận thành công**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sye-platform crates/sye-cli/src/daemon.rs
git commit -m "feat(notify): banner command queue, button labels, and top-center geometry"
```

---

### Task 5: Banner macOS theo bố cục A

**Files:**
- Modify: `crates/sye-platform/src/notify.rs` `mod macos_impl`

**Interfaces:**
- Consumes: `push_banner_command`, `pre_break_button_labels`, `compute_macos_banner_origin`, `buttons_armed`, `BANNER_SLIDE_*` (Task 4). `show_banner` nhận thêm `controls: PreBreakControls` và `held: bool`.

Thay đổi:
1. Bỏ hành vi ẩn banner khi bấm vào thân card (`BannerClickView::mouse_down` và `USER_DISMISSED`).
2. Thêm hàng nút dưới tầng nội dung. Mỗi nút là một view có `mouseDown:` gọi `push_banner_command` khi `buttons_armed` trả `true`. Nút bị ẩn khi `controls` không cho phép. Khi `controls.any()` là `false`, banner giữ chiều cao cũ.
3. Nút Tạm dừng mở dropdown vẽ trong chính panel: panel cao thêm để chứa 3 mục. Mục chọn gọi `push_banner_command(BannerCommand::Pause { .. })`. Không dùng `NSMenu`, vì menu native chạy vòng lặp modal trên main thread và chặn vòng lặp daemon.
4. Thêm `NSTrackingArea` trên card. `mouseEntered:` gửi `Hold(true)`. `mouseExited:` gửi `Hold(false)`. Vùng tracking phủ cả dropdown khi dropdown mở.
5. Khi `held` là `true`, badge hiện `⏸ <N>s`.
6. Thay `progress_track` bằng 2 `CAShapeLayer` trên card: viền nền (`border`, 1.5pt) và viền progress (`fill`, 3pt, `lineCap = round`). Path là hình chữ nhật bo góc 16pt, bắt đầu ở giữa cạnh trên, đi theo chiều kim đồng hồ. Animate `strokeStart` từ `1 - remaining` tới `1`. Ở 3 giây cuối, đổi `strokeColor` sang `urgent_border`. Khi đang giữ, dừng animation tại giá trị hiện tại.
7. Mở: đặt panel lệch lên trên bằng chiều cao card, rồi animate về vị trí đích (`BANNER_SLIDE_IN_SECS`, `COZY_EASE_OUT`) cùng với alpha. Đóng: animate ngược lại (`BANNER_SLIDE_OUT_SECS`), rồi `orderOut`. Khi Reduce Motion bật, chỉ animate alpha.

- [ ] **Step 1: Build**

Run: `cargo build -p sye-cli`
Expected: build sạch, không cảnh báo.

- [ ] **Step 2: Kiểm tra trên app thật**

Dùng skill `run` để chạy daemon với `short_break_interval_secs = 60` và `pre_break_warning_secs = 10`. Chụp screenshot vào `.tmp/`. Kiểm tra:
- Banner ở top center, dưới menu bar.
- 3 nút hiện đúng nhãn.
- Viền rút dần và đổi màu ở 3 giây cuối.
- Rê chuột thì badge hiện ⏸ và viền dừng.
- Từng nút cho kết quả đúng: lệnh `safe-your-eyes --status` báo `Waiting`, `Waiting` với break mới, `Stopped`.
- Với `strict_break = true`, banner không có nút.
- Bật Reduce Motion: banner chỉ fade.

- [ ] **Step 3: Commit**

```bash
git add crates/sye-platform/src/notify.rs
git commit -m "feat(notify-macos): top-center pre-break banner with actions and border progress"
```

---

### Task 6: Banner Windows theo bố cục A

**Files:**
- Modify: `crates/sye-platform/src/notify.rs` `mod windows_impl`

**Interfaces:**
- Consumes: giống Task 5, cộng `border_progress_polyline` và `compute_windows_banner_origin`.

Thay đổi:
1. Bỏ hành vi ẩn banner khi click vào thân card.
2. Vẽ 3 nút bằng GDI trong `layout` và `paint` hiện có. Hit-test trong `WM_LBUTTONDOWN`. Chỉ nhận click khi `buttons_armed` trả `true`.
3. Nút Tạm dừng mở dropdown vẽ bằng GDI trong chính cửa sổ banner (cửa sổ cao thêm). Không dùng `TrackPopupMenu`, vì lý do giống Task 5.
4. Dùng `TrackMouseEvent(TME_LEAVE)`. `WM_MOUSEMOVE` đầu tiên gửi `Hold(true)`. `WM_MOUSELEAVE` gửi `Hold(false)`.
5. Thay progress bar bằng `Polyline` từ `border_progress_polyline`, vẽ trong timer 60fps hiện có. Viền nền vẽ bằng `RoundRect`.
6. Slide: dùng timer hiện có để dịch `SetWindowPos` theo trục y với Cozy ease-out, kết hợp `SetLayeredWindowAttributes` cho alpha. Khi Reduce Motion bật (`SPI_GETCLIENTAREAANIMATION` trả `FALSE`), chỉ đổi alpha.

- [ ] **Step 1: Kiểm tra biên dịch**

Run: `cargo check -p sye-platform --target x86_64-pc-windows-msvc` (cần target đã cài). Nếu không có target, đẩy branch để CI build Windows.
Expected: không lỗi, không cảnh báo.

- [ ] **Step 2: Kiểm tra trên máy Windows**

Chạy app trên máy Windows hoặc VM và lặp lại danh sách kiểm tra của Task 5, Step 2. Nếu không có máy Windows, ghi rõ việc này trong mô tả PR.

- [ ] **Step 3: Commit**

```bash
git add crates/sye-platform/src/notify.rs
git commit -m "feat(notify-windows): top-center pre-break banner with actions and border progress"
```

---

### Task 7: Action trên thông báo Linux

**Files:**
- Modify: `crates/sye-platform/src/notify.rs` (nhánh `cfg(all(unix, not(target_os = "macos")))` của `show_pre_break` và `spawn_close_listener`)

**Interfaces:**
- Consumes: `push_banner_command`, `pre_break_button_labels` (Task 4).
- Produces: 3 action id: `"postpone"`, `"skip"`, `"pause_30m"`.

Thay đổi:
1. Thêm `.action(id, label)` cho từng nút mà `controls` cho phép. Nhãn Tạm dừng là `"<pause> <pause_30m>"`, ví dụ "Tạm dừng 30 phút".
2. Đổi listener để nhận cả action và sự kiện đóng (`wait_for_action`). Action gọi `push_banner_command`: `"pause_30m"` ánh xạ sang `Pause { minutes: Some(30) }`.
3. Khi `update()` thông báo đang hiện, giữ nguyên danh sách action.

- [ ] **Step 1: Viết test thất bại** cho hàm thuần `fn linux_action_to_command(id: &str) -> Option<BannerCommand>`. 3 id ở trên ánh xạ đúng. `"default"` và id lạ trả `None`.

- [ ] **Step 2: Chạy test, xác nhận thất bại**

Run: `cargo test -p sye-platform notify::tests::linux_action` (chạy trên Linux hoặc trong CI).
Expected: FAIL.

- [ ] **Step 3: Cài đặt** theo các thay đổi ở trên.

- [ ] **Step 4: Chạy test, xác nhận thành công**

Run: `cargo test -p sye-platform` trên Linux (hoặc trong CI).
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sye-platform/src/notify.rs
git commit -m "feat(notify-linux): postpone, skip, and pause actions on the pre-break notification"
```

---

### Task 8: Cập nhật spec, dọn plan

**Files:**
- Modify: `docs/specs/SPEC.md` (§5 `PreBreak`, §6 `allow_postpone` mặc định `true`, §7.3 lệnh từ banner, §8 schema v2 và migrate, §9.1 banner mới)
- Modify: `CHANGELOG.md`
- Modify: `.gitignore` (thêm `/.superpowers`)
- Delete: `docs/plans/2026-12-01-pre-break-actions.md`

- [ ] **Step 1:** Chuyển mọi quyết định lâu dài từ design doc vào `SPEC.md`:
  - 3 nút và quy tắc ẩn nút.
  - Giữ đếm ngược tối đa 60 giây.
  - Nút chỉ nhận click sau animation mở cộng 500ms.
  - Vị trí top center và animation trượt.
  - Viền progress và màu ở 3 giây cuối.
  - Action trên Linux.
  - Schema v2 và cách migrate.

  Xóa câu cũ "click hoặc đóng banner thì dừng cập nhật đếm ngược" ở §9.1.
- [ ] **Step 2:** Thêm mục vào `CHANGELOG.md` ở phần chưa phát hành.
- [ ] **Step 3:** Thêm `/.superpowers` vào `.gitignore`.
- [ ] **Step 4:** Xóa file plan này.
- [ ] **Step 5: Kiểm tra và commit**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

```bash
git add docs/specs/SPEC.md CHANGELOG.md .gitignore
git rm docs/plans/2026-12-01-pre-break-actions.md
git commit -m "docs: document pre-break banner actions in SPEC and remove the plan"
```

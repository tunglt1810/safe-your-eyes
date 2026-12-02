# Kế hoạch triển khai nhận diện thông minh cuộc họp và cuộc gọi

> **Dành cho agent thực thi:** Sử dụng quy trình `subagent-driven-development` (khuyến nghị) hoặc `executing-plans` để triển khai kế hoạch theo từng task. Đánh dấu từng bước bằng hộp kiểm (`- [ ]`).

**Goal:** Triển khai tính năng nhận diện thông minh cuộc họp và cuộc gọi điện (`while_in_meeting`) trên macOS, Windows và Linux.

**Spec:** Xem đầy đủ thiết kế và bảng từ khóa tại [2026-12-02-smart-meeting-detection-design.md](file:///Users/bez/Workspace/repos/bez/safe-your-eyes/docs/specs/2026-12-02-smart-meeting-detection-design.md) và đặc tả tổng tại [SPEC.md](file:///Users/bez/Workspace/repos/bez/safe-your-eyes/docs/specs/SPEC.md).

**Architecture:** Mở rộng `DoNotDisturbConfig`, `DndContext`, và `DoNotDisturbPolicy` trong `sye-core`, đồng thời tách bộ phân loại sang `crates/sye-core/src/meeting.rs`. Tách lớp truy vấn tín hiệu zero-permission trên ba hệ điều hành sang `crates/sye-platform/src/meeting.rs` rồi nối vào `sye-platform/src/dnd.rs`, `sye-cli/src/daemon.rs`, và `sye-ui`.

**Tech Stack:** Rust workspace (`sye-core`, `sye-platform`, `sye-ui`, `sye-cli`, `sye-e2e`), CoreAudio và CoreMediaIO FFI (macOS), `windows-sys` cùng `windows` feature `Win32_Media_Audio` (Windows), pure safe Rust với `pactl`, `/proc` và `x11rb` (Linux), `nsh_testing::Headless`.

## Global Constraints

- Giữ nguyên `CONFIG_SCHEMA_VERSION = 2`.
- Không thêm crate phụ thuộc mới vào workspace, chỉ bật feature `Win32_Media_Audio` trên crate `windows` đã có sẵn.
- Đảm bảo zero-permission trên cả ba hệ điều hành, không kích hoạt hộp thoại xin quyền Microphone, Camera, Accessibility hoặc Screen Recording.
- Giữ `#![forbid(unsafe_code)]` trong `sye-core` và trên Linux của `sye-platform`.
- Cô lập mọi khối `unsafe` FFI trong `crates/sye-platform/src/meeting.rs` trên macOS và Windows kèm chú thích `// SAFETY:` đầy đủ.
- Không dùng `unwrap()`, `expect()`, hoặc `panic!()` ở các đường dẫn có thể phát sinh lỗi.
- Đạt sạch ` cargo fmt --all -- --check` và ` cargo clippy --workspace --all-targets -- -D warnings`.

## Bản đồ cấu trúc tệp

- Tạo mới `crates/sye-core/src/meeting.rs`: chứa các hàm phân loại thuần Rust cho tiến trình loại trừ, thiết bị ảo loại trừ, ứng dụng liên lạc, tiến trình phụ cuộc gọi, tiêu đề cửa sổ cuộc họp, và ngữ cảnh cuộc họp.
- Sửa `crates/sye-core/src/config.rs`, `traits.rs`, `policies.rs`, `lib.rs`, `scheduler.rs`: mở rộng cấu hình `while_in_meeting`, tùy chọn truy vấn `check_meeting`, ngữ cảnh `DndContext`, lý do `DndReason::Meeting`, thứ tự ưu tiên 9 bước, và cập nhật kiểm thử scheduler.
- Tạo mới `crates/sye-platform/src/meeting.rs`: chứa `MeetingSnapshot` và bộ truy vấn đa nền tảng trên macOS, Windows và Linux.
- Sửa `crates/sye-platform/Cargo.toml`, `lib.rs`, `dnd.rs`: bật feature `Win32_Media_Audio` trên Windows và nối `MeetingSnapshot` vào `query_dnd_context_with`.
- Sửa `crates/sye-cli/src/daemon.rs`: truyền `check_meeting` từ cấu hình vào `DndQueryOptions`.
- Sửa `crates/sye-ui/src/i18n.rs`, `settings.rs`: bổ sung nhãn song ngữ và công tắc `Pause during meetings & calls (auto-detect)` trong tab `Policies`.
- Sửa `crates/sye-e2e/tests/tier1_features.rs` và `docs/specs/SPEC.md`: xác minh cấu hình mặc định qua CLI và đồng bộ mục `7.2 DoNotDisturb`.

---

### Task 1: Cấu hình, Tùy chọn truy vấn và Lõi chính sách (`sye-core`)

**Files:**
- Create: `crates/sye-core/src/meeting.rs`
- Modify: `crates/sye-core/src/config.rs:80-108,445-545`
- Modify: `crates/sye-core/src/traits.rs:106-122`
- Modify: `crates/sye-core/src/policies.rs:92-124,282-312,573-773`
- Modify: `crates/sye-core/src/lib.rs:1-125`
- Modify: `crates/sye-core/src/scheduler.rs:1705-1755,1943-1970`

**Interfaces:**
- Consumes: `DoNotDisturbConfig`, `DndContext`, `DndReason`, `DndDecision`, `DoNotDisturbPolicy` hiện có trong `sye-core`.
- Produces:

```rust
// crates/sye-core/src/config.rs
pub struct DoNotDisturbConfig {
    pub enabled: bool,
    pub skip_break_windows: Vec<String>,
    pub take_break_windows: Vec<String>,
    pub while_on_battery: bool,
    pub while_gaming: bool,
    pub while_in_meeting: bool,
}

// crates/sye-core/src/traits.rs
pub struct DndQueryOptions {
    pub check_fullscreen: bool,
    pub check_gaming: bool,
    pub check_meeting: bool,
    pub check_battery: bool,
}

// crates/sye-core/src/policies.rs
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

pub enum DndReason {
    OnBattery,
    SkipWindow,
    Meeting,
    Fullscreen,
    Gaming,
    SystemInhibited,
}

// crates/sye-core/src/meeting.rs (re-export qua sye_core)
pub fn is_excluded_meeting_process(name: Option<&str>) -> bool
pub fn is_excluded_virtual_device(name: &str) -> bool
pub fn is_known_communication_app(name: Option<&str>) -> bool
pub fn is_active_call_helper_process(name: Option<&str>) -> bool
pub fn is_meeting_window_title(process_name: Option<&str>, title: &str) -> bool
pub fn is_meeting_context(ctx: &DndContext) -> bool
```

- [ ] **Step 1: Viết các bài kiểm thử thất bại trước cho `config.rs`, `meeting.rs`, `policies.rs`, và `scheduler.rs`**
  - Trong `crates/sye-core/src/config.rs`, bổ sung kiểm thử xác nhận `Config::default().do_not_disturb.while_in_meeting` bằng `true`, nạp TOML thiếu khóa `while_in_meeting` vẫn giữ `true`, round-trip `while_in_meeting = false`, và `DoNotDisturbConfig::needs_query()` trả về `true` khi chỉ có `while_in_meeting` được bật.
  - Tạo khung test trong `crates/sye-core/src/meeting.rs` cho tất cả hàm phân loại ở mục 3.2 của spec thiết kế, bao gồm danh sách tiến trình loại trừ, thiết bị ảo loại trừ, ứng dụng liên lạc, tiến trình phụ `cpthost`, các mẫu tiêu đề tích cực (`Meet - abc-defg-hij - Chrome`, `Zoom Meeting`) và mẫu tiêu cực (`Google Meet pricing - Chrome`, `Zoom documentation - Firefox`).
  - Trong `crates/sye-core/src/policies.rs`, bổ sung kiểm thử cho thứ tự ưu tiên 9 bước và 4 tình huống ngoại lệ `take_break_windows` ở mục 3.3 của spec thiết kế (đang họp Zoom trong khi focus VS Code nằm trong `take_break_windows` vẫn chặn, mọi ứng dụng họp nằm trong `take_break_windows` thì cho phép, có hai ứng dụng họp nhưng chỉ một nằm trong `take_break_windows` thì vẫn chặn, và tín hiệu ẩn danh `meeting_app_names` rỗng vẫn chặn).
  - Trong `crates/sye-core/src/scheduler.rs`, bổ sung kiểm thử xác nhận `Scheduler::tick_with_policies` chặn lượt nghỉ tại `PreBreak` và `Break` khi `while_in_meeting = true` (kể cả khi `do_not_disturb.enabled = false`), và vẫn cho hiện giờ nghỉ khi `while_in_meeting = false`.

- [ ] **Step 2: Chạy test để xác nhận lỗi biên dịch hoặc thất bại ban đầu**

```zsh
 cargo test -p sye-core
```
Kỳ vọng: thất bại vì chưa có `crates/sye-core/src/meeting.rs`, chưa có `while_in_meeting`, `check_meeting`, `DndReason::Meeting`, và hai trường mới trong `DndContext`.

- [ ] **Step 3: Triển khai tối thiểu trên `sye-core`**
  - Mở rộng `DoNotDisturbConfig`, `DndQueryOptions`, `DndReason`, `DndContext`, và hàm `needs_query()`.
  - Cập nhật các struct literal `DoNotDisturbConfig { ... }` trong kiểm thử ở `policies.rs` (các dòng 575, 595, 649, 763) và `scheduler.rs` (dòng 1711) để gán giá trị `while_in_meeting` rõ ràng.
  - Triển khai đầy đủ `crates/sye-core/src/meeting.rs` theo bảng quy tắc ở mục 3.2 của spec thiết kế và khai báo `pub mod meeting` cùng các `pub use` trong `crates/sye-core/src/lib.rs`.
  - Cập nhật `DoNotDisturbPolicy::evaluate` trong `crates/sye-core/src/policies.rs` theo đúng 9 bước ưu tiên ở mục 3.3 của spec thiết kế.

- [ ] **Step 4: Chạy test và clippy cho `sye-core`**

```zsh
 cargo test -p sye-core
 cargo clippy -p sye-core --all-targets -- -D warnings
```
Kỳ vọng: toàn bộ unit test của `sye-core` đạt PASS và không có cảnh báo clippy.

- [ ] **Step 5: Commit Task 1**

```zsh
 git add crates/sye-core/src/config.rs crates/sye-core/src/traits.rs crates/sye-core/src/policies.rs crates/sye-core/src/meeting.rs crates/sye-core/src/lib.rs crates/sye-core/src/scheduler.rs
 git commit -m "feat(core): add smart meeting detection policy and classifiers"
```

---

### Task 2: Bộ nhận diện cuộc họp đa nền tảng (`sye-platform`)

**Files:**
- Create: `crates/sye-platform/src/meeting.rs`
- Modify: `crates/sye-platform/Cargo.toml:143-149`
- Modify: `crates/sye-platform/src/lib.rs:1-30`
- Modify: `crates/sye-platform/src/dnd.rs:365-405,585-648,702-731`

**Interfaces:**
- Consumes: `DndQueryOptions.check_meeting` và các hàm phân loại từ `sye_core` (`is_excluded_meeting_process`, `is_excluded_virtual_device`, `is_known_communication_app`, `is_active_call_helper_process`, `is_meeting_window_title`).
- Produces:

```rust
// crates/sye-platform/src/meeting.rs
pub(crate) struct MeetingSnapshot {
    pub detected: bool,
    pub app_names: Vec<String>,
}

pub(crate) fn query_meeting_snapshot() -> MeetingSnapshot // trên macOS và Windows
pub(crate) fn query_meeting_snapshot_linux(x11_state: Option<&X11DndStateView>) -> MeetingSnapshot // trên Linux hoặc nhận callback/danh sách cửa sổ từ dnd.rs
```

- [ ] **Step 1: Viết các bài kiểm thử đơn vị thuần cho parser đa nền tảng trong `crates/sye-platform/src/meeting.rs`**
  - Viết test chạy chéo trên mọi hệ điều hành (đặt dưới `#[cfg(test)]` hoặc `#[cfg(any(target_os = "...", test))]`) cho:
    - Hàm chuẩn hóa `MeetingSnapshot::push_app` lọc chuỗi rỗng, lọc trùng không phân biệt hoa thường, và đặt `detected = true`.
    - Bộ phân tích đầu ra `pactl list source-outputs` (bỏ qua khối có `Corked: yes`, bỏ qua stream `Peak detect`, `pavucontrol`, `gnome-control-center`, lọc `is_excluded_meeting_process`, lấy `application.process.binary` hoặc `application.name`).
    - Bộ phân tích đầu ra `pactl list sink-inputs` (bỏ qua khối `Corked: yes`, chỉ nhận khối có `media.role` bằng `phone` hoặc `communication`).
    - Bộ phân tích tệp trạng thái ALSA `/proc/asound/card*/pcm*c/sub*/status` nhận diện `state: RUNNING`.
    - Bộ giải mã tên tiến trình từ khóa `NonPackaged` trong `ConsentStore` của Windows (đổi `#` thành `\`, lấy tên tệp thực thi).
    - Bộ kiểm tra thiết bị ảo macOS loại bỏ các tên thiết bị ảo theo `sye_core::is_excluded_virtual_device`.

- [ ] **Step 2: Chạy test để xác nhận lỗi biên dịch ban đầu**

```zsh
 cargo test -p sye-platform
```
Kỳ vọng: thất bại vì chưa có module `crates/sye-platform/src/meeting.rs`.

- [ ] **Step 3: Bật `Win32_Media_Audio` và triển khai `crates/sye-platform/src/meeting.rs` cùng kết nối vào `dnd.rs`**
  - Trong `crates/sye-platform/Cargo.toml`, thêm `"Win32_Media_Audio"` vào danh sách `features` của crate `windows` dưới `[target.'cfg(windows)'.dependencies]`.
  - Khai báo `mod meeting` trong `crates/sye-platform/src/lib.rs` (chú ý giữ nguyên `#![cfg_attr(not(any(target_os = "windows", target_os = "macos")), forbid(unsafe_code))]`).
  - Triển khai phần macOS trong `meeting.rs` đúng 4 tầng ở mục 4.1 của spec thiết kế với `CoreAudio.framework` và `CoreMediaIO.framework` FFI tối giản (giải phóng `CFStringRef` sau khi đọc bundle ID, chú thích `// SAFETY:` đầy đủ, không chạy tầng 2 nếu hệ thống hỗ trợ `kAudioHardwarePropertyProcessObjectList`).
  - Triển khai phần Windows trong `meeting.rs` đúng 3 tầng ở mục 4.2 của spec thiết kế: Privacy Registry `ConsentStore`, WASAPI `IAudioSessionManager2` với COM guard an toàn và quy tắc chống false-positive trên `eRender`/`eCommunications`, cùng `EnumWindows` kết hợp `GetWindowTextW`.
  - Triển khai phần Linux trong `meeting.rs` đúng 4 tầng ở mục 4.3 của spec thiết kế bằng 100% pure safe Rust (`pactl`, ALSA `/proc/asound`, camera `/proc/<pid>/fd`, và tiêu đề cửa sổ X11 qua `x11rb` dùng chung kết nối hoặc trạng thái từ `X11DndState`).
  - Trong `crates/sye-platform/src/dnd.rs`, gọi truy vấn cuộc họp khi `options.check_meeting` là `true` ở cả `linux_impl`, `macos_impl`, và `windows_impl` rồi gán `meeting_detected` và `meeting_app_names` vào `DndContext`.

- [ ] **Step 4: Chạy test và clippy cho `sye-platform`**

```zsh
 cargo test -p sye-platform
 cargo clippy -p sye-platform --all-targets -- -D warnings
```
Kỳ vọng: toàn bộ unit test parser và smoke test `system_dnd_provider_returns_ok_in_headless_env` (với `DndQueryOptions::default()` có `check_meeting: true`) đều PASS và không có cảnh báo clippy.

- [ ] **Step 5: Commit Task 2**

```zsh
 git add crates/sye-platform/Cargo.toml crates/sye-platform/src/lib.rs crates/sye-platform/src/meeting.rs crates/sye-platform/src/dnd.rs
 git commit -m "feat(platform): detect active meetings and calls without OS permissions"
```

---

### Task 3: Tích hợp Daemon (`sye-cli`) và Settings UI + i18n (`sye-ui`)

**Files:**
- Modify: `crates/sye-cli/src/daemon.rs:924-942`
- Modify: `crates/sye-ui/src/i18n.rs:52-66,189-203,326-340`
- Modify: `crates/sye-ui/src/settings.rs:1066-1106,2985-3005,3797-3815,5420-5475`

**Interfaces:**
- Consumes: `DoNotDisturbConfig.while_in_meeting`, `DndQueryOptions.check_meeting`, `DoNotDisturbConfig::needs_query()`.
- Produces: truyền `check_meeting` trong `daemon.rs` và công tắc UI `pause_while_in_meeting` (EN: `Pause during meetings & calls (auto-detect)`, VI: `Tạm dừng khi họp hoặc gọi điện (tự nhận diện)`).

- [ ] **Step 1: Viết kiểm thử headless UI thất bại trước và cập nhật test phụ thuộc `needs_query()` trong `crates/sye-ui/src/settings.rs`**
  - Thêm bài kiểm thử `nsh_headless_meeting_toggle_autosaves_and_resets_to_default` (bên cạnh test của `while_gaming` quanh dòng 3797) để mở tab `Policies`, bật tắt công tắc `Pause during meetings & calls (auto-detect)`, kiểm tra `config.toml` lưu `while_in_meeting = false`, và kiểm tra `Reset to defaults` khôi phục về `true`.
  - Trong bài kiểm thử ở các dòng 5439–5455 của `crates/sye-ui/src/settings.rs`, bổ sung bước tắt `Pause during meetings & calls (auto-detect)` trước khi kiểm tra trạng thái vô hiệu hóa của nút `Remove` thuộc danh sách `Take-break` (vì `needs_query()` chỉ trả về `false` khi cả ba tùy chọn DND fullscreen, gaming và meeting đều tắt).
  - Trong test ở dòng 2991, cập nhật thêm `vm.config.do_not_disturb.while_in_meeting = false` để kiểm tra tính năng reset toàn diện.

- [ ] **Step 2: Chạy test của `sye-ui` để xác nhận bài kiểm thử mới thất bại**

```zsh
 cargo test -p sye-ui nsh_headless_meeting_toggle
```
Kỳ vọng: FAIL vì chưa có chuỗi nhãn và công tắc `Pause during meetings & calls (auto-detect)` trên giao diện.

- [ ] **Step 3: Cập nhật `daemon.rs`, `i18n.rs`, và `settings.rs`**
  - Trong `crates/sye-cli/src/daemon.rs` (quanh dòng 929), truyền thêm `check_meeting: dnd_cfg.while_in_meeting` vào `DndQueryOptions`.
  - Trong `crates/sye-ui/src/i18n.rs`, thêm trường `pub pause_while_in_meeting: &'static str` vào `UiText`, gán `"Pause during meetings & calls (auto-detect)"` cho `EN_TEXT` và `"Tạm dừng khi họp hoặc gọi điện (tự nhận diện)"` cho `VI_TEXT`. Cập nhật `policies_smart_dnd_caption` và `window_rules_caption` cho cả `EN_TEXT` và `VI_TEXT` để đề cập tới họp và gọi điện.
  - Trong `crates/sye-ui/src/settings.rs` (ngay dưới `pause_while_gaming` quanh dòng 1088), thêm một `stagger_item` chứa `cozy_switch` độc lập cho `m.config.do_not_disturb.while_in_meeting` và điều chỉnh chỉ số thứ tự `stagger_item` của các phần tử bên dưới tăng lên 1.

- [ ] **Step 4: Chạy test và clippy cho `sye-cli` và `sye-ui`**

```zsh
 cargo test -p sye-cli -p sye-ui
 cargo clippy -p sye-cli -p sye-ui --all-targets -- -D warnings
```
Kỳ vọng: toàn bộ test của `sye-cli` và `sye-ui` (bao gồm các headless test vừa thêm và test `Take-break`) đều PASS và không có cảnh báo clippy.

- [ ] **Step 5: Commit Task 3**

```zsh
 git add crates/sye-cli/src/daemon.rs crates/sye-ui/src/i18n.rs crates/sye-ui/src/settings.rs
 git commit -m "feat(ui,daemon): expose smart meeting detection toggle and daemon option"
```

---

### Task 4: E2E Test, Kiểm chứng toàn Workspace và Đồng bộ `SPEC.md`

**Files:**
- Modify: `crates/sye-e2e/tests/tier1_features.rs:120-135`
- Modify: `docs/specs/SPEC.md:146-170`

**Interfaces:**
- Consumes: `safe-your-eyes --print-default-config` và đặc tả `7.2 DoNotDisturb`.
- Produces: kiểm chứng E2E cho khóa cấu hình `do_not_disturb.while_in_meeting` và tài liệu `SPEC.md` đồng bộ.

- [ ] **Step 1: Cập nhật E2E test mặc định cấu hình trong `crates/sye-e2e/tests/tier1_features.rs`**
  - Ngay dưới kiểm tra `do_not_disturb.while_gaming == Some(true)` (quanh dòng 131), bổ sung kiểm tra `do_not_disturb.while_in_meeting == Some(true)`.

- [ ] **Step 2: Đồng bộ mục `7.2 DoNotDisturb` trong `docs/specs/SPEC.md`**
  - Viết bằng tiếng Anh chuẩn ASD-STE100 theo quy chuẩn của `SPEC.md`: cập nhật `do_not_disturb.while_in_meeting` mặc định `true` (hoạt động độc lập với `do_not_disturb.enabled`), liệt kê đủ 9 bước ưu tiên của `DoNotDisturbPolicy::evaluate` (với bước 4 cho phép `take_break_windows` ghi đè chỉ khi toàn bộ ứng dụng họp xác định được đều nằm trong danh sách đó), và mô tả ngắn cơ chế zero-permission trên Windows, macOS và Linux.

- [ ] **Step 3: Chạy toàn bộ cổng kiểm chứng workspace**

```zsh
 cargo fmt --all -- --check
 cargo clippy --workspace --all-targets -- -D warnings
 cargo test --workspace
```
Kỳ vọng: `cargo fmt` trả mã 0, `cargo clippy` không có cảnh báo hay lỗi trên tất cả target, và 100% test của các crate (`sye-core`, `sye-platform`, `sye-ui`, `sye-cli`, `sye-e2e`) đều PASS.

- [ ] **Step 4: Commit Task 4**

```zsh
 git add crates/sye-e2e/tests/tier1_features.rs docs/specs/SPEC.md
 git commit -m "docs(spec): sync DoNotDisturb specification and verify default config E2E"
```

---

### Task 5: Dọn dẹp sau khi hoàn tất

- [ ] **Step 1: Rà soát mọi quyết định lâu dài phát sinh khi triển khai**
  - Chuyển mọi quyết định lâu dài phát sinh trong quá trình thực hiện vào [SPEC.md](file:///Users/bez/Workspace/repos/bez/safe-your-eyes/docs/specs/SPEC.md) hoặc tệp ADR nếu có.
- [ ] **Step 2: Xóa tệp kế hoạch tạm sau khi nhánh được merge**

```zsh
 git rm docs/plans/2026-12-02-smart-meeting-detection.md
 git commit -m "chore(plans): remove completed smart meeting detection plan"
```

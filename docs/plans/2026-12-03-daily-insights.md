# Kế hoạch triển khai Thống kê nghỉ mắt cục bộ (Daily Insights)

> **Dành cho agent thực thi:** BẮT BUỘC dùng kỹ năng `subagent-driven-development` (khuyên dùng) hoặc `executing-plans` để thực thi từng task theo thứ tự. Các bước dùng hộp kiểm (`- [ ]`) để theo dõi tiến độ.

**Mục tiêu:** Bổ sung tính năng ghi nhận và hiển thị thống kê nghỉ mắt 100% cục bộ trong `insights.toml`, tab `Insights` của Settings, và lệnh `safe-your-eyes --status`.

**Kiến trúc:** `sye-core` cung cấp mô hình dữ liệu thuần Rust (`LocalDate`, `InsightsStore`) và phát `SchedulerAction::RecordInsight` từ `Scheduler` cùng `IpcCommand::ClearInsights`. `sye-platform` bổ sung đường dẫn `insights_file` và hàm `local_today()` giữ nguyên `#![forbid(unsafe_code)]` trên Linux. `sye-ui` tách giao diện tab sang `crates/sye-ui/src/insights_tab.rs` không dùng thêm thẻ KPI, còn `sye-cli` lưu bền vào `insights.toml` và nối tóm tắt vào `--status`.

**Công nghệ:** Rust edition 2024, `serde`, `serde_json`, `toml`, `nsh-core` / `nsh-base` / `nsh-testing`, `sye-e2e`.

**Tài liệu thiết kế tham chiếu:** [docs/specs/2026-12-03-daily-insights-design.md](../specs/2026-12-03-daily-insights-design.md)

## Ràng buộc toàn cục

- Yêu cầu phiên bản Rust 1.97 trở lên với edition 2024.
- Mọi crate phải vượt qua `cargo fmt --check` và `cargo clippy --all-targets -- -D warnings`.
- Workspace cấm `unwrap()`, `expect()`, `panic!()`, `todo!()`, `unimplemented!()` trên mọi đường chạy có thể lỗi.
- `sye-core` và Linux trong `sye-platform` áp đặt `#![forbid(unsafe_code)]`.
- Không thêm bất kỳ crate phụ thuộc mới nào vào bất kỳ tệp `Cargo.toml` nào.
- Không tính chuỗi ngày (streak), không cắt gọn giới hạn 90 ngày, không thêm thẻ KPI mới trong tab `Insights`, không thêm công tắc bật hoặc tắt ghi thống kê trong `config.toml`.
- Mọi tệp tạm trong kiểm thử phải nằm trong thư mục `.tmp/` của kho mã nguồn, không dùng `/tmp` của hệ điều hành.

---

## Cấu trúc tệp thay đổi

- Tạo mới `crates/sye-core/src/insights.rs`: định nghĩa `LocalDate`, `DayInsights`, `InsightsStore`, `InsightOutcome`, `BreakInsightEvent`, `InsightsSummary`, `DailyBarPoint`, `InsightsError`.
- Sửa `crates/sye-core/src/lib.rs`: khai báo module `pub mod insights` và tái xuất các kiểu công khai.
- Sửa `crates/sye-core/src/scheduler.rs`: thêm `SchedulerAction::RecordInsight`, `StatusSnapshot.insights`, theo dõi loại và thời lượng lượt nghỉ đang chạy, phát hành động ở các nhánh kết thúc hợp lệ.
- Sửa `crates/sye-core/src/ipc.rs`: thêm `IpcCommand::ClearInsights` và cập nhật `classify_command_error`.
- Sửa `crates/sye-platform/src/paths.rs`: thêm trường `insights_file` vào `AppPaths` và hàm `insights_path_for_config`.
- Sửa `crates/sye-platform/src/clock.rs`: thêm hàm `local_today()`.
- Sửa `crates/sye-platform/src/lib.rs`: tái xuất `insights_path_for_config` và `local_today`.
- Tạo mới `crates/sye-ui/src/insights_tab.rs`: tách định dạng thời gian, trạng thái tab `Insights`, biểu đồ 7 ngày và nút xóa lịch sử 2 bước.
- Sửa `crates/sye-ui/src/i18n.rs`: bổ sung chuỗi EN và VI cho tab `Insights`.
- Sửa `crates/sye-ui/src/settings.rs`: thêm `SettingsTab::Insights`, cấu hình `SettingsInsightsConfig`, tự nạp lại khi đổi tab hoặc poll trạng thái, và nối vào `run_settings_with_hooks`.
- Sửa `crates/sye-ui/src/lib.rs`: khai báo `mod insights_tab` và tái xuất `SettingsInsightsConfig` cùng kiểu callback mới.
- Sửa `crates/sye-cli/src/daemon.rs`: nạp và lưu `InsightsStore`, xử lý `SchedulerAction::RecordInsight`, xử lý `IpcCommand::ClearInsights`, điền `StatusSnapshot.insights`, cập nhật `format_human_status`, thêm `clear_insights`.
- Sửa `crates/sye-cli/src/main.rs`: nối `SettingsInsightsConfig` thật cho lệnh mở Settings.
- Sửa `crates/sye-e2e/tests/tier1_features.rs`: thêm kịch bản E2E kiểm tra `--status`, `--status --json` và tính bền vững của `insights.toml` qua khởi động lại daemon.
- Sửa `docs/specs/SPEC.md` và xóa `docs/plans/2026-12-03-daily-insights.md` khi hoàn tất.

---

### Task 1: Mô hình dữ liệu và lưu trữ `sye-core::insights`

**Files:**
- Create: `crates/sye-core/src/insights.rs`
- Modify: `crates/sye-core/src/lib.rs:6-18,90-125`
- Test: `crates/sye-core/src/insights.rs`

**Interfaces:**
- Consumes: `crate::config::BreakType`, `crate::write_string_atomic`
- Produces:
```rust
pub const INSIGHTS_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl LocalDate {
    pub fn parse_ymd(input: &str) -> Option<Self>;
    pub fn format_ymd(&self) -> String;
    pub const fn to_days_since_epoch(&self) -> i64;
    pub const fn from_days_since_epoch(days: i64) -> Self;
    pub const fn add_days(&self, delta: i64) -> Self;
    pub const fn weekday(&self) -> u8;
    pub fn last_n_days(today: Self, count: usize) -> Vec<Self>;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DayInsights {
    pub short_completed: u64,
    pub long_completed: u64,
    pub skipped: u64,
    pub postponed: u64,
    pub rest_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsightOutcome {
    Completed,
    Skipped,
    Postponed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BreakInsightEvent {
    pub break_type: BreakType,
    pub outcome: InsightOutcome,
    pub rest_secs: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InsightsSummary {
    pub today_completed: u64,
    pub today_short_completed: u64,
    pub today_long_completed: u64,
    pub today_skipped: u64,
    pub today_postponed: u64,
    pub today_rest_secs: u64,
    pub total_rest_secs: u64,
    pub total_completed: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DailyBarPoint {
    pub date: LocalDate,
    pub completed: u64,
    pub rest_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InsightsStore {
    pub schema_version: u32,
    pub days: BTreeMap<String, DayInsights>,
}

impl InsightsStore {
    pub fn record(&mut self, date: LocalDate, event: BreakInsightEvent);
    pub fn clear(&mut self);
    pub fn summary(&self, today: LocalDate) -> InsightsSummary;
    pub fn last_7_days(&self, today: LocalDate) -> Vec<DailyBarPoint>;
    pub fn from_toml_str(input: &str) -> Result<Self, InsightsError>;
    pub fn to_toml_string(&self) -> Result<String, InsightsError>;
    pub fn load_or_default(path: &Path) -> (Self, Option<InsightsError>);
    pub fn save_to_path(&self, path: &Path) -> Result<(), InsightsError>;
}
```

- [ ] **Step 1: Khai báo module rỗng và viết test TDD trong `crates/sye-core/src/insights.rs`**

Tạo khung tối thiểu của `crates/sye-core/src/insights.rs` chỉ chứa chữ ký các kiểu dữ liệu công khai trả về giá trị rỗng tạm thời, gắn `pub mod insights` vào `crates/sye-core/src/lib.rs`, và viết đầy đủ các test cho `LocalDate` (năm nhuận `2024-02-29`, năm không nhuận `2023-02-29`, chuyển ngày qua ranh giới `12-31` sang `01-01`, `weekday`, `last_n_days`), `InsightsStore::record`, `summary`, `last_7_days` (có ngày trống ở giữa), `clear`, `from_toml_str` / `to_toml_string`, và `load_or_default` với tệp thiếu, tệp hỏng hoặc sai `schema_version` trong `.tmp/sye-core-insights-test`.

```rust
#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn local_date_parsing_leap_years_and_rollover() {
        assert_eq!(
            LocalDate::parse_ymd("2024-02-29"),
            Some(LocalDate { year: 2024, month: 2, day: 29 })
        );
        assert_eq!(LocalDate::parse_ymd("2023-02-29"), None);
        assert_eq!(LocalDate::parse_ymd("2026-13-01"), None);

        let nye = LocalDate { year: 2025, month: 12, day: 31 };
        let nyd = nye.add_days(1);
        assert_eq!(nyd, LocalDate { year: 2026, month: 1, day: 1 });
        assert_eq!(nyd.add_days(-1), nye);
        assert_eq!(LocalDate { year: 2026, month: 12, day: 3 }.weekday(), 3);
    }

    #[test]
    fn insights_store_records_summarizes_persists_and_clears() -> Result<(), Box<dyn std::error::Error>> {
        let mut store = InsightsStore::default();
        let d1 = LocalDate { year: 2026, month: 12, day: 1 };
        let d3 = LocalDate { year: 2026, month: 12, day: 3 };

        store.record(d1, BreakInsightEvent {
            break_type: BreakType::Short,
            outcome: InsightOutcome::Completed,
            rest_secs: 15,
        });
        store.record(d3, BreakInsightEvent {
            break_type: BreakType::Long,
            outcome: InsightOutcome::Completed,
            rest_secs: 60,
        });
        store.record(d3, BreakInsightEvent {
            break_type: BreakType::Short,
            outcome: InsightOutcome::Skipped,
            rest_secs: 0,
        });
        store.record(d3, BreakInsightEvent {
            break_type: BreakType::Short,
            outcome: InsightOutcome::Postponed,
            rest_secs: 0,
        });

        let sum = store.summary(d3);
        assert_eq!(sum.today_completed, 1);
        assert_eq!(sum.today_long_completed, 1);
        assert_eq!(sum.today_skipped, 1);
        assert_eq!(sum.today_postponed, 1);
        assert_eq!(sum.today_rest_secs, 60);
        assert_eq!(sum.total_completed, 2);
        assert_eq!(sum.total_rest_secs, 75);

        let bars = store.last_7_days(d3);
        assert_eq!(bars.len(), 7);
        assert_eq!(bars[4].date, d1);
        assert_eq!(bars[4].completed, 1);
        assert_eq!(bars[5].completed, 0);
        assert_eq!(bars[6].date, d3);
        assert_eq!(bars[6].completed, 1);

        let repo_tmp = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join(".tmp")
            .join("sye-core-insights-test");
        std::fs::create_dir_all(&repo_tmp)?;
        let file = repo_tmp.join("insights.toml");
        store.save_to_path(&file)?;
        let (reloaded, err) = InsightsStore::load_or_default(&file);
        assert!(err.is_none());
        assert_eq!(reloaded, store);

        store.clear();
        assert_eq!(store.summary(d3).total_completed, 0);
        assert!(store.days.is_empty());
        Ok(())
    }

    #[test]
    fn insights_store_falls_back_on_corrupt_or_wrong_schema() -> Result<(), Box<dyn std::error::Error>> {
        let repo_tmp = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join(".tmp")
            .join("sye-core-insights-fallback");
        std::fs::create_dir_all(&repo_tmp)?;

        let corrupt = repo_tmp.join("corrupt.toml");
        std::fs::write(&corrupt, "schema_version = \"bad\"\n")?;
        let (s1, err1) = InsightsStore::load_or_default(&corrupt);
        assert_eq!(s1, InsightsStore::default());
        assert!(matches!(err1, Some(InsightsError::Parse { .. })));

        let wrong_ver = repo_tmp.join("wrong_ver.toml");
        std::fs::write(&wrong_ver, "schema_version = 99\n")?;
        let (s2, err2) = InsightsStore::load_or_default(&wrong_ver);
        assert_eq!(s2, InsightsStore::default());
        assert!(matches!(err2, Some(InsightsError::UnsupportedSchemaVersion { found: 99, .. })));
        Ok(())
    }
}
```

- [ ] **Step 2: Chạy test để xác nhận thất bại trước khi cài đặt**

Run: ` cargo test -p sye-core insights`
Expected: FAIL với các assertion trong `local_date_parsing_leap_years_and_rollover` và `insights_store_records_summarizes_persists_and_clears`.

- [ ] **Step 3: Cài đặt đầy đủ `crates/sye-core/src/insights.rs` và tái xuất tại `crates/sye-core/src/lib.rs`**

Cài đặt thuật toán Hinnant cho `to_days_since_epoch` / `from_days_since_epoch`, kiểm tra năm nhuận trong `parse_ymd`, toàn bộ phương thức `InsightsStore` với `saturating_add` và `write_string_atomic`, không cắt gọn 90 ngày, rồi tái xuất các kiểu công khai trong `crates/sye-core/src/lib.rs`.

- [ ] **Step 4: Chạy kiểm tra pass**

Run: ` cargo test -p sye-core insights`
Expected: PASS toàn bộ test trong module `insights`.

---

### Task 2: Tích hợp `Scheduler`, `StatusSnapshot` và `IpcCommand::ClearInsights`

**Files:**
- Modify: `crates/sye-core/src/scheduler.rs`
- Modify: `crates/sye-core/src/ipc.rs:10-26,134-150`
- Modify: `crates/sye-core/src/lib.rs`
- Test: `crates/sye-core/src/scheduler.rs`, `crates/sye-core/src/ipc.rs`

**Interfaces:**
- Consumes: `BreakInsightEvent`, `InsightOutcome`, `InsightsSummary` từ Task 1
- Produces:
```rust
// crates/sye-core/src/scheduler.rs
pub enum SchedulerAction {
    // ... các biến thể hiện có giữ nguyên
    RecordInsight(BreakInsightEvent),
}

pub struct StatusSnapshot {
    // ... các trường hiện có giữ nguyên
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insights: Option<InsightsSummary>,
}

// crates/sye-core/src/ipc.rs
pub enum IpcCommand {
    // ... các biến thể hiện có giữ nguyên
    ClearInsights,
}
```

- [ ] **Step 1: Viết test TDD trong `scheduler.rs` và `ipc.rs`**

Thêm test vào `crates/sye-core/src/scheduler.rs` kiểm tra các kịch bản sau:
- Hoàn thành lượt nghỉ (kể cả lượt nghỉ thủ công `--long-break` khi hàng đợi đang đứng ở short break) phát `SchedulerAction::RecordInsight` với `InsightOutcome::Completed`, đúng `break_type` và `rest_secs`.
- Bỏ qua ở overlay (`OverlayOutcome::Skipped`) và ở thông báo trước giờ nghỉ (`PreBreakSkip`) phát `RecordInsight` với `InsightOutcome::Skipped` và `rest_secs == 0`.
- Hoãn ở overlay (`OverlayOutcome::Postponed`) và ở thông báo trước giờ nghỉ (`PreBreakPostpone`) phát `RecordInsight` với `InsightOutcome::Postponed` và `rest_secs == 0`.
- Đóng ngang overlay (`OverlayOutcome::Closed`) không phát `RecordInsight`.
- Khởi tạo `StatusSnapshot` từ JSON cũ không có khóa `insights` vẫn deserialize thành công với `insights: None`.

Thêm test vào `crates/sye-core/src/ipc.rs` kiểm tra `encode_line` và `decode_command` cho `IpcCommand::ClearInsights` (`{"cmd":"clear_insights"}`).

- [ ] **Step 2: Chạy test để xác nhận lỗi biên dịch hoặc thất bại**

Run: ` cargo test -p sye-core`
Expected: FAIL do chưa có `SchedulerAction::RecordInsight`, `StatusSnapshot.insights`, và `IpcCommand::ClearInsights`.

- [ ] **Step 3: Cập nhật `scheduler.rs` và `ipc.rs`**

Thực hiện đúng các điểm sau để tránh sai sót:
- Thêm trường `active_break_type: Option<BreakType>` và `active_break_duration_secs: u64` trên `Scheduler`, gán giá trị khi gọi `enter_break`, và xóa về `None` / `0` khi rời trạng thái `Break` (kể cả trong `cleanup` hoặc hoàn thành).
- Trong `complete_break`, đọc `active_break_type` và `active_break_duration_secs` trước khi xóa để phát `SchedulerAction::RecordInsight(BreakInsightEvent { break_type, outcome: InsightOutcome::Completed, rest_secs })`.
- Trong `handle_overlay_finished(OverlayOutcome::Skipped)`, đọc `active_break_type` trước khi gọi `advance_after_skip_or_close(true)` và phát `RecordInsight` với `InsightOutcome::Skipped`.
- Trong `handle_overlay_finished(OverlayOutcome::Postponed { .. })`, đọc `active_break_type` để phát `RecordInsight` với `InsightOutcome::Postponed`.
- Trong `handle_pre_break_skip` và `handle_pre_break_postpone`, đọc `self.queue.as_ref().map(|q| q.current().break_type)` trước khi gọi `advance_after_skip_or_close(false)` để phát `RecordInsight` tương ứng.
- Trong `StatusSnapshot` tại `scheduler.rs` và mọi struct literal test của `scheduler.rs`, thêm `insights: None`.
- Trong `ipc.rs`, thêm `IpcCommand::ClearInsights` và đưa `"clear_insights"` vào `classify_command_error`.

- [ ] **Step 4: Chạy toàn bộ test của `sye-core`**

Run: ` cargo test -p sye-core`
Expected: PASS toàn bộ test trong `sye-core`.

---

### Task 3: Đường dẫn `insights_file` và hàm `local_today()` trong `sye-platform`

**Files:**
- Modify: `crates/sye-platform/src/paths.rs:8-94,118-181`
- Modify: `crates/sye-platform/src/clock.rs:1-102`
- Modify: `crates/sye-platform/src/lib.rs:35,47-49`
- Test: `crates/sye-platform/src/paths.rs`, `crates/sye-platform/src/clock.rs`

**Interfaces:**
- Consumes: `sye_core::LocalDate` từ Task 1
- Produces:
```rust
// crates/sye-platform/src/paths.rs
pub struct AppPaths {
    pub config_file: PathBuf,
    pub session_file: PathBuf,
    pub update_cache_file: PathBuf,
    pub insights_file: PathBuf,
    pub socket_path: PathBuf,
}

pub fn insights_path_for_config(config_path: &Path) -> PathBuf;

// crates/sye-platform/src/clock.rs
pub fn local_today() -> LocalDate;
```

- [ ] **Step 1: Viết test TDD cho `AppPaths.insights_file`, `insights_path_for_config` và `local_today()`**

Trong `crates/sye-platform/src/paths.rs`, thêm test kiểm tra `AppPaths::resolve()` đặt `insights_file` tên `insights.toml` cùng thư mục với `session_file`, và `AppPaths::with_overrides(Some(custom_cfg), None)` gán `insights_file` bằng `insights_path_for_config(&custom_cfg)`.

Trong `crates/sye-platform/src/clock.rs`, thêm test kiểm tra `local_today()` trả về `LocalDate` có `year >= 2024`, `month` trong `1..=12`, và `day` trong `1..=31`.

- [ ] **Step 2: Chạy test để xác nhận thất bại**

Run: ` cargo test -p sye-platform`
Expected: FAIL do chưa có trường `insights_file`, hàm `insights_path_for_config`, và hàm `local_today`.

- [ ] **Step 3: Cài đặt trong `paths.rs`, `clock.rs`, và `lib.rs`**

Cài đặt lần lượt theo quy tắc mỗi nền tảng:
- Cập nhật `AppPaths::resolve` và `AppPaths::with_overrides` trong `paths.rs` để gán `insights_file` đồng nhất với `session_file` và `update_cache_file`, và thêm `pub fn insights_path_for_config(config_path: &Path) -> PathBuf`.
- Trong `clock.rs`, cài đặt `pub fn local_today() -> LocalDate`:
  - `#[cfg(target_os = "macos")]`: lấy giây từ `SystemTime::now()`, khởi tạo `libc::tm` zeroed, gọi `libc::localtime_r(&secs, &mut tm)` với chú thích `// SAFETY:`, kiểm tra con trỏ khác null và ánh xạ năm (`tm_year + 1900`), tháng (`tm_mon + 1`), ngày (`tm_mday`).
  - `#[cfg(target_os = "windows")]`: gọi `windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st)` với chú thích `// SAFETY:`.
  - `#[cfg(all(unix, not(target_os = "macos")))]`: giữ `#![forbid(unsafe_code)]` bằng `std::process::Command::new("date").arg("+%Y-%m-%d").output()` và phân tích bằng `LocalDate::parse_ymd`.
  - Fallback chung khi lệnh OS lỗi: tính từ `SystemTime::now().duration_since(UNIX_EPOCH)` chia `86_400` giây bằng `LocalDate::from_days_since_epoch`.
- Tái xuất `local_today` và `insights_path_for_config` trong `crates/sye-platform/src/lib.rs`.

- [ ] **Step 4: Chạy test `sye-platform`**

Run: ` cargo test -p sye-platform`
Expected: PASS toàn bộ test trong `sye-platform`.

---

### Task 4: Giao diện tab `Insights` trong `sye-ui`

**Files:**
- Create: `crates/sye-ui/src/insights_tab.rs`
- Modify: `crates/sye-ui/src/i18n.rs`
- Modify: `crates/sye-ui/src/settings.rs`
- Modify: `crates/sye-ui/src/lib.rs`
- Modify: `crates/sye-cli/src/main.rs:273-283` (chỉ cập nhật lời gọi `run_settings_with_hooks` truyền `SettingsInsightsConfig::default()` tạm để toàn workspace biên dịch xanh trước Task 5)
- Test: `crates/sye-ui/src/insights_tab.rs`, `crates/sye-ui/src/settings.rs`

**Interfaces:**
- Consumes: `sye_core::{InsightsStore, InsightsSummary, LocalDate, Locale}`
- Produces:
```rust
// crates/sye-ui/src/insights_tab.rs & crates/sye-ui/src/lib.rs
pub type ClearInsightsCallback = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;
pub type LocalTodayCallback = Arc<dyn Fn() -> LocalDate + Send + Sync>;

#[derive(Clone, Default)]
pub struct SettingsInsightsConfig {
    pub insights_path: Option<PathBuf>,
    pub local_today: Option<LocalTodayCallback>,
    pub on_clear_insights: Option<ClearInsightsCallback>,
}

// crates/sye-ui/src/settings.rs
pub enum SettingsTab {
    Timing,
    Policies,
    Exercises,
    Insights,
    About,
}
```

- [ ] **Step 1: Tạo khung `insights_tab.rs` và viết test TDD + Headless UI test**

Viết unit test cho các hàm định dạng thời gian (`format_today_rest_duration`, `format_total_rest_duration`) ở cả `Locale::Vi` và `Locale::En` theo đúng quy tắc trong mục 5.3 của spec, và viết test `nsh_testing::Headless` cho tab `Insights`:
- Khi `InsightsStore` rỗng: hiển thị chuỗi rỗng và nút Xóa lịch sử ở trạng thái vô hiệu hóa.
- Khi `InsightsStore` có dữ liệu trong 7 ngày: hiển thị dòng Hôm nay, dòng Tổng thời gian nghỉ mắt tính bằng giờ, nhãn 7 ngày gần nhất, không có hàng thẻ KPI thừa bên trong nội dung tab.
- Kiểm tra luồng xác nhận 2 bước: bấm `Xóa lịch sử` rồi bấm `Hủy` vẫn giữ nguyên dữ liệu, còn bấm `Xóa lịch sử` rồi bấm `Xác nhận xóa?` gọi `on_clear_insights`, xóa sạch store và vô hiệu hóa nút.

- [ ] **Step 2: Chạy test `sye-ui` để xác nhận thất bại**

Run: ` cargo test -p sye-ui`
Expected: FAIL do chưa cài đặt `insights_tab.rs`, chuỗi i18n, và `SettingsTab::Insights`.

- [ ] **Step 3: Cài đặt `insights_tab.rs`, `i18n.rs`, `settings.rs`, `lib.rs` và cập nhật lời gọi tại `sye-cli/src/main.rs`**

Thực hiện chi tiết:
- Trong `crates/sye-ui/src/i18n.rs`: thêm các trường `tab_insights`, tiêu đề dòng Hôm nay, tiêu đề dòng Tổng thời gian nghỉ mắt, tiêu đề và phụ đề biểu đồ 7 ngày, nhãn cột Hôm nay và các thứ trong tuần, thông báo trống, ghi chú lưu cục bộ, nhãn nút `Xóa lịch sử`, `Xác nhận xóa?`, `Hủy`, và lỗi khi xóa thất bại cho cả EN và VI.
- Trong `crates/sye-ui/src/insights_tab.rs`: cài đặt `SettingsInsightsConfig`, hàm định dạng thời gian (dùng dấu phẩy thập phân ở VI và dấu chấm ở EN cho tổng giờ), hàm dựng card tóm tắt 2 dòng, card biểu đồ 7 cột dùng màu `kpi::SAGE_ACCENT` / `colors::TRACK`, trạng thái rỗng, và nút xóa lịch sử 2 bước inline (`destructive_button` + `secondary_button`) kèm hiển thị lỗi qua signal banner nếu callback thất bại.
- Trong `crates/sye-ui/src/settings.rs`: thêm `SettingsTab::Insights` vào `SettingsTab::ALL` ở vị trí thứ 4, nạp `InsightsStore` khi khởi tạo, khi chuyển sang tab `Insights`, và khi vòng poll `on_poll_status` nhận `StatusSnapshot.insights` thay đổi. Thêm tham số `insights_config: SettingsInsightsConfig` vào `run_settings_with_hooks` và tái xuất tại `crates/sye-ui/src/lib.rs`.
- Trong `crates/sye-cli/src/main.rs`: truyền `sye_ui::SettingsInsightsConfig::default()` tạm vào `run_settings_with_hooks` để workspace biên dịch xanh.

- [ ] **Step 4: Chạy test `sye-ui` và kiểm tra biên dịch workspace**

Run: ` cargo test -p sye-ui && cargo check --workspace --all-targets`
Expected: PASS toàn bộ unit test và headless UI test của `sye-ui`, toàn workspace biên dịch không lỗi.

---

### Task 5: Tích hợp Daemon, IPC `ClearInsights`, CLI `--status` và dây nối Settings thật trong `sye-cli`

**Files:**
- Modify: `crates/sye-cli/src/daemon.rs`
- Modify: `crates/sye-cli/src/main.rs:220-290`
- Test: `crates/sye-cli/src/daemon.rs`

**Interfaces:**
- Consumes: `InsightsStore`, `IpcCommand::ClearInsights`, `SchedulerAction::RecordInsight`, `AppPaths.insights_file`, `sye_platform::local_today`, `sye_ui::SettingsInsightsConfig`
- Produces:
```rust
// crates/sye-cli/src/daemon.rs
pub(crate) fn clear_insights(socket_path: &Path, insights_file: &Path) -> Result<(), String>;
pub(crate) fn format_human_status(snapshot: &sye_core::scheduler::StatusSnapshot) -> String;
```

- [ ] **Step 1: Viết test TDD trong `crates/sye-cli/src/daemon.rs`**

Thêm các unit test sau vào `crates/sye-cli/src/daemon.rs`:
- `format_human_status` khi `insights` là `None` giữ nguyên chuỗi cũ.
- `format_human_status` khi `insights` có dữ liệu kiểm tra đúng số ít (`1 break`), số nhiều (`6 breaks`), và các ngưỡng `0m`, `45s`, `2m 15s`, `12.4h`.
- `clear_insights` khi không có daemon đang chạy ở `socket_path` sẽ ghi trực tiếp `InsightsStore::default()` vào `insights_file`.
- Xử lý `IpcCommand::ClearInsights` trên đường IPC của daemon xóa sạch `InsightsStore` và trả `IpcResponse::Ok`.

- [ ] **Step 2: Chạy test `sye-cli` để xác nhận thất bại**

Run: ` cargo test -p sye-cli`
Expected: FAIL do chưa có `clear_insights`, chưa xử lý `RecordInsight` / `ClearInsights`, và chưa cập nhật `format_human_status`.

- [ ] **Step 3: Cài đặt trong `daemon.rs` và nối dây trong `main.rs`**

Thực hiện lần lượt:
- Trên `DaemonHost<'a>` trong `crates/sye-cli/src/daemon.rs`, thêm `insights_file: &'a Path` và `insights: InsightsStore` (nạp lúc khởi động từ `&paths.insights_file`, log cảnh báo ra stderr nếu tệp hỏng).
- Trong `DaemonHost::execute`, xử lý `SchedulerAction::RecordInsight(event)` bằng cách gọi `self.insights.record(sye_platform::local_today(), event)` rồi `save_to_path(self.insights_file)` (cảnh báo stderr nếu lỗi đĩa).
- Trong nhánh xử lý `IpcCommand::Status`, điền `insights: Some(self.insights.summary(sye_platform::local_today()))` vào `StatusSnapshot`.
- Trong nhánh xử lý `IpcCommand::ClearInsights`, tạo bản sao dự phòng trong RAM, gọi `self.insights.clear()` và lưu xuống `self.insights_file`. Nếu lưu thành công trả `IpcResponse::Ok`. Nếu lưu thất bại khôi phục bản sao và trả `IpcResponse::Error { code: IpcErrorCode::InternalError, .. }`.
- Cập nhật `format_human_status` để nối ` | Today: <N> break(s) (<today_dur>) | Total rest: <total_dur>` khi `snapshot.insights` là `Some(summary)`.
- Cài đặt `pub(crate) fn clear_insights(socket_path: &Path, insights_file: &Path) -> Result<(), String>` gửi `IpcCommand::ClearInsights` tới daemon, và chỉ khi nhận lỗi không kết nối được daemon thì ghi trực tiếp `InsightsStore::default()` vào `insights_file`.
- Trong `crates/sye-cli/src/main.rs`, tạo `SettingsInsightsConfig` với `insights_path: Some(paths.insights_file.clone())`, `local_today: Some(Arc::new(sye_platform::local_today))`, và `on_clear_insights` gọi `daemon::clear_insights`.

- [ ] **Step 4: Chạy test toàn workspace**

Run: ` cargo test --workspace`
Expected: PASS toàn bộ unit test và integration test trên tất cả crate.

---

### Task 6: Kiểm thử E2E, xác minh chất lượng toàn cục và hoàn tất tài liệu

**Files:**
- Modify: `crates/sye-e2e/tests/tier1_features.rs`
- Modify: `docs/specs/SPEC.md`
- Delete: `docs/plans/2026-12-03-daily-insights.md`

- [ ] **Step 1: Viết kiểm thử E2E trong `crates/sye-e2e/tests/tier1_features.rs`**

Thêm kịch bản E2E mới (đặt tên theo quy ước `test_t1_insights_*`) khởi chạy daemon `--headless`, kích hoạt `--short-break`, chờ break hoàn thành, kiểm tra `safe-your-eyes --status` và `--status --json` có `today_completed == 1`, `today_short_completed == 1`, `total_completed == 1`, `total_rest_secs >= 1`, sau đó dừng daemon và khởi động lại trên cùng `--config` để xác nhận `insights.toml` giữ nguyên số liệu tích lũy.

- [ ] **Step 2: Build binary và chạy E2E + toàn bộ kiểm tra chất lượng**

Run:
```bash
 cargo fmt --check
 cargo clippy --all-targets -- -D warnings
 cargo test --workspace
 cargo build --bin safe-your-eyes
 SYE_E2E_BIN=target/debug/safe-your-eyes cargo test -p sye-e2e --features e2e -- --test-threads=4
```
Expected: Mọi lệnh thoát với mã `0`, không có cảnh báo clippy, toàn bộ E2E test đạt 100%.

- [ ] **Step 3: Cập nhật `docs/specs/SPEC.md` và xóa tệp kế hoạch**

Ghi nhận các quyết định lâu dài của Daily Insights (tệp `insights.toml`, `IpcCommand::ClearInsights`, trường `StatusSnapshot.insights`, đầu ra `--status` và tab `Insights`) vào `docs/specs/SPEC.md`, rồi xóa tệp `docs/plans/2026-12-03-daily-insights.md` theo đúng quy tắc quản lý plan.

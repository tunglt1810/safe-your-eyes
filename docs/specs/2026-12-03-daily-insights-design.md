# Thiết kế tính năng Thống kê nghỉ mắt cục bộ (Daily Insights)

## 1. Mục tiêu và Phạm vi

Safe Your Eyes bổ sung tính năng ghi nhận và hiển thị thống kê nghỉ mắt 100% cục bộ trên macOS, Windows và Linux.

Tính năng này tuân theo các nguyên tắc thiết kế sau:

1. Ứng dụng lưu toàn bộ lịch sử thống kê theo ngày `YYYY-MM-DD` trong tệp `insights.toml` trên máy người dùng và không cắt gọn giới hạn 90 ngày.
2. Cửa sổ Settings hiển thị số liệu hôm nay, tổng thời gian nghỉ mắt tích lũy và biểu đồ 7 ngày gần nhất trong tab `Insights` (`Thống kê`).
3. Lệnh `safe-your-eyes --status` và `safe-your-eyes --status --json` hiển thị tóm tắt thống kê hôm nay và tổng thời gian nghỉ mắt tích lũy.
4. Workspace không thêm crate phụ thuộc mới nào.

Các hạng mục sau nằm ngoài phạm vi thiết kế này:

- Không tính chuỗi ngày liên tiếp (streak).
- Không thêm hàng thẻ KPI mới bên trong tab `Insights` vì cửa sổ Settings đã có sẵn `kpi_row` cố định ở đầu trang.
- Không thêm công tắc bật hoặc tắt việc ghi thống kê trong `config.toml`.
- Không lưu tên ứng dụng, tiêu đề cửa sổ, tên bài tập hoặc mốc giờ chi tiết trong ngày.
- Không gửi bất kỳ dữ liệu thống kê nào ra mạng.

## 2. Thuật ngữ thống nhất

Mỗi khái niệm dùng một tên gọi duy nhất xuyên suốt tài liệu này và mã nguồn:

| Khái niệm | Định danh Rust | Ý nghĩa |
|---|---|---|
| Ngày dương lịch cục bộ | `LocalDate` | Ngày gồm năm, tháng, ngày theo đồng hồ địa phương, định dạng chuẩn `YYYY-MM-DD`. |
| Thống kê một ngày | `DayInsights` | Bộ đếm số lượt nghỉ ngắn hoàn thành, nghỉ dài hoàn thành, bỏ qua, hoãn và tổng giây nghỉ trong một ngày. |
| Kho lưu trữ thống kê | `InsightsStore` | Cấu trúc gốc lưu trong `insights.toml`, chứa `schema_version` và bản đồ `days`. |
| Phiên bản lược đồ | `INSIGHTS_SCHEMA_VERSION` | Hằng số phiên bản tệp `insights.toml`, giá trị hiện tại là `1`. |
| Kết quả lượt nghỉ | `InsightOutcome` | Biến thể kết thúc lượt nghỉ được ghi nhận gồm `Completed`, `Skipped` và `Postponed`. |
| Sự kiện thống kê lượt nghỉ | `BreakInsightEvent` | Dữ liệu một lượt nghỉ do `Scheduler` phát ra để daemon ghi vào `InsightsStore`. |
| Tóm tắt thống kê | `InsightsSummary` | Ảnh chụp số liệu hôm nay và tổng tích lũy gửi qua `StatusSnapshot` và hiển thị trong UI. |
| Điểm cột biểu đồ ngày | `DailyBarPoint` | Dữ liệu một cột trong biểu đồ 7 ngày gần nhất gồm ngày, số lượt hoàn thành và tổng giây nghỉ. |
| Hành động ghi thống kê | `SchedulerAction::RecordInsight` | Hành động từ `Scheduler` yêu cầu daemon ghi nhận một `BreakInsightEvent`. |
| Lệnh xóa lịch sử IPC | `IpcCommand::ClearInsights` | Lệnh IPC yêu cầu daemon xóa sạch dữ liệu trong `InsightsStore` và ghi lại `insights.toml`. |

## 3. Mô hình dữ liệu và Lưu trữ (`crates/sye-core/src/insights.rs`)

### 3.1 Lịch cục bộ thuần Rust (`LocalDate`)

Module `crates/sye-core/src/insights.rs` giữ nguyên thuộc tính `#[forbid(unsafe_code)]` của `sye-core` và định nghĩa `LocalDate { pub year: i32, pub month: u8, pub day: u8 }` với các phương thức sau:

1. `parse_ymd(input: &str) -> Option<Self>` phân tích chuỗi `YYYY-MM-DD` dài đúng 10 byte, kiểm tra tháng trong khoảng `1..=12`, và kiểm tra ngày hợp lệ theo lịch Gregory kể cả năm nhuận.
2. `format_ymd(&self) -> String` trả về chuỗi định dạng `YYYY-MM-DD` có đủ số `0` ở đầu.
3. `to_days_since_epoch(&self) -> i64` và `from_days_since_epoch(days: i64) -> Self` chuyển đổi qua lại với số ngày tính từ `1970-01-01` bằng thuật toán lịch dân dụng Hinnant.
4. `add_days(&self, delta: i64) -> Self` cộng hoặc trừ số ngày an toàn bằng phép toán bão hòa.
5. `weekday(&self) -> u8` trả về thứ trong tuần theo quy ước `0` là Thứ Hai đến `6` là Chủ Nhật.
6. `last_n_days(today: Self, count: usize) -> Vec<Self>` trả về danh sách `count` ngày liên tiếp kết thúc tại `today` theo thứ tự tăng dần thời gian.

### 3.2 Lược đồ `InsightsStore` và tính toán số liệu

1. Hằng số `pub const INSIGHTS_SCHEMA_VERSION: u32 = 1` xác định phiên bản tệp `insights.toml`.
2. `DayInsights` mang `#[serde(default)]` và chứa năm trường `u64` gồm `short_completed`, `long_completed`, `skipped`, `postponed` và `rest_secs`.
3. `InsightsStore` mang `#[serde(default)]` và chứa `pub schema_version: u32` cùng `pub days: BTreeMap<String, DayInsights>`.
4. `InsightsStore.days` là nguồn chân lý duy nhất cho cả số liệu từng ngày lẫn tổng tích lũy, không lưu trùng bộ đếm tổng riêng để tránh sai lệch khi sửa hoặc đọc tệp.
5. `InsightsStore::record(&mut self, date: LocalDate, event: BreakInsightEvent)` lấy hoặc tạo mục `days[date.format_ymd()]` rồi cộng dồn bằng `saturating_add`:
   - Nếu `event.outcome` là `InsightOutcome::Completed`, tăng `short_completed` hoặc `long_completed` thêm `1` tùy `event.break_type`, và cộng `event.rest_secs` vào `rest_secs`.
   - Nếu `event.outcome` là `InsightOutcome::Skipped`, tăng `skipped` thêm `1`.
   - Nếu `event.outcome` là `InsightOutcome::Postponed`, tăng `postponed` thêm `1`.
6. `InsightsStore::clear(&mut self)` gọi `self.days.clear()` để xóa toàn bộ lịch sử.
7. `InsightsStore::summary(&self, today: LocalDate) -> InsightsSummary` tính các trường hôm nay từ khóa `today.format_ymd()` trong `days` (mặc định `0` nếu chưa có) và tính `total_rest_secs` cùng `total_completed` bằng cách cộng toàn bộ các mục trong `days` với `saturating_add`.
8. `InsightsStore::last_7_days(&self, today: LocalDate) -> Vec<DailyBarPoint>` duyệt qua `LocalDate::last_n_days(today, 7)` và trả về đúng 7 `DailyBarPoint`, trong đó những ngày không có mặt trong `days` nhận `completed = 0` và `rest_secs = 0`.
9. `InsightsStore::load_or_default(path: &Path) -> (Self, Option<InsightsError>)` trả về `(Self::default(), None)` khi tệp chưa tồn tại, và trả về `(Self::default(), Some(err))` khi gặp lỗi I/O, lỗi cú pháp TOML hoặc `schema_version != INSIGHTS_SCHEMA_VERSION`.
10. `InsightsStore::save_to_path(&self, path: &Path) -> Result<(), InsightsError>` tuần tự hóa TOML và ghi xuống đĩa qua `crate::write_string_atomic`.

### 3.3 Các kiểu sự kiện và tóm tắt

1. `InsightOutcome` gồm ba biến thể `Completed`, `Skipped` và `Postponed`.
2. `BreakInsightEvent` gồm `pub break_type: BreakType`, `pub outcome: InsightOutcome` và `pub rest_secs: u64`.
3. `InsightsSummary` mang `#[serde(default)]` và gồm tám trường `u64`: `today_completed`, `today_short_completed`, `today_long_completed`, `today_skipped`, `today_postponed`, `today_rest_secs`, `total_rest_secs` và `total_completed`.

## 4. Tích hợp `Scheduler`, `IPC`, `sye-platform` và `sye-cli`

### 4.1 `Scheduler` và `StatusSnapshot` (`crates/sye-core/src/scheduler.rs`)

1. Thêm biến thể `RecordInsight(BreakInsightEvent)` vào `SchedulerAction`.
2. `Scheduler` phát `SchedulerAction::RecordInsight` tại đúng ba nhóm nhánh chuyển trạng thái sau:
   - `SchedulerEvent::OverlayFinished(OverlayOutcome::Completed)` phát `InsightOutcome::Completed` với `rest_secs` bằng thời lượng `duration_secs` của lượt nghỉ đang hoạt động.
   - `SchedulerEvent::OverlayFinished(OverlayOutcome::Skipped)` và `SchedulerEvent::PreBreakSkip` phát `InsightOutcome::Skipped` với `rest_secs = 0`.
   - `SchedulerEvent::OverlayFinished(OverlayOutcome::Postponed { .. })` và `SchedulerEvent::PreBreakPostpone` phát `InsightOutcome::Postponed` với `rest_secs = 0`.
3. Nhánh `SchedulerEvent::OverlayFinished(OverlayOutcome::Closed)` không phát `SchedulerAction::RecordInsight` vì lượt nghỉ bị hệ thống hoặc chính sách Do Not Disturb đóng ngang.
4. Thêm trường `#[serde(default, skip_serializing_if = "Option::is_none")] pub insights: Option<InsightsSummary>` vào `StatusSnapshot` để giữ tương thích ngược hoàn toàn với các client hoặc daemon phiên bản cũ.

### 4.2 Giao thức IPC (`crates/sye-core/src/ipc.rs`)

1. Thêm biến thể `ClearInsights` vào `IpcCommand`, tuần tự hóa thành `{"cmd":"clear_insights"}`.
2. Thêm `"clear_insights"` vào danh sách tên lệnh hợp lệ trong `classify_command_error`.

### 4.3 Đường dẫn tệp và đồng hồ ngày địa phương (`sye-platform`)

1. Trong `crates/sye-platform/src/paths.rs`, thêm `pub insights_file: PathBuf` vào `AppPaths`, mặc định trỏ tới `proj.data_local_dir().join("insights.toml")`.
2. Thêm hàm `pub fn insights_path_for_config(config_path: &Path) -> PathBuf` dùng `sibling_path_for_config(config_path, "insights.toml")` khi chạy với `--config` tùy chỉnh, đồng nhất với `session_path_for_config` và `update_cache_path_for_config`.
3. Trong `crates/sye-platform/src/clock.rs`, thêm hàm `pub fn local_today() -> LocalDate`:
   - Trên macOS, gọi `libc::localtime_r` từ thời gian `SystemTime::now()` với chú thích `// SAFETY:` để lấy năm, tháng, ngày địa phương.
   - Trên Windows, gọi Win32 `GetLocalTime` với chú thích `// SAFETY:` đầy đủ theo chuẩn workspace.
   - Trên Linux và các nền tảng Unix khác, giữ nguyên `#![forbid(unsafe_code)]` của `sye-platform` bằng cách đọc trực tiếp dữ liệu múi giờ TZif từ biến `TZ` hoặc `/etc/localtime` bằng mã Rust an toàn. Hàm chỉ gọi lệnh `date +%Y-%m-%d` khi biến `TZ` dùng chuỗi POSIX DST phức tạp không có tệp zoneinfo tương ứng.
   - Khi cuộc gọi hệ điều hành thất bại hoặc trả giá trị ngoài biên hợp lệ, rơi về tính ngày UTC từ `SystemTime::now()` bằng `LocalDate::from_days_since_epoch`.

### 4.4 Tích hợp Daemon và đầu ra CLI (`crates/sye-cli/src/daemon.rs`)

1. Khi daemon khởi động, nạp `InsightsStore::load_or_default(&paths.insights_file)` vào bộ nhớ và ghi log cảnh báo ra stderr nếu tệp cũ bị lỗi.
2. Khi `Scheduler` trả về `SchedulerAction::RecordInsight(event)`, daemon gọi `insights.record(local_today(), event)` và lưu xuống `paths.insights_file`. Nếu ghi đĩa lỗi, daemon ghi log ra stderr và không làm gián đoạn vòng lặp `Scheduler`.
3. Khi nhận `IpcCommand::Status`, daemon điền `insights: Some(insights.summary(local_today()))` vào `StatusSnapshot`.
4. Khi nhận `IpcCommand::ClearInsights`, daemon gọi `insights.clear()` và lưu ngay ra `paths.insights_file`. Nếu lưu thành công, trả về `IpcResponse::Ok`. Nếu lưu thất bại, khôi phục lại trạng thái trước khi xóa trong RAM và trả về `IpcResponse::Error` với mã `IpcErrorCode::InternalError`.
5. Hàm `format_human_status` kiểm tra `snapshot.insights`. Khi giá trị là `Some(summary)`, hàm nối thêm chuỗi sau vào cuối dòng trạng thái:
   - Dùng `break` khi `summary.today_completed == 1` và `breaks` cho mọi giá trị khác.
   - Định dạng tổng quát là ` | Today: <N> break(s) (<today_dur>) | Total rest: <total_dur>`, ví dụ ` | Today: 6 breaks (2m 15s) | Total rest: 12.4h` hoặc ` | Today: 0 breaks (0s) | Total rest: 0m`.

## 5. Giao diện tab `Insights` (`crates/sye-ui`)

### 5.1 Vị trí điều hướng và tách module

1. Thêm biến thể `Insights` vào `SettingsTab::ALL` ở vị trí thứ tư theo thứ tự `Timing`, `Policies`, `Exercises`, `Insights`, `About`.
2. Toàn bộ state phụ trợ và hàm dựng giao diện của tab mới nằm trong tệp riêng `crates/sye-ui/src/insights_tab.rs` để giữ `crates/sye-ui/src/settings.rs` gọn gàng.
3. Toàn bộ nhãn tiếng Anh và tiếng Việt được khai báo trong `crates/sye-ui/src/i18n.rs`.

### 5.2 Bố cục tab `Insights`

Tab `Insights` không sử dụng thẻ KPI mới và gồm ba khối xếp dọc từ trên xuống:

1. **Card tóm tắt 2 dòng** (nền `BACKGROUND_SURFACE`, viền `BORDER_EMPHASIZED`):
   - Dòng **Hôm nay / Today**: bên trái là tiêu đề dòng, bên phải hiển thị số lượt nghỉ hoàn thành kèm tách ngắn/dài và thời gian nghỉ mắt hôm nay. Số lượt bỏ qua và số lượt hoãn chỉ xuất hiện thêm ở cuối dòng khi giá trị lớn hơn `0`. Khi chưa có hoạt động hôm nay, dòng hiển thị trạng thái nhẹ `Chưa có lần nghỉ nào` / `No breaks completed yet`.
   - Dòng **Tổng thời gian nghỉ mắt / Total eye rest time**: bên trái là tiêu đề dòng, bên phải hiển thị tổng thời gian nghỉ mắt tích lũy cùng tổng số lượt nghỉ hoàn thành toàn thời gian.
2. **Card biểu đồ 7 ngày gần nhất** (nền `BACKGROUND_SURFACE`, viền `BORDER_EMPHASIZED`):
   - Phần đầu hiển thị tiêu đề `7 ngày gần nhất` / `Last 7 days`, phụ đề giải thích số lượt hoàn thành mỗi ngày và nhãn tổng số lượt trong 7 ngày.
   - Khi có ít nhất một lượt hoàn thành trong 7 ngày, hiển thị 7 cột dọc tương ứng từ `today - 6` đến `today`. Mỗi cột hiển thị số lượt ở đỉnh cột, thanh cột bo tròn chiều cao tỷ lệ theo ngày cao nhất (ngày `0` chỉ vẽ vạch đáy mờ màu `TRACK`), nhãn thứ ngắn (hoặc `Hôm nay` / `Today` ở cột cuối) và ngày `dd/mm`. Cột hôm nay dùng màu Sage nhấn mạnh.
   - Khi cả 7 ngày đều bằng `0`, hiển thị thông điệp trạng thái rỗng ở giữa card thay cho biểu đồ cột.
3. **Dòng chân trang quản lý dữ liệu**:
   - Bên trái là ghi chú quyền riêng tư: `Lưu hoàn toàn cục bộ trên máy, không gửi đi đâu.` / `Stored locally on this device only. Nothing is sent anywhere.`.
   - Bên phải là nút **Xóa lịch sử / Clear history** (`destructive_button`) sử dụng xác nhận 2 bước ngay trên hàng nút. Khi không có dữ liệu (`total_completed == 0` và `days.is_empty()`), nút ở trạng thái vô hiệu hóa. Bấm lần đầu chuyển sang hai nút `Hủy` / `Cancel` và `Xác nhận xóa?` / `Confirm clear?`. Bấm `Xác nhận xóa?` mới thực thi xóa lịch sử.

### 5.3 Quy tắc định dạng thời gian

1. **Thời gian nghỉ hôm nay (UI)**:
   - Bằng `0`: `0s` ở cả hai ngôn ngữ.
   - Dưới `60` giây: `<S>g` (VI) hoặc `<S>s` (EN).
   - Từ `60` đến `3599` giây: `<M>p <S>g` (VI) hoặc `<M>m <S>s` (EN).
   - Từ `3600` giây trở lên: `<H>g <M>p` (VI) hoặc `<H>h <M>m` (EN).
2. **Tổng thời gian nghỉ mắt tích lũy**:
   - Bằng `0`: `0 phút` (VI), `0 min` (EN), `0m` (CLI).
   - Từ `1` đến `59` giây: `<S> giây` (VI), `<S> sec` (EN), `<S>s` (CLI).
   - Từ `60` đến `3599` giây: `<M> phút` (VI), `<M> min` (EN), `<M>m` (CLI).
   - Từ `3600` giây trở lên: số giờ làm tròn 1 chữ số thập phân, dùng dấu phẩy ở tiếng Việt (`12,4 giờ`) và dấu chấm ở tiếng Anh (`12.4 hrs`) cũng như CLI (`12.4h`).

### 5.4 Nạp lại dữ liệu và luồng xóa từ UI

1. Settings nạp `InsightsStore` từ `insights_path_for_config(&config_path)` khi khởi tạo, khi người dùng chuyển sang tab `Insights`, và tự nạp lại trong vòng poll trạng thái nền khi `StatusSnapshot.insights` thay đổi so với lần poll trước.
2. Khi người dùng bấm `Xác nhận xóa?`:
   - UI gửi `IpcCommand::ClearInsights` qua `socket_path` tới daemon đang chạy.
   - Nếu kết nối daemon báo không chạy (không có socket hoặc daemon chưa bật), UI ghi trực tiếp `InsightsStore::default()` vào tệp `insights.toml` bằng `save_to_path`.
   - Nếu thao tác xóa thành công, UI cập nhật trạng thái tab về rỗng ngay lập tức.
   - Nếu gặp lỗi từ daemon hoặc lỗi I/O khi ghi đĩa, UI giữ nguyên dữ liệu hiện có, đóng trạng thái xác nhận và hiển thị `status_banner` báo lỗi.

## 6. Xử lý lỗi, Biên độ và Kế hoạch kiểm thử

### 6.1 Biên độ và phục hồi lỗi

1. **Tệp `insights.toml` hỏng hoặc sai phiên bản**: `load_or_default` trả về `InsightsStore::default()` cùng lỗi mô tả để daemon và UI tiếp tục chạy bình thường. Khi daemon gặp lỗi cú pháp TOML, daemon sao lưu tệp hiện có sang `insights.toml.bak` trước khi dùng kho mới. Khi gặp `schema_version` không hỗ trợ, daemon giữ trạng thái trong RAM và tạm ngừng ghi đè tệp cho tới khi người dùng nâng cấp hoặc chủ động xóa lịch sử qua `ClearInsights`.
2. **Qua nửa đêm hoặc đổi múi giờ**: daemon và UI gọi `local_today()` tại thời điểm ghi và thời điểm hiển thị nên qua `00:00` lịch tự sang khóa ngày mới và khung 7 ngày tự trượt đúng.
3. **Tràn số học**: mọi phép cộng dồn `short_completed`, `long_completed`, `skipped`, `postponed`, `rest_secs` đều dùng `saturating_add`.
4. **Hàng nghìn ngày dữ liệu**: `InsightsStore.days` lưu mỗi ngày đúng một bản ghi nhỏ (~80 byte TOML), tương đương dưới 30 KB cho một năm sử dụng liên tục nên nạp và tổng hợp tức thì.

### 6.2 Kế hoạch kiểm thử

1. **Unit (`sye-core`)**:
   - Kiểm tra `LocalDate::parse_ymd`, năm nhuận (`2024-02-29` hợp lệ, `2023-02-29` từ chối), chuyển ngày qua ranh giới tháng và giao thừa (`12-31` sang `01-01`), và `last_n_days`.
   - Kiểm tra `InsightsStore::record`, `summary`, `last_7_days` (có ngày trống ở giữa), `clear`, TOML round-trip và fallback khi tệp hỏng hoặc sai `schema_version`.
   - Kiểm tra `Scheduler` phát `RecordInsight` đúng nhánh `Completed`, `Skipped`, `Postponed`, `PreBreakSkip`, `PreBreakPostpone` và không phát tại `OverlayFinished(OverlayOutcome::Closed)`.
   - Kiểm tra `IpcCommand::ClearInsights` codec và `StatusSnapshot` deserialize thành công khi JSON cũ không có khóa `insights`.
2. **Platform (`sye-platform`)**:
   - Kiểm tra `local_today()` trả về ngày hợp lệ với năm từ `2024` trở lên.
   - Kiểm tra `AppPaths::resolve()` và `AppPaths::with_overrides()` gán đúng `insights_file` mặc định và sibling khi dùng `--config`.
3. **Headless UI (`sye-ui`)**:
   - Kiểm tra render tab `Insights` bằng `nsh_testing::Headless` cho cả hai trạng thái rỗng và có dữ liệu ở hai ngôn ngữ EN/VI.
   - Kiểm tra luồng xác nhận 2 bước của nút Xóa lịch sử: bấm `Xóa lịch sử` rồi `Hủy` giữ nguyên dữ liệu, bấm `Xóa lịch sử` rồi `Xác nhận xóa?` xóa sạch dữ liệu và vô hiệu hóa nút.
4. **E2E (`sye-e2e`)**:
   - Khởi chạy daemon `--headless`, kích hoạt và hoàn thành một lượt nghỉ, kiểm tra `safe-your-eyes --status` và `--status --json` có số liệu thống kê khớp thực tế.
   - Khởi động lại daemon trên cùng `--config` để xác nhận `insights.toml` được nạp bền vững.

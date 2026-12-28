# Thiết kế tính năng nhận diện thông minh cuộc họp và cuộc gọi

## 1. Mục tiêu và Phạm vi

Safe Your Eyes bổ sung tính năng nhận diện thông minh cuộc họp và cuộc gọi điện trên macOS, Windows và Linux.

Hành vi của tính năng này tuân theo cơ chế của `while_gaming`:

1. `Scheduler` chỉ kiểm tra ngữ cảnh Do Not Disturb theo yêu cầu ngay trước khi vào `PreBreak` và ngay trước khi vào `Break`.
2. Khi `DoNotDisturbPolicy` phát hiện người dùng đang họp hoặc đang gọi điện, `Scheduler` bỏ qua lượt nghỉ hiện tại.
3. `Scheduler` hủy thông báo `PreBreak` nếu có, tiến `BreakQueue`, và bắt đầu chu kỳ `Waiting` mới.

Tính năng này tuân thủ nguyên tắc không xin quyền hệ điều hành (zero-permission) trên cả ba nền tảng:

- Ứng dụng không kích hoạt hộp thoại xin quyền Microphone, Camera, Accessibility hoặc Screen Recording.
- Workspace không thêm crate phụ thuộc mới nào.
- Trên Windows, `sye-platform` chỉ bật thêm feature `Win32_Media_Audio` có sẵn trong crate `windows`.

Các hạng mục sau nằm ngoài phạm vi thiết kế này:

- Không thêm trạng thái mới vào `SchedulerState`.
- Không chạy tác vụ kiểm tra nền định kỳ trong trạng thái `Waiting`.
- Không tạm hoãn lượt nghỉ để chờ kết thúc cuộc họp rồi nghỉ bù.
- Không đọc tiêu đề tab trình duyệt trên macOS hoặc Linux Wayland khi cuộc họp tắt hoàn toàn cả micro lẫn camera.

## 2. Thuật ngữ thống nhất

Mỗi khái niệm dùng một tên gọi duy nhất xuyên suốt tài liệu này và mã nguồn:

| Khái niệm | Định danh Rust | Ý nghĩa |
|---|---|---|
| Cờ bật nhận diện họp/gọi | `while_in_meeting` | Trường cấu hình trong `DoNotDisturbConfig`, mặc định là `true`. |
| Tùy chọn truy vấn họp/gọi | `DndQueryOptions.check_meeting` | Cờ điều khiển `SystemDndProvider` có kiểm tra tín hiệu cuộc họp hay không. |
| Trạng thái họp/gọi | `DndContext.meeting_detected` | Giá trị `bool` cho biết hệ điều hành phát hiện phiên họp hoặc cuộc gọi đang hoạt động. |
| Danh sách ứng dụng họp/gọi | `DndContext.meeting_app_names` | Tập tên tiến trình, bundle ID hoặc tên ứng dụng đang giữ micro, camera hoặc cửa sổ cuộc gọi. |
| Lý do chặn Do Not Disturb | `DndReason::Meeting` | Lý do chặn lượt nghỉ khi đang họp hoặc gọi điện. |
| Ảnh chụp trạng thái họp/gọi | `MeetingSnapshot` | Kết quả trả về từ `sye-platform` gồm `detected` và `app_names`. |

## 3. Thiết kế lõi và Luật ưu tiên (`sye-core`)

### 3.1 Cấu hình và giao diện dữ liệu

1. Trong `crates/sye-core/src/config.rs`, thêm `pub while_in_meeting: bool` vào `DoNotDisturbConfig` với giá trị mặc định là `true`.
2. Nhờ thuộc tính `#[serde(default)]`, tệp `config.toml` cũ không có khóa `while_in_meeting` vẫn nạp thành công với giá trị `true` và giữ nguyên `CONFIG_SCHEMA_VERSION = 2`.
3. Cập nhật `DoNotDisturbConfig::needs_query(&self)` thành `self.enabled || self.while_gaming || self.while_in_meeting`.
4. Trong `crates/sye-core/src/traits.rs`, thêm `pub check_meeting: bool` vào `DndQueryOptions` với giá trị mặc định là `true`.
5. Trong `crates/sye-core/src/policies.rs`, thêm biến thể `Meeting` vào `DndReason`.
6. Trong `crates/sye-core/src/policies.rs`, thêm `pub meeting_detected: bool` và `pub meeting_app_names: Vec<String>` vào `DndContext`.

### 3.2 Module phân loại thuần Rust (`crates/sye-core/src/meeting.rs`)

Tách logic phân loại cuộc họp sang `crates/sye-core/src/meeting.rs` để giữ `policies.rs` gọn và kiểm thử độc lập:

- `is_excluded_meeting_process(name: Option<&str>) -> bool`: chuẩn hóa tên về chữ thường, loại bỏ phần mở rộng `.exe`, và trả về `true` cho các tiến trình nền, bộ xử lý DSP hoặc ứng dụng thu âm không phải cuộc gọi gồm `siri`, `com.apple.siri`, `sirincservice`, `com.apple.sirincservice`, `corespeechd`, `com.apple.corespeech`, `com.apple.corespeechd`, `assistantd`, `com.apple.assistantd`, `speechrecognition`, `com.apple.speechrecognitioncore`, `dictation`, `voicememos`, `com.apple.voicememos`, `audacity`, `garageband`, `logic pro`, `obs`, `obs64`, `krisp`, `voicemeeter`, `voicemeeterpro`, `voicemeeter8`, `nvidia broadcast`, `coreaudiod`, `com.apple.audio.coreaudiod`, `audiomxd`, `com.apple.audiomxd`, `mediaremoteui`, `com.apple.mediaremoteui`, `mediaremoteuiservice`, `com.apple.mediaremoteuiservice`, `mediaremoted`, `com.apple.mediaremoted`, `controlcenter`, `com.apple.controlcenter`, `screencaptureui`, `com.apple.screencaptureui`, `replayd`, `com.apple.replayd`, `pavucontrol`, `gnome-control-center`, `pulseaudio`, `pipewire`, `wireplumber`, `easyeffects`, `pulseeffects`, `cava`.
- `is_excluded_virtual_device(name: &str) -> bool`: chuẩn hóa chữ thường và trả về `true` cho các thiết bị âm thanh hoặc camera ảo thường chạy ngầm gồm `blackhole`, `loopback`, `soundflower`, `vb-cable`, `cable output`, `cable input`, `virtual audio`, `obs virtual camera`, `obs-camera`, `krisp`, `ndi video`, `mmhmm`, `snap camera`, `zoomaudiodevice`, `teams audio`, `background music`, `existential audio`, `screaming bee`.
- `is_known_communication_app(name: Option<&str>) -> bool`: nhận diện ứng dụng họp và gọi điện chuyên dụng gồm `zoom`, `cphost`, `cpthost`, `ms-teams`, `ms-teams_modulehost`, `teams`, `teams-for-linux`, `webex`, `ciscocollabhost`, `slack`, `discord`, `discordptb`, `discordcanary`, `zalo`, `telegram`, `whatsapp`, `skype`, `facetime`, `lark`, `feishu`, `viber`, `signal`, `element`, `gotomeeting`, `ringcentral`, `bluejeans`, `chime`, `amazon chime`, `line`, `kakaotalk`, `wechat`, `messenger`.
- `call_helper_owner_app(name: Option<&str>) -> Option<&'static str>` và `is_active_call_helper_process(name: Option<&str>) -> bool`: nhận diện tiến trình phụ chỉ xuất hiện khi người dùng đang trong cuộc gọi hoặc đang chia sẻ màn hình và ánh xạ về ứng dụng mẹ (`cpthost` ánh xạ về `zoom`), không khớp các ứng dụng chat chỉ mở nền.
- `is_meeting_window_title(process_name: Option<&str>, title: &str) -> bool`: nhận diện cuộc họp chỉ nghe (listen-only) qua tiêu đề cửa sổ trên Windows và Linux X11. Hàm chỉ xét khi `process_name` thuộc nhóm trình duyệt (`chrome`, `chromium`, `msedge`, `firefox`, `brave`, `arc`, `vivaldi`, `opera`, `safari`, `zen`, `waterfox`) hoặc khớp `is_known_communication_app`.
  - Hàm loại bỏ tiền tố số đếm thông báo như `(1)` hoặc `[2]` trước khi phân tích tiêu đề.
  - Hàm khớp các mẫu tiêu đề phiên họp thực tế như `meet - ` hoặc `| google meet`, `zoom meeting` (và tab `zoom workplace` trên trình duyệt), tiêu đề phòng họp đơn đoạn `| microsoft teams` hoặc `call with` / `cuộc gọi với`, `huddle` trên Slack, `webex meeting` hoặc `<phòng> | cisco webex`, `<phòng> | jitsi meet`, và `gather`.
  - Hàm từ chối các cửa sổ chat hoặc kênh nhiều phân đoạn (`Chat | ... | Microsoft Teams`, `General | ... | Microsoft Teams`), cửa sổ rảnh không có tên phòng (`Cisco Webex`, `Jitsi Meet`), cùng các trang tài liệu hoặc bảng giá (`google meet pricing`, `zoom documentation`).
- `is_meeting_context(ctx: &DndContext) -> bool`: trả về `true` khi `ctx.meeting_detected` là `true` hoặc `is_active_call_helper_process(ctx.active_process_name.as_deref())` là `true`.

### 3.3 Thứ tự ưu tiên trong `DoNotDisturbPolicy::evaluate`

`DoNotDisturbPolicy::evaluate` đánh giá các quy tắc theo đúng 9 bước từ trên xuống dưới:

1. Nếu `!cfg.needs_query()`, trả về `DndDecision::Allow`.
2. Nếu `cfg.enabled && cfg.while_on_battery && ctx.on_battery`, trả về `DndDecision::Suppress(DndReason::OnBattery)`.
3. Nếu `cfg.enabled && matches_context_window(ctx, &cfg.skip_break_windows)`, trả về `DndDecision::Suppress(DndReason::SkipWindow)`.
4. Nếu `cfg.while_in_meeting && is_meeting_context(ctx)`:
   - Nếu mọi ứng dụng họp xác định được (bao gồm ánh xạ tiến trình phụ `cpthost` về `zoom`) đều khớp `cfg.take_break_windows` (so khớp chuỗi con không phân biệt hoa thường), bỏ qua bước 4 và đi tiếp xuống bước 5.
   - Trong mọi trường hợp còn lại (ứng dụng họp không nằm trong `take_break_windows` hoặc tín hiệu ẩn danh có `meeting_app_names` rỗng), trả về `DndDecision::Suppress(DndReason::Meeting)`.
5. Nếu `matches_context_window(ctx, &cfg.take_break_windows)` (kể cả ánh xạ tiến trình phụ `cpthost` về `zoom`), trả về `DndDecision::Allow`.
6. Nếu `cfg.enabled && ctx.is_fullscreen`, trả về `DndDecision::Suppress(DndReason::Fullscreen)`.
7. Nếu `cfg.while_gaming && is_gaming_context(ctx)`, trả về `DndDecision::Suppress(DndReason::Gaming)`.
8. Nếu `cfg.enabled && ctx.system_inhibited`, trả về `DndDecision::Suppress(DndReason::SystemInhibited)`.
9. Trả về `DndDecision::Allow`.

Quy tắc ở bước 4 đảm bảo khi người dùng đang họp trên Zoom và làm việc trên một cửa sổ thuộc `take_break_windows` (như `code`), ứng dụng vẫn chặn giờ nghỉ. Người dùng chỉ nhận giờ nghỉ khi chủ động thêm chính ứng dụng đang họp vào `take_break_windows`.

## 4. Nhận diện đa nền tảng (`crates/sye-platform/src/meeting.rs`)

Tách toàn bộ logic truy vấn hệ điều hành cho cuộc họp vào `crates/sye-platform/src/meeting.rs`. `crates/sye-platform/src/dnd.rs` chỉ gọi `query_meeting_snapshot()` khi `options.check_meeting` là `true` và điền `meeting_detected` cùng `meeting_app_names` vào `DndContext`.

`MeetingSnapshot` loại bỏ trùng lặp tên ứng dụng trong `app_names` và không đưa các tên rỗng vào danh sách.

### 4.1 macOS

macOS dùng FFI tối giản gọi trực tiếp `CoreAudio.framework` và `CoreMediaIO.framework` mà không thêm crate mới:

Trước khi chạy Tầng 1 và Tầng 2, macOS kiểm tra cổng micro vật lý theo các bước sau:

- Đọc `kAudioHardwarePropertyDevices` và giữ thiết bị có kênh đầu vào.
- Bỏ qua thiết bị ảo theo `kAudioDeviceTransportTypeVirtual` hoặc `is_excluded_virtual_device`.
- Với thiết bị gộp (`kAudioDeviceTransportTypeAggregate`, `kAudioDeviceTransportTypeAutoAggregate`), đọc `kAudioAggregateDevicePropertyActiveSubDeviceList`.
- Coi thiết bị gộp không chứa sub-device micro vật lý là thiết bị ảo.
- Giữ thiết bị gộp khi không đọc được danh sách sub-device. Ví dụ: private aggregate của VoiceProcessingIO.
- Đọc `kAudioDevicePropertyDeviceIsRunningSomewhere` trên từng micro vật lý.

Khi mọi micro vật lý đều rảnh, macOS bỏ qua cả Tầng 1 và Tầng 2.

1. **Tầng 1 — Micro theo tiến trình (macOS 14.2 trở lên)**:
   - Đọc `kAudioHardwarePropertyProcessObjectList` và lọc các tiến trình có `kAudioProcessPropertyIsRunningInput` khác `0`.
   - Đọc `kAudioProcessPropertyPID` và bỏ qua chính tiến trình daemon hiện tại.
   - Đọc `kAudioProcessPropertyBundleID` cùng tên tiến trình (giải phóng `CFStringRef` sau khi đọc) để đánh dấu các tiến trình khớp `is_excluded_meeting_process`.
   - Đọc `kAudioProcessPropertyDevices` ở scope đầu vào để loại bỏ process tap có danh sách rỗng.
   - Loại bỏ tiến trình chỉ gắn thiết bị ảo khi không có tiến trình nào giữ thiết bị vật lý.
   - Giữ tiến trình chỉ gắn thiết bị ảo khi một tiến trình khác giữ thiết bị vật lý. Ví dụ: Krisp đi kèm Zoom.
2. **Tầng 2 — Fallback theo thiết bị vật lý (macOS cũ hơn 14.2)**: khi có micro vật lý đang chạy và hệ điều hành không hỗ trợ `kAudioHardwarePropertyProcessObjectList`, macOS đánh dấu phát hiện cuộc họp trực tiếp từ kết quả cổng micro vật lý.
3. **Tầng 3 — Camera (mọi phiên bản macOS)**: đọc `kCMIOHardwarePropertyDevices`, bỏ qua thiết bị khớp `is_excluded_virtual_device`, và kiểm tra `kCMIODevicePropertyDeviceIsRunningSomewhere`.
4. **Tầng 4 — Tiến trình phụ cuộc gọi**: duyệt `NSWorkspace.sharedWorkspace.runningApplications` để khớp `is_active_call_helper_process`.

### 4.2 Windows

Windows dùng `windows-sys` có sẵn và bật thêm feature `Win32_Media_Audio` trong crate `windows` đã có sẵn:

1. **Tầng 1 — Privacy Registry (`ConsentStore`)**: đọc hai nhánh `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone` và `webcam`. Với cả subkey UWP lẫn nhánh `NonPackaged` (giải mã ký tự `#` thành `\`), module chỉ ghi nhận mục có `LastUsedTimeStop == 0`, `LastUsedTimeStart` thuộc phiên khởi động hiện tại (tính từ `GetTickCount64`), và không khớp `is_excluded_meeting_process`.
2. **Tầng 2 — WASAPI (`IAudioSessionManager2`)**: khởi tạo COM qua guard an toàn với `CoInitializeEx(COINIT_MULTITHREADED)` (chấp nhận `S_OK`, `S_FALSE`, `RPC_E_CHANGED_MODE`, và chỉ gọi `CoUninitialize` khi tự khởi tạo).
   - Trên luồng `eCapture` (`eCommunications` và `eConsole`), mọi session ở trạng thái `AudioSessionStateActive` không phải system sounds và không khớp `is_excluded_meeting_process` đều ghi nhận vào `MeetingSnapshot`.
   - Trên luồng `eRender` (`eCommunications`), chỉ ghi nhận cuộc gọi khi endpoint ID của `eCommunications` khác endpoint ID của `eConsole`, hoặc khi tiến trình sở hữu session khớp `is_known_communication_app`. Điều kiện này ngăn chặn việc phát nhạc hoặc video thông thường kích hoạt nhầm trên máy chỉ có một loa mặc định.
3. **Tầng 3 — Tiêu đề cửa sổ và tiến trình phụ**: duyệt cửa sổ hiển thị bằng `EnumWindows`, `GetWindowTextW`, `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` và `QueryFullProcessImageNameW` để khớp `is_active_call_helper_process` hoặc `is_meeting_window_title`.

### 4.3 Linux

Linux giữ nguyên `#![forbid(unsafe_code)]` với 100% pure safe Rust và không thêm thư viện build hệ thống:

1. **Tầng 1 — PipeWire và PulseAudio qua `pactl`**:
   - Chạy `pactl list source-outputs`: bỏ qua khối có `Corked: yes`, bỏ qua stream đo mức âm lượng hoặc bộ lọc DSP (`stream.monitor = true`, `media.name = Peak detect`, `media.role = DSP/filter`, `pavucontrol`, `gnome-control-center`), lọc qua `is_excluded_meeting_process`, lấy `application.process.binary` hoặc `application.name`, và đánh dấu phát hiện ẩn danh nếu stream thu âm hợp lệ không đính kèm tên ứng dụng.
   - Chạy `pactl list sink-inputs`: bỏ qua khối có `Corked: yes`, chỉ lấy stream có `media.role` là `phone` hoặc `communication` để bắt cuộc gọi chỉ nghe trên cả Wayland và X11.
2. **Tầng 2 — Fallback ALSA**: khi hệ thống không có `pactl` hoặc lệnh trả lỗi, đọc `/proc/asound/card*/pcm*c/sub*/status` và tìm dòng chứa `state: RUNNING`.
3. **Tầng 3 — Camera qua `/proc`**: quét `/proc/<pid>/fd/*` tìm symlink trỏ tới `/dev/video*` thuộc user hiện tại, đọc tên tiến trình từ `/proc/<pid>/{exe,comm}`, và lọc qua `is_excluded_meeting_process`.
4. **Tầng 4 — Tiêu đề cửa sổ X11 và tiến trình phụ**: tái sử dụng kết nối `X11DndState` có sẵn, đọc danh sách cửa sổ từ `_NET_CLIENT_LIST` (hoặc `_NET_ACTIVE_WINDOW`), đọc `_NET_WM_NAME` hoặc `WM_NAME` cùng `_NET_WM_PID` để khớp `is_active_call_helper_process` hoặc `is_meeting_window_title`.

## 5. Tích hợp Daemon, Settings UI và Tài liệu tổng

1. Trong `crates/sye-cli/src/daemon.rs`, tại nhánh `!headless && scheduler.needs_policy_check()`, truyền `check_meeting: dnd_cfg.while_in_meeting` vào `DndQueryOptions`. Chế độ `--headless` tiếp tục bỏ qua truy vấn phần cứng để giữ tính ổn định cho kiểm thử E2E.
2. Trong `crates/sye-ui/src/settings.rs` và `crates/sye-ui/src/i18n.rs`:
   - Thêm một `cozy_switch` độc lập ngay dưới `pause_while_gaming` trong tab `Policies` (luôn bật tương tác được ngay cả khi `do_not_disturb.enabled` là `false`).
   - Đặt nhãn tiếng Anh là `Pause during meetings & calls (auto-detect)` và nhãn tiếng Việt là `Tạm dừng khi họp hoặc gọi điện (tự nhận diện)`.
   - Cập nhật `policies_smart_dnd_caption` và `window_rules_caption` ở cả hai ngôn ngữ để phản ánh thêm quy tắc họp và gọi điện.
   - Tự động lưu thay đổi vào `config.toml` ngay lập tức và đặt lại về `true` khi người dùng bấm `Reset to defaults`.
3. Khi triển khai mã nguồn, đồng bộ mô tả của `DoNotDisturb` ở mục 7.2 trong [SPEC.md](./SPEC.md).

## 6. Xử lý lỗi, An toàn và Hiệu năng

- **Fail-open ở mọi tầng**: khi một API hệ điều hành lỗi, thiếu quyền hoặc thiếu công cụ `pactl`, tầng đó trả về không phát hiện và nhường cho tầng kế tiếp mà không bao giờ panic hay làm treo daemon.
- **Cô lập `unsafe`**: mọi khối `unsafe` cho FFI trên macOS và Windows nằm gọn trong `crates/sye-platform/src/meeting.rs` kèm chú thích `// SAFETY:` rõ ràng. Linux và `sye-core` duy trì `#![forbid(unsafe_code)]`.
- **Hiệu năng khi chờ**: vòng lặp daemon không gọi `query_meeting_snapshot()` trong trạng thái `Waiting` trước thời điểm `PreBreak`.

## 7. Chiến lược Kiểm thử

1. **`sye-core`**:
   - Kiểm tra `Config::default()` có `while_in_meeting == true`, phân tích TOML thiếu khóa `while_in_meeting` vẫn giữ `true`, round-trip TOML, và `DoNotDisturbConfig::needs_query()`.
   - Kiểm tra `meeting.rs` cho các bảng loại trừ tiến trình, loại trừ thiết bị ảo, nhận diện tiến trình phụ, và cả trường hợp đúng lẫn sai của `is_meeting_window_title`.
   - Kiểm tra `DoNotDisturbPolicy::evaluate` đủ 9 mức ưu tiên, bao gồm 4 trường hợp của ngoại lệ `take_break_windows` (ứng dụng họp không nằm trong ngoại lệ nhưng cửa sổ đang focus nằm trong ngoại lệ, mọi ứng dụng họp đều nằm trong ngoại lệ, có nhiều ứng dụng họp trong đó một ứng dụng không nằm trong ngoại lệ, và tín hiệu ẩn danh không có tên ứng dụng).
   - Kiểm tra `Scheduler` hủy lượt nghỉ tại `PreBreak` và `Break` khi `while_in_meeting == true` và vẫn chạy nghỉ bình thường khi `while_in_meeting == false`.
2. **`sye-platform`**:
   - Kiểm tra các hàm phân tích thuần cho đầu ra `pactl list source-outputs`, `pactl list sink-inputs`, trạng thái `/proc/asound`, giải mã khóa `NonPackaged` của `ConsentStore` trên Windows, và bộ lọc thiết bị ảo macOS.
   - Chạy smoke test `query_dnd_context_with` với `check_meeting: true` trên ba hệ điều hành CI để đảm bảo không lỗi và không panic.
3. **`sye-ui`**:
   - Dùng `nsh_testing::Headless` bật tắt công tắc `while_in_meeting`, kiểm tra lưu tự động vào `config.toml` và khôi phục mặc định qua `Reset to defaults`.
4. **`sye-e2e`**:
   - Kiểm tra lệnh `--print-default-config` xuất `while_in_meeting = true`.

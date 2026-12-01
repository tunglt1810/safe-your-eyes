# Thiết kế: banner pre-break có nút Hoãn, Bỏ qua, Tạm dừng

Ngày: 2026-12-01. Trạng thái: chờ duyệt.
Spec gốc: [SPEC.md](SPEC.md) §5, §6, §7.3, §9.1.

## 1. Mục đích

Người dùng cần chặn break ngay khi banner pre-break hiện ra, trước khi overlay mở.
Ba tình huống chính:

1. Người dùng đang làm dở việc. Họ cần hoãn ngắn (vài phút).
2. Người dùng đang họp. Họ cần tạm dừng lâu (30 phút trở lên).
3. Người dùng đang share màn hình. Overlay hiện lên thì người xem cũng thấy.

Hiện tại banner không có nút.
Bấm vào banner chỉ ẩn banner, còn break vẫn đến.
Nút Skip và Postpone chỉ có trên overlay.

## 2. Mục tiêu

- Banner có 3 nút: **Hoãn N phút**, **Bỏ qua**, **Tạm dừng ▾**.
- Banner nằm ở top center, trượt xuống khi mở và trượt lên khi đóng.
- Progress chạy quanh viền card, thay cho progress bar ở đáy.

## 3. Không làm

- Không tự phát hiện cuộc họp hoặc share màn hình.
- Không thêm thời lượng hoãn tùy chọn trên banner. Nút Hoãn dùng `postpone_duration_secs`.
- Không đổi overlay, trừ phần đổi mặc định `allow_postpone`.
- Không thêm nút vào thông báo tạm thời khác (`show_notice`, ví dụ thông báo update).

## 4. Điều làm hỏng tính năng dù code chạy đúng

- Banner cho phép lách `strict_break` hoặc giới hạn skip liên tiếp.
- Banner chiếm focus của app đang dùng (bàn phím, cửa sổ đang active).
- Người dùng bấm nhầm khi đang gõ hoặc rê chuột qua mép trên màn hình.
- Rê chuột vào banner làm break bị hoãn vô hạn mà người dùng không biết.

## 5. Các cách đã cân nhắc

| Cách | Nội dung | Đánh đổi |
|------|----------|----------|
| A | Các nút chỉ hoãn break này N phút | Không phục vụ tốt tình huống họp lâu |
| B | Các nút chỉ tạm dừng cả app N phút | Hoãn ngắn khi dở việc lại thành reset chu kỳ |
| **C (đã chọn)** | Hoãn ngắn + Bỏ qua + menu Tạm dừng | Banner cao hơn, Linux chỉ có nút action cố định |

Anh guộc chọn C vì hoãn ngắn và tạm dừng dài phục vụ hai tình huống khác nhau.

Bố cục banner có 3 phương án: thẻ hai tầng, viên thuốc một hàng, gọn và hiện nút khi rê chuột.
Anh guộc chọn **thẻ hai tầng** và thay progress bar bằng viền chạy quanh card.

Về `allow_postpone` có 3 phương án: banner theo cờ và đổi mặc định, banner luôn hiện Hoãn, giữ mặc định `false`.
Anh guộc chọn **banner theo cờ, đổi mặc định thành `true` và migrate config cũ**.

## 6. Thiết kế đã quyết định

### 6.1 Giao diện (macOS và Windows)

- Vị trí: giữa cạnh trên của vùng làm việc trên màn hình đang active.
  - macOS dùng `visibleFrame` để banner nằm dưới menu bar và notch.
  - Windows dùng work area của màn hình dưới con trỏ, giống hiện tại.
  - Lề trên giữ 16px.
- Bố cục thẻ hai tầng:
  - Tầng trên: icon app, tên loại break, tên bài tập, badge đếm ngược. Giữ như hiện tại.
  - Tầng dưới: 3 nút ngang nhau. Nút Hoãn là nút chính (màu accent). Hai nút còn lại có viền.
- Nút Tạm dừng mở menu thả xuống: **30 phút**, **1 giờ**, **Đến khi bật lại**.
- Progress quanh viền:
  - Đường viền bo góc theo bán kính card (16px).
  - Lúc mở, viền đầy. Viền rút dần theo chiều kim đồng hồ, bắt đầu từ giữa cạnh trên.
  - Viền nền dùng màu `border-emphasized`. Viền progress dùng `accent`, dày khoảng 3px.
  - Ở 3 giây cuối, viền progress đổi sang màu `focus-ring` (sáng `#A84A24`, tối `#F2A57E`) cùng lúc với badge. *(Quyết định của Claude: badge đã dùng `accent`, nên viền cần một màu khác để thấy rõ thay đổi.)*
  - Khi Reduce Motion bật, viền nhảy theo từng giây như progress bar hiện tại.
- Animation:
  - Khi mở, banner trượt xuống từ trên và hiện dần (khoảng 320ms, Cozy ease-out).
  - Khi đóng, banner trượt lên và mờ dần (khoảng 220ms, ease-in).
  - Khi Reduce Motion bật, banner chỉ fade, không trượt.
- Theme sáng và tối theo `Config.theme`, giống hiện tại.
- Mockup tham khảo: `.superpowers/brainstorm/*/content/banner-layout-v2.html` (không commit).

### 6.2 Hành vi của nút

- **Hoãn N phút:**
  - N lấy từ `postpone_duration_secs` và hiện trên nhãn nút (ví dụ "Hoãn 5 phút").
  - Break này quay lại sau N phút với cùng bài tập. `BreakQueue` không tiến.
  - Lần hoãn được tính vào `consecutive_skips`, giống Postpone trên overlay.
- **Bỏ qua:**
  - App chuyển sang bài tập tiếp theo và bắt đầu chu kỳ chờ mới. Không phát chime.
  - Lần bỏ qua được tính vào `consecutive_skips`.
- **Tạm dừng:**
  - Dùng chung logic `Disable` với tray (30 phút, 1 giờ, hoặc vô thời hạn).
  - Không tính vào `consecutive_skips`.
- Sau mỗi nút, banner trượt lên và đóng.
- Bấm vào thân card không còn ẩn banner.
- Khi rê chuột vào card, đếm ngược dừng lại. Khi chuột rời card, đếm ngược chạy tiếp. *(Các điểm sau là quyết định của Claude.)*
  - Tổng thời gian dừng do rê chuột trong một lần pre-break tối đa là 60 giây. Hết 60 giây, đếm ngược chạy tiếp dù chuột còn trên card.
  - Khi đếm ngược dừng, badge hiện biểu tượng ⏸ cạnh số giây.
  - Khi menu Tạm dừng đang mở, app tính như chuột vẫn trên card.
  - Khi banner không có nút nào (`strict_break` bật), rê chuột không dừng đếm ngược.
- Các nút chỉ nhận click sau khi animation mở xong và thêm 500ms. *(Quyết định của Claude: chặn click nhầm khi banner vừa trượt xuống dưới con trỏ. Không dùng `shortcut_disable_secs` vì 2 giây chiếm quá nhiều trong 10 giây cảnh báo.)*

### 6.3 Quy tắc bảo vệ

- Khi `strict_break` bật, banner ẩn cả 3 nút. Banner hiện như bản không có nút.
- Khi giới hạn skip liên tiếp đã đạt, banner ẩn Hoãn và Bỏ qua. Nút Tạm dừng vẫn hiện.
- Khi `allow_postpone` tắt, banner ẩn nút Hoãn.
- Scheduler kiểm tra lại các quy tắc này khi nhận lệnh từ banner. Scheduler không tin trạng thái nút trên UI.

### 6.4 `allow_postpone`

- Đổi giá trị mặc định thành `true`.
- Daemon ghi toàn bộ config ra đĩa khi chạy lần đầu. Vì vậy mọi file config hiện có đều chứa `allow_postpone = false`, kể cả khi người dùng không tự tắt cờ này.
- Thêm migration:
  1. Tăng `schema_version` từ 1 lên 2.
  2. Khi đọc file có `schema_version = 1`, đặt `allow_postpone = true` và ghi lại file với `schema_version = 2`.
  3. Người dùng đã cố ý tắt cờ này phải tắt lại một lần. Anh guộc chấp nhận đánh đổi này.

### 6.5 Linux

- Giữ thông báo `notify-rust`, thêm 3 action: **Hoãn N phút**, **Bỏ qua**, **Tạm dừng 30 phút**.
- Linux không có menu thả xuống, không có vị trí top center, không có animation trượt, không có viền progress.
- Quy tắc ở §6.3 cũng áp dụng cho action trên Linux.

### 6.6 Luồng sự kiện

1. Banner nhận lệnh từ người dùng.
2. `OsNotifier` chuyển lệnh thành sự kiện cho daemon.
3. Daemon gửi sự kiện vào `Scheduler`.
4. `Scheduler` ở trạng thái `PreBreak` kiểm tra quy tắc §6.3, rồi trả `SchedulerAction` để đóng banner và đổi trạng thái.

Hiện tại `Scheduler` chỉ xử lý Skip và Postpone khi ở trạng thái `Break`.
Thiết kế này thêm xử lý Skip, Postpone và dừng đếm ngược khi ở `PreBreak`.

## 7. Việc để lại cho người làm

- Tên và hình dạng sự kiện mới giữa banner, daemon và `Scheduler`.
- Cách vẽ viền progress trên Windows (GDI hiện tại hoặc cách khác) ở 60fps.
- Kích thước chính xác của nút, khoảng cách và chiều cao banner, theo lưới 4px của Cozy.
- Chuỗi i18n cho tiếng Anh và tiếng Việt.
- Cập nhật [SPEC.md](SPEC.md) §5, §6, §9.1 và test e2e liên quan.

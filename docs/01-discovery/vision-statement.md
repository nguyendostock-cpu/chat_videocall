# Tuyên Ngôn Tầm Nhìn Sản Phẩm (`vision-statement.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Chặng**: Chặng 1 — Discovery & Product Backlog *(Đã cập nhật sau Phản biện Gate 1 — Vòng 1)*
- **Vai trò thực hiện**: `agile-po-ba`
- **Cập nhật lần cuối**: 2026-11-21
- **Căn cứ đầu vào**: `agile-state.md` (Quyết định A1–A4), `reference-systems-benchmark.md`, `production-readiness-requirements.md`, `gate-1-critique.md`

---

## 1. Tuyên Ngôn Tầm Nhìn (Product Vision Statement)

> **Dành cho** các nhóm làm việc, tổ chức và người dùng cá nhân sử dụng đa thiết bị trên cả **5 hệ điều hành (Windows, macOS, Ubuntu/Debian Linux, Android, iOS)** — đặc biệt tại các môi trường máy tính/điện thoại cấu hình vừa phải, mạng di động chập chờn hoặc hạ tầng máy chủ ngân sách tối giản —
> **những người đang mệt mỏi với** các ứng dụng chat/họp trực tuyến chạy Electron ngốn hàng trăm MB RAM, mở app chậm khi mất mạng, gọi video vỡ hình/đứt tiếng khi qua mạng doanh nghiệp hay 4G yếu, và chi phí vận hành máy chủ phình to theo dung lượng lịch sử tin nhắn & lưu lượng media.
>
> **Hệ thống Chat & Video Call Hiệu năng cao (High-Efficiency Local-First Chat & RTC)** là **nền tảng nhắn tin thời gian thực, gọi thoại/video và chia sẻ màn hình đa nền tảng gốc (native)**
> **mang lại** trải nghiệm mở ứng dụng tức thì (0ms chờ mạng), tìm kiếm lịch sử tiếng Việt ngoại tuyến trong vài chục mili-giây, gọi 1-1 sắc nét và gọi nhóm 3–16 người mượt mà trên băng thông cực thấp, trong khi tiêu tốn RAM/pin chỉ bằng một phần nhỏ ứng dụng truyền thống và có thể khởi chạy phân tầng trung thực ngay trên **1 VPS nhỏ (2 GB RAM cho GĐ1–GĐ2; 4 GB RAM từ GĐ3 khi bật SFU)** nhưng vẫn sẵn sàng mở rộng ngang lên **100.000+ người dùng**.
>
> **Khác với** các nền tảng phụ thuộc trình duyệt/Electron nặng nề (như Discord/Slack Desktop), các hệ thống lưu vĩnh viễn toàn bộ lịch sử trên máy chủ gây đội chi phí ổ cứng gấp 10 lần, hoặc các giải pháp gọi nhóm trộn video (MCU) ngốn CPU máy chủ,
> **sản phẩm của chúng ta** kết hợp **Lõi Rust dùng chung (`core-sdk`) + Giao diện Flutter native**, lấy **SQLite cục bộ làm nguồn chân lý duy nhất (Local-First)** cùng **bộ đệm máy chủ có thời hạn TTL 7–30 ngày** và **kiến trúc Media lai (1-1 P2P trực tiếp + SFU không giải mã cho 3–16 người)**.

---

## 2. Vấn Đề Cốt Lõi Cần Giải Quyết (Problem Statement)

1. **Lãng phí tài nguyên thiết bị người dùng (Client Bloat)**: Các ứng dụng Desktop phổ biến đóng gói nhân trình duyệt (Electron) thường chiếm 350–800 MB RAM ngay cả khi nhàn rỗi, làm nóng máy, tụt pin laptop và gây giật lag cho lập trình viên hoặc nhân viên văn phòng mở nhiều công cụ.
2. **Phụ thuộc mạng & độ trễ khởi động**: Nhiều ứng dụng "server-first" hiển thị màn hình xoay tải mỗi khi mở app trên mạng yếu, không cho đọc hoặc tìm kiếm tin nhắn cũ khi ngoại tuyến, đồng thời liên tục gửi gói giữ kết nối lẻ tẻ làm hao pin ngầm trên di động (*Radio Tail Energy*).
3. **Chi phí hạ tầng máy chủ tăng phi tuyến**: Lưu trữ vĩnh viễn hàng tỷ tin nhắn trên máy chủ và định tuyến toàn bộ lưu lượng gọi 1-1 qua máy chủ trung gian (hoặc giải mã trộn video MCU) khiến chi phí VPS/Cloud tăng vọt ngay từ quy mô vài nghìn người dùng.
4. **Trải nghiệm thiếu nhất quán trên 5 hệ điều hành**: Người dùng Linux Desktop (Ubuntu/Debian dùng Wayland) thường bị bỏ rơi hoặc lỗi đen màn hình khi chia sẻ màn hình; trong khi trên di động, nhiều ứng dụng dễ bị iOS/Android tiêu diệt tiến trình nền dẫn đến mất chuông cuộc gọi đến.

---

## 3. Giá Trị Đề Xuất Cốt Lõi (Core Value Proposition — Bám sát A1–A4)

| Trụ cột | Cam kết Giá trị cho Người dùng & Nhà vận hành | Định hướng Nền tảng |
| :--- | :--- | :--- |
| **Siêu nhẹ trên 5 Hệ điều hành** | RAM khi nghỉ **≤ 120 MB (Desktop)** / **≤ 90 MB (Mobile)** *(đo chuẩn `Private WS` / `Pss` / `phys_footprint`)*; bộ cài gọn (**≤ 20 MB** Mobile GĐ1 / **≤ 35 MB** Mobile GĐ2–4 per-ABI; **≤ 45 MB** `.msi`/`.deb`/`.dmg`; **≤ 75 MB** `AppImage`); không dùng Electron. | **A4**: Shared Rust Core SDK + Flutter qua `flutter_rust_bridge` + Native WebRTC. |
| **Mở App 0ms & Làm chủ Dữ liệu Cục bộ** | Hiển thị danh sách hội thoại **≤ 800 ms (Desktop)** / **≤ 1.000 ms (Mobile)** và tìm kiếm toàn văn tiếng Việt (kể cả không dấu `đ/Đ ↔ d`) trên 100.000 tin nhắn **≤ 30–60 ms** ngay cả khi không có mạng; gửi tin ngoại tuyến tự đồng bộ không trùng lặp. | **A2**: Client SQLite (`WAL` + `FTS5`, độc quyền trong private sandbox) là *Single Source of Truth* + Server TTL 7–30 ngày đồng bộ nhị phân *Snapshot + Delta (`seq_id`)* kèm `timeline_epoch` & Tombstone. |
| **Gọi Mượt trên Mạng Yếu, Chi phí Băng thông Tối thiểu** | ~80–85% cuộc gọi 1-1 đi trực tiếp P2P (0 tốn băng thông media server); vượt tường lửa doanh nghiệp/CGNAT bằng TURN-TLS 443 (L4 SNI multiplexing); gọi nhóm 3–16 người & chia sẻ màn hình siêu nhẹ qua SFU không giải mã; tự chuyển sang **Audio-first Fallback** khi mạng sụt giảm. | **A3**: Hybrid 1-1 P2P (STUN/TURN) + SFU 3–16 người + Opus (DTX/FEC/RED) + VP9/AV1 SVC + Viewport-aware Subscription. |
| **Phân tầng VPS Trung thực, Sẵn sàng Scale 100k+** | Khởi chạy **GĐ1–GĐ2** (Chat + 1-1 P2P/TURN, ≤ 2.000 WS) gọn trên **1 VPS 2 GB RAM** (Peak RSS ≤ 1.400 MB / 68.4%); nâng lên **1 VPS 4 GB RAM** từ **GĐ3** khi bật SFU 5–10 phòng (≤ 5.000 WS, Peak RSS ≤ 3.000 MB / 73.2%); tiết kiệm ~90% ổ cứng và sẵn sàng scale ngang lên **100.000+ người dùng**. | **A1**: Hybrid Architecture (Modular Monolith phân tầng phần cứng trung thực → Stateless Gateway & Media Cluster). |

---

## 4. Tinh Hoa Kế Thừa Từ Các Hệ Thống Tham Chiếu

Dựa trên báo cáo `reference-systems-benchmark.md`, sản phẩm chắt lọc những mô hình đã chứng minh hiệu quả trên quy mô hàng trăm triệu người dùng — đồng thời chủ động tránh các cạm bẫy của chính họ:

| Hệ thống tham chiếu | Tinh hoa kế thừa trực tiếp vào sản phẩm | Cạm bẫy chủ động né tránh |
| :--- | :--- | :--- |
| **WhatsApp** | Mở app tức thì từ SQLite cục bộ; máy chủ không ôm lịch sử vĩnh viễn giúp tối thiểu hóa chi phí/user. | Bổ sung cửa sổ đệm **TTL 7–30 ngày** trên server + bảng trạng thái bền vững (`head_seq_id`, `last_read_seq_id`) + Tombstone thu hồi tin để đồng bộ đa thiết bị sạch sẽ. |
| **Facebook Messenger (LightSpeed / MSYS / Iris)** | Lõi dùng chung quản lý độc quyền SQLite (Single Source of Truth); giao thức *Snapshot + Delta* cắt giảm ~40% lưu lượng nền. | Dùng **Rust** thay vì C để an toàn bộ nhớ; cấm tuyệt đối UI hoặc iOS NSE chia sẻ ghi chung file SQLite WAL (chống `SQLITE_BUSY` & crash `0xdead10cc`). |
| **Telegram (TDLib / MTProto / `tgcalls`)** | Tách sạch lõi xử lý khỏi lớp UI; Optimistic UI 0ms; đóng gói nhị phân + batching; vá lỗ hổng đồng bộ theo chuỗi thứ tự (`seq_id`). | Không lưu lịch sử vĩnh viễn trên server; không tự chế thuật toán mật mã (dùng chuẩn công nghiệp TLS 1.3 / DTLS-SRTP); tách truyền tệp 25 MB qua HTTP/2 Streaming riêng khỏi WSS. |
| **Discord (Rust Services)** | Dùng Rust cho tầng nhạy cảm độ trễ để loại bỏ GC spike và cắt ~50% CPU; chiến lược *Request Coalescing* khi scale phòng nóng. | Tuyệt đối không dùng Electron trên Desktop (tránh ngốn 350–800 MB RAM). |
| **Signal (RingRTC & Rust SFU)** | Chuyển sang SFU không giải mã từ người thứ 3 (tránh Full-Mesh $O(N^2)$); thích nghi lớp chất lượng theo băng thông từng người nhận; mô hình iOS NSE dùng spool files phẳng. | Bổ sung cửa sổ TTL + luồng UX tường minh khi hết hạn TTL (`SYNC_GAP_EXPIRED`) và sau khôi phục backup (`TIMELINE_EPOCH_RESET`). |
| **WeChat (`Mars`/`WCDB`) & Zalo** | Gom gói nền (batching) + giãn nhịp tim thích ứng chống hao pin *Radio Tail Energy*; nén ảnh/media thích ứng tại Client cho mạng di động tầm trung. | Không biến thành "super-app" cồng kềnh; giữ sản phẩm tập trung, gọn nhẹ. |

---

## 5. Chỉ Số Thành Công & Ngưỡng Định Lượng (Success Metrics & North Star KPIs)

Toàn bộ các ngưỡng sau đồng bộ tuyệt đối với `production-readiness-requirements.md` (Vòng 1) để làm thước đo nghiệm thu qua các giai đoạn:

| Nhóm chỉ số | Chỉ số đo lường (KPI / SLO) | Mục tiêu MVP (Phân tầng 1 VPS 2 GB → 4 GB) | Mục tiêu Scale (100k+ Users) |
| :--- | :--- | :--- | :--- |
| **Hiệu năng Client** | RAM khi nghỉ *(đo `Private WS` / `Pss` / `phys_footprint`)* | Desktop **≤ 120 MB**; Mobile **≤ 90 MB** | Duy trì ổn định |
| **Hiệu năng Client** | RAM khi gọi Video nhóm (4–9 người + Screen Share) | Desktop **≤ 320 MB**; Mobile **≤ 220 MB** | Duy trì ổn định |
| **Hiệu năng Client** | Khởi động lạnh (Cold Start → Hiện hội thoại SQLite) | Desktop **≤ 800 ms**; Mobile **≤ 1.000 ms** (P95) | Duy trì ổn định |
| **Hiệu năng Client** | Tìm kiếm toàn văn ngoại tuyến (FTS5 / 100.000 tin, gồm `đ/Đ ↔ d`) | Desktop **≤ 30 ms**; Mobile **≤ 60 ms** (P95) | Duy trì ổn định |
| **Kích thước Bộ cài** | Dung lượng tải xuống chuẩn từng nền tảng | Mobile per-ABI **≤ 20 MB** (GĐ1) / **≤ 35 MB** (GĐ2–4); Desktop **≤ 45 MB**; Linux `AppImage` **≤ 75 MB** | Duy trì ổn định |
| **Pin & Mạng Di động** | CPU Idle & Mobile Standby | CPU **< 1%** (Desktop) / **< 0.5%** (Mobile); **CI**: 0 mạng/timer sau 30s nền; **Thực địa 24h**: **< 2% pin** | Tối ưu thêm bằng Smart Heartbeat |
| **Hiệu năng Server** | Phân tầng tải mục tiêu & Peak RSS trên 1 VPS | **VPS 2 GB (GĐ1–GĐ2, không SFU)**: ≤ 2.000 WS, 100–150 msg/s, 20–30 P2P, Peak RSS **≤ 1.400 MB (68.4%)**.<br>**VPS 4 GB (GĐ3, có SFU)**: ≤ 5.000 WS, 150–300 msg/s, 30–50 P2P, 5–10 SFU, Peak RSS **≤ 3.000 MB (73.2%)**.<br>Trần đĩa Media cục bộ **≤ 40–50% SSD**. | 10k–25k WS/gateway node; chi phí lưu trữ **< 10%** so với lưu vĩnh viễn; Media trên S3/R2 |
| **Độ trễ & Độ tin cậy** | Độ trễ tin nhắn 1-1 / Nhóm (≤ 50 online) | 1-1: **P95 ≤ 150 ms** (P99 ≤ 350 ms); Nhóm: **P95 ≤ 250 ms** (P99 ≤ 500 ms) | 1-1: P95 ≤ 200 ms; Nhóm: P95 ≤ 300 ms (liên vùng) |
| **Độ tin cậy Dữ liệu** | Tỷ lệ mất tin đã được Server ACK & Khả dụng | **0%** mất tin trong cửa sổ TTL; Availability **≥ 99.5%** | **0%** mất tin; Availability **≥ 99.9%** |
| **Chất lượng Cuộc gọi** | Thời gian thiết lập cuộc gọi (Bấm nhận → Có tiếng) | **P95 ≤ 1.5 s** (P2P) / **≤ 2.0 s** (TURN/SFU) | Duy trì ổn định theo vùng địa lý |
| **Tối ưu Băng thông** | Tỷ lệ P2P trực tiếp & Băng thông Thoại/Video | ~80–85% P2P (TURN Ratio ≤ 25%); Thoại **16–32 kbps** (< 2 kbps DTX); Nhóm **≤ 1.2 Mbps Up / ≤ 1.5 Mbps Down** | Duy trì & mở rộng AV1 SVC |

---

## 6. Nguyên Tắc Thiết Kế Sản Phẩm & Những Điều Không Làm (Product Non-Goals)

- **Nguyên tắc 1 — Local-First Độc quyền & An toàn Xuyên tiến trình**: Mọi màn hình chat, danh sách phòng và tìm kiếm đều đọc từ SQLite cục bộ do lõi Rust sở hữu độc quyền trong private sandbox (cấm UI hoặc tiến trình mở rộng iOS NSE mở ghi chung SQLite WAL).
- **Nguyên tắc 2 — Minh bạch & Toàn vẹn Vòng đời Dữ liệu TTL**: Không bao giờ báo mất tin giả tạo khi xóa phân vùng TTL, không mất trạng thái chưa đọc, không tê liệt đồng bộ sau khi khôi phục backup (`TIMELINE_EPOCH_RESET`), và không để sót "bóng ma" tin nhắn đã thu hồi nhờ Revocation Tombstone.
- **Nguyên tắc 3 — Giữ trọn tiếng nói trước khi giữ hình ảnh**: Khi mạng suy giảm, hệ thống ưu tiên bảo vệ độ rõ của âm thanh (Audio-first Fallback) thay vì cố truyền video đứng hình.
- **Nguyên tắc 4 — Sản phẩm Sẵn sàng Production & Trung thực Phần cứng từ Ngày đầu**: Mọi ngân sách RAM/ổ đĩa được tính theo Peak RSS thực tế; bảo mật, chống lạm dụng, tự dọn rác không khóa DB, tắt máy mượt và giám sát siêu nhẹ là bắt buộc ở Giai đoạn 1.
- **Không làm (Non-Goals)**: Không xây dựng hệ sinh thái "super-app" (ví điện tử, mạng xã hội công khai, mini-app), không dùng Electron cho bản Desktop, không cung cấp hội nghị phát sóng hàng nghìn người (Broadcast/Webinar) hay tổng đài điện thoại truyền thống (PSTN/SIP).

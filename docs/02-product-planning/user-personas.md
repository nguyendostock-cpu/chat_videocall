# Chân Dung Người Dùng Mục Tiêu (`user-personas.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Chặng**: Chặng 1 — Discovery & Product Backlog *(Đã cập nhật sau Phản biện Gate 1 — Vòng 1)*
- **Vai trò thực hiện**: `agile-po-ba`
- **Cập nhật lần cuối**: 2026-11-21
- **Mục đích**: Đảm bảo mọi Epic, User Story và tiêu chí chấp nhận (Acceptance Criteria) đều giải quyết đúng nỗi đau thực tế trên cả **5 hệ điều hành (Windows, macOS, Ubuntu/Debian, Android, iOS)**, các điều kiện mạng yếu/tường lửa chặt và vai trò vận hành phân tầng trên 1 VPS 2–4 GB RAM.

---

## Tổng Quan 5 Chân Dung Chính

| Mã | Tên & Vai trò | Hệ điều hành / Thiết bị | Đặc thù Mạng & Môi trường | Giai đoạn Tác động Chính |
| :--- | :--- | :--- | :--- | :--- |
| **`P-01`** | **Minh** — Kỹ sư Phần mềm (Linux Power User) | Ubuntu 24.04 (Wayland) + Android 14 | Mở nhiều IDE/Docker, cần RAM cực nhẹ, hay chia sẻ màn hình code, tìm kiếm tiếng Việt không dấu | GĐ1, GĐ2, GĐ3, GĐ4 |
| **`P-02`** | **Lan** — Quản lý Dự án Di động (Mobile-First Lead) | macOS (Apple Silicon) + iPhone (iOS 17/18) | Hay di chuyển (Wi-Fi ↔ 4G/5G), mạng công ty Symmetric NAT, cần CallKit ổn định, thu hồi tin/thiết bị & chặn spam | GĐ1, GĐ2, GĐ3, GĐ4 |
| **`P-03`** | **Hùng** — Nhân viên Vận hành / CSKH (Windows & Android tầm trung) | Windows 11 (2 màn hình DPI 100%/150%) + Android Xiaomi/Oppo | Máy công ty RAM 8 GB, điện thoại bị hãng bóp pin mạnh (OEM Battery Killer), gửi ảnh/tệp thường xuyên | GĐ1, GĐ2, GĐ3, GĐ4 |
| **`P-04`** | **Thảo** — Người dùng Mạng yếu & Ít mở Máy phụ | Android cấu hình thấp + iPad/Laptop phụ | Sóng 3G/4G chập chờn, hay mất kết nối, máy phụ mở sau > 30 ngày | GĐ1, GĐ2 |
| **`P-05`** | **Tuấn** — DevOps / Quản trị Hạ tầng (Self-host & Scale Owner) | Linux VPS 1 IPv4 (2 GB cho GĐ1–GĐ2 → 4 GB cho GĐ3 SFU → Cụm 100k+) | Ngân sách tối giản, cần chống OOM/đầy đĩa Media/Image Bomb, dễ giám sát siêu nhẹ & restore backup không kẹt `seq_id` | GĐ1 (Ops Day-1), GĐ2, GĐ3, GĐ4 |

---

## Chi Tiết Từng Chân Dung

### 1. `P-01`: Minh — Kỹ sư Phần mềm (29 tuổi)
- **Thiết bị & Hệ điều hành**: Laptop làm việc chạy **Ubuntu 24.04 LTS (mặc định Wayland)** cấu hình 16 GB RAM (thường xuyên chạy Docker, compiler, trình duyệt nên rất tiếc RAM) + Điện thoại **Android 14**.
- **Mục tiêu (Goals)**:
  - Có ứng dụng chat & gọi nhóm cài đặt nhanh bằng `.deb` (≤ 45 MB) hoặc `AppImage` (≤ 75 MB, không xung đột PipeWire host), chạy nền chỉ tốn ~60–100 MB RAM (`Pss`) và < 1% CPU.
  - Tìm kiếm tức thì đoạn log, quyết định kỹ thuật từ 6 tháng trước bằng từ khóa tiếng Việt có dấu lẫn không dấu (kể cả gõ `"dong bo"` khớp `"đồng bộ"`) ngay cả khi ngoại tuyến.
  - Chia sẻ cửa sổ IDE/terminal cho nhóm 4–8 đồng nghiệp với chữ sắc nét, không bị màn hình đen hay treo UI trên Wayland, và nhận thông báo cuộc gọi có nút `Accept`/`Decline` thân thiện chuẩn Wayland.
- **Nỗi đau hiện tại (Pain Points)**:
  - Ứng dụng chat Electron ngốn 500–800 MB RAM và làm quạt laptop quay ầm ĩ.
  - Nhiều app gọi video không hỗ trợ PipeWire/`xdg-desktop-portal` trên Ubuntu Wayland, hoặc ép bật focus cửa sổ thất bại, hoặc AppImage đóng gói sai thư viện hệ thống khiến chạy lỗi.
- **Kịch bản tiêu biểu**: Minh lỡ gửi nhầm đoạn khóa cấu hình nội bộ vào phòng nhóm nên bấm **Thu hồi tin nhắn** ngay lập tức (xóa sạch cả trên máy đồng nghiệp bật muộn qua Tombstone); sau đó nâng cấp cuộc gọi 1-1 lên phòng SFU 6 người và chia sẻ cửa sổ VS Code sắc nét trên Ubuntu Wayland.
- **Ánh xạ Backlog**: `EP-02` (Local-First FTS5 `đ/Đ ↔ d`, Edit/Revoke Tombstone), `EP-04` (Linux Wayland Notification), `EP-05` (SFU + PipeWire Screen Share), `EP-06` (`.deb`/AppImage).

---

### 2. `P-02`: Lan — Quản lý Dự án (34 tuổi)
- **Thiết bị & Hệ điều hành**: **MacBook Air (macOS)** tại văn phòng + **iPhone (iOS)** khi di chuyển.
- **Mục tiêu (Goals)**:
  - Nhận cuộc gọi đến tức thì trên iPhone qua giao diện gốc **CallKit** ngay cả khi khóa màn hình, kể cả khi người gọi hủy sớm hoặc Lan bắt máy cực nhanh trên MacBook (không bị iOS giết app hay khóa quyền VoIP Push).
  - Chuyển đổi mượt từ Wi-Fi văn phòng (chặn UDP, chỉ mở cổng TCP 443) sang 4G/5G mà không đứt cuộc gọi.
  - Quản trị quyền thành viên nhóm (RBAC), đổi mật khẩu hoặc thu hồi ngay lập tức phiên trên chiếc máy bị quên (chặn cả tải tệp qua HTTP REST ngay lập tức), và có quyền chặn kẻ lạ quấy rối.
- **Nỗi đau hiện tại (Pain Points)**:
  - Nhiều ứng dụng gọi VoIP trên iOS bị mất chuông hoặc crash ngầm (`0xdead10cc`) khi chạy nền/nhận thông báo.
  - Chia sẻ màn hình lần đầu trên macOS bị hiện mỗi hình nền desktop vì thiếu hướng dẫn cấp quyền TCC Screen Recording.
  - Mạng công ty chặn UDP khiến cuộc gọi quay mãi không kết nối được.
- **Kịch bản tiêu biểu**: Lan nhận cuộc gọi khách hàng trên iPhone đang khóa màn hình qua CallKit; khi bước vào văn phòng có firewall chặt, hệ thống tự fallback sang TURN-TLS cổng 443 qua L4 SNI; cuối tuần Lan vào mục Thiết bị thu hồi phiên máy cũ và chặn một tài khoản spam.
- **Ánh xạ Backlog**: `EP-01` (Password Reset/Change, RBAC, Remote Revoke WS+HTTP, Block/Report/Delete), `EP-03` (TURN-TLS 443, ICE Restart), `EP-04` (iOS PushKit→CallKit & Private Sandbox), `EP-05` (macOS TCC Screen Share).

---

### 3. `P-03`: Hùng — Nhân viên Vận hành & Hỗ trợ (26 tuổi)
- **Thiết bị & Hệ điều hành**: Máy tính để bàn **Windows 11** (RAM 8 GB, 2 màn hình DPI 150% và 100%) + Điện thoại **Android 14 tầm trung (Xiaomi/Oppo)**.
- **Mục tiêu (Goals)**:
  - Mở ứng dụng Windows tức thì đầu giờ sáng không làm chậm máy RAM 8 GB; gửi ảnh chụp màn hình/tệp hướng dẫn (≤ 25 MB) nhanh mà không làm nghẽn tin nhắn chat đang gõ.
  - Chia sẻ màn hình trên Windows 2 màn hình khác DPI không bị cắt góc hay lệch tọa độ.
  - Nhận chuông cuộc gọi toàn màn hình đúng lúc trên Android 14+ (được hướng dẫn bật đủ quyền `USE_FULL_SCREEN_INTENT` & Pin không hạn chế) mà không tụt pin quá 2%/ngày.
- **Nỗi đau hiện tại (Pain Points)**:
  - Điện thoại Xiaomi/Oppo thường giết tiến trình nền hoặc Android 14 chặn hiển thị toàn màn hình cuộc gọi đến khi khóa máy.
  - Chia sẻ màn hình đa DPI trên Windows hay bị vỡ/cắt khung; gửi tệp lớn làm treo hẳn khung chat.
- **Kịch bản tiêu biểu**: Hùng gửi tệp báo cáo 15 MB qua luồng HTTP/2 Streaming riêng trong khi vẫn chat liên tục mượt mà; ngoài giờ làm việc, Android 14 ở chế độ Doze nhận FCM High-Priority đổ chuông tức thì.
- **Ánh xạ Backlog**: `EP-02` (Offline Outbox, HTTP/2 Media Streaming), `EP-04` (Android 14+ FGS/`canUseFullScreenIntent()`/FCM + Battery Optimization + Desktop Notification), `EP-05` (Windows WGC DPI), `EP-06` (Windows Installer `.msi`/`.exe`).

---

### 4. `P-04`: Thảo — Người dùng Gia đình & Kết nối Khu vực Sóng yếu (42 tuổi)
- **Thiết bị & Hệ điều hành**: Điện thoại **Android cấu hình thấp** (bộ nhớ trong 64 GB, sóng 3G/4G ngoại ô chập chờn) + 1 **iPad/Laptop phụ** chỉ thỉnh thoảng mở sau 1–2 tháng.
- **Mục tiêu (Goals)**:
  - Gọi video trên mạng yếu nhưng tiếng nói luôn trong trẻo nhờ tự chuyển **Audio-first Fallback** thay vì đứng hình mất tiếng.
  - Dung lượng ứng dụng nhẹ (≤ 20 MB GĐ1 / ≤ 35 MB GĐ2–4 per-ABI), không làm đầy bộ nhớ điện thoại.
  - Mở lại máy tính bảng phụ sau 45 ngày không bị báo mất tin giả tạo (với các phòng không có tin mới), và hiển thị rõ ràng dấu mốc thời gian với các phòng có tin đã quá hạn TTL 14–30 ngày.
- **Nỗi đau hiện tại (Pain Points)**:
  - Mạng chập chờn khiến cuộc gọi vừa giật hình vừa mất tiếng; tin nhắn bị gửi trùng 2–3 lần.
  - Máy phụ để lâu ngày mở lại bị lỗi đồng bộ hoặc nhảy sai hàng loạt số tin chưa đọc.
- **Kịch bản tiêu biểu**: Đang gọi video 1-1 trên 4G yếu (loss > 8%), app tự hạ sang **Audio-first Fallback** giữ trọn tiếng nói. Sau 45 ngày Thảo mở máy phụ: phòng gia đình im lặng suốt 2 tháng vẫn báo đồng bộ xong sạch sẽ (không báo mất tin giả), còn phòng nhóm sôi nổi hiện rõ mốc `SYNC_GAP_EXPIRED` và tải mượt các tin trong cửa sổ TTL.
- **Ánh xạ Backlog**: `EP-02` (Outbox Idempotency, `SYNC_GAP_EXPIRED` chống báo động giả, `last_read_seq_id` bền vững), `EP-03` (Opus DTX/FEC/RED + Audio-first Fallback), `EP-06` (Split ABI ≤ 20–35 MB, P2P/LAN History Transfer).

---

### 5. `P-05`: Tuấn — Quản trị viên Hệ thống / DevOps (31 tuổi)
- **Thiết bị & Hệ điều hành**: Vận hành phân tầng trên **1 Linux VPS 1 IPv4** (**2 GB RAM** cho GĐ1–GĐ2 Chat + 1-1 Call ≤ 2.000 WS; nâng lên **4 GB RAM** cho GĐ3 khi bật SFU 5–10 phòng ≤ 5.000 WS), lộ trình scale cụm 100.000+ người dùng.
- **Mục tiêu (Goals)**:
  - Toàn bộ tiến trình nằm gọn dưới trần **Peak RSS < 80%** mà không bị OOM Killer giết (nhờ Slow-Consumer `64–128 KB/conn` + Global Cap, Argon2id `32 MB × 2 luồng`, Postgres `max_connections=20–25`, HTTP/2 Streaming `≤ 64 KB` và `/metrics` siêu nhẹ ≤ 80 MB không chạy full Prometheus Server trên VPS 2 GB).
  - Bảo vệ tuyệt đối ổ SSD 20–80 GB của VPS bằng trần đĩa Media ≤ 40–50% SSD, Quota 100 MB/ngày/user, Early Eviction > 75% (hoặc gắn S3/R2 ngoài) và Daily `DROP PARTITION` TTL GC (< 50 ms).
  - Chạy chung HTTPS/WSS và TURN-TLS trên đúng cổng `TCP 443` của 1 IPv4 qua **L4 TLS SNI Multiplexing**.
  - Khôi phục máy chủ từ bản backup hàng ngày (`RPO ≤ 24h`) mà không làm tê liệt đồng bộ `seq_id` của hàng nghìn client nhờ **`timeline_epoch` / `TIMELINE_EPOCH_RESET`**.
  - Nâng cấp không mất tin (`Graceful Shutdown`), nạp lại cấu hình gọn nhẹ qua `SIGHUP`/CLI, và khi vượt 10k–100k+ users thì mở rộng ngang tuyến tính không đổi giao thức Client.
- **Nỗi đau hiện tại (Pain Points)**:
  - Các hệ thống chat nặng đòi 8–16 GB RAM (Elasticsearch, Redis, Node.js, full Prometheus+Grafana) và dễ nổ ổ đĩa khi người dùng tải file lớn.
  - Khôi phục backup bị lệch bộ đếm tin nhắn làm client kẹt đồng bộ vĩnh viễn; một bức ảnh độc hại 150 KB (Image Decompression Bomb) có thể đánh sập OOM tiến trình xử lý.
- **Kịch bản tiêu biểu**: VPS gặp sự cố đĩa lúc 14h và Tuấn khôi phục từ bản backup 0h trong 20 phút — cơ chế tăng `timeline_epoch` tự động giúp toàn bộ 2.000 thiết bị nối lại bình thường; hàng ngày Tuấn theo dõi `/metrics` từ công cụ giám sát ngoài và dùng CLI `kick_user` khóa ngay một tài khoản spam (chặn tức thì cả WS lẫn HTTP API).
- **Ánh xạ Backlog**: `EP-07` (Argon2id Cap, Rate Limit & Media Quota, Zero-PII & Audit Log, TURN HMAC + L4 SNI), `EP-08` (Partition TTL GC & Early Eviction, Slow-Consumer Cap & Circuit Breaker, Graceful Shutdown & Peak RSS Verification, `/metrics` Siêu nhẹ, CLI/`SIGHUP` & Backup `timeline_epoch`), `EP-09` (Horizontal Scaling 100k+ Users & Remote Telemetry).

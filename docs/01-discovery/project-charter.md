# Hiến Chương Dự Án & Lộ Trình Triển Khai Từng Giai Đoạn (`project-charter.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Chặng**: Chặng 1 — Discovery & Product Backlog *(Đã cập nhật sau Phản biện Gate 1 — Vòng 1)*
- **Vai trò thực hiện**: `agile-po-ba`
- **Cập nhật lần cuối**: 2026-11-21
- **Căn cứ quyết định đã chốt**: `A1` (Hybrid 1 VPS 2–4 GB RAM → 100k+ users), `A2` (Local-First SQLite WAL/FTS5 + Server TTL 7–30 ngày), `A3` (1-1 WebRTC P2P + 3–16 người SFU + Screen Share), `A4` (Shared Rust Core + Flutter native 5 OS).

---

## 1. Mục Tiêu Dự Án (Project Objectives)

Xây dựng và bàn giao theo lộ trình từ nhỏ đến lớn một hệ thống nhắn tin thời gian thực, gọi thoại/video và chia sẻ màn hình đa nền tảng (Windows, macOS, Ubuntu/Debian Linux, Android, iOS) đạt đồng thời ba mục tiêu:
1. **Tiết kiệm tài nguyên vượt trội & Phân tầng phần cứng trung thực**: Khởi chạy GĐ1–GĐ2 (Chat + 1-1 P2P/TURN, ≤ 2.000 WS) ổn định trên **1 VPS 2 GB RAM** (Peak RSS ≤ 1.400 MB / 68.4%), nâng lên **1 VPS 4 GB RAM** từ GĐ3 khi bật SFU 5–10 phòng (≤ 5.000 WS, Peak RSS ≤ 3.000 MB / 73.2%), và giữ RAM ứng dụng ở mức siêu nhẹ (≤ 120 MB Desktop / ≤ 90 MB Mobile khi nhàn rỗi).
2. **Độ tin cậy, Toàn vẹn Dữ liệu & Sẵn sàng Production từ Ngày đầu (Day-1)**: Chống trùng lặp tin nhắn (`client_msg_id`), tách bạch bảng trạng thái bền vững khỏi bảng phân vùng TTL, xử lý chuẩn xác `SYNC_GAP_EXPIRED`, `TIMELINE_EPOCH_RESET` (sau restore backup) và `Revocation Tombstone`, cùng bảo mật đa tầng (`revoked_sessions` trên cả WS & HTTP, chống Image Bomb, HTTP/2 Streaming Media), tự dọn rác TTL không khóa bảng, tắt máy mượt và giám sát siêu nhẹ.
3. **Kiến trúc mở rộng tiến hóa (Evolutionary Architecture)**: Không cần đập đi xây lại khi sản phẩm tăng trưởng từ 1 VPS lên 100.000+ người dùng và mở rộng dần từ Chat MVP (GĐ1a → GĐ1b) → Gọi 1-1 P2P (GĐ2) → Gọi nhóm SFU 3–16 người & Chia sẻ màn hình (GĐ3) → Đóng gói 5 OS, Bảo mật nâng cao & Scale ngang (GĐ4).

> **Lưu ý phân tách vai trò**: Tài liệu này định nghĩa phạm vi sản phẩm, lộ trình bàn giao và năng lực nghiệp vụ/phi chức năng ở cấp độ Product/BA. Việc chốt phiên bản thư viện/crate cụ thể, đặc tả định dạng nhị phân chi tiết và thiết kế lược đồ CSDL vật lý sẽ do `agile-tech-lead` và `agile-architect` thực hiện ở **Chặng 2**.

---

## 2. Phạm Vi Dự Án (In-Scope & Out-of-Scope)

### 2.1. Trong phạm vi (In-Scope — Phân bổ theo 4 Giai đoạn)
- **Định danh, Bảo mật Phiên & An toàn Người dùng**: Đăng ký/đăng nhập, đổi mật khẩu (thu hồi phiên thiết bị khác) & đặt lại mật khẩu, quản lý đa thiết bị & thu hồi tức thì trên cả WS/HTTP (`revoked_sessions`), phân quyền phòng chat (`OWNER`, `ADMIN`, `MEMBER`), chặn/báo cáo người dùng và xóa tài khoản trong ứng dụng (tuân thủ Apple App Store 5.1.1(v)/1.2 & Google Play Policy).
- **Nhắn tin Local-First & Đa thiết bị**: Chat 1-1 và chat nhóm (≤ 50 thành viên online mục tiêu MVP), sửa & thu hồi tin nhắn/tệp kèm **Revocation Tombstone (90–180 ngày)**, ảnh & tệp đính kèm nén qua **HTTP/2 Streaming I/O** tách khỏi WebSocket (≤ 25 MB/tệp, quota ≤ 100 MB/ngày/user, trần đĩa ≤ 40–50% SSD, chống Image Decompression Bomb), lưu trữ cục bộ SQLite (`WAL` + `FTS5` tiếng Việt gồm `đ/Đ ↔ d`) trong private sandbox, tìm kiếm ngoại tuyến, hàng đợi gửi ngoại tuyến, đồng bộ nhị phân *Snapshot + Delta* (`seq_id`, `SYNC_GAP_EXPIRED` chống báo động giả, `TIMELINE_EPOCH_RESET`).
- **Gọi Thoại & Video 1-1 P2P**: Báo hiệu cuộc gọi trên kênh nhị phân sẵn có, STUN + TURN fallback (UDP/TCP/TLS 443 qua L4 SNI multiplexing trên 1 IPv4), Opus (DTX + In-band FEC/RED), thích ứng chất lượng video & Audio-first Fallback.
- **Tích hợp Sâu 5 Hệ điều hành**: iOS Native Swift PushKit (*Unconditional Report-Then-Immediate-End*) → CallKit + APNs (nghiêm cấm NSE ghi chung SQLite WAL), Android 14+ Foreground Service types + `canUseFullScreenIntent()` + Telecom `ConnectionService` + FCM High-Priority, Windows, macOS và Ubuntu/Debian Linux (Wayland `xdg-activation` & action notifications).
- **Gọi Nhóm 3–16 Người (SFU) & Chia sẻ Màn hình**: SFU không giải mã (zero-transcoding trên VPS 4 GB), nâng cấp liền mạch P2P → SFU, VP9/AV1 SVC + Viewport-aware Subscription, Screen Share độ nét cao (`contentHint="detail"`) tương thích PipeWire Wayland (Ubuntu/Debian), TCC (macOS), WGC DPI (Windows) và `mediaProjection` (Android).
- **Vận hành, Bảo mật, Đóng gói 5 OS & Lộ trình Scale**: Production Readiness Day-1 siêu nhẹ, bộ cài chuẩn 5 OS, mã hóa DB cục bộ (SQLCipher) / tùy chọn E2EE nâng cao (kèm iOS NSE spool files phẳng), và kiến trúc scale ngang 100.000+ users.

### 2.2. Ngoài phạm vi (Out-of-Scope — Không triển khai trong lộ trình hiện tại)
- **Phiên bản Web Browser Client (PWA/SPA)**: Hệ thống ưu tiên hiệu năng native trên 5 OS qua Flutter + Rust Core (xem xét ở roadmap hậu GĐ4 nếu cần).
- **Hội nghị trực tuyến quy mô lớn / Livestream (> 16 người bật cam/mic đồng thời hoặc Webinar hàng nghìn người xem)** và **Ghi hình cuộc gọi phía server (Cloud Recording / MCU Transcoding)**.
- **Kết nối mạng viễn thông truyền thống (PSTN / SIP Trunking / Gọi số di động)**.
- **Các tính năng mạng xã hội / Super-App**: Bảng tin (Newsfeed/Stories), ví thanh toán, sàn mini-app, chợ bot công khai, tính năng AI tóm tắt/dịch thuật tự động.
- **Lưu trữ lịch sử tin nhắn vĩnh viễn không giới hạn trên Server**: Trái với quyết định **A2** nhằm tiết kiệm ~90% chi phí lưu trữ.

---

## 3. Kế Hoạch Lộ Trình Triển Khai Từng Giai Đoạn (Phased Delivery Roadmap)

Lộ trình áp dụng **phân tầng phần cứng trung thực** và **kiểm soát chặt phạm vi MVP** (chia nhỏ GĐ1 thành 2 mốc bàn giao `GĐ1a` → `GĐ1b`, mọi Story GĐ1 ≤ 5 SP):

```text
[GĐ 1 (VPS 2 GB): MVP Core Chat & Ops Day-1]  ──►  [GĐ 2 (VPS 2 GB): Voice & Video 1-1 P2P + 5 OS Lifecycle]
  ├─ GĐ 1a: Core 1-1 Text, Rust+SQLite, Ops Day-1      (STUN/TURN TLS 443 L4 SNI, Opus DTX/FEC,
  └─ GĐ 1b: Group RBAC, Edit/Revoke, HTTP/2 Media       iOS CallKit, Android 14 FGS/FSI, Block/Delete)
                                                                    │
                                                                    ▼
[GĐ 4 (Cluster): 5 OS Packaging, Bảo mật & Scale 100k+] ◄── [GĐ 3 (VPS 4 GB): Group SFU 3–16 & Screen Share]
  (.msi/.dmg/.deb/AppImage/.apk/.ipa, SQLCipher/E2EE,          (Zero-transcoding SFU, P2P→SFU, VP9 SVC,
   Stateless Gateways + NATS + Remote Telemetry + Geo)          Viewport-aware, PipeWire/TCC/WGC)
```

### 3.1. Giai đoạn 1 — MVP Core: Chat Siêu nhẹ, Local-First & Vận hành Day-1 *(Hạ tầng tối thiểu: 1 VPS 2 GB RAM / 2 vCPU)*
Để tránh phình phạm vi (Scope Creep) và hỗ trợ phát triển song song an toàn, GĐ1 được bàn giao qua 2 mốc tăng dần:

- **Mốc GĐ1a — Core Local-First 1-1 Chat & Production Foundation *(19 Stories — 85 SP, 100% Must-have)***:
  1. **Lõi Client `core-sdk` (Rust) + Cầu nối `flutter_rust_bridge` v2 + CI Biên dịch Chéo 5 OS**: Ngay từ GĐ1, pipeline CI tự động chạy kiểm tra biên dịch thành công (`compile check`) trên cả **5 target OS** để phát hiện sớm xung đột crate nền tảng.
  2. **Lưu trữ Cục bộ SQLite (`WAL` + `FTS5` Tiếng Việt `đ/Đ ↔ d`) Độc quyền trong Private Sandbox**: Mô hình Single-Writer + Reader Pool, tự động checkpoint `-wal` & incremental vacuum, Cold-start 0ms, tìm kiếm ngoại tuyến cực nhanh.
  3. **Giao thức Nhị phân & Đồng bộ Toàn vẹn Đa thiết bị**: Optimistic UI, Outbox `client_msg_id`, Delta Sync `seq_id` + Gap-Fill + Batching; tách bạch bảng trạng thái bền vững (`head_seq_id`, `min_retained_seq_id`, `last_read_seq_id`, `timeline_epoch`) khỏi bảng TTL; xử lý chuẩn `SYNC_GAP_EXPIRED` (không báo động giả) và `TIMELINE_EPOCH_RESET` (sau restore backup).
  4. **Định danh & Bảo mật Phiên Đa thiết bị**: Đăng nhập JWT 15 phút + Rotating Refresh Token gắn `device_id`, đổi & đặt lại mật khẩu, thu hồi phiên tức thì qua `revoked_sessions` kiểm tra **cả WebSocket lẫn HTTP REST API**, lưu khóa trong OS Keychain 5 nền tảng.
  5. **Production Readiness Day-1 Siêu nhẹ (Peak RSS ≤ 1.400 MB trên VPS 2 GB)**:
     - Argon2id giới hạn đồng thời `32 MB × tối đa 2 luồng` (= 64 MB); Rate Limit đa tầng; Zero-PII JSON Logs + Audit Log (90–180 ngày).
     - Dọn rác **TTL GC bằng Daily Partition Drop (< 50 ms)** không khóa bảng.
     - Slow-Consumer Backpressure **`64–128 KB/conn` + Global WS Send Buffer Cap ≤ 128 MB**, Circuit Breaker cho dịch vụ ngoài, **Graceful Shutdown** (`SERVER_DRAINING`).
     - Giám sát siêu nhẹ **≤ 80 MB RAM** (chỉ mở `/metrics` chuẩn OpenMetrics để scrape ngoài hoặc VictoriaMetrics `-memory.allowedBytes=64MB`; không chạy full Prometheus Server và dời Remote Client Telemetry sang GĐ3/GĐ4); `/healthz`, `/readyz`, cảnh báo Sev-1/Sev-2, CLI/`SIGHUP` nạp cấu hình đơn giản, và sao lưu có kiểm thử khôi phục hàng tuần (`timeline_epoch`).
- **Mốc GĐ1b — Chat Nhóm RBAC, Sửa/Thu hồi Tin nhắn & Tệp Đính kèm HTTP/2 Streaming *(4 Stories — 18 SP)***:
  1. **Chat Nhóm & Phân quyền Phòng (RBAC `OWNER`/`ADMIN`/`MEMBER`)**: Phân phối tin nhóm ≤ 50 thành viên online, chống IDOR.
  2. **Sửa & Thu hồi Tin nhắn / Tệp đính kèm**: Xóa sạch nội dung + tệp trên server + chỉ mục FTS5 cục bộ, lưu **Revocation Tombstone (90–180 ngày)** để thiết bị mở muộn sau TTL vẫn xóa sạch "bóng ma tin nhắn".
  3. **Ảnh & Tệp Đính kèm qua HTTP/2 Streaming I/O *(chốt chi tiết theo `OQ-03`)***: Tách hoàn toàn khỏi WebSocket, Streaming I/O `≤ 64 KB buffer`, nén & tạo thumbnail tại Client chống **Image Decompression Bomb (`> 8192 × 8192 px`)**, kiểm tra Magic Bytes + `nosniff`/`attachment`, **Hard Media Budget ≤ 40–50% SSD**, Quota **≤ 100 MB/ngày/user**, **LRU/FIFO Early Media Eviction > 75% SSD** (khuyến nghị gắn S3-compatible/R2 ngoài nếu lưu tệp lớn).
- **Tiêu chí Hoàn thành Giai đoạn 1 (Exit Criteria)**:
  - Đạt chuẩn ngân sách Client đo bằng metric chuẩn (`Private WS`/`Pss`/`phys_footprint`): Idle RAM ≤ 120 MB Desktop / ≤ 90 MB Mobile; Cold-start ≤ 800 ms / ≤ 1.000 ms; FTS5 100k tin (gồm `đ/Đ ↔ d`) ≤ 30 ms / ≤ 60 ms; 0 lỗi `SQLITE_BUSY`; CI compile-check xanh trên đủ 5 target OS.
  - Chạy ổn định trên **1 VPS 2 GB RAM / 2 vCPU** với tải mục tiêu **≤ 2.000 WS online, 100–150 msg/s**, tổng Peak RSS **≤ 1.400 MB (< 80%)**, độ trễ 1-1 P95 ≤ 150 ms, 0% mất tin đã ACK.
  - Diễn tập đạt 100%: mất mạng không trùng tin, phòng im lặng > 30 ngày không báo `SYNC_GAP_EXPIRED` giả, restore backup có `RPO > 0` tự phục hồi bằng `TIMELINE_EPOCH_RESET`, thu hồi tin nhắn xóa sạch FTS5 sau TTL, Graceful Shutdown không rớt tin `in-flight`, và thu hồi thiết bị chặn ngay cả HTTP API trong ≤ 3 giây.

### 3.2. Giai đoạn 2 — Voice & Video Call 1-1 P2P, An toàn Store & Vòng đời 5 OS *(Hạ tầng tối thiểu: 1 VPS 2 GB RAM / 2 vCPU)*
- **Mục tiêu cốt lõi**: Bổ sung gọi thoại và video 1-1 với ~80–85% lưu lượng đi thẳng P2P, vượt tường lửa doanh nghiệp qua TURN-TLS 443, tích hợp sâu vòng đời cuộc gọi 5 OS và hoàn thiện các tính năng an toàn người dùng bắt buộc cho App Store/Play Store.
- **Hạng mục bàn giao chính *(10 Stories — 62 SP)***:
  1. **An toàn Người dùng & Tuân thủ Cửa hàng Ứng dụng**: Chặn/Bỏ chặn người dùng (chặn cả chat lẫn đổ chuông), Báo cáo vi phạm (Apple Guideline 1.2) và Xóa tài khoản trong ứng dụng (Apple Guideline 5.1.1(v) & Play Policy).
  2. **Báo hiệu Cuộc gọi & Media P2P + TURN-TLS 443**: Call Signaling nhị phân (kèm multi-device ring suppression & giải quyết Glare), STUN + `coturn` (UDP/TCP 3478 & **TURN over TLS 443** qua **L4 TLS SNI/ALPN Multiplexing** trên 1 VPS 1 IPv4), chứng chỉ ephemeral HMAC (12–24h) + `max-bps`, Opus (DTX + FEC/RED, 16–32 kbps / < 2 kbps im lặng), Video thích ứng 250–900 kbps + **Audio-first Fallback** (< 150 kbps hoặc loss > 8% trong 5s) + ICE Restart khi đổi mạng.
  3. **Tích hợp Sâu Vòng đời 5 OS & Tiết kiệm Pin**:
     - **iOS**: Native Swift PushKit áp dụng quy tắc bắt buộc **"Unconditional Report-Then-Immediate-End"** → CallKit; APNs nền **tuyệt đối không để NSE chạm SQLite WAL chính** (tránh `0xdead10cc` & Jetsam 24 MB).
     - **Android 14+**: FGS types (`phoneCall`, `microphone`, `camera`), Telecom `ConnectionService`, kiểm tra **`NotificationManager.canUseFullScreenIntent()`** + FCM High-Priority TTL 30–45s.
     - **Desktop**: Windows Toast, macOS Notification Center, Linux Wayland **`xdg-activation`** + fallback thông báo có nút `Accept`/`Decline` qua `org.freedesktop.Notifications`.
     - **Pin Di động**: Adaptive Heartbeat & ngắt WebSocket nền (CI kiểm chứng 0 khung mạng/timer sau 30s nền; thực địa 24h Standby < 2% pin).
- **Tiêu chí Hoàn thành Giai đoạn 2 (Exit Criteria)**:
  - Thời gian thiết lập cuộc gọi P95 ≤ 1.5 s (P2P) / ≤ 2.0 s (TURN); vượt thành công Symmetric NAT / firewall chỉ mở cổng 443 qua L4 SNI; xác minh Audio-first Fallback mượt khi loss > 8%.
  - VPS 2 GB chạy ổn định tải GĐ2 (≤ 2.000 WS, 20–30 cuộc gọi 1-1 P2P đồng thời, Peak RSS ≤ 1.400 MB).
  - Kiểm thử máy thật: iOS đạt 0 crash PushKit/CallKit kể cả kịch bản hủy sau 300ms hoặc bắt máy trên Laptop; Android 14+ đạt 0 `SecurityException`; Ubuntu Wayland nhận & trả lời được cuộc gọi từ notification.

### 3.3. Giai đoạn 3 — Group Call 3–16 Người qua SFU & Chia sẻ Màn hình Đa Hệ Điều Hành *(Hạ tầng tối thiểu: Nâng lên 1 VPS 4 GB RAM / 2–4 vCPU)*
- **Mục tiêu cốt lõi**: Mở rộng mượt mà sang họp nhóm 3–16 người và chia sẻ màn hình sắc nét trên cả 5 OS bằng kiến trúc SFU không giải mã trên 1 VPS 4 GB RAM.
- **Hạng mục bàn giao chính *(5 Stories — 40 SP)***:
  1. **SFU Không Giải Mã (Zero-Transcoding SFU)**: Động cơ SFU gọn trong stack Rust (định hướng `mediasoup-rs` 1–2 C++ workers, không Node.js), bảo vệ bằng **Call Join Token** có chữ ký (hạn ≤ 5 phút, gắn quyền `can_publish`/`can_screen_share`), giới hạn cứng 16 người/phòng.
  2. **Nâng cấp Liền mạch P2P → SFU**: Chuyển đổi make-before-break khi mời thêm người thứ 3 (gián đoạn ≤ 1.5 giây), giữ nguyên P2P nếu người thứ 3 từ chối.
  3. **Tối ưu Băng thông & RAM Gọi Nhóm**: **VP9/AV1 SVC** (hoặc Simulcast) + **Viewport-aware Subscription** (180p cho ô nhỏ, 2–4 Active Speakers, pause video ngoài khung nhìn/khi thu nhỏ app; Upload ≤ 1.2 Mbps, Download ≤ 1.5 Mbps).
  4. **Chia sẻ Màn hình Đa Hệ Điều Hành (`contentHint="detail"`, 5–15 fps, 200–800 kbps)**: Ubuntu/Debian Wayland PipeWire `xdg-desktop-portal` + X11 fallback; macOS TCC preflight + hướng dẫn khởi động lại; Windows WGC + Per-Monitor DPI Awareness v2; Android 14+ `mediaProjection` FGS.
- **Tiêu chí Hoàn thành Giai đoạn 3 (Exit Criteria)**:
  - Phòng gọi nhóm 4–9 người + Screen Share giữ RAM Client ≤ 320 MB (Desktop) / ≤ 220 MB (Mobile), Upload ≤ 1.2 Mbps, Download ≤ 1.5 Mbps.
  - **1 VPS 4 GB RAM (2–4 vCPU)** chịu tải ổn định **≤ 5.000 WS, 150–300 msg/s, 30–50 P2P và 5–10 phòng SFU đồng thời** với tổng Peak RSS **≤ 3.000 MB (73.2% < 80%)**, CPU/core SFU ≤ 70%.
  - Xác minh thực tế chia sẻ màn hình rõ chữ trên đủ 4 nền tảng phát (Ubuntu Wayland, macOS, Windows đa DPI, Android 14+) và xem mượt trên cả 5 OS (kể cả iOS).

### 3.4. Giai đoạn 4 — Đóng Gói Chuẩn 5 Hệ Điều Hành, Bảo Mật Nâng Cao & Scale Ngang 100k+ Users *(Hạ tầng: Cụm mở rộng ngang)*
- **Mục tiêu cốt lõi**: Phát hành bộ cài chuẩn thương mại trên cả 5 OS, bổ sung mã hóa cục bộ/E2EE nâng cao và kích hoạt kiến trúc scale ngang cho 100.000+ người dùng.
- **Hạng mục bàn giao chính *(7 Stories — 53 SP)***:
  1. **Đóng gói & Phân phối Chuẩn 5 OS (Ngân sách kích thước thực tế)**:
     - **Windows**: `.msi`/`.exe` (**≤ 45 MB**), ngoại lệ Firewall, ký số mã nguồn.
     - **macOS**: single-arch `.dmg` (**≤ 45 MB**), Entitlements đầy đủ, Hardened Runtime & Apple Notarization.
     - **Ubuntu/Debian**: `.deb` (**≤ 45 MB**, khai báo đủ `Depends:`) & **`AppImage` (≤ 75 MB**, build trên glibc nền thấp Ubuntu 22.04 LTS, `RPATH=$ORIGIN/lib`, **không đóng gói cứng thư viện xung đột ABI với host PipeWire/XDG Portal**).
     - **Android / iOS**: `.apk`/`.aab` split ABI & `.ipa` (**≤ 35 MB/ABI** khi chứa đủ `libwebrtc` + `SQLCipher`), tuân thủ đầy đủ chính sách Google Play & App Store.
  2. **Bảo mật Dữ liệu Nâng cao & Lịch sử Vượt TTL**:
     - Mã hóa toàn bộ SQLite cục bộ (SQLCipher, kèm bước encrypt-in-place migration an toàn cho dữ liệu từ GĐ1–GĐ3).
     - Đồng bộ lịch sử vượt cửa sổ TTL 7–30 ngày giữa các thiết bị (LAN/P2P mã hóa qua QR hoặc sao lưu cục bộ mã hóa).
     - Tùy chọn E2EE toàn phần (mô hình Signal Protocol + SFrame cho SFU); trên iOS, NSE giải mã E2EE chỉ ghi ra **append-only encrypted spool files** phẳng trong App Group để duy nhất Main App hợp nhất vào SQLite chính.
  3. **Mở rộng Ngang lên 100.000+ Người dùng & Remote Telemetry**:
     - Cụm **Stateless Gateway Nodes** + **Message Broker** (NATS JetStream / Redis Streams) + **Request Coalescing** + kích hoạt **Pipeline thu thập Client Telemetry từ xa** (dời khỏi GĐ1 để giữ VPS 2 GB gọn nhẹ).
     - Phân mảnh tầng lưu trữ (Sharding/Replicas hoặc ScyllaDB, WAL archiving RPO ≤ 15 phút, Availability ≥ 99.9%), Media Blob 100% trên S3/R2 có Lifecycle TTL, cụm **SFU & TURN đa vùng (Geo-routing)**, **QUIC/WebTransport** & **Smart Heartbeat**.
- **Tiêu chí Hoàn thành Giai đoạn 4 (Exit Criteria)**:
  - Cài đặt sạch và vượt qua E2E smoke test trên đủ 5 OS mục tiêu với kích thước bộ cài đạt trần mới; vượt kiểm duyệt chính sách Store.
  - Kiểm thử tải cụm đạt ≥ 20.000–30.000 kết nối đồng thời (≥ 100.000 người dùng hoạt động), Availability ≥ 99.9%, Delivery P95 ≤ 200 ms.

---

## 4. Các Bên Liên Quan & Cơ Chế Cổng Duyệt (Governance Gates)

| Cổng Duyệt | Nội dung Trình duyệt | Người phê duyệt |
| :--- | :--- | :--- |
| **Gate 1** *(Hiện tại)* | Nghiên cứu hệ thống tham chiếu, Yêu cầu Production, Vision, Project Charter (Phased Roadmap), Personas & Product Backlog *(đã qua phản biện `agile-critic`)*. | Chủ sở hữu Sản phẩm (Người dùng) |
| **Gate 2** | Tech Stack chi tiết (ADRs), Kiến trúc Hệ thống, API/Binary Protocol Contracts, Lược đồ CSDL & Kế hoạch Sprint cho Giai đoạn 1. | Chủ sở hữu Sản phẩm (Người dùng) |
| **Gate 3** | Mã nguồn hoàn chỉnh theo từng Giai đoạn, Báo cáo Kiểm thử Chức năng + Tải + Bảo mật + Tài nguyên 5 OS và Checklist Go-Live. | Chủ sở hữu Sản phẩm (Người dùng) |

---

## 5. Giả Định Cốt Lõi (Key Assumptions)

- **`ASM-01` (Hạ tầng VPS Phân tầng & Mạng 1 IPv4)**:
  - GĐ1–GĐ2 vận hành trên tối thiểu **1 VPS Linux 2 vCPU / 2 GB RAM** (Peak RSS ≤ 1.400 MB); từ GĐ3 khi bật SFU nâng lên tối thiểu **1 VPS 2–4 vCPU / 4 GB RAM** (Peak RSS ≤ 3.000 MB).
  - Nếu 1 VPS chỉ có **1 địa chỉ IPv4 công cộng**, Reverse Proxy bắt buộc áp dụng **L4 TLS SNI/ALPN Multiplexing trên cổng `TCP 443`** để tách `chat.<domain>` (HTTPS/WSS/HTTP2) và `turn.<domain>` (`coturn` TURN-TLS), hoặc hạ tầng cấp 2 IPv4 công cộng riêng biệt.
- **`ASM-02` (Tài khoản Nhà phát triển & Dịch vụ Push)**: Ở GĐ2 và GĐ4, chủ dự án cung cấp tài khoản Apple Developer (APNs/PushKit/Notarization) và Firebase/Google Play (FCM/AAB), cùng chứng chỉ ký số Windows/macOS khi phát hành rộng rãi.
- **`ASM-03` (Cấu hình Cửa sổ TTL & Đĩa Media)**: Thời hạn lưu đệm tin nhắn trên máy chủ cấu hình động trong biên **7–30 ngày** (mặc định đề xuất **14 ngày**). Nếu lưu Media trên đĩa cục bộ VPS, tổng dung lượng Media bị khóa cứng ≤ 40–50% SSD kèm Early Eviction khi đĩa > 75%; khuyến nghị gắn S3-compatible/R2 ngoài nếu lưu lượng tệp cao.
- **`ASM-04` (Giới hạn Nhóm Chat ở MVP)**: GĐ1 tối ưu cho hội thoại 1-1 và nhóm làm việc vừa (≤ 50 thành viên online đồng thời, tối đa 200 thành viên/phòng); nhóm hàng nghìn người thuộc phạm vi mở rộng ở GĐ4.
- **`ASM-05` (Phiên bản Hệ điều hành Tối thiểu Hỗ trợ)**: Windows 10 (1903+) / 11 (x64); macOS 12+ (arm64/x64); Ubuntu 22.04 LTS / Debian 12+ (x64); Android 10+ (API 29+, ưu tiên chuẩn Android 14/15); iOS 15+.
- **`ASM-06` (Lộ trình Mã hóa GĐ1 vs. GĐ4)**: GĐ1–GĐ3 dùng TLS 1.3 + DTLS-SRTP + OS Keychain; SQLCipher (kèm encrypt-in-place migration) và E2EE Signal/SFrame kích hoạt ở GĐ4.

---

## 6. Rủi Ro Cấp Sản Phẩm & Biện Pháp Giảm Thiểu (Risks & Mitigations)

| Mã | Rủi ro | Mức độ | Biện pháp giảm thiểu ngay từ Thiết kế & Backlog |
| :--- | :--- | :---: | :--- |
| **`RSK-01`** | **Xung đột khóa SQLite (`SQLITE_BUSY`), phình `-wal` & Crash iOS `0xdead10cc`** nếu chia sẻ WAL xuyên tiến trình. | **Cao** | Rust Core Single-Writer + Reader Pool độc quyền trong private sandbox; **cấm tuyệt đối iOS NSE ghi chung App Group SQLite WAL** (GĐ4 dùng append-only spool files); chuẩn hóa tiếng Việt `đ/Đ ↔ d` trong FTS5 (`NFR-01`, `US-008`, `US-015`, `US-021`, `US-033`). |
| **`RSK-02`** | **OOM Killer & Đầy 100% Ổ cứng SSD trên VPS 2 GB** do buffer WS, Argon2id, full Prometheus hoặc upload file 25 MB. | **Cao** | Phân tầng VPS 2 GB (không SFU) vs 4 GB (có SFU); Slow-Consumer `64–128 KB/conn` + Global Cap; Argon2id `32 MB × 2 luồng`; HTTP/2 Streaming `≤ 64 KB` + Hard Media Budget ≤ 40–50% SSD + Early Eviction > 75% + chống Image Bomb (`> 8192×8192 px`); chỉ mở `/metrics` siêu nhẹ (`US-012`, `US-034`, `US-038`..`US-041`). |
| **`RSK-03`** | **Đứt gãy đồng bộ `seq_id` khi xóa phân vùng TTL, Restore Backup (`RPO > 0`) hoặc sót tin đã thu hồi**. | **Cao** | Tách bảng trạng thái bền vững (`head_seq_id`, `min_retained_seq_id`, `last_read_seq_id`, `timeline_epoch`) khỏi bảng TTL; khóa điều kiện `SYNC_GAP_EXPIRED`; cơ chế `TIMELINE_EPOCH_RESET` sau restore; bảng Revocation Tombstone 90–180 ngày (`US-011`, `US-013`, `US-014`, `US-038`, `US-042`). |
| **`RSK-04`** | **iOS khóa quyền VoIP Push, Android 14+ thiếu quyền FGS/FSI, hoặc bị App Store/Play Store từ chối duyệt**. | **Cao** | Quy tắc Swift PushKit *"Unconditional Report-Then-Immediate-End"*; Android 14+ FGS + `canUseFullScreenIntent()`; tích hợp bắt buộc Chặn/Báo cáo người dùng & Xóa tài khoản trong app (`US-006`, `US-021`, `US-022`, `US-031`). |
| **`RSK-05`** | **Lỗi Chia sẻ Màn hình / Thông báo trên Ubuntu Wayland, macOS TCC hoặc xung đột cổng `TCP 443` trên 1 VPS 1 IPv4**. | **Cao** | Wayland PipeWire `xdg-desktop-portal` + `xdg-activation`/action notifications + AppImage không bundle cứng thư viện xung đột host; macOS TCC preflight; L4 TLS SNI multiplexing cổng 443 (`US-018`, `US-023`, `US-028`..`US-030`). |
| **`RSK-06`** | **Chi phí băng thông TURN bị lạm dụng hoặc cửa sổ mù 15 phút sau khi thu hồi thiết bị**. | **Trung bình** | TURN ephemeral HMAC (12–24h) + `max-bps` + chặn relay RFC1918 + cảnh báo TURN Ratio > 30%; bảng `revoked_sessions` (TTL 15m) kiểm tra trên **cả WS lẫn mọi HTTP API** (`US-002`, `US-037`). |
| **`RSK-07`** | **Trượt tiến độ GĐ1 (Scope Creep) & chậm phát hiện lỗi biên dịch chéo 5 OS**. | **Trung bình** | Tách GĐ1 thành `GĐ1a` (Core Text MVP + Ops, 85 SP) và `GĐ1b` (Group/Edit-Revoke/Media, 18 SP), mọi story GĐ1 ≤ 5 SP; dời Remote Client Telemetry sang GĐ3/GĐ4; bật CI cross-compile 5 OS ngay từ GĐ1 (`US-007`). |

---

## 7. Các Câu Hỏi Mở & Đánh Đổi Chiến Lược Cần Chốt Tại Gate 1 (Open Questions)

Để Chặng 2 (Thiết kế Kiến trúc & Kế hoạch Sprint) chốt dứt điểm không lệch kỳ vọng, kính đề nghị người dùng xác nhận 6 quyết định sau tại **Gate 1**:

1. **`OQ-01` (Phương thức Đăng ký / Đăng nhập & Đặt lại Mật khẩu ở GĐ1)**: Khởi đầu bằng **Username/Email + Mật khẩu** (hỗ trợ đặt lại mật khẩu qua Email hoặc Admin CLI reset, không phụ thuộc nhà cung cấp SMS trả phí) hay bắt buộc có **OTP Số điện thoại (SMS)** ngay từ GĐ1? *(Khuyến nghị PO: Username/Email + Mật khẩu cho GĐ1; mở rộng OTP/OAuth về sau)*.
2. **`OQ-02` (Thời hạn TTL Mặc định trên Server)**: Trong khoảng **7–30 ngày** (Quyết định A2), giá trị mặc định cho GĐ1 là **14 ngày** hay **30 ngày**? *(Khuyến nghị PO: Mặc định **14 ngày**, chỉnh động 7–30 ngày qua `SIGHUP`/CLI để bảo vệ ổ đĩa VPS nhỏ)*.
3. **`OQ-03` (Lưu trữ Media Đính kèm ở GĐ1 — Đánh đổi Chi phí vs. Độc lập 1 VPS)**: Ở GĐ1b (Ảnh/Tệp ≤ 25 MB qua HTTP/2 Streaming), người dùng muốn:
   - *(Phương án A — Độc lập 1 VPS)*: Lưu trực tiếp trên đĩa cục bộ VPS kèm trần cứng ≤ 40–50% SSD, quota 100 MB/ngày và Early Eviction > 75% đĩa; hay
   - *(Phương án B — Khuyến nghị nếu hay gửi tệp nặng)*: Gắn sẵn **Object Storage tương thích S3** (như Cloudflare R2 / MinIO ngoài) qua Presigned URL để giải phóng hoàn toàn áp lực ổ đĩa & backup của VPS 2 GB; hay
   - *(Phương án C)*: Giữ GĐ1 hoàn toàn **Text-only (chỉ GĐ1a)** và đưa Media sang GĐ2?
4. **`OQ-04` (Mô hình Định danh Mở vs. Tổ chức Nội bộ)**: Mở tìm kiếm & kết bạn qua **Username/Mã mời** (giống Telegram/Signal, yêu cầu chống spam/chặn người dùng chặt) hay **Nội bộ tổ chức đóng do Admin cấp tài khoản** (giống Slack/Mattermost self-hosted)? *(Khuyến nghị PO: Hỗ trợ Username/Mã mời kèm cờ cấu hình tắt tự đăng ký cho chế độ self-host đóng)*.
5. **`OQ-05` (Thứ tự Nghiệm thu Thực địa 5 OS ở GĐ1)**: Pipeline CI sẽ kiểm tra biên dịch chéo (`compile check`) cho `core-sdk` trên **đủ cả 5 OS ngay từ GĐ1**, còn thiết bị thật chạy nghiệm thu UI/E2E đầu tiên ở GĐ1 người dùng muốn ưu tiên cặp nào trước? *(Khuyến nghị PO: **Windows/Ubuntu Desktop + Android** ở GĐ1; mở rộng kiểm thử máy thật **macOS + iOS CallKit** từ GĐ2)*.
6. **`OQ-06` (Thời điểm Bật Mã hóa DB Cục bộ SQLCipher & E2EE — Đánh đổi Tốc độ MVP vs. Di trú DB)**: Đồng thuận giữ **TLS 1.3 + DTLS-SRTP + OS Keychain** ở GĐ1–GĐ3 và bật **SQLCipher (kèm bước encrypt-in-place migration) + E2EE Signal/SFrame** ở GĐ4, hay yêu cầu bật **SQLCipher** ngay từ GĐ1? *(Khuyến nghị PO: Giữ lộ trình GĐ4 để tăng tốc độ ra MVP GĐ1 và giảm độ phức tạp build FTS5 đa OS ban đầu)*.

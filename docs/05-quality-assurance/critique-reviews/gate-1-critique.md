# Báo Cáo Phản Biện Độc Lập & Kiểm Chứng Trước Cổng Duyệt 1 (`gate-1-critique.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Chặng kiểm định**: Chặng 1 — Discovery, Phased Roadmap & Product Backlog (Tái thẩm định sau Vòng sửa 1)
- **Vai trò thực hiện**: `agile-critic` (Independent Principal Reviewer & Red-Team Devil's Advocate)
- **Cập nhật lần cuối**: 2026-11-21
- **Phạm vi tài liệu đã kiểm chứng (Bản cập nhật Vòng 1)**:
  1. `docs/04-sprint-management/agile-state.md` (Quyết định nền tảng `A1`–`A4`)
  2. `docs/01-discovery/reference-systems-benchmark.md` (`agile-researcher` — Vòng 1)
  3. `docs/01-discovery/production-readiness-requirements.md` (`agile-researcher` — Vòng 1)
  4. `docs/01-discovery/vision-statement.md` (`agile-po-ba` — Vòng 1)
  5. `docs/01-discovery/project-charter.md` (`agile-po-ba` — Vòng 1)
  6. `docs/02-product-planning/user-personas.md` (`agile-po-ba` — Vòng 1)
  7. `docs/02-product-planning/product-backlog.md` (`agile-po-ba` — Vòng 1: 9 Epics, 45 Stories, 258 SP)

---

## 1. Phán Quyết Cuối Cùng Tại Gate 1 (Final Verdict)

> ### ✅ PHÁN QUYẾT: **`[APPROVED FOR GATE]`**
> *(Toàn bộ **11/11 phát hiện** ở Vòng phản biện đầu tiên — gồm **3/3 🔴 `Blocker`**, **4/4 🟠 `High Risk`** và **4/4 🟡 `Medium`** — đã được `agile-researcher` và `agile-po-ba` khắc phục triệt để, đồng bộ nhất quán 100% số liệu/hợp đồng trên cả 6 tài liệu và không phát sinh mâu thuẫn mới. Đủ điều kiện trình Người dùng phê duyệt **Gate 1** kèm mục **⚖️ `Strategic Trade-offs`** tại Mục 4).*

### Tổng hợp Kết quả Kiểm toán Qua 2 Vòng

| Phân loại | Phát hiện Vòng đầu | Đã đóng đạt chuẩn | Tồn đọng | Kết luận Kiểm toán |
| :--- | :---: | :---: | :---: | :--- |
| 🔴 **Blocker** | 3 (`BLK-01`..`BLK-03`) | **3 / 3** | **0** | Đã xử lý tận gốc nguy cơ OOM/đầy đĩa VPS 2 GB, crash `0xdead10cc` trên iOS và đứt gãy `seq_id` sau xóa TTL / khôi phục backup. |
| 🟠 **High Risk** | 4 (`HRK-01`..`HRK-04`) | **4 / 4** | **0** | Đã bổ sung đủ nghiệp vụ sống còn & điều kiện duyệt Store, khóa chặt chính sách 5 OS, tách HTTP/2 Streaming chống Image Bomb và chia nhỏ GĐ1 (`GĐ1a`/`GĐ1b`, mọi story ≤ 5 SP). |
| 🟡 **Medium** | 4 (`MED-01`..`MED-04`) | **4 / 4** | **0** | Đã bổ sung L4 TLS SNI cổng 443, chuẩn hóa metric RAM & tiếng Việt `đ/Đ ↔ d`, đóng cửa sổ mù 15 phút JWT trên HTTP và bật CI cross-compile 5 OS từ GĐ1. |

---

## 2. Bảng Kiểm Chứng Chi Tiết Từng Phát Hiện (Verification Matrix)

### 2.1. Nhóm 🔴 `Blocker` (Đã đóng 3/3)

| Mã | Lỗ hổng Gốc (Vòng 1) | Bằng chứng Khắc phục Thực tế Đã Kiểm chứng | Trạng thái |
| :--- | :--- | :--- | :---: |
| **`BLK-01`** | **Vỡ ngân sách RAM & ổ đĩa trên VPS 2 GB; mâu thuẫn cấu hình SFU giữa các tài liệu.** | - **Phân tầng phần cứng trung thực theo Peak RSS** xuyên suốt 6 tài liệu (`production-readiness` §2.2, `vision` §3/§5, `charter` §1/§3.1–3.3/`ASM-01`, `US-040`):<br>  • **VPS 2 GB RAM / 2 vCPU (GĐ1–GĐ2, không SFU, ≤ 2.000 WS)**: OS+Proxy `300 MB` + Rust `420 MB` + Postgres `450 MB` (`max_connections=20–25`) + `coturn` `150 MB` + `/metrics` `80 MB` = **Peak RSS ≤ 1.400 MB (68.4% < 80%, đệm 648 MB)**.<br>  • **VPS 4 GB RAM / 2–4 vCPU (GĐ3, bật SFU 5–10 phòng, ≤ 5.000 WS)**: **Peak RSS ≤ 3.000 MB (73.2% < 80%, đệm 1.096 MB)**.<br>- Khóa cứng Slow-Consumer **`64–128 KB/conn` + Global WS Send Buffer Cap (`≤ 128 MB` / `≤ 256 MB`)** (`US-039`), Argon2id **`32 MB × 2 luồng` (= 64 MB)** (`US-034`), bỏ chạy full Prometheus Server trên VPS 2 GB (`US-041`).<br>- Bổ sung **Hard Media Storage Budget ≤ 40–50% SSD**, Quota **≤ 100 MB/ngày/user** và **LRU/FIFO Early Eviction > 75% SSD** (`US-012`, `US-035`, `US-038`). | ✅ **VERIFIED & CLOSED** |
| **`BLK-02`** | **iOS Notification Service Extension (NSE) ghi chung App Group SQLite WAL gây crash `0xdead10cc` & vượt trần Jetsam 24 MB.** | - Nghiêm cấm tuyệt đối Main App và iOS NSE mở ghi chung file SQLite WAL xuyên tiến trình (`reference-systems-benchmark` §3.2 & §6.1, `production-readiness` `NFR-01`, `US-008`, `US-021`, `US-031`).<br>- Chốt kiến trúc chuẩn: **Main App giữ độc quyền SQLite trong private sandbox**; GĐ1–GĐ3 dùng APNs Alert chuẩn (hoặc NSE `< 24 MB` không chạm SQLite chính); GĐ4 khi bật E2EE (`US-033`), NSE chỉ giải mã ghi vào **append-only encrypted spool files** phẳng trong App Group để duy nhất Main App Single-Writer hợp nhất. | ✅ **VERIFIED & CLOSED** |
| **`BLK-03`** | **Báo động giả `SYNC_GAP_EXPIRED`, mất trạng thái đã xem khi `DROP PARTITION`, và tê liệt đồng bộ sau khi Restore Backup (`RPO ≤ 24h`).** | - Tách bạch **Bảng Trạng thái Bền vững** (`conversations (head_seq_id, min_retained_seq_id, timeline_epoch)`, `conversation_members (last_read_seq_id, role)` — không bị TTL xóa và được backup hàng ngày) khỏi **Bảng Tin nhắn Phân vùng theo Ngày (TTL)** (`production-readiness` §3.1/§3.4, `US-013`, `US-038`).<br>- Khóa điều kiện `SYNC_GAP_EXPIRED` (`US-014` AC#1–2): chỉ kích hoạt khi đồng thời **`local_last_seq < head_seq_id` VÀ `local_last_seq + 1 < min_retained_seq_id`**; phòng im lặng > 30 ngày trả `UP_TO_DATE` (0 báo động giả).<br>- Bổ sung **`timeline_epoch` & `TIMELINE_EPOCH_RESET`** (`US-014` AC#3, `US-042` AC#2): khi restore backup có `RPO > 0` làm `local_last_seq > server_head_seq`, Server tăng `timeline_epoch + 1` để Client đóng nhánh cũ an toàn và đồng bộ tiếp theo epoch mới. | ✅ **VERIFIED & CLOSED** |

### 2.2. Nhóm 🟠 `High Risk` (Đã đóng 4/4)

| Mã | Rủi ro Gốc (Vòng 1) | Bằng chứng Khắc phục Thực tế Đã Kiểm chứng | Trạng thái |
| :--- | :--- | :--- | :---: |
| **`HRK-01`** | **Thiếu Đổi/Quên mật khẩu, Sửa/Thu hồi tin nhắn, và thiếu Chặn/Xóa tài khoản bắt buộc trên App Store & Google Play.** | - Thêm **`US-003` (3 SP, GĐ1a)**: Đổi mật khẩu (tự thu hồi toàn bộ phiên thiết bị khác qua `revoked_sessions`) + Đặt lại mật khẩu (qua Email token ngắn hạn hoặc Admin CLI cho self-host).<br>- Thêm **`US-011` (5 SP, GĐ1b)**: Sửa & Thu hồi tin nhắn/tệp cho mọi người kèm bảng **Revocation Tombstone lưu 90–180 ngày** xóa sạch cả nội dung, blob media lẫn chỉ mục **FTS5** ngay cả khi thiết bị phụ mở muộn sau TTL.<br>- Thêm **`US-006` (5 SP, GĐ2)**: Chặn/Bỏ chặn người dùng (chặn cả chat & chuông gọi), Báo cáo vi phạm (*Apple Guideline 1.2*) và Xóa tài khoản trong ứng dụng (*Apple Guideline 5.1.1(v) & Google Play Policy*). | ✅ **VERIFIED & CLOSED** |
| **`HRK-02`** | **Bẫy chính sách iOS PushKit Race, Android 14+ FSI, Ubuntu Wayland Focus/AppImage ABI và trần kích thước bộ cài phi vật lý.** | - **`US-021` AC#2**: Khóa quy tắc Native Swift **"Unconditional Report-Then-Immediate-End"** (100% gói PushKit tới phải gọi `reportNewIncomingCall` rồi mới `reportCallEnded`, kể cả khi hủy sau 300ms hoặc đã nghe ở máy khác).<br>- **`US-022` AC#2 & AC#4**: Bổ sung kiểm tra `NotificationManager.canUseFullScreenIntent()` và điều hướng mở `ACTION_MANAGE_APP_USE_FULL_SCREEN_INTENT` trên Android 14+.<br>- **`US-023` AC#2**: Trên Ubuntu/Debian Wayland, đính kèm nút `Accept`/`Decline` trực tiếp trên thông báo hệ thống (`org.freedesktop.Notifications`) và truyền `xdg-activation` token khi mở cửa sổ.<br>- **`US-030`, `US-031`, `production-readiness` §2.1**: Hiệu chỉnh kích thước bộ cài thực tế (`≤ 20 MB` Mobile GĐ1 / `≤ 35 MB` Mobile GĐ2–4 per-ABI; `≤ 45 MB` `.msi`/`.deb`/single-arch `.dmg`; `≤ 75 MB` `AppImage` không bundle cứng thư viện xung đột ABI với host PipeWire/XDG Portal). | ✅ **VERIFIED & CLOSED** |
| **`HRK-03`** | **Lỗ hổng truyền tải tệp 25 MB qua WSS & nguy cơ tấn công Image Decompression Bomb / XSS.** | - **`US-012` & `production-readiness` §4.3**: Tách tải lên/tải xuống tệp 25 MB qua **HTTP/2 Streaming I/O riêng biệt** khỏi WebSocket (`≤ 64 KB buffer/stream` trên Server); Client nén/sinh thumbnail và **từ chối giải mã mọi ảnh `> 8192 × 8192 px`** trước khi cấp phát bitmap; Server kiểm tra **Magic Bytes** thực tế và ép trả `X-Content-Type-Options: nosniff` + `Content-Disposition: attachment`. | ✅ **VERIFIED & CLOSED** |
| **`HRK-04`** | **Scope Creep GĐ1 (100 SP) & các story 8 SP quá lớn (`US-005`, `US-006` cũ) cộng thêm Remote Client Telemetry.** | - Tách các story 8 SP cũ ở GĐ1 thành `US-007` (5 SP), `US-008` (5 SP), `US-009` (5 SP), `US-010` (3 SP) — **100% Stories GĐ1 hiện đều ≤ 5 SP**.<br>- Chia GĐ1 thành 2 mốc kiểm soát rủi ro rõ rệt: **`GĐ1a`** (Core 1-1 Text & Ops Day-1: 19 Stories / 85 SP) và **`GĐ1b`** (Group RBAC, Edit/Revoke & HTTP/2 Media: 4 Stories / 18 SP).<br>- Dời *Remote Client Telemetry Ingestion* sang GĐ4 (`US-043`) và đơn giản hóa reload cấu hình qua `SIGHUP`/CLI (`US-042`). | ✅ **VERIFIED & CLOSED** |

### 2.3. Nhóm 🟡 `Medium` (Đã đóng 4/4)

| Mã | Điểm Cần Làm Rõ (Vòng 1) | Bằng chứng Khắc phục Thực tế Đã Kiểm chứng | Trạng thái |
| :--- | :--- | :--- | :---: |
| **`MED-01`** | Xung đột cổng `TCP 443` trên 1 VPS 1 IPv4 giữa HTTPS/WSS và `coturn` TURN-TLS. | Đã đặc tả bắt buộc **L4 TLS SNI/ALPN Multiplexing trên cổng `TCP 443`** (`chat.<domain>` vs `turn.<domain>`) trong `production-readiness` §2.2, `ASM-01`, `US-018` và `US-037`. | ✅ **VERIFIED & CLOSED** |
| **`MED-02`** | Thiếu chuẩn metric đo RAM Client, lỗi chữ `đ/Đ` trong FTS5 không dấu và bài đo pin 24h trên CI. | Đã chuẩn hóa `PSS` (Android), `phys_footprint` (iOS/macOS), `Private Working Set` (Windows), `Pss smaps_rollup` (Linux) (`US-040`); chuẩn hóa ánh xạ `đ/Đ ↔ d` trong `US-015` AC#2; tách CI proxy test (0 mạng/timer sau 30s nền) và thực địa 24h `< 2%` trong `US-024` AC#2. | ✅ **VERIFIED & CLOSED** |
| **`MED-03`** | Cửa sổ mù 15 phút của Access Token trên HTTP API sau khi thu hồi phiên. | Đã khóa chặt bảng `revoked_sessions` (RAM, TTL 15 phút) kiểm tra trên **cả kết nối WebSocket lẫn mọi HTTP REST API** trong `production-readiness` §4.1, `US-002` AC#1, `US-012` AC#1 và `US-042` AC#1. | ✅ **VERIFIED & CLOSED** |
| **`MED-04`** | Rủi ro phát hiện muộn lỗi biên dịch chéo 5 OS nếu chờ đến GĐ4. | Đã đưa **CI Cross-Compile Check trên đủ 5 target OS ngay từ GĐ1a** vào `US-007` AC#2 và `project-charter.md` (§3.1 & `OQ-05`). | ✅ **VERIFIED & CLOSED** |

---

## 3. Kiểm Toán Chéo Số Liệu & Tính Nhất Quán Toàn Hệ Thống

Tôi đã kiểm tra lại toàn bộ phép cộng toán học và tham chiếu chéo giữa `product-backlog.md`, `project-charter.md`, `vision-statement.md`, `user-personas.md` và `production-readiness-requirements.md`:
- **Tổng số Epics & Stories**: `9 Epics` — `45 INVEST User Stories` (`US-001`..`US-045` liên tục, không khuyết mã, không trùng lặp).
- **Tổng Story Points**: `24 (EP-01) + 48 (EP-02) + 26 (EP-03) + 26 (EP-04) + 40 (EP-05) + 29 (EP-06) + 18 (EP-07) + 23 (EP-08) + 24 (EP-09) = 258 SP` — khớp chính xác 100% với phân bổ theo giai đoạn: `85 SP (GĐ1a, 19 stories) + 18 SP (GĐ1b, 4 stories) + 62 SP (GĐ2, 10 stories) + 40 SP (GĐ3, 5 stories) + 53 SP (GĐ4, 7 stories) = 258 SP`.
- **Chuẩn kích thước INVEST**: 100% Stories toàn dự án `≤ 8 SP`; 100% Stories Giai đoạn 1 (`GĐ1a` & `GĐ1b`) `≤ 5 SP`.
- **Truy vết NFR**: 100% yêu cầu `NFR-01`..`NFR-05` và các ngưỡng SLO định lượng đều có mặt trong Acceptance Criteria (`Given / When / Then`) kiểm thử được.

---

## 4. ⚖️ Các Đánh Đổi Chiến Lược Khách Quan Trình Người Dùng Tại Gate 1 (`Strategic Trade-offs`)

Theo đúng quy chuẩn phê duyệt Cổng 1, dưới đây là **5 đánh đổi chiến lược khách quan** (gắn trực tiếp với các câu hỏi mở `OQ-01`..`OQ-06` trong `project-charter.md`) để Coordinator / Scrum Master trình bày minh bạch cho Người dùng ra quyết định cuối cùng trước khi sang Chặng 2:

### ⚖️ Trade-off 1: Lưu Media Đính kèm Cục bộ trên 1 VPS vs. Tách S3-Compatible/R2 Ngoài vs. GĐ1 Thuần Text (`OQ-02`, `OQ-03`)
- **Lựa chọn A (Lưu trực tiếp trên SSD của VPS 2 GB — Độc lập 100% trên 1 máy chủ)**: Không cần cấu hình thêm tài khoản lưu trữ đám mây bên ngoài; tuy nhiên trên VPS 20–80 GB SSD, hệ thống buộc phải áp dụng trần đĩa Media `≤ 40–50% SSD` và cơ chế **Early Eviction (> 75% SSD)** — nghĩa là nếu người dùng gửi nhiều file nặng, một số file cũ có thể bị thu hồi sớm hơn mốc TTL 14 ngày để bảo vệ PostgreSQL.
- **Lựa chọn B (Gắn Object Storage S3-compatible như Cloudflare R2 / MinIO ngoài ngay từ GĐ1b)**: Phức tạp hơn một bước cấu hình biến môi trường S3 + Presigned URL, nhưng giải phóng gần như 100% áp lực ổ đĩa, băng thông I/O và thời gian backup cho VPS 2 GB với chi phí lưu trữ R2/S3 cực thấp (~vài USD/tháng khi có Lifecycle TTL 14 ngày).
- **Lựa chọn C (Chỉ bàn giao `GĐ1a` Text-only trước, lùi Media `GĐ1b` sang sau)**: Rút ngắn thời gian ra mắt bản chạy thử đầu tiên nhanh nhất (-18 SP), đổi lại bản đầu chưa gửi được ảnh chụp màn hình.

### ⚖️ Trade-off 2: Khởi đầu bằng VPS 2 GB (GĐ1–GĐ2) rồi Nâng lên 4 GB ở GĐ3 vs. Cấp sẵn VPS 4 GB Ngay Từ Đầu (`A1`, `ASM-01`)
- **Phân tầng 2 GB → 4 GB**: Tiết kiệm ~40–50% chi phí thuê hạ tầng hàng tháng trong suốt giai đoạn Chat & Gọi 1-1 P2P (≤ 2.000 WS online); đổi lại cần 1 thao tác nâng cấp gói VPS lên 4 GB RAM (gián đoạn bảo trì vài phút) trước khi kích hoạt GĐ3 SFU gọi nhóm.
- **Cấp sẵn VPS 4 GB ngay từ GĐ1**: Chi phí cao hơn vài USD/tháng ở giai đoạn đầu nhưng tăng gấp đôi khoảng đệm OS Page Cache cho PostgreSQL và không cần resize máy chủ khi lên GĐ3.

### ⚖️ Trade-off 3: Lộ trình Bật SQLCipher & E2EE ở GĐ4 vs. Bật SQLCipher Ngay Từ GĐ1 (`OQ-06`, `ASM-06`)
- **Bật ở GĐ4 (Khuyến nghị hiện tại của Backlog)**: Giảm mạnh rủi ro biên dịch chéo thư viện C (`libcrypto`/SQLCipher + FTS5) trên 5 hệ điều hành ở GĐ1, giúp gỡ lỗi đồng bộ/truy vấn SQLite nhanh hơn; đánh đổi là ở GĐ4 bắt buộc phải thực thi bước di trú mã hóa tại chỗ (`encrypt-in-place migration` trong `US-032`) cho dữ liệu cục bộ đã sinh ra từ GĐ1–GĐ3.
- **Bật SQLCipher ngay từ GĐ1**: Không bao giờ cần chạy migration mã hóa DB về sau và bảo vệ dữ liệu trên đĩa máy tính ngay từ ngày đầu (trường hợp laptop chưa bật BitLocker/FileVault/LUKS), nhưng làm tăng độ phức tạp toolchain build 5 OS và nhỉnh nhẹ kích thước binary ở ngay Sprint 1.

### ⚖️ Trade-off 4: Mô hình Không gian Mở (Username công khai) vs. Nội bộ Tổ chức Đóng & Vị trí `US-006` (`OQ-01`, `OQ-04`)
- **Nếu vận hành Nội bộ Tổ chức / Nhóm Đóng**: Để `US-006` (Chặn/Báo cáo người dùng & Xóa tài khoản) ở **GĐ2** (trước khi nộp lên App Store / Google Play) là hoàn toàn hợp lý vì GĐ1 đã có công cụ Admin `kick_user` (`US-042`).
- **Nếu mở Đăng ký Công khai trên Internet ngay từ GĐ1**: Người dùng lạ có thể tìm thấy nhau qua Username ngay ở GĐ1; khi đó tại Chặng 2 nên cân nhắc kéo riêng phần *Block/Unblock User* của `US-006` về `GĐ1b` và bật xác thực Email/chống bot khi đăng ký (`OQ-01`).

### ⚖️ Trade-off 5: Thứ tự Cặp Hệ điều hành Nghiệm thu Thiết bị Thật ở GĐ1 (`OQ-05`)
- Dù CI đã kiểm tra biên dịch chéo (`compile check`) cho `core-sdk` đủ cả 5 OS ngay từ GĐ1a (`US-007`), việc khóa trước **2–3 nền tảng chạy kiểm thử UI/E2E chính ở GĐ1** (ví dụ: **Windows + Ubuntu Desktop + Android**) giúp đội ngũ hội tụ chất lượng nhanh mà chưa bị chặn bởi thủ tục xét duyệt tài khoản Apple Developer — sau đó mở rộng nghiệm thu máy thật sang **macOS + iOS CallKit** ở GĐ2.

---

## 5. Lưu Ý Kỹ Thuật Chuyển Tiếp Sớm Cho Chặng 2 (`Architecture & Tech Stack Guardrails`)

Các điểm sau thuộc phạm vi thiết kế chi tiết ở **Chặng 2** (không phải lỗi của Backlog Chặng 1), được ghi chú sẵn để `agile-tech-lead` và `agile-architect` lưu tâm khi thiết kế Schema & Wire Protocol trước Gate 2:
1. **Gộp con trỏ đồng bộ khi người dùng tham gia nhiều phòng (`US-013`)**: Khi thiết kế khung nhị phân kết nối lại ở Chặng 2, tránh bắt Client gửi lẻ tẻ 200 yêu cầu cho 200 phòng; nên dùng 1 khung tóm tắt watermark gọn (hoặc đối chiếu `user_sync_cursor` / danh sách phòng có `head_seq_id` thay đổi kể từ lần kết nối cuối) để đảm bảo dễ dàng đạt SLO `Delta Sync ≤ 400 ms`.
2. **Khóa chính tổ hợp có `timeline_epoch` trong SQLite Client (`US-014`)**: Trong lược đồ SQLite cục bộ ở Chặng 2, khóa định danh thứ tự tin nhắn trong phòng nên bao gồm `(conversation_id, timeline_epoch, seq_id)` để khi nhận `TIMELINE_EPOCH_RESET` sau khôi phục thảm họa, tin nhắn mới ở `new_epoch` không bao giờ đụng khóa với lịch sử cũ được giữ lại ở `old_epoch`.
3. **Chiến lược lập chỉ mục FTS5 Tiếng Việt (`US-015`)**: Ở Chặng 2, `agile-architect` cần chỉ rõ dùng custom FTS5 tokenizer viết bằng Rust trong `core-sdk` (khử dấu + chuẩn hóa `đ/Đ → d` ngay trong luồng tokenize mà vẫn giữ nguyên văn bản gốc trong bảng `messages` để highlight snippet) nhằm không phải lưu nhân đôi cột văn bản không dấu làm tốn ổ cứng thiết bị.

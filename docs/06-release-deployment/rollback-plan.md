# Kế Hoạch Rollback & Cứu Hộ Dữ Liệu (`rollback-plan.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Phiên bản áp dụng**: `0.1.0` (`GĐ1a` + `GĐ1b`), `0.2.0` (`GĐ2` `coturn` L4 SNI `5349`) & `0.3.0` (`GĐ3` `chat-sfu-node` SFU trên VPS 4 GB)
- **Mục tiêu khôi phục (VPS 2 GB / VPS 4 GB)**: `RPO ≤ 24 giờ` (backup hàng ngày Tầng 1 & Tầng 2) | `RTO ≤ 30 phút`
- **Cập nhật lần cuối**: 2026-11-23

---

## 1. Ngưỡng Kích Hoạt Rollback (Tự Động & Thủ Công)

### 1.1. Ngưỡng Sev-1 — Bắt Buộc Rollback Ngay Lập Tức
Kích hoạt rollback ngay nếu xuất hiện **bất kỳ** dấu hiệu nào sau đây ngay sau khi phát hành hoặc khi `scripts/synthetic-probe.sh` phát cảnh báo `Sev-1`:

| Chỉ số / Sự cố | Ngưỡng kích hoạt | Cơ chế phát hiện |
| :--- | :--- | :--- |
| **Readiness chết kéo dài** | `GET /readyz` không trả `200` **> 1 phút** | `scripts/synthetic-probe.sh` (mỗi 5p) / `systemd` / Nginx upstream error |
| **Crash loop tiến trình** | `chat-gateway` khởi động lại liên tục hoặc `SIGTERM` thoát khác `0` | `systemctl status chat-gateway` / `journalctl -u chat-gateway` |
| **Nguy cơ OOM trên VPS 2 GB / 4 GB** | VPS 2 GB: RAM **> 85%** (`> 1,740 MB`) 5p, `chat-gateway` chạm `MemoryMax=512M` hoặc `coturn > 150 MB`. VPS 4 GB (GĐ3): tổng Peak RSS vượt **`3,000 MB`** hoặc RAM **> 85%** (`> 3,480 MB`) 5p, `chat-sfu-node > 650 MB`, `coturn > 250 MB` | `/metrics`, `free -m`, `docker stats`, `dmesg -T \| grep -i oom` |
| **Sự cố SFU GĐ3 (`chat-sfu-node`)** | `CallJoinToken` xác thực lỗi hàng loạt, `kick_participant > 3s`, rò phòng SFU (`> 10` phòng) hoặc cạn dải UDP `40000..=49999`, hoặc `RECONNECT_MEDIA` thất bại `> 5s` | `/readyz`, `/metrics` (`sfu_*`), `journalctl -u chat-gateway` |
| **Cạn đĩa SSD** | Dung lượng đĩa **> 80%**, hoặc `LocalFsStorage` kích hoạt Early Eviction liên tục | `df -h`, metric `media_disk_usage_pct` |
| **Mất tin nhắn hoặc hỏng đồng bộ** | Tỷ lệ mất tin nhắn sau khi đã gửi `SendMessageAck` **> 0%**, hoặc vòng lặp đồng bộ sai `seq_id` | Báo cáo lỗi / `SYNC_GAP_EXPIRED` bất thường / lỗi DB constraint |
| **Hở bảo mật nghiêm trọng** | `/metrics` truy cập được từ Internet (`200` thay vì `403`/`404`), lỗi kiểm tra `revoked_sessions`, `403 SignatureDoesNotMatch` hàng loạt trên Presigned URL, hoặc **`coturn` cho phép relay tới `127.0.0.1`/RFC1918 (thiếu `denied-peer-ip`)** | `scripts/synthetic-probe.sh` / kiểm tra Smoke Test / `turnutils_uclient -e 127.0.0.1` |

### 1.2. Ngưỡng Sev-2 — Cân Nhắc Giảm Tải Bằng `SIGHUP` Trước Khi Rollback
Với các cảnh báo Sev-2, ưu tiên xử lý nhanh bằng `SIGHUP` / `chat-admin-cli` nếu không tự hồi phục sau 15 phút thì tiến hành rollback:
- **Độ trễ tin nhắn 1-1 `P99 > 500 ms`** kéo dài `> 10 phút` (thử kiểm tra pool DB / tải CPU).
- **TTL GC job thất bại 2 lần liên tiếp** (kiểm tra phân vùng ngày `messages_YYYY_MM_DD` và quyền DB).
- **Lỗi đẩy Push APNs/FCM > 5%** (kiểm tra Circuit Breaker / chứng chỉ Push).
- **Lỗi TURN-TLS `:443` / chứng chỉ `turn.<domain>` hết hạn hoặc lỗi `coturn` reload** (kiểm tra `turnutils_uclient -S -T -p 443` và chạy reload kép `sudo systemctl reload nginx && sudo systemctl reload coturn`).

---

## 2. Quy Trình Hạ Phiên Bản Ứng Dụng (`chat-gateway`, `chat-admin-cli` & `coturn`)

Áp dụng khi lỗi nằm ở mã ứng dụng / cấu hình mới nhưng cơ sở dữ liệu chưa bị hỏng (hoặc schema mới tuân thủ *Expand-and-Contract* vẫn tương thích ngược với bản cũ):

### Bước 1 — Tắt Máy Mượt Phiên Bản Lỗi (`SIGTERM` 30s Drain)
```bash
sudo systemctl stop chat-gateway
```
- `chat-gateway.service` gửi `SIGTERM` với `TimeoutStopSec=35`:
  - `/readyz` lập tức trả `503`.
  - Toàn bộ Client WebSocket nhận `SERVER_DRAINING` (`jitter_min_ms=1000..15000`) và tự giãn cách chờ reconnect.
  - Tiến trình hoàn tất `COMMIT` cho toàn bộ tin nhắn `in-flight` trước khi đóng pool và thoát.
- Xác nhận tiến trình đã dừng hẳn:
  ```bash
  sudo systemctl is-active chat-gateway   # Kỳ vọng: inactive
  ```

### Bước 2 — Khôi Phục Binary & Cấu Hình Trước Đó
- **Triển khai Host / Systemd**:
  ```bash
  sudo install -m 0755 /opt/chat-server/releases/<PREVIOUS_TAG>/chat-gateway /usr/local/bin/chat-gateway
  sudo install -m 0755 /opt/chat-server/releases/<PREVIOUS_TAG>/chat-admin-cli /usr/local/bin/chat-admin-cli
  # Nếu có thay đổi biến môi trường hoặc nginx.conf ở bản lỗi, khôi phục lại bản trước đó:
  # sudo cp /etc/chat-server/chat-gateway.env.bak /etc/chat-server/chat-gateway.env
  # sudo cp /etc/nginx/nginx.conf.bak /etc/nginx/nginx.conf && sudo nginx -t && sudo systemctl reload nginx
  ```
- **Triển khai Docker Compose (`deploy/docker-compose.yml`)**:
  ```bash
  CHAT_GATEWAY_IMAGE="chat-gateway:<PREVIOUS_TAG>" \
    docker compose -f deploy/docker-compose.yml --profile app up -d chat-gateway
  ```

### Bước 3 — Khởi Động Lại & Kiểm Chứng Sau Rollback
```bash
sudo systemctl start chat-gateway
curl -fsS http://127.0.0.1:8080/healthz
curl -fsS http://127.0.0.1:8080/readyz
chat-admin-cli --socket /run/chat-server/admin.sock stats
BASE_URL="https://chat.<domain>" bash scripts/synthetic-probe.sh
```
- Kiểm tra `journalctl -u chat-gateway -n 100 --no-pager` xác nhận `moka` cache đã nạp lại danh sách thu hồi từ `revoked_device_events WHERE expires_at > NOW()` và không có lỗi khởi động.

### Bước 4 — Khôi Phục / Cô Lập `coturn` & Nginx L4 SNI (Nếu Sự Cố Thuộc Tầng TURN GĐ2)
- **Trường hợp lỗi cấu hình `turnserver.conf` / `nginx.conf` hoặc rò SSRF**:
  ```bash
  sudo cp /etc/turnserver.conf.bak /etc/turnserver.conf
  sudo cp /etc/nginx/nginx.conf.bak /etc/nginx/nginx.conf
  sudo nginx -t && sudo systemctl reload nginx && sudo systemctl restart coturn
  ```
- **Trường hợp `coturn` hết hạn TLS sau Certbot renew** *(sao chép khóa với quyền `0640` nhóm `turnserver` / GID `65533`, không trỏ symlink tới tệp `0600` của Let's Encrypt)*:
  ```bash
  sudo ln -sf /etc/letsencrypt/live/chat.<domain>/fullchain.pem /etc/nginx/certs/fullchain.pem
  sudo ln -sf /etc/letsencrypt/live/chat.<domain>/privkey.pem /etc/nginx/certs/privkey.pem
  sudo install -d -m 0750 -o root -g turnserver /etc/coturn/certs
  sudo install -m 0644 -o root -g turnserver /etc/letsencrypt/live/chat.<domain>/fullchain.pem /etc/coturn/certs/fullchain.pem
  sudo install -m 0640 -o root -g turnserver /etc/letsencrypt/live/chat.<domain>/privkey.pem /etc/coturn/certs/privkey.pem
  sudo systemctl reload nginx && sudo systemctl reload coturn
  ```
- **Trường hợp `coturn` gây OOM trên VPS 2 GB (ngưng khẩn cấp relay mà vẫn giữ Chat/WSS & P2P STUN)**:
  ```bash
  # Host systemd:
  sudo systemctl stop coturn
  # Hoặc Docker Compose:
  COTURN_IMAGE="coturn/coturn:4.6.3-alpine" \
    docker compose -f deploy/docker-compose.yml --profile turn stop coturn
  ```
  *(Khi `coturn` dừng, Nginx L4 vẫn định tuyến `chat.<domain>` bình thường và kiểm tra `nginx -t` không bị lỗi nhờ dynamic resolver)*.

### Bước 5 — Cô Lập Khẩn Cấp `chat-sfu-node` SFU (GĐ3 VPS 4 GB — Giữ Nguyên Chat/WSS & Gọi 1-1 P2P)
- **Trường hợp SFU gây tăng RSS vượt `650 MB` (tổng VPS 4 GB vượt `3,000 MB`), nghẽn UDP `40000–49999`, hoặc lỗi nâng cấp P2P → SFU**:
  1. Tắt nhanh tính năng SFU trong `/etc/chat-server/chat-gateway.env` (hoặc override Compose) và khởi động lại mượt (`SIGTERM` drain 30s):
     ```bash
     sudo sed -i 's/^SFU_ENABLED=true/SFU_ENABLED=false/' /etc/chat-server/chat-gateway.env
     sudo systemctl restart chat-gateway
     ```
  2. Xác nhận `/readyz` trả `200 OK`, Chat WSS và cuộc gọi 1-1 P2P/`coturn` hoạt động bình thường; kiểm tra `nginx.conf` vẫn giữ nguyên phân tách giới hạn thân gói tin `64k` (`/api/`) và `26m` (`^/api/v1/media/[^/]+/upload-stream$`) theo `SEC-G2-M01`.

---

## 3. Quy Trình Khôi Phục Dữ Liệu An Toàn Với `TIMELINE_EPOCH_RESET`

Áp dụng khi xảy ra sự cố dữ liệu PostgreSQL (hỏng ổ đĩa, lỗi migration không tương thích ngược, xóa nhầm dữ liệu Tầng 1/Tầng 2) buộc phải khôi phục từ bản sao lưu mã hóa được tạo bởi `deploy/backup/backup-persistent.sh`.

> [!CAUTION]
> **BẤT BIẾN SỐNG CÒN (`US-042` AC#2 / `database-design.md` §1.5)**:
> Khi khôi phục bản backup có `RPO > 0` (ví dụ mất dữ liệu vài giờ gần nhất), `head_seq_id` trên Server sẽ bị **lùi thấp hơn** `local_last_seq` mà các máy Client đã đồng bộ trước sự cố.
> **BẮT BUỘC** phải dừng `chat-gateway` trước khi restore và **chạy `deploy/backup/restore-with-epoch-bump.sh` trước khi mở lại lưu lượng** để tăng `timeline_epoch = timeline_epoch + 1`. Nếu bỏ qua bước này, Client sẽ kẹt vĩnh viễn ở nhánh đồng bộ sai `seq_id`!

### Bước 1 — Cô Lập Lưu Lượng & Dừng `chat-gateway`
```bash
sudo systemctl stop chat-gateway
sudo systemctl is-active chat-gateway   # Phải là: inactive
```
*(Nếu dùng Docker Compose profile `app`: `docker compose -f deploy/docker-compose.yml --profile app stop chat-gateway`)*.

### Bước 2 — Xác Định Bản Backup & Chạy Kiểm Tra Khô (`--dry-run`)
1. Liệt kê các bản backup mã hóa tại `/var/backups/chat-server/`:
   ```bash
   ls -lh /var/backups/chat-server/chat_persistent_*.dump.enc*
   ```
2. Chạy `--dry-run` để kiểm chứng toàn vẹn chữ ký `.sha256`, giải mã AES-256-CBC (PBKDF2 200,000 vòng) và đọc mục lục `pg_restore --list` **mà chưa ghi đè DB**:
   ```bash
   BACKUP_ENCRYPTION_PASSPHRASE="<passphrase>" \
     ./deploy/backup/restore-with-epoch-bump.sh \
     /var/backups/chat-server/chat_persistent_<TIMESTAMP>.dump.enc --dry-run
   ```
   - Nếu chạy PostgreSQL trong container Docker (`deploy/docker-compose.yml`), truyền thêm biến `POSTGRES_CONTAINER=<tên_container_postgres>`.

### Bước 3 — Thực Thi Khôi Phục & Tự Động Kích Hoạt `TIMELINE_EPOCH_RESET`
Chạy lệnh thực thi chính thức (sau khi `--dry-run` thành công):
```bash
BACKUP_ENCRYPTION_PASSPHRASE="<passphrase>" \
  ./deploy/backup/restore-with-epoch-bump.sh \
  /var/backups/chat-server/chat_persistent_<TIMESTAMP>.dump.enc
```
Script `deploy/backup/restore-with-epoch-bump.sh` sẽ thực thi nguyên tử chuỗi bước sau (đồng thời gắn `trap 'on_err $LINENO' ERR` để tự động gửi cảnh báo JSON `Sev-1` — hoặc `Sev-2` khi `--dry-run` — tới `ALERT_WEBHOOK_URL` nếu lỗi ở bất kỳ công đoạn nào):
1. Kiểm tra `sha256sum -c` khớp tuyệt đối tệp `.sha256`.
2. Giải mã archive `.dump.enc` ra tệp tạm trong `/tmp` (tự động xóa qua `trap cleanup EXIT`).
3. Làm sạch schema `public` theo đúng `SCHEMA_RESET_SQL` trước khi chạy `pg_restore --no-owner --no-privileges --single-transaction` để tránh lỗi PostgreSQL 18 `cannot drop inherited constraint` trên các phân vùng con (`messages_*`, `audit_logs_*`) khi dùng `--clean --if-exists`:
   ```sql
   BEGIN;
   DROP SCHEMA IF EXISTS public CASCADE;
   CREATE SCHEMA public;
   COMMIT;
   ```
   *(Tầng 3 `messages*` và `message_idempotency` không nằm trong backup theo thiết kế Local-First `A2` — lịch sử cũ vẫn được lưu an toàn trên SQLite của từng Client).*
   > [!IMPORTANT]
   > **Lưu ý phân quyền role runtime ít đặc quyền (`chat_app`)**: Nếu môi trường production tách biệt role owner/migrator với role runtime `chat_app`, hãy chạy `restore-with-epoch-bump.sh` bằng role sở hữu DB (hoặc superuser) rồi cấp lại quyền schema ngay sau bước `CREATE SCHEMA public;` / `pg_restore`:
   > ```sql
   > GRANT ALL ON SCHEMA public TO chat_app;
   > GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO chat_app;
   > GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO chat_app;
   > ```
4. Thực thi giao dịch `EPOCH_BUMP_SQL` bắt buộc tăng epoch toàn hệ thống:
   ```sql
   BEGIN;
   UPDATE system_metadata
      SET value = ((value::INT) + 1)::TEXT,
          updated_at = NOW()
    WHERE key = 'global_timeline_epoch';

   UPDATE conversations
      SET timeline_epoch = timeline_epoch + 1,
          min_retained_seq_id = head_seq_id + 1,
          updated_at = NOW();
   COMMIT;
   ```
5. In ra `global_timeline_epoch` mới cùng `conversations_count`, `min_conv_epoch`, `max_conv_epoch` để vận hành viên đối chiếu.

### Bước 4 — Xác Minh Phân Vùng Ngày & Mở Lại `chat-gateway`
1. Kiểm tra `global_timeline_epoch` và các bảng phân vùng ngày `messages_YYYY_MM_DD` (job TTL GC lúc khởi động của `chat-gateway` sẽ tự tạo sẵn phân vùng `today .. today + 3 ngày`, hoặc xác minh phân vùng ngày hiện tại đã sẵn sàng):
   ```bash
   psql -h 127.0.0.1 -U chat_app -d chat_videocall -c \
     "SELECT key, value FROM system_metadata WHERE key = 'global_timeline_epoch';"
   ```
2. Khởi động lại `chat-gateway` (và kiểm tra `nginx`):
   ```bash
   sudo systemctl start chat-gateway
   ```
3. Kiểm chứng hoạt động:
   - `curl -fsS https://chat.<domain>/readyz` → `200 OK`.
   - `BASE_URL="https://chat.<domain>" bash scripts/synthetic-probe.sh` → `[PASS]`.
   - Quan sát log kết nối lại của Client: khi Client gửi `(client_epoch, local_last_seq)` với `server_epoch > client_epoch`, Server trả **`TIMELINE_EPOCH_RESET (new_epoch, server_head_seq)`**. `core-sdk` giữ nguyên lịch sử `old_epoch` trong SQLite (không đụng khóa chính vì PK chứa `timeline_epoch`), chèn 1 dấu mốc `SYSTEM_EPOCH_RESET` (`seq_sub_order = 1`, tuân thủ `chk_messages_marker_seq`), và tiếp tục đồng bộ bình thường trên `new_epoch`.

---

## 4. Hậu Kiểm & Duy Trì Sẵn Sàng Cứu Hộ

- [ ] Xác nhận toàn bộ log sự cố không chứa PII (`Redacted<T>`, Zero-PII JSON).
- [ ] Tạo bản backup mới ngay sau khi khôi phục ổn định (`backup-persistent.sh`).
- [ ] Duy trì lịch **kiểm thử khôi phục tự động hàng tuần (Weekly Restore Drill)** trên môi trường staging/container biệt lập bằng `restore-with-epoch-bump.sh` để bảo đảm chuỗi mật mã backup và quy trình `TIMELINE_EPOCH_RESET` luôn sẵn sàng.

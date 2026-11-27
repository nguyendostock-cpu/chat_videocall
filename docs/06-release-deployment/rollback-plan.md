# Kế Hoạch Rollback & Cứu Hộ Dữ Liệu (`rollback-plan.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Phiên bản áp dụng**: `0.1.0`..`0.3.0` → **`0.4.0` (GĐ4 + Wave 5–5.3 — Cụm `gateway-1`/`gateway-2`, QUIC `8444/udp`, Geo-SFU, `CME1` E2EE Media (`000005`..`000006`), `wal-archive-s3.sh` & AEAD Backup `chat-admin-cli`)**
- **Mục tiêu khôi phục**: **`RPO ≤ 15 phút`** (khi bật `wal-archive-s3.sh` + base dump) / `RPO ≤ 24 giờ` (base dump độc lập) | **`RTO ≤ 30 phút`**
- **Cập nhật lần cuối**: 2026-11-27

---

## 1. Ngưỡng Kích Hoạt Rollback (Tự Động & Thủ Công)

### 1.1. Ngưỡng Sev-1 — Bắt Buộc Rollback / Failover Ngay Lập Tức
| Chỉ số / Sự cố | Ngưỡng kích hoạt | Cơ chế phát hiện |
| :--- | :--- | :--- |
| **Readiness chết kéo dài** | `GET /readyz` không trả `200` **> 1 phút** trên cả cụm | `scripts/synthetic-probe.sh` / load balancer / Nginx upstream |
| **Crash loop / OOM** | Tiến trình `chat-gateway` crash hoặc RAM VPS vượt **85%** 5 phút (`2 GB`: `> 1,740 MB`; `4 GB`: `> 3,480 MB`) | `systemctl status`, `docker stats`, `/metrics`, `dmesg -T \| grep -i oom` |
| **Phân mảnh / Nghẽn Cụm `ClusterBroker`** | Độ trễ liên node `P95 > 200 ms` kéo dài > 5 phút hoặc mất đồng bộ `FORCE_LOGOUT` xuyên node | `chat-admin-cli cluster-status`, `/metrics` (`cluster_*`) |
| **Sự cố Geo-SFU / TURN** | Region lỗi healthcheck nhưng failover quá **`30s`**, hoặc `SFU` CPU/core `> 70%` kéo dài gây rớt media | `/metrics` (`sfu_*`, `region_*`), `turnutils_uclient` |
| **Vi phạm RPO WAL Archiving** | `wal-archive-s3.sh check-rpo` báo `lag > 900s` (`> 15 phút`) | Cron / systemd timer + `ALERT_WEBHOOK_URL` (`Sev-1`) |
| **Mất tin nhắn hoặc hở bảo mật** | Mất tin sau `SendMessageAck > 0%`, `/metrics` trả `200` ra Internet, hoặc lỗi xác thực AEAD/TURN SSRF | `synthetic-probe.sh`, kiểm tra smoke test |

### 1.2. Ngưỡng Sev-2 — Cô Lập Nhanh / Điều Chỉnh Qua `SIGHUP` Trước Khi Rollback
- **Lỗi bắt tay QUIC hàng loạt (`> 2,000 ms` hoặc mất gói UDP ISP)**: Tắt `QUIC_ENABLED=false` để ép 100% client đi thẳng qua WSS/TLS 1.3 (`:443`) mà không cần hạ phiên bản gateway.
- **Độ trễ DB Read Replica vượt ngưỡng (`> SHARD_MAX_REPLICA_LAG_MS`)**: `ReadReplicaSelector` tự fallback về Primary; kiểm tra replication slot & I/O trước khi tháo replica.
- **Lỗi Telemetry Ingestion**: Tắt `TELEMETRY_ENABLED=false` để cô lập hoàn toàn khỏi đường nóng chat/call.

---

## 2. Quy Trình Rolling Rollback Cụm (`gateway-1` → `gateway-2`, `Availability ≥ 99.9%`)

Áp dụng khi lỗi nằm ở binary/image mới nhưng lược đồ PostgreSQL (tuân thủ *Expand-and-Contract* `000004`..`000006`, các migration `000005` & `000006` đều kèm sẵn khối `-- ROLLBACK` an toàn nếu cần hạ lược đồ media) vẫn tương thích ngược:

1. **Rút & Hạ phiên bản `gateway-1` trước (giữ `gateway-2` phục vụ lưu lượng)**:
   ```bash
   # Systemd:
   sudo systemctl stop chat-gateway    # SIGTERM -> /readyz=503 -> SERVER_DRAINING (1-15s) -> COMMIT in-flight
   sudo install -m 0755 /opt/chat-server/releases/<PREVIOUS_TAG>/chat-gateway /usr/local/bin/chat-gateway
   sudo install -m 0755 /opt/chat-server/releases/<PREVIOUS_TAG>/chat-admin-cli /usr/local/bin/chat-admin-cli
   sudo systemctl start chat-gateway
   # Hoặc Docker Compose cluster profile:
   CHAT_GATEWAY_IMAGE="chat-gateway:<PREVIOUS_TAG>" \
     docker compose -f deploy/docker-compose.yml --profile cluster up -d --no-deps gateway-1
   ```
2. **Xác nhận `gateway-1` khỏe mạnh**:
   ```bash
   curl -fsS http://127.0.0.1:8081/readyz
   chat-admin-cli --socket /run/chat-server/admin.sock cluster-status
   ```
3. **Lặp lại cho `gateway-2`** (sau khi `gateway-1` đã trả `200 OK` và nhận kết nối mới).
4. **Cô lập nhanh tính năng đơn lẻ (không cần rollback toàn bộ binary)**:
   - Tắt QUIC về WSS thuần: đặt `QUIC_ENABLED=false` và `restart` mượt từng node.
   - Tắt SFU về P2P 1-1: đặt `SFU_ENABLED=false` và `restart` mượt từng node.
   - Dừng khẩn cấp `coturn` nếu OOM VPS 2 GB (`sudo systemctl stop coturn` hoặc `docker compose --profile turn stop coturn`).

---

## 3. Quy Trình Khôi Phục Dữ Liệu AEAD (`0` OpenSSL) + WAL PITR + `TIMELINE_EPOCH_RESET`

Áp dụng khi cơ sở dữ liệu PostgreSQL 18 bị hỏng hoặc mất dữ liệu buộc khôi phục từ bản AEAD backup (`deploy/backup/backup-persistent.sh`) kết hợp WAL S3 (`deploy/backup/wal-archive-s3.sh` để đạt `RPO ≤ 15 phút`).

> [!CAUTION]
> **BẤT BIẾN SỐNG CÒN (`US-042` AC#2 / `database-design.md` §1.5)**:
> Khi khôi phục bản backup có `RPO > 0` (`head_seq_id` trên Server lùi thấp hơn `local_last_seq` của Client), **BẮT BUỘC** dừng toàn bộ node `chat-gateway` (`gateway-1`, `gateway-2`) trước khi restore và **chạy `deploy/backup/restore-with-epoch-bump.sh` (hoặc thực thi `EPOCH_BUMP_SQL` sau PITR WAL) trước khi mở lại lưu lượng**.

### Bước 1 — Cô Lập Lưu Lượng & Dừng Toàn Bộ Gateway Nodes
```bash
sudo systemctl stop chat-gateway
# Hoặc Docker Compose:
docker compose -f deploy/docker-compose.yml --profile cluster stop gateway-1 gateway-2
```

### Bước 2 — Chạy Kiểm Tra Khô (`--dry-run`) Bản AEAD Backup
Kiểm chứng `.sha256`, giải mã & xác thực thẻ AEAD (`Argon2id` + `ChaCha20-Poly1305`) qua **`chat-admin-cli backup-open`** (không sử dụng `openssl enc`) và kiểm tra `pg_restore --list`:
```bash
BACKUP_ENCRYPTION_PASSPHRASE="<passphrase>" \
  ./deploy/backup/restore-with-epoch-bump.sh \
  /var/backups/chat-server/chat_persistent_<TIMESTAMP>.dump.enc --dry-run
```
*(Nếu dùng PostgreSQL trong container Docker, truyền thêm `POSTGRES_CONTAINER=<tên_container>`)*.

### Bước 3 — Khôi Phục Base AEAD Dump & Bắt Buộc Tăng `timeline_epoch`
```bash
BACKUP_ENCRYPTION_PASSPHRASE="<passphrase>" \
  ./deploy/backup/restore-with-epoch-bump.sh \
  /var/backups/chat-server/chat_persistent_<TIMESTAMP>.dump.enc
```
Script thực thi nguyên tử:
1. Kiểm tra `sha256sum -c` khớp tuyệt đối `.sha256`.
2. Gọi `chat-admin-cli backup-open --input <enc> --output <tmp> --passphrase-env BACKUP_ENCRYPTION_PASSPHRASE` xác thực AEAD tag chống giả mạo trước khi giải mã.
3. Reset schema `public` (`DROP SCHEMA IF EXISTS public CASCADE; CREATE SCHEMA public;`) để tránh lỗi PG18 `cannot drop inherited constraint` trên phân vùng con, chạy `pg_restore --single-transaction`.
4. Nếu có role runtime ít đặc quyền (`chat_app`), cấp lại quyền `GRANT ALL ON SCHEMA public TO chat_app;` & `GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO chat_app;`.
5. Thực thi `EPOCH_BUMP_SQL` tăng `global_timeline_epoch + 1` và `conversations.timeline_epoch = timeline_epoch + 1`, `min_retained_seq_id = head_seq_id + 1`.

### Bước 4 — Áp Dụng WAL S3 Cho PITR (`RPO ≤ 15m`, Nếu Khôi Phục Toàn Cụm PG18)
Khi khôi phục vật lý cụm PG18 tới mốc thời gian trước sự cố (`recovery_target_time`):
1. Tải các tệp WAL cần thiết từ `s3://<WAL_S3_BUCKET>/wal/<POSTGRES_DB>/`, kiểm tra `.sha256`, giải mã bằng `chat-admin-cli backup-open` (nếu bật `WAL_ENCRYPT=true`) và giải nén `zstd -d` / `gzip -d`.
2. Khởi động PG18 ở chế độ `restore_command` tới thư mục WAL đã giải mã, chờ Postgres hoàn tất replay và promote lên Primary.
3. Chạy lại `EPOCH_BUMP_SQL` (bảo đảm `timeline_epoch` tăng `+ 1`) trước khi mở lại `gateway-1`/`gateway-2`.

### Bước 5 — Mở Lại Cụm Gateway & Kiểm Chứng
```bash
docker compose -f deploy/docker-compose.yml --profile cluster start gateway-1 gateway-2
BASE_URL="https://chat.<domain>" CHECK_PUBLIC_METRICS_BLOCK="true" bash scripts/synthetic-probe.sh
```
- Xác nhận Client tự nhận `TIMELINE_EPOCH_RESET (new_epoch, server_head_seq)`, giữ nguyên lịch sử cũ trong SQLite VFS mã hóa, chèn dấu mốc `SYSTEM_EPOCH_RESET` và đồng bộ lại mượt mà.

---

## 4. Hậu Kiểm & Duy Trì Sẵn Sàng Cứu Hộ

- [ ] Xác nhận 100% log JSON sự cố & Telemetry có `0%` PII, mật khẩu hay passphrase.
- [ ] Chạy ngay `BACKUP_ENCRYPTION_PASSPHRASE=... ./deploy/backup/backup-persistent.sh` và `wal-archive-s3.sh check-rpo` sau khi ổn định.
- [ ] Duy trì kiểm thử khôi phục định kỳ hàng tuần (**Weekly AEAD Restore + WAL PITR Drill**) trên môi trường staging.

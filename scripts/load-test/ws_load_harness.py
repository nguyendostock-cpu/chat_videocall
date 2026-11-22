#!/usr/bin/env python3
"""Zero-dependency asyncio WebSocket (RFC 6455) & Protobuf v3 load harness.

Performs real ClientHello -> ServerHello authentication and measures
SendMessageRequest -> SendMessageAck RTT percentiles (p50/p95/p99/max).
"""
from __future__ import annotations
import argparse, asyncio, base64, hashlib, json, os, ssl, struct, sys, time, uuid
import urllib.parse, urllib.request
from dataclasses import dataclass, field

WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
ERROR_CODE_NAMES = (
    "UNSPECIFIED", "INVALID_INPUT", "UNAUTHENTICATED", "SESSION_REVOKED", "SESSION_COMPROMISED",
    "FORBIDDEN", "NOT_FOUND", "CONFLICT", "RATE_LIMITED", "PAYLOAD_TOO_LARGE", "QUOTA_EXCEEDED",
    "MEDIA_EXPIRED", "SYNC_GAP_EXPIRED", "TIMELINE_EPOCH_RESET", "UPGRADE_REQUIRED",
    "ROOM_CAPACITY_REACHED", "SERVICE_UNAVAILABLE", "INTERNAL",
)

@dataclass
class TokenTarget:
    jwt: str
    device_id: str
    conversation_id: str

@dataclass
class Stats:
    connected: int = 0
    authenticated: int = 0
    connect_failures: int = 0
    auth_failures: int = 0
    frames_sent: int = 0
    acks_received: int = 0
    send_failures: int = 0
    error_frames: int = 0
    close_1008: int = 0
    early_closes: int = 0
    rtt_ms_samples: list[float] = field(default_factory=list)
    errors: list[str] = field(default_factory=list)
    def record_error(self, msg: str) -> None:
        if len(self.errors) < 10:
            self.errors.append(msg)

def encode_varint(value: int) -> bytes:
    v, out = value & 0xFFFFFFFFFFFFFFFF, bytearray()
    while True:
        b, v = v & 0x7F, v >> 7
        out.append(b | 0x80 if v else b)
        if not v:
            return bytes(out)

def decode_varint(buf: bytes, pos: int) -> tuple[int, int]:
    result, shift = 0, 0
    while pos < len(buf):
        b = buf[pos]; pos += 1
        result |= (b & 0x7F) << shift
        if not (b & 0x80):
            return result, pos
        shift += 7
        if shift >= 70:
            raise ValueError("varint overflow")
    raise ValueError("truncated varint")

def _signed_i64(val: int) -> int:
    return val - 0x10000000000000000 if val >= 0x8000000000000000 else val

def encode_field_varint(field_no: int, value: int) -> bytes: return encode_varint(field_no << 3) + encode_varint(value)
def encode_field_bytes(field_no: int, data: bytes) -> bytes: return encode_varint((field_no << 3) | 2) + encode_varint(len(data)) + data
def encode_field_str(field_no: int, text: str) -> bytes: return encode_field_bytes(field_no, text.encode("utf-8"))

def iter_fields(buf: bytes):
    pos, end = 0, len(buf)
    while pos < end:
        tag, pos = decode_varint(buf, pos)
        fno, wt = tag >> 3, tag & 0x07
        if wt == 0:
            val, pos = decode_varint(buf, pos); yield fno, wt, val
        elif wt in (1, 5):
            sz = 8 if wt == 1 else 4
            if pos + sz > end: raise ValueError(f"truncated fixed{sz * 8}")
            yield fno, wt, buf[pos : pos + sz]; pos += sz
        elif wt == 2:
            ln, pos = decode_varint(buf, pos)
            if pos + ln > end: raise ValueError("truncated length-delimited field")
            yield fno, wt, buf[pos : pos + ln]; pos += ln
        else:
            raise ValueError(f"unsupported wire_type={wt}")

def encode_client_hello(
    access_token: str, device_id: str, platform: int = 3, app_version: str = "0.1.0-loadtest", supports_zstd: bool = False
) -> bytes:
    parts = [
        encode_field_varint(1, 1), encode_field_str(2, access_token),
        encode_field_str(3, device_id), encode_field_varint(4, platform), encode_field_str(5, app_version),
    ]
    if supports_zstd: parts.append(encode_field_varint(6, 1))
    return b"".join(parts)

def encode_send_message_request(conversation_id: str, client_msg_id: str, body_text: str, msg_type: int = 1) -> bytes:
    return b"".join([
        encode_field_str(1, conversation_id), encode_field_str(2, client_msg_id),
        encode_field_varint(3, msg_type), encode_field_str(4, body_text),
    ])

def encode_wire_envelope(correlation_id: int, sent_at_ms: int, body_field: int, body_bytes: bytes) -> bytes:
    parts = []
    if correlation_id: parts.append(encode_field_varint(1, correlation_id))
    if sent_at_ms: parts.append(encode_field_varint(2, sent_at_ms))
    parts.append(encode_field_bytes(3, encode_field_bytes(body_field, body_bytes)))
    return b"".join(parts)

def decode_wire_envelope(raw: bytes) -> dict:
    corr_id, sent_at_ms, body_field, body_bytes, is_zstd = 0, 0, None, b"", False
    for fno, wt, val in iter_fields(raw):
        if fno == 1 and wt == 0: corr_id = int(val)
        elif fno == 2 and wt == 0: sent_at_ms = _signed_i64(int(val))
        elif fno == 3 and wt == 2:
            for pfno, pwt, pval in iter_fields(bytes(val)):
                if pwt == 2: body_field, body_bytes = pfno, bytes(pval)
        elif fno == 4 and wt == 2: is_zstd, body_bytes = True, bytes(val)
    return {"correlation_id": corr_id, "sent_at_ms": sent_at_ms, "body_field": body_field, "body_bytes": body_bytes, "is_zstd": is_zstd}

def _decode_proto_table(raw: bytes, schema: dict[int, tuple[str, str, object]]) -> dict:
    out = {name: default for name, _, default in schema.values()}
    for fno, wt, val in iter_fields(raw):
        spec = schema.get(fno)
        if not spec: continue
        name, kind, _ = spec
        if kind == "str" and wt == 2: out[name] = bytes(val).decode("utf-8", errors="replace")
        elif kind == "int" and wt == 0: out[name] = int(val)
        elif kind == "i64" and wt == 0: out[name] = _signed_i64(int(val))
        elif kind == "bool" and wt == 0: out[name] = bool(val)
    return out

_SH_SCHEMA = {1: ("negotiated_version", "int", 0), 2: ("server_time_ms", "i64", 0), 3: ("heartbeat_interval_secs", "int", 0), 4: ("max_text_bytes", "int", 0), 5: ("max_ws_frame_bytes", "int", 0), 6: ("server_ttl_days", "int", 0)}
_ACK_SCHEMA = {1: ("conversation_id", "str", ""), 2: ("client_msg_id", "str", ""), 3: ("server_msg_id", "str", ""), 4: ("timeline_epoch", "int", 0), 5: ("seq_id", "int", 0), 6: ("created_at_ms", "i64", 0), 7: ("is_duplicate", "bool", False)}
_ERR_SCHEMA = {1: ("code", "int", 0), 2: ("message", "str", ""), 3: ("retry_after_ms", "int", 0), 4: ("is_retryable", "bool", False)}

def decode_server_hello(raw: bytes) -> dict: return _decode_proto_table(raw, _SH_SCHEMA)
def decode_send_message_ack(raw: bytes) -> dict: return _decode_proto_table(raw, _ACK_SCHEMA)
def decode_error_frame(raw: bytes) -> dict:
    out = _decode_proto_table(raw, _ERR_SCHEMA)
    c = out["code"]
    out["code_name"] = ERROR_CODE_NAMES[c] if 0 <= c < len(ERROR_CODE_NAMES) else f"CODE_{c}"
    return out

def build_ws_frame(opcode: int, payload: bytes) -> bytes:
    """Builds a masked client-to-server RFC 6455 frame."""
    length, mask_key = len(payload), os.urandom(4)
    header = bytearray([0x80 | (opcode & 0x0F)])
    if length < 126: header.append(0x80 | length)
    elif length < 65536: header.extend([0x80 | 126, *struct.pack("!H", length)])
    else: header.extend([0x80 | 127, *struct.pack("!Q", length)])
    header.extend(mask_key)
    return bytes(header) + bytes(b ^ mask_key[i % 4] for i, b in enumerate(payload))

def build_ws_binary_frame(payload: bytes) -> bytes: return build_ws_frame(0x2, payload)

async def read_ws_frame(reader: asyncio.StreamReader) -> tuple[bool, int, bytes] | None:
    try:
        b1, b2 = await reader.readexactly(2)
    except (asyncio.IncompleteReadError, ConnectionResetError, OSError):
        return None
    fin, opcode, masked, length = (b1 & 0x80) != 0, b1 & 0x0F, (b2 & 0x80) != 0, b2 & 0x7F
    if length == 126: (length,) = struct.unpack("!H", await reader.readexactly(2))
    elif length == 127: (length,) = struct.unpack("!Q", await reader.readexactly(8))
    mask_key = await reader.readexactly(4) if masked else b""
    payload = await reader.readexactly(length) if length else b""
    if masked: payload = bytes(b ^ mask_key[i % 4] for i, b in enumerate(payload))
    return fin, opcode, payload

def check_http_health(http_url: str, insecure: bool) -> float:
    ctx = ssl._create_unverified_context() if insecure else None
    t0 = time.perf_counter()
    with urllib.request.urlopen(urllib.request.Request(f"{http_url.rstrip('/')}/healthz"), timeout=5, context=ctx) as resp:
        if resp.status != 200: raise RuntimeError(f"/healthz returned HTTP {resp.status}")
    return (time.perf_counter() - t0) * 1000.0

async def open_ws(
    parsed: urllib.parse.ParseResult, ssl_ctx: ssl.SSLContext | None, timeout: float
) -> tuple[asyncio.StreamReader, asyncio.StreamWriter]:
    host, port = parsed.hostname or "127.0.0.1", parsed.port or (443 if parsed.scheme == "wss" else 80)
    path = (parsed.path or "/v1/ws") + (f"?{parsed.query}" if parsed.query else "")
    reader, writer = await asyncio.wait_for(asyncio.open_connection(host, port, ssl=ssl_ctx), timeout=timeout)
    key = base64.b64encode(os.urandom(16)).decode("ascii")
    writer.write((
        f"GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\n"
        f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    ).encode("ascii"))
    await asyncio.wait_for(writer.drain(), timeout=timeout)
    raw_headers = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), timeout=timeout)
    status_line = raw_headers.split(b"\r\n", 1)[0].decode("latin1")
    expected = base64.b64encode(hashlib.sha1(f"{key}{WS_GUID}".encode("ascii")).digest()).decode("ascii")
    if "101" not in status_line or expected.encode("ascii") not in raw_headers:
        writer.close(); raise RuntimeError(f"WS handshake failed: {status_line}")
    return reader, writer

async def send_ws_frame(writer: asyncio.StreamWriter, write_lock: asyncio.Lock, frame: bytes) -> None:
    async with write_lock:
        writer.write(frame)
        await writer.drain()

async def ws_reader_loop(
    reader: asyncio.StreamReader, writer: asyncio.StreamWriter, write_lock: asyncio.Lock,
    stats: Stats, pending_acks: dict[int, float], hello_event: asyncio.Event,
    closed_event: asyncio.Event, closing_local: list[bool], unauth_probe: bool,
) -> None:
    frag_buf = bytearray()
    while (frame := await read_ws_frame(reader)) is not None:
        fin, opcode, payload = frame
        if opcode == 0x9:
            await send_ws_frame(writer, write_lock, build_ws_frame(0xA, payload))
        elif opcode == 0x8:
            code = struct.unpack("!H", payload[:2])[0] if len(payload) >= 2 else 1005
            if not closing_local[0]:
                stats.early_closes += 1; stats.close_1008 += int(code == 1008)
                if not unauth_probe: stats.record_error(f"WS close code={code} reason={payload[2:].decode('utf-8', 'replace')}")
            closed_event.set(); return
        elif opcode in (0x0, 0x2):
            frag_buf.extend(payload)
            if not fin: continue
            env = decode_wire_envelope(bytes(frag_buf)); frag_buf.clear(); bf = env["body_field"]
            if bf == 2 and decode_server_hello(env["body_bytes"])["negotiated_version"] >= 1: hello_event.set()
            elif bf == 25:
                t0 = pending_acks.pop(env["correlation_id"], None); stats.acks_received += 1
                if t0 is not None: stats.rtt_ms_samples.append((time.perf_counter() - t0) * 1000.0)
            elif bf == 5:
                err = decode_error_frame(env["body_bytes"]); stats.error_frames += 1
                stats.record_error(f"ErrorFrame {err['code_name']}: {err['message']}")
    if not closing_local[0]: stats.early_closes += 1
    closed_event.set()

@dataclass
class LoadBarrier:
    total: int
    duration: float
    ready_event: asyncio.Event = field(default_factory=asyncio.Event)
    handshake_done: int = 0
    deadline_holder: list[float] = field(default_factory=lambda: [0.0])
    def mark_done(self) -> None:
        self.handshake_done += 1
        if self.handshake_done >= self.total: self.release()
    def release(self) -> None:
        if not self.ready_event.is_set():
            self.deadline_holder[0] = time.monotonic() + self.duration; self.ready_event.set()

async def _sleep_until_closed(closed_event: asyncio.Event, delay: float) -> None:
    if delay > 0:
        try: await asyncio.wait_for(closed_event.wait(), timeout=delay)
        except asyncio.TimeoutError: pass

async def worker_client(
    idx: int, parsed: urllib.parse.ParseResult, ssl_ctx: ssl.SSLContext | None,
    target: TokenTarget | None, interval_secs: float, stats: Stats,
    barrier: LoadBarrier, unauth_probe: bool,
) -> None:
    handshake_marked = False
    try:
        reader, writer = await open_ws(parsed, ssl_ctx, timeout=8.0); stats.connected += 1
    except Exception as exc:
        stats.connect_failures += 1; stats.record_error(f"connect failed: {exc}")
        barrier.mark_done(); return
    write_lock, pending_acks = asyncio.Lock(), {}
    hello_event, closed_event, closing_local = asyncio.Event(), asyncio.Event(), [False]
    reader_task = asyncio.create_task(
        ws_reader_loop(reader, writer, write_lock, stats, pending_acks, hello_event, closed_event, closing_local, unauth_probe)
    )
    try:
        if unauth_probe:
            handshake_marked = True; barrier.mark_done(); await barrier.ready_event.wait()
            stop_at = barrier.deadline_holder[0]
            await _sleep_until_closed(closed_event, min((idx % 50) * 0.01, max(0.0, stop_at - time.monotonic())))
            probe_frame, step = build_ws_binary_frame(b"\x08\x01"), (interval_secs if interval_secs > 0 else barrier.duration)
            while time.monotonic() < stop_at and not closed_event.is_set():
                await send_ws_frame(writer, write_lock, probe_frame); stats.frames_sent += 1
                await _sleep_until_closed(closed_event, min(step, max(0.0, stop_at - time.monotonic())))
            return
        assert target is not None
        corr_id = 1
        hello = encode_client_hello(target.jwt, target.device_id, supports_zstd=False)
        await send_ws_frame(writer, write_lock, build_ws_binary_frame(encode_wire_envelope(corr_id, int(time.time() * 1000), 1, hello)))
        _, pending = await asyncio.wait(
            {asyncio.create_task(hello_event.wait()), asyncio.create_task(closed_event.wait())},
            timeout=5.0, return_when=asyncio.FIRST_COMPLETED,
        )
        for p in pending: p.cancel()
        if not hello_event.is_set(): stats.auth_failures += 1; return
        stats.authenticated += 1; handshake_marked = True; barrier.mark_done()
        await barrier.ready_event.wait()
        stop_at = barrier.deadline_holder[0]
        if target.conversation_id and interval_secs > 0:
            initial_delay = (idx / max(1, barrier.total)) * interval_secs
            next_send = time.monotonic() + initial_delay
            await _sleep_until_closed(closed_event, min(initial_delay, max(0.0, stop_at - time.monotonic())))
            while time.monotonic() < stop_at and not closed_event.is_set():
                now = time.monotonic()
                if now + 1e-4 < next_send:
                    await _sleep_until_closed(closed_event, min(next_send - now, max(0.0, stop_at - now))); continue
                corr_id += 1
                msg_req = encode_send_message_request(target.conversation_id, str(uuid.uuid4()), f"load-test-{idx}-{corr_id}")
                pending_acks[corr_id] = time.perf_counter()
                await send_ws_frame(writer, write_lock, build_ws_binary_frame(encode_wire_envelope(corr_id, int(time.time() * 1000), 24, msg_req)))
                stats.frames_sent += 1; next_send += interval_secs; now = time.monotonic()
                await _sleep_until_closed(closed_event, min(max(0.0, next_send - now), max(0.0, stop_at - now)))
        else:
            await _sleep_until_closed(closed_event, max(0.0, stop_at - time.monotonic()))
        drain_deadline = time.monotonic() + 1.0
        while pending_acks and time.monotonic() < drain_deadline and not closed_event.is_set(): await asyncio.sleep(0.02)
    except Exception as exc:
        stats.send_failures += 1; stats.record_error(f"worker error: {exc}")
    finally:
        if not handshake_marked: barrier.mark_done()
        closing_local[0] = True; reader_task.cancel()
        try: await asyncio.wait_for(send_ws_frame(writer, write_lock, build_ws_frame(0x8, struct.pack("!H", 1000))), timeout=0.5)
        except Exception: pass
        writer.close()
        try: await asyncio.wait_for(writer.wait_closed(), timeout=0.5)
        except Exception: pass

def _decode_jwt_device_id(token: str) -> str:
    try:
        b64 = token.split(".")[1]
        return str(json.loads(base64.urlsafe_b64decode(b64 + "=" * (-len(b64) % 4)).decode("utf-8")).get("did", ""))
    except Exception:
        return ""

def load_targets(args: argparse.Namespace) -> list[TokenTarget]:
    if args.tokens_file:
        with open(args.tokens_file, "r", encoding="utf-8") as fh:
            objs = [json.loads(line) for line in fh if line.strip()]
        targets = []
        for obj in objs:
            jwt = str(obj.get("jwt") or obj.get("access_token") or "")
            dev = str(obj.get("device_id") or _decode_jwt_device_id(jwt))
            if not jwt or not dev: raise ValueError("Each tokens-file JSONL line requires jwt and device_id")
            targets.append(TokenTarget(jwt, dev, str(obj.get("conversation_id") or args.conversation_id or "")))
        if not targets: raise ValueError("tokens-file is empty")
        return targets
    if args.jwt:
        dev = args.device_id or _decode_jwt_device_id(args.jwt)
        if not dev: raise ValueError("--device-id is required when JWT has no 'did' claim")
        return [TokenTarget(args.jwt, dev, args.conversation_id or "")]
    return []

def percentile(sorted_vals: list[float], pct: float) -> float:
    return sorted_vals[min(len(sorted_vals) - 1, max(0, int((len(sorted_vals) * pct + 99.9999) // 100) - 1))] if sorted_vals else 0.0

async def run_load(args: argparse.Namespace) -> int:
    targets = load_targets(args)
    if not targets and not args.unauth_probe:
        print("[error] --tokens-file or --jwt is required (pass --unauth-probe explicitly for legacy probe)", file=sys.stderr)
        return 1
    if targets and args.rate > 0 and any(not t.conversation_id for t in targets):
        print("[error] conversation_id is required when --rate > 0 in authenticated mode", file=sys.stderr)
        return 1
    print(f"[healthz] OK in {check_http_health(args.http_url, args.insecure):.2f} ms")
    parsed = urllib.parse.urlparse(args.ws_url)
    ssl_ctx = ssl.create_default_context() if parsed.scheme == "wss" else None
    if ssl_ctx and args.insecure: ssl_ctx.check_hostname, ssl_ctx.verify_mode = False, ssl.CERT_NONE
    stats, interval, tasks = Stats(), ((args.connections / args.rate) if args.rate > 0 else 0.0), []
    barrier = LoadBarrier(args.connections, args.duration, deadline_holder=[time.monotonic() + args.duration + 12.0])
    for i in range(args.connections):
        target = None if args.unauth_probe else targets[i % len(targets)]
        tasks.append(asyncio.create_task(worker_client(i, parsed, ssl_ctx, target, interval, stats, barrier, args.unauth_probe)))
        if (i + 1) % 100 == 0: await asyncio.sleep(0.05)
    try: await asyncio.wait_for(barrier.ready_event.wait(), timeout=0.0 if args.connections <= 0 else 12.0)
    except asyncio.TimeoutError: barrier.release()
    await asyncio.gather(*tasks)
    samples = sorted(stats.rtt_ms_samples)
    p50, p95, p99, rmax = percentile(samples, 50), percentile(samples, 95), percentile(samples, 99), (samples[-1] if samples else 0.0)
    print(
        f"[summary] target={args.connections} connected={stats.connected} authenticated={stats.authenticated} "
        f"connect_failures={stats.connect_failures} auth_failures={stats.auth_failures} frames_sent={stats.frames_sent} "
        f"acks_received={stats.acks_received} send_failures={stats.send_failures} error_frames={stats.error_frames} "
        f"close_1008={stats.close_1008} early_closes={stats.early_closes} rtt_ms(p50={p50:.2f}, p95={p95:.2f}, p99={p99:.2f}, max={rmax:.2f})"
    )
    for err in stats.errors: print(f"[error-sample] {err}", file=sys.stderr)
    if args.unauth_probe: return 0 if stats.connect_failures == 0 else 1
    ok = (stats.connect_failures == 0 and stats.auth_failures == 0 and stats.send_failures == 0
          and stats.error_frames == 0 and stats.close_1008 == 0 and stats.early_closes == 0 and stats.authenticated == args.connections)
    return 0 if ok else 1

def main() -> int:
    p = argparse.ArgumentParser(description="VPS 2 GB authenticated WS & HTTP load harness")
    p.add_argument("--http-url", default="http://127.0.0.1:8080")
    p.add_argument("--ws-url", default="ws://127.0.0.1:8080/v1/ws")
    p.add_argument("--tokens-file", help="JSONL file with {jwt, device_id, conversation_id}")
    p.add_argument("--jwt", help="Single Ed25519 access token for authenticated load")
    p.add_argument("--device-id", help="Device UUID (optional if JWT contains 'did' claim)")
    p.add_argument("--conversation-id", help="Default conversation UUID for SendMessageRequest")
    p.add_argument("--connections", type=int, default=2000)
    p.add_argument("--rate", type=float, default=150.0, help="Aggregate SendMessageRequest/sec")
    p.add_argument("--duration", type=float, default=30.0, help="Test duration in seconds")
    p.add_argument("--insecure", action="store_true", help="Allow self-signed TLS certs")
    p.add_argument("--unauth-probe", action="store_true", help="Explicit unauthenticated probe fallback")
    return asyncio.run(run_load(p.parse_args()))

if __name__ == "__main__":
    raise SystemExit(main())

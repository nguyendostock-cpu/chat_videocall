#!/usr/bin/env python3
"""Shared stdlib-only Protobuf, RFC 6455 WS, HTTP, stats & RSS helpers for load harnesses."""
from __future__ import annotations

import asyncio, base64, hashlib, json, os, re, ssl, struct, subprocess, sys, time, uuid
import urllib.error, urllib.parse, urllib.request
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
    jwt: str; device_id: str; conversation_id: str = ""; user_id: str = ""

@dataclass
class LoadBarrier:
    total: int; duration: float
    ready_event: asyncio.Event = field(default_factory=asyncio.Event)
    done: int = 0; deadline: list[float] = field(default_factory=lambda: [0.0])
    def mark(self) -> None:
        self.done += 1
        if self.done >= self.total: self.force_release()
    def force_release(self) -> None:
        if not self.ready_event.is_set():
            self.deadline[0] = time.monotonic() + self.duration; self.ready_event.set()

def encode_varint(value: int) -> bytes:
    v, out = value & 0xFFFFFFFFFFFFFFFF, bytearray()
    while True:
        b, v = v & 0x7F, v >> 7; out.append(b | 0x80 if v else b)
        if not v: return bytes(out)

def decode_varint(buf: bytes, pos: int) -> tuple[int, int]:
    result = shift = 0
    while pos < len(buf):
        b = buf[pos]; pos += 1; result |= (b & 0x7F) << shift
        if not (b & 0x80): return result, pos
        shift += 7
        if shift >= 70: raise ValueError("varint overflow")
    raise ValueError("truncated varint")

def signed_i64(val: int) -> int:
    return val - 0x10000000000000000 if val >= 0x8000000000000000 else val

def encode_field_varint(fno: int, value: int) -> bytes:
    return encode_varint(fno << 3) + encode_varint(value)

def encode_field_bytes(fno: int, data: bytes | str) -> bytes:
    raw = data.encode("utf-8") if isinstance(data, str) else data
    return encode_varint((fno << 3) | 2) + encode_varint(len(raw)) + raw

def encode_field_str(fno: int, text: str) -> bytes:
    return encode_field_bytes(fno, text.encode("utf-8"))

def iter_fields(buf: bytes):
    pos, end = 0, len(buf)
    while pos < end:
        tag, pos = decode_varint(buf, pos); fno, wt = tag >> 3, tag & 0x07
        if wt == 0: val, pos = decode_varint(buf, pos); yield fno, wt, val
        elif wt in (1, 5):
            sz = 8 if wt == 1 else 4
            if pos + sz > end: raise ValueError(f"truncated fixed{sz * 8}")
            yield fno, wt, buf[pos : pos + sz]; pos += sz
        elif wt == 2:
            ln, pos = decode_varint(buf, pos)
            if pos + ln > end: raise ValueError("truncated length-delimited field")
            yield fno, wt, buf[pos : pos + ln]; pos += ln
        else: raise ValueError(f"unsupported wire_type={wt}")

def encode_wire_envelope(corr_id: int, sent_at_ms: int, body_field: int, body_bytes: bytes) -> bytes:
    parts = [encode_field_varint(1, corr_id)] if corr_id else []
    if sent_at_ms: parts.append(encode_field_varint(2, sent_at_ms))
    parts.append(encode_field_bytes(3, encode_field_bytes(body_field, body_bytes)))
    return b"".join(parts)

def encode_envelope(corr_id: int, body_field: int, body_bytes: bytes) -> bytes:
    return encode_wire_envelope(corr_id, int(time.time() * 1000), body_field, body_bytes)

def decode_wire_envelope(raw: bytes) -> dict:
    corr_id, sent_at_ms, body_field, body_bytes, is_zstd = 0, 0, None, b"", False
    for fno, wt, val in iter_fields(raw):
        if fno == 1 and wt == 0: corr_id = int(val)
        elif fno == 2 and wt == 0: sent_at_ms = signed_i64(int(val))
        elif fno == 3 and wt == 2:
            for pfno, pwt, pval in iter_fields(bytes(val)):
                if pwt == 2: body_field, body_bytes = pfno, bytes(pval)
        elif fno == 4 and wt == 2: is_zstd, body_bytes = True, bytes(val)
    return {"correlation_id": corr_id, "sent_at_ms": sent_at_ms, "body_field": body_field, "body_bytes": body_bytes, "is_zstd": is_zstd}

def decode_envelope(raw: bytes) -> tuple[int, int | None, bytes]:
    env = decode_wire_envelope(raw)
    return env["correlation_id"], env["body_field"], env["body_bytes"]

def decode_proto_table(raw: bytes, schema: dict[int, tuple[str, str, object]]) -> dict:
    out = {name: default for name, _, default in schema.values()}
    for fno, wt, val in iter_fields(raw):
        spec = schema.get(fno)
        if not spec: continue
        name, kind, _ = spec
        if kind == "str" and wt == 2: out[name] = bytes(val).decode("utf-8", errors="replace")
        elif kind == "int" and wt == 0: out[name] = int(val)
        elif kind == "i64" and wt == 0: out[name] = signed_i64(int(val))
        elif kind == "bool" and wt == 0: out[name] = bool(val)
    return out

_SH_SCHEMA = {1: ("negotiated_version", "int", 0), 2: ("server_time_ms", "i64", 0), 3: ("heartbeat_interval_secs", "int", 0), 4: ("max_text_bytes", "int", 0), 5: ("max_ws_frame_bytes", "int", 0), 6: ("server_ttl_days", "int", 0)}
_ERR_SCHEMA = {1: ("code", "int", 0), 2: ("message", "str", ""), 3: ("retry_after_ms", "int", 0), 4: ("is_retryable", "bool", False)}

def decode_server_hello(raw: bytes) -> dict: return decode_proto_table(raw, _SH_SCHEMA)

def decode_error_frame(raw: bytes) -> dict:
    out = decode_proto_table(raw, _ERR_SCHEMA); c = out["code"]
    out["code_name"] = ERROR_CODE_NAMES[c] if 0 <= c < len(ERROR_CODE_NAMES) else f"CODE_{c}"
    return out

def decode_first_str(raw: bytes, target_fno: int = 1) -> str:
    for fno, wt, val in iter_fields(raw):
        if fno == target_fno and wt == 2: return bytes(val).decode("utf-8", errors="replace")
    return ""

def encode_client_hello(
    access_token: str, device_id: str, platform: int = 3, app_version: str = "0.1.0-loadtest", supports_zstd: bool = False
) -> bytes:
    parts = [encode_field_varint(1, 1), encode_field_str(2, access_token), encode_field_str(3, device_id), encode_field_varint(4, platform), encode_field_str(5, app_version)]
    if supports_zstd: parts.append(encode_field_varint(6, 1))
    return b"".join(parts)

def encode_send_message_request(conversation_id: str, client_msg_id: str, body_text: str, msg_type: int = 1) -> bytes:
    return b"".join([encode_field_str(1, conversation_id), encode_field_str(2, client_msg_id), encode_field_varint(3, msg_type), encode_field_str(4, body_text)])

def build_ssl_context(scheme: str, insecure: bool) -> ssl.SSLContext | None:
    if scheme not in ("wss", "https"): return None
    ctx = ssl.create_default_context()
    if insecure: ctx.check_hostname, ctx.verify_mode = False, ssl.CERT_NONE
    return ctx

def build_ws_frame(opcode: int, payload: bytes) -> bytes:
    ln, mask = len(payload), os.urandom(4)
    hdr = bytearray([0x80 | (opcode & 0x0F)])
    if ln < 126: hdr.append(0x80 | ln)
    elif ln < 65536: hdr.extend([0x80 | 126, *struct.pack("!H", ln)])
    else: hdr.extend([0x80 | 127, *struct.pack("!Q", ln)])
    hdr.extend(mask)
    return bytes(hdr) + bytes(b ^ mask[i & 3] for i, b in enumerate(payload))

async def read_ws_frame(reader: asyncio.StreamReader) -> tuple[bool, int, bytes] | None:
    try: b1, b2 = await reader.readexactly(2)
    except (asyncio.IncompleteReadError, ConnectionResetError, OSError): return None
    fin, op, masked, ln = (b1 & 0x80) != 0, b1 & 0x0F, (b2 & 0x80) != 0, b2 & 0x7F
    if ln == 126: (ln,) = struct.unpack("!H", await reader.readexactly(2))
    elif ln == 127: (ln,) = struct.unpack("!Q", await reader.readexactly(8))
    mask = await reader.readexactly(4) if masked else b""
    data = await reader.readexactly(ln) if ln else b""
    return fin, op, (bytes(b ^ mask[i & 3] for i, b in enumerate(data)) if masked else data)

async def send_ws_frame(writer: asyncio.StreamWriter, write_lock: asyncio.Lock, frame: bytes) -> None:
    async with write_lock: writer.write(frame); await writer.drain()

async def open_ws(
    parsed: urllib.parse.ParseResult, ssl_ctx: ssl.SSLContext | None, timeout: float = 8.0
) -> tuple[asyncio.StreamReader, asyncio.StreamWriter]:
    host, port = parsed.hostname or "127.0.0.1", parsed.port or (443 if parsed.scheme == "wss" else 80)
    path = (parsed.path or "/v1/ws") + (f"?{parsed.query}" if parsed.query else "")
    reader, writer = await asyncio.wait_for(asyncio.open_connection(host, port, ssl=ssl_ctx), timeout=timeout)
    key = base64.b64encode(os.urandom(16)).decode("ascii")
    req = f"GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    writer.write(req.encode("ascii")); await asyncio.wait_for(writer.drain(), timeout=timeout)
    hdrs = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), timeout=timeout)
    status_line = hdrs.split(b"\r\n", 1)[0].decode("latin1")
    exp = base64.b64encode(hashlib.sha1(f"{key}{WS_GUID}".encode("ascii")).digest())
    if "101" not in status_line or exp not in hdrs:
        writer.close(); raise RuntimeError(f"WS upgrade rejected: {status_line}")
    return reader, writer

async def sleep_until_closed(ev: asyncio.Event, delay: float) -> None:
    if delay > 0:
        try: await asyncio.wait_for(ev.wait(), timeout=delay)
        except asyncio.TimeoutError: pass

def http_json(method: str, url: str, token: str | None, body: dict | None, insecure: bool, timeout: float = 8.0) -> tuple[int, dict]:
    ctx = ssl._create_unverified_context() if insecure and url.startswith("https") else None
    headers = {"Accept": "application/json", **({"Authorization": f"Bearer {token}"} if token else {})}
    raw_body = None
    if body is not None:
        headers.update({"Content-Type": "application/json", "Idempotency-Key": str(uuid.uuid4())})
        raw_body = json.dumps(body).encode("utf-8")
    try:
        with urllib.request.urlopen(urllib.request.Request(url, data=raw_body, headers=headers, method=method), timeout=timeout, context=ctx) as resp:
            txt = resp.read().decode("utf-8"); return resp.status, (json.loads(txt) if txt else {})
    except urllib.error.HTTPError as err:
        txt = err.read().decode("utf-8", errors="replace")
        return err.code, (json.loads(txt) if txt.startswith("{") else {"raw": txt})

def check_http_health(http_url: str, insecure: bool) -> float:
    t0 = time.perf_counter()
    st, _ = http_json("GET", f"{http_url.rstrip('/')}/healthz", None, None, insecure, timeout=5.0)
    if st != 200: raise RuntimeError(f"/healthz returned HTTP {st}")
    return (time.perf_counter() - t0) * 1000.0

def http_register_or_login(http_url: str, username: str, password: str, device_id: str, insecure: bool) -> TokenTarget:
    base, payload = http_url.rstrip("/"), {"username": username, "password": password, "device_id": device_id}
    st, body = http_json("POST", f"{base}/api/v1/auth/login", None, payload, insecure)
    if st not in (200, 201): st, body = http_json("POST", f"{base}/api/v1/auth/register", None, payload, insecure)
    if st not in (200, 201) or "access_token" not in body: raise RuntimeError(f"auth failed HTTP {st}: {body}")
    jwt = str(body["access_token"])
    return TokenTarget(jwt=jwt, device_id=device_id, user_id=str(body.get("user_id") or decode_jwt_claims(jwt).get("sub") or ""))

def decode_jwt_claims(token: str) -> dict:
    try:
        b64 = token.split(".")[1]
        return json.loads(base64.urlsafe_b64decode(b64 + "=" * (-len(b64) % 4)).decode("utf-8"))
    except Exception: return {}

def load_tokens_jsonl(path: str, default_conv_id: str = "", require_user_id: bool = False) -> list[TokenTarget]:
    with open(path, "r", encoding="utf-8") as fh: rows = [json.loads(ln) for ln in fh if ln.strip()]
    out: list[TokenTarget] = []
    for r in rows:
        jwt = str(r.get("access_token") or r.get("jwt") or ""); claims = decode_jwt_claims(jwt)
        uid, did, cid = str(r.get("user_id") or claims.get("sub") or ""), str(r.get("device_id") or claims.get("did") or ""), str(r.get("conversation_id") or default_conv_id or "")
        if not (jwt and did) or (require_user_id and not uid):
            raise ValueError("tokens-file JSONL requires jwt, device_id" + (", user_id" if require_user_id else ""))
        out.append(TokenTarget(jwt=jwt, device_id=did, conversation_id=cid, user_id=uid))
    if not out: raise ValueError("tokens-file is empty")
    return out

def percentile(sorted_vals: list[float], pct: float) -> float:
    return sorted_vals[min(len(sorted_vals) - 1, max(0, int((len(sorted_vals) * pct + 99.9999) // 100) - 1))] if sorted_vals else 0.0

def latency_summary(samples: list[float]) -> tuple[float, float, float, float]:
    s = sorted(samples); return percentile(s, 50), percentile(s, 95), percentile(s, 99), (s[-1] if s else 0.0)

def sample_pid_rss_mb(pid: int) -> float:
    proc_path = f"/proc/{pid}/status"
    if os.path.exists(proc_path):
        with open(proc_path, "r", encoding="utf-8", errors="ignore") as f:
            for line in f:
                if line.startswith("VmRSS:"): return float(line.split()[1]) / 1024.0
    if sys.platform == "win32":
        out = subprocess.check_output(["tasklist", "/FI", f"PID eq {pid}", "/FO", "CSV", "/NH"], text=True)
        for part in out.strip().splitlines():
            cols = [c.strip('"') for c in part.split('","')]
            if len(cols) >= 5:
                kb = re.sub(r"[^\d]", "", cols[4]); return float(kb) / 1024.0 if kb else 0.0
    return 0.0

def scan_logs_for_pii(paths: list[str]) -> list[str]:
    rxs = [("jwt", re.compile(r"eyJ[A-Za-z0-9_-]{12,}\.[A-Za-z0-9_-]{12,}")), ("bearer", re.compile(r"Bearer\s+[A-Za-z0-9._-]{16,}")), ("raw_sdp", re.compile(r"v=0\\r\\no=|a=fingerprint:")), ("email", re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"))]
    hits: list[str] = []
    for p in paths:
        if os.path.exists(p):
            with open(p, "r", encoding="utf-8", errors="ignore") as f:
                for idx, line in enumerate(f, 1): hits.extend(f"{p}:{idx}:{k}" for k, rx in rxs if rx.search(line))
    return hits

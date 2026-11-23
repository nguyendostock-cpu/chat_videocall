#!/usr/bin/env python3
"""Zero-dependency Phase 2 load & TURN/L4-SNI/SSRF verification harness (VPS 2 GB)."""
from __future__ import annotations
import argparse, asyncio, base64, hashlib, hmac, ipaddress, json, os, socket, ssl, struct, sys, time, uuid, zlib
import urllib.error, urllib.parse, urllib.request
from dataclasses import dataclass, field

WS_GUID, STUN_COOKIE = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11", 0x2112A442
SDP_OFFER_SENTINEL = "v=0\r\no=- 1 1 IN IP4 198.51.100.10\r\ns=-\r\na=fingerprint:sha-256 P2P_LOAD_OFFER_PII_SENTINEL\r\n"
SDP_ANSWER_SENTINEL = "v=0\r\no=- 2 1 IN IP4 198.51.100.11\r\ns=-\r\na=fingerprint:sha-256 P2P_LOAD_ANSWER_PII_SENTINEL\r\n"
ICE_CAND_SENTINEL = "candidate:1 1 UDP 2122252543 198.51.100.20 54400 typ host P2P_LOAD_ICE_PII_SENTINEL"
ERROR_CODE_NAMES = ("UNSPECIFIED", "INVALID_INPUT", "UNAUTHENTICATED", "SESSION_REVOKED", "SESSION_COMPROMISED", "FORBIDDEN", "NOT_FOUND", "CONFLICT", "RATE_LIMITED", "PAYLOAD_TOO_LARGE", "QUOTA_EXCEEDED", "MEDIA_EXPIRED", "SYNC_GAP_EXPIRED", "TIMELINE_EPOCH_RESET", "UPGRADE_REQUIRED", "ROOM_CAPACITY_REACHED", "SERVICE_UNAVAILABLE", "INTERNAL")

@dataclass
class TokenTarget:
    user_id: str; device_id: str; jwt: str; conversation_id: str
@dataclass
class TurnReport:
    udp_stun_ok: bool = False; udp_alloc_ok: bool = False; udp_relayed_addr: str = ""
    udp_deny_loopback_403: bool = False; udp_deny_rfc1918_403: bool = False
    tcp_stun_ok: bool = False; tls_sni_stun_ok: bool = False; tls_sni_alloc_ok: bool = False
    tls_sni_relayed_addr: str = ""; tls_sni_deny_loopback_403: bool = False
    tls_sni_deny_rfc1918_403: bool = False; error: str = ""
@dataclass
class Stats:
    connected: int = 0; authenticated: int = 0; connect_failures: int = 0; auth_failures: int = 0
    frames_sent: int = 0; acks_received: int = 0; send_failures: int = 0; error_frames: int = 0
    close_1008: int = 0; early_closes: int = 0; ice_http_ok: int = 0
    calls_invited: int = 0; calls_ringing: int = 0; calls_answered: int = 0
    ice_relayed: int = 0; media_updates_relayed: int = 0; calls_hungup: int = 0
    call_failures: int = 0; call_events_delivered: int = 0
    rtt_ms_samples: list[float] = field(default_factory=list)
    call_setup_ms_samples: list[float] = field(default_factory=list)
    errors: list[str] = field(default_factory=list)
    def record_error(self, msg: str) -> None:
        if len(self.errors) < 15: self.errors.append(msg)

def encode_varint(value: int) -> bytes:
    v, out = value & 0xFFFFFFFFFFFFFFFF, bytearray()
    while True:
        b, v = v & 0x7F, v >> 7; out.append(b | 0x80 if v else b)
        if not v: return bytes(out)
def decode_varint(buf: bytes, pos: int) -> tuple[int, int]:
    result, shift = 0, 0
    while pos < len(buf):
        b = buf[pos]; pos += 1; result |= (b & 0x7F) << shift
        if not (b & 0x80): return result, pos
        shift += 7
        if shift >= 70: raise ValueError("varint overflow")
    raise ValueError("truncated varint")
def _f_var(fno: int, val: int) -> bytes: return encode_varint(fno << 3) + encode_varint(val)
def _f_bytes(fno: int, data: bytes) -> bytes: return encode_varint((fno << 3) | 2) + encode_varint(len(data)) + data
def _f_str(fno: int, text: str) -> bytes: return _f_bytes(fno, text.encode("utf-8"))
def iter_fields(buf: bytes):
    pos, end = 0, len(buf)
    while pos < end:
        tag, pos = decode_varint(buf, pos); fno, wt = tag >> 3, tag & 0x07
        if wt == 0: val, pos = decode_varint(buf, pos); yield fno, wt, val
        elif wt in (1, 5): sz = 8 if wt == 1 else 4; yield fno, wt, buf[pos : pos + sz]; pos += sz
        elif wt == 2: ln, pos = decode_varint(buf, pos); yield fno, wt, buf[pos : pos + ln]; pos += ln
        else: raise ValueError(f"unsupported wire_type={wt}")
def encode_envelope(corr_id: int, body_field: int, body_bytes: bytes) -> bytes:
    parts = [_f_var(1, corr_id)] if corr_id else []
    return b"".join([*parts, _f_var(2, int(time.time() * 1000)), _f_bytes(3, _f_bytes(body_field, body_bytes))])
def decode_envelope(raw: bytes) -> tuple[int, int | None, bytes]:
    corr_id, bf, bb = 0, None, b""
    for fno, wt, val in iter_fields(raw):
        if fno == 1 and wt == 0: corr_id = int(val)
        elif fno == 3 and wt == 2:
            for pfno, pwt, pval in iter_fields(bytes(val)):
                if pwt == 2: bf, bb = pfno, bytes(pval)
    return corr_id, bf, bb
def decode_first_str(raw: bytes, target_fno: int = 1) -> str:
    for fno, wt, val in iter_fields(raw):
        if fno == target_fno and wt == 2: return bytes(val).decode("utf-8", errors="replace")
    return ""
def decode_error_frame(raw: bytes) -> str:
    code, msg = 0, ""
    for fno, wt, val in iter_fields(raw):
        if fno == 1 and wt == 0: code = int(val)
        elif fno == 2 and wt == 2: msg = bytes(val).decode("utf-8", errors="replace")
    return f"{ERROR_CODE_NAMES[code] if 0 <= code < len(ERROR_CODE_NAMES) else f'CODE_{code}'}: {msg}"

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
async def open_ws(parsed: urllib.parse.ParseResult, ssl_ctx: ssl.SSLContext | None, timeout: float = 8.0):
    host, port = parsed.hostname or "127.0.0.1", parsed.port or (443 if parsed.scheme == "wss" else 80)
    reader, writer = await asyncio.wait_for(asyncio.open_connection(host, port, ssl=ssl_ctx), timeout=timeout)
    key = base64.b64encode(os.urandom(16)).decode("ascii")
    req = (f"GET {parsed.path or '/v1/ws'} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\n"
           f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n")
    writer.write(req.encode("ascii")); await asyncio.wait_for(writer.drain(), timeout=timeout)
    hdrs = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), timeout=timeout)
    exp = base64.b64encode(hashlib.sha1(f"{key}{WS_GUID}".encode("ascii")).digest())
    if b"101" not in hdrs.split(b"\r\n", 1)[0] or exp not in hdrs:
        writer.close(); raise RuntimeError("WS upgrade rejected")
    return reader, writer
def http_json(method: str, url: str, token: str | None, body: dict | None, insecure: bool) -> tuple[int, dict]:
    ctx = ssl._create_unverified_context() if insecure and url.startswith("https") else None
    headers = {"Accept": "application/json", **({"Authorization": f"Bearer {token}"} if token else {})}
    raw_body = None
    if body is not None:
        headers.update({"Content-Type": "application/json", "Idempotency-Key": str(uuid.uuid4())})
        raw_body = json.dumps(body).encode("utf-8")
    try:
        with urllib.request.urlopen(urllib.request.Request(url, data=raw_body, headers=headers, method=method), timeout=8, context=ctx) as resp:
            txt = resp.read().decode("utf-8"); return resp.status, (json.loads(txt) if txt else {})
    except urllib.error.HTTPError as err:
        txt = err.read().decode("utf-8", errors="replace")
        return err.code, (json.loads(txt) if txt.startswith("{") else {"raw": txt})
def build_stun_msg(msg_type: int, tx_id: bytes, attrs: list[tuple[int, bytes]], lt_key: bytes | None = None) -> bytes:
    body = bytearray()
    for atype, aval in attrs:
        body.extend(struct.pack("!HH", atype, len(aval)) + aval + (b"\x00" * ((4 - (len(aval) % 4)) % 4)))
    if lt_key is not None:
        mi = hmac.new(lt_key, struct.pack("!HHI12s", msg_type, len(body) + 24, STUN_COOKIE, tx_id) + body, hashlib.sha1).digest()
        body.extend(struct.pack("!HH", 0x0008, 20) + mi)
    fp = (zlib.crc32(struct.pack("!HHI12s", msg_type, len(body) + 8, STUN_COOKIE, tx_id) + body) ^ 0x5354554E) & 0xFFFFFFFF
    body.extend(struct.pack("!HHI", 0x8028, 4, fp))
    return struct.pack("!HHI12s", msg_type, len(body), STUN_COOKIE, tx_id) + bytes(body)
def parse_stun_msg(buf: bytes) -> dict:
    if len(buf) < 20: raise ValueError("short STUN packet")
    mtype, mlen, cookie, tx_id = struct.unpack("!HHI12s", buf[:20])
    if cookie != STUN_COOKIE: raise ValueError("bad STUN cookie")
    out: dict = {"type": mtype, "tx_id": tx_id, "err": 0, "realm": "", "nonce": b"", "relayed": "", "mapped": ""}
    pos, end = 20, min(len(buf), 20 + mlen)
    while pos + 4 <= end:
        atype, alen = struct.unpack("!HH", buf[pos : pos + 4]); aval = buf[pos + 4 : pos + 4 + alen]
        pos += 4 + alen + ((4 - (alen % 4)) % 4)
        if atype == 0x0014: out["realm"] = aval.decode("utf-8", "replace")
        elif atype == 0x0015: out["nonce"] = aval
        elif atype == 0x0009 and len(aval) >= 4: out["err"] = (aval[2] & 0x07) * 100 + aval[3]
        elif atype in (0x0016, 0x0020) and len(aval) >= 8 and aval[1] == 0x01:
            port = struct.unpack("!H", aval[2:4])[0] ^ 0x2112
            ip_s = str(ipaddress.IPv4Address(struct.unpack("!I", aval[4:8])[0] ^ STUN_COOKIE))
            out["relayed" if atype == 0x0016 else "mapped"] = f"{ip_s}:{port}"
    return out

def _xor_peer_ipv4(ip_str: str, port: int = 9000) -> bytes:
    return struct.pack("!BBHI", 0, 0x01, (port ^ 0x2112) & 0xFFFF, int(ipaddress.IPv4Address(ip_str)) ^ STUN_COOKIE)
async def _run_turn_flow(rpc, username: str, credential: str) -> tuple[bool, bool, str, bool, bool]:
    req_t = (0x0019, struct.pack("!BBBB", 17, 0, 0, 0))
    r_bind = await rpc(build_stun_msg(0x0001, os.urandom(12), []))
    r_chal = await rpc(build_stun_msg(0x0003, os.urandom(12), [req_t]))
    if r_chal["type"] != 0x0113 or r_chal["err"] != 401: raise RuntimeError(f"TURN challenge unexpected: {r_chal}")
    realm, nonce = r_chal["realm"], r_chal["nonce"]
    lt_key = hashlib.md5(f"{username}:{realm}:{credential}".encode("utf-8")).digest()
    auth_a = [(0x0006, username.encode()), (0x0014, realm.encode()), (0x0015, nonce)]
    r_alloc = await rpc(build_stun_msg(0x0003, os.urandom(12), [req_t, *auth_a], lt_key))
    r_lo = await rpc(build_stun_msg(0x0008, os.urandom(12), [(0x0012, _xor_peer_ipv4("127.0.0.1")), *auth_a], lt_key))
    r_10 = await rpc(build_stun_msg(0x0008, os.urandom(12), [(0x0012, _xor_peer_ipv4("10.0.0.1")), *auth_a], lt_key))
    _ = await rpc(build_stun_msg(0x0004, os.urandom(12), [(0x000D, struct.pack("!I", 0)), *auth_a], lt_key))
    return (r_bind["type"] == 0x0101 and bool(r_bind["mapped"]), r_alloc["type"] == 0x0103 and bool(r_alloc["relayed"]), r_alloc["relayed"], r_lo["type"] == 0x0118 and r_lo["err"] == 403, r_10["type"] == 0x0118 and r_10["err"] == 403)
async def _stun_stream_rpc(reader: asyncio.StreamReader, writer: asyncio.StreamWriter, pkt: bytes) -> dict:
    writer.write(pkt); await asyncio.wait_for(writer.drain(), timeout=5.0)
    hdr = await asyncio.wait_for(reader.readexactly(20), timeout=5.0); _, mlen, _, _ = struct.unpack("!HHI12s", hdr)
    return parse_stun_msg(hdr + (await asyncio.wait_for(reader.readexactly(mlen), timeout=5.0) if mlen else b""))
async def verify_turn_all(args: argparse.Namespace, username: str, credential: str) -> TurnReport:
    rep = TurnReport()
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.settimeout(4.0); sock.connect((args.turn_host, args.turn_port))
            async def _udp_rpc(pkt: bytes) -> dict:
                def _io() -> dict: sock.send(pkt); return parse_stun_msg(sock.recv(2048))
                return await asyncio.to_thread(_io)
            rep.udp_stun_ok, rep.udp_alloc_ok, rep.udp_relayed_addr, rep.udp_deny_loopback_403, rep.udp_deny_rfc1918_403 = await _run_turn_flow(_udp_rpc, username, credential)
        r_tcp, w_tcp = await asyncio.wait_for(asyncio.open_connection(args.turn_host, args.turn_port), timeout=5.0)
        try:
            res_tcp = await _stun_stream_rpc(r_tcp, w_tcp, build_stun_msg(0x0001, os.urandom(12), []))
            rep.tcp_stun_ok = res_tcp["type"] == 0x0101 and bool(res_tcp["mapped"])
        finally: w_tcp.close()
        tls_ctx = ssl.create_default_context()
        if args.insecure: tls_ctx.check_hostname, tls_ctx.verify_mode = False, ssl.CERT_NONE
        r_tls, w_tls = await asyncio.wait_for(asyncio.open_connection(args.turns_host, args.turns_port, ssl=tls_ctx, server_hostname=args.turns_sni), timeout=6.0)
        try:
            rep.tls_sni_stun_ok, rep.tls_sni_alloc_ok, rep.tls_sni_relayed_addr, rep.tls_sni_deny_loopback_403, rep.tls_sni_deny_rfc1918_403 = await _run_turn_flow(lambda p: _stun_stream_rpc(r_tls, w_tls, p), username, credential)
        finally: w_tls.close()
    except Exception as exc: rep.error = f"{type(exc).__name__}: {exc}"
    return rep

@dataclass
class WsSession:
    idx: int; target: TokenTarget; is_call_actor: bool; writer: asyncio.StreamWriter | None = None
    write_lock: asyncio.Lock = field(default_factory=asyncio.Lock)
    hello_event: asyncio.Event = field(default_factory=asyncio.Event)
    closed_event: asyncio.Event = field(default_factory=asyncio.Event)
    pending_acks: dict[int, float] = field(default_factory=dict)
    call_inbox: asyncio.Queue[tuple[int, str]] = field(default_factory=asyncio.Queue)
    corr_seq: int = 1
    def next_corr(self) -> int: self.corr_seq += 1; return self.corr_seq
    async def send_proto(self, bf: int, body: bytes) -> int:
        cid = self.next_corr(); frame = build_ws_frame(0x2, encode_envelope(cid, bf, body))
        async with self.write_lock:
            assert self.writer is not None; self.writer.write(frame); await self.writer.drain()
        return cid

@dataclass
class LoadBarrier:
    total: int; duration: float; ready_event: asyncio.Event = field(default_factory=asyncio.Event)
    done: int = 0; deadline: list[float] = field(default_factory=lambda: [0.0])
    def mark(self) -> None:
        self.done += 1
        if self.done >= self.total: self.force_release()
    def force_release(self) -> None:
        if not self.ready_event.is_set():
            self.deadline[0] = time.monotonic() + self.duration; self.ready_event.set()

async def ws_reader_loop(reader: asyncio.StreamReader, sess: WsSession, stats: Stats, closing: list[bool]) -> None:
    frag = bytearray()
    while (fr := await read_ws_frame(reader)) is not None:
        fin, op, payload = fr
        if op == 0x9 and sess.writer is not None:
            async with sess.write_lock: sess.writer.write(build_ws_frame(0xA, payload)); await sess.writer.drain()
        elif op == 0x8:
            code = struct.unpack("!H", payload[:2])[0] if len(payload) >= 2 else 1005
            if not closing[0]:
                stats.early_closes += 1; stats.close_1008 += int(code == 1008); stats.record_error(f"WS[{sess.idx}] early close={code}")
            sess.closed_event.set(); return
        elif op in (0x0, 0x2):
            frag.extend(payload)
            if not fin: continue
            cid, bf, bb = decode_envelope(bytes(frag)); frag.clear()
            if bf == 2: sess.hello_event.set()
            elif bf == 25:
                t0 = sess.pending_acks.pop(cid, None); stats.acks_received += 1
                if t0 is not None: stats.rtt_ms_samples.append((time.perf_counter() - t0) * 1000.0)
            elif bf == 5: stats.error_frames += 1; stats.record_error(f"WS[{sess.idx}] ErrorFrame {decode_error_frame(bb)}")
            elif bf in (50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 61) and sess.is_call_actor: sess.call_inbox.put_nowait((bf, decode_first_str(bb, 1)))
            elif bf == 26 and sess.is_call_actor: stats.call_events_delivered += 1
    if not closing[0]: stats.early_closes += 1
    sess.closed_event.set()

async def _sleep_or_close(ev: asyncio.Event, delay: float) -> None:
    if delay > 0:
        try: await asyncio.wait_for(ev.wait(), timeout=delay)
        except asyncio.TimeoutError: pass

async def worker_client(sess: WsSession, parsed: urllib.parse.ParseResult, ssl_ctx: ssl.SSLContext | None, interval: float, barrier: LoadBarrier, stats: Stats) -> None:
    marked, closing = False, [False]
    try: reader, writer = await open_ws(parsed, ssl_ctx); sess.writer = writer; stats.connected += 1
    except Exception as exc: stats.connect_failures += 1; stats.record_error(f"connect[{sess.idx}]: {exc}"); barrier.mark(); return
    rtask = asyncio.create_task(ws_reader_loop(reader, sess, stats, closing))
    try:
        await sess.send_proto(1, b"".join([_f_var(1, 1), _f_str(2, sess.target.jwt), _f_str(3, sess.target.device_id), _f_var(4, 3), _f_str(5, "0.2.0-load")]))
        try: await asyncio.wait_for(sess.hello_event.wait(), timeout=6.0)
        except asyncio.TimeoutError: stats.auth_failures += 1; return
        stats.authenticated += 1; marked = True; barrier.mark(); await barrier.ready_event.wait(); stop_at = barrier.deadline[0]
        if sess.target.conversation_id and interval > 0:
            init_d = (sess.idx / max(1, barrier.total)) * interval; next_t = time.monotonic() + init_d
            await _sleep_or_close(sess.closed_event, min(init_d, max(0.0, stop_at - time.monotonic())))
            while time.monotonic() < stop_at and not sess.closed_event.is_set():
                now = time.monotonic()
                if now + 1e-4 < next_t: await _sleep_or_close(sess.closed_event, min(next_t - now, max(0.0, stop_at - now))); continue
                cid = sess.next_corr()
                mreq = b"".join([_f_str(1, sess.target.conversation_id), _f_str(2, str(uuid.uuid4())), _f_var(3, 1), _f_str(4, f"p2-msg-{sess.idx}-{cid}")])
                sess.pending_acks[cid] = time.perf_counter(); frame = build_ws_frame(0x2, encode_envelope(cid, 24, mreq))
                async with sess.write_lock: writer.write(frame); await writer.drain()
                stats.frames_sent += 1; next_t += interval; now = time.monotonic()
                await _sleep_or_close(sess.closed_event, min(max(0.0, next_t - now), max(0.0, stop_at - now)))
        else: await _sleep_or_close(sess.closed_event, max(0.0, stop_at - time.monotonic()))
        t_drain = time.monotonic() + 1.5
        while sess.pending_acks and time.monotonic() < t_drain and not sess.closed_event.is_set(): await asyncio.sleep(0.02)
    except Exception as exc: stats.send_failures += 1; stats.record_error(f"worker[{sess.idx}]: {exc}")
    finally:
        if not marked: barrier.mark()
        closing[0] = True; rtask.cancel()
        try:
            async with sess.write_lock: writer.write(build_ws_frame(0x8, struct.pack("!H", 1000))); await writer.drain()
        except Exception: pass
        writer.close()

async def _wait_signal(sess: WsSession, exp_bf: int, call_id: str, timeout: float = 8.0) -> None:
    deadline = time.monotonic() + timeout
    while (rem := deadline - time.monotonic()) > 0:
        bf, got_id = await asyncio.wait_for(sess.call_inbox.get(), timeout=rem)
        if got_id == call_id and bf in (53, 54, 56, 57, 58) and bf != exp_bf:
            raise RuntimeError(f"unexpected terminal/glare call frame bf={bf} call={call_id}")
        if bf == exp_bf and got_id == call_id: return
    raise TimeoutError(f"WS[{sess.idx}] timeout waiting bf={exp_bf} call={call_id}")
def _check_unexpected_inbox(sess: WsSession, call_id: str) -> None:
    kept: list[tuple[int, str]] = []
    while not sess.call_inbox.empty():
        bf, got_id = sess.call_inbox.get_nowait()
        if got_id == call_id and bf in (53, 54, 56, 57, 58): raise RuntimeError(f"unexpected terminal/glare call frame bf={bf} call={call_id}")
        kept.append((bf, got_id))
    for item in kept: sess.call_inbox.put_nowait(item)

async def run_call_pair(pair_idx: int, caller: WsSession, callee: WsSession, dm_id: str, http_url: str, insecure: bool, barrier: LoadBarrier, stats: Stats) -> None:
    await barrier.ready_event.wait()
    if not (caller.hello_event.is_set() and callee.hello_event.is_set()):
        stats.call_failures += 1; stats.record_error(f"call[{pair_idx}] unauthenticated peer"); return
    await asyncio.sleep(pair_idx * 0.03)
    try:
        st_ice, _ = await asyncio.to_thread(http_json, "GET", f"{http_url.rstrip('/')}/api/v1/calls/ice-servers", caller.target.jwt, None, insecure)
        if st_ice != 200: raise RuntimeError(f"ice-servers HTTP {st_ice}")
        stats.ice_http_ok += 1; call_id = f"p2-call-{pair_idx:03d}-{uuid.uuid4().hex[:8]}"; t0 = time.perf_counter()
        await caller.send_proto(50, b"".join([_f_str(1, call_id), _f_str(2, dm_id), _f_var(5, 2), _f_str(6, SDP_OFFER_SENTINEL)]))
        await _wait_signal(callee, 50, call_id); stats.calls_invited += 1
        await callee.send_proto(51, b"".join([_f_str(1, call_id), _f_str(2, callee.target.device_id)]))
        await _wait_signal(caller, 51, call_id); stats.calls_ringing += 1
        await callee.send_proto(52, b"".join([_f_str(1, call_id), _f_str(2, callee.target.device_id), _f_str(3, SDP_ANSWER_SENTINEL)]))
        await _wait_signal(caller, 52, call_id); await asyncio.sleep(0); _check_unexpected_inbox(callee, call_id); stats.calls_answered += 1
        stats.call_setup_ms_samples.append((time.perf_counter() - t0) * 1000.0)
        ice_pkt = b"".join([_f_str(1, call_id), _f_str(2, ICE_CAND_SENTINEL), _f_str(3, "0"), _f_var(4, 0)])
        await caller.send_proto(59, ice_pkt); await callee.send_proto(59, ice_pkt)
        await _wait_signal(callee, 59, call_id); await _wait_signal(caller, 59, call_id); stats.ice_relayed += 2
        await caller.send_proto(61, b"".join([_f_str(1, call_id), _f_var(2, 0), _f_var(3, 0), _f_var(4, 0), _f_var(5, 1)]))
        await _wait_signal(callee, 61, call_id); stats.media_updates_relayed += 1
        await asyncio.sleep(max(0.2, (barrier.deadline[0] - 2.5) - time.monotonic()))
        await caller.send_proto(55, b"".join([_f_str(1, call_id), _f_str(2, "NORMAL")]))
        await _wait_signal(callee, 55, call_id); stats.calls_hungup += 1
    except Exception as exc: stats.call_failures += 1; stats.record_error(f"call[{pair_idx}]: {exc}")

def load_targets(path: str) -> list[TokenTarget]:
    with open(path, "r", encoding="utf-8") as fh: rows = [json.loads(ln) for ln in fh if ln.strip()]
    out: list[TokenTarget] = []
    for r in rows:
        jwt = str(r.get("access_token") or r.get("jwt") or ""); claims = {}
        try: b64 = jwt.split(".")[1]; claims = json.loads(base64.urlsafe_b64decode(b64 + "=" * (-len(b64) % 4)).decode("utf-8"))
        except Exception: pass
        uid, did, cid = str(r.get("user_id") or claims.get("sub") or ""), str(r.get("device_id") or claims.get("did") or ""), str(r.get("conversation_id") or "")
        if not (jwt and uid and did): raise ValueError("token JSONL requires jwt, user_id, device_id")
        out.append(TokenTarget(uid, did, jwt, cid))
    return out

def pct(vals: list[float], p: float) -> float:
    return vals[min(len(vals) - 1, max(0, int((len(vals) * p + 99.9999) // 100) - 1))] if vals else 0.0

async def prepare_direct_rooms(http_url: str, targets: list[TokenTarget], calls: int, insecure: bool) -> list[str]:
    sem, dms = asyncio.Semaphore(10), [""] * calls
    async def _mk(k: int) -> None:
        async with sem:
            st, body = await asyncio.to_thread(http_json, "POST", f"{http_url.rstrip('/')}/api/v1/conversations", targets[2 * k].jwt, {"conv_type": "DIRECT", "member_user_ids": [targets[2 * k + 1].user_id]}, insecure)
            if st not in (200, 201) or "id" not in body: raise RuntimeError(f"create DIRECT[{k}] HTTP {st}: {body}")
            dms[k] = str(body["id"])
    await asyncio.gather(*(_mk(k) for k in range(calls))); return dms

async def run_all(args: argparse.Namespace) -> int:
    targets = load_targets(args.tokens_file)
    if len(targets) < max(1, args.calls * 2): print(f"[error] need >= {args.calls * 2} users", file=sys.stderr); return 1
    st_h, _ = await asyncio.to_thread(http_json, "GET", f"{args.http_url.rstrip('/')}/healthz", None, None, args.insecure)
    if st_h != 200: print(f"[error] /healthz returned {st_h}", file=sys.stderr); return 1
    st_ice, ice_body = await asyncio.to_thread(http_json, "GET", f"{args.http_url.rstrip('/')}/api/v1/calls/ice-servers", targets[0].jwt, None, args.insecure)
    if st_ice != 200: print(f"[error] /api/v1/calls/ice-servers returned {st_ice}: {ice_body}", file=sys.stderr); return 1
    turn_srv, turn_ok, stats = ice_body["ice_servers"][1], True, Stats(ice_http_ok=1)
    if not args.skip_turn:
        trep = await verify_turn_all(args, str(turn_srv["username"]), str(turn_srv["credential"]))
        if trep.error: stats.record_error(f"TURN/TLS-SNI error ({args.turns_host}:{args.turns_port} SNI={args.turns_sni}): {trep.error}")
        print(f"[turn] udp_stun={trep.udp_stun_ok} udp_alloc={trep.udp_alloc_ok}({trep.udp_relayed_addr}) udp_ssrf_403(127.0.0.1={trep.udp_deny_loopback_403},10.0.0.1={trep.udp_deny_rfc1918_403}) tcp_stun={trep.tcp_stun_ok} tls_sni_stun={trep.tls_sni_stun_ok} tls_sni_alloc={trep.tls_sni_alloc_ok}({trep.tls_sni_relayed_addr}) tls_sni_ssrf_403(127.0.0.1={trep.tls_sni_deny_loopback_403},10.0.0.1={trep.tls_sni_deny_rfc1918_403}) err={trep.error or 'none'}")
        turn_ok = all([trep.udp_stun_ok, trep.udp_alloc_ok, trep.udp_deny_loopback_403, trep.udp_deny_rfc1918_403, trep.tcp_stun_ok, trep.tls_sni_stun_ok, trep.tls_sni_alloc_ok, trep.tls_sni_deny_loopback_403, trep.tls_sni_deny_rfc1918_403])
        if args.turn_only: return 0 if turn_ok else 1
    dms = await prepare_direct_rooms(args.http_url, targets, args.calls, args.insecure) if args.calls > 0 else []
    parsed = urllib.parse.urlparse(args.ws_url)
    ssl_ctx = ssl.create_default_context() if parsed.scheme == "wss" else None
    if ssl_ctx and args.insecure: ssl_ctx.check_hostname, ssl_ctx.verify_mode = False, ssl.CERT_NONE
    interval = (args.connections / args.rate) if args.rate > 0 else 0.0
    barrier = LoadBarrier(args.connections, args.duration, deadline=[time.monotonic() + args.duration + 15.0])
    sessions = [WsSession(i, targets[i % len(targets)], i < args.calls * 2) for i in range(args.connections)]
    ws_tasks: list[asyncio.Task] = []
    for i, s in enumerate(sessions):
        ws_tasks.append(asyncio.create_task(worker_client(s, parsed, ssl_ctx, interval, barrier, stats)))
        if (i + 1) % 100 == 0: await asyncio.sleep(0.05)
    call_tasks = [asyncio.create_task(run_call_pair(k, sessions[2 * k], sessions[2 * k + 1], dms[k], args.http_url, args.insecure, barrier, stats)) for k in range(args.calls)]
    try: await asyncio.wait_for(barrier.ready_event.wait(), timeout=15.0)
    except asyncio.TimeoutError: barrier.force_release()
    await asyncio.gather(*call_tasks, *ws_tasks)
    rtts, csetups = sorted(stats.rtt_ms_samples), sorted(stats.call_setup_ms_samples)
    print(f"[summary] ws_target={args.connections} connected={stats.connected} authenticated={stats.authenticated} frames_sent={stats.frames_sent} acks_received={stats.acks_received} error_frames={stats.error_frames} close_1008={stats.close_1008} early_closes={stats.early_closes} chat_rtt_ms(p50={pct(rtts,50):.2f},p95={pct(rtts,95):.2f},p99={pct(rtts,99):.2f},max={(rtts[-1] if rtts else 0.0):.2f}) calls(target={args.calls},ice_http_ok={stats.ice_http_ok},invited={stats.calls_invited},ringing={stats.calls_ringing},answered={stats.calls_answered},ice_relayed={stats.ice_relayed},media_updates={stats.media_updates_relayed},hungup={stats.calls_hungup},failures={stats.call_failures},call_events={stats.call_events_delivered},setup_p95_ms={pct(csetups,95):.2f})")
    for e in stats.errors: print(f"[error-sample] {e}", file=sys.stderr)
    ok = (turn_ok and stats.connect_failures == 0 and stats.auth_failures == 0 and stats.send_failures == 0 and stats.error_frames == 0 and stats.close_1008 == 0 and stats.early_closes == 0 and stats.authenticated == args.connections and stats.call_failures == 0 and stats.calls_answered == args.calls and stats.calls_hungup == args.calls)
    return 0 if ok else 1

def main() -> int:
    p = argparse.ArgumentParser(description="Phase 2 VPS 2 GB WS + 150 msg/s + 30 P2P Calls + coturn/L4-SNI harness")
    p.add_argument("--http-url", default="http://127.0.0.1:8080"); p.add_argument("--ws-url", default="ws://127.0.0.1:8080/v1/ws")
    p.add_argument("--tokens-file", required=True); p.add_argument("--connections", type=int, default=2000)
    p.add_argument("--rate", type=float, default=150.0); p.add_argument("--calls", type=int, default=30)
    p.add_argument("--duration", type=float, default=25.0); p.add_argument("--turn-host", default="127.0.0.1")
    p.add_argument("--turn-port", type=int, default=3478); p.add_argument("--turns-host", default="127.0.0.1")
    p.add_argument("--turns-port", type=int, default=9443); p.add_argument("--turns-sni", default="turn.example.com")
    p.add_argument("--insecure", action="store_true"); p.add_argument("--skip-turn", action="store_true"); p.add_argument("--turn-only", action="store_true")
    return asyncio.run(run_all(p.parse_args()))

if __name__ == "__main__":
    raise SystemExit(main())

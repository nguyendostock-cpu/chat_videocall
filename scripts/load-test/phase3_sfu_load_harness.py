#!/usr/bin/env python3
"""Phase 3 VPS 4 GB mixed load harness (stdlib only, <= 400 lines, WP-28a).

Target: 5,000 WS + 150-300 msg/s + 30-50 P2P + 5-10 SFU rooms (3-16 peers) with UDP RTP/SRTP.
Budgets: Cluster Peak RSS <= 3,000 MB, SFU JOIN P95 <= 2.0 s, CPU/core <= 70%, 0% PII in logs.
"""
from __future__ import annotations

import argparse, asyncio, base64, http.client, json, os, re, socket, ssl, struct, subprocess, sys, time, urllib.parse, uuid
from dataclasses import dataclass, field


def enc_varint(v: int) -> bytes:
    v, out = v & 0xFFFFFFFFFFFFFFFF, bytearray()
    while True:
        b, v = v & 0x7F, v >> 7
        out.append(b | 0x80 if v else b)
        if not v:
            return bytes(out)


def dec_varint(buf: bytes, pos: int) -> tuple[int, int]:
    res = shift = 0
    while pos < len(buf):
        b = buf[pos]
        pos += 1
        res |= (b & 0x7F) << shift
        if not (b & 0x80):
            return res, pos
        shift += 7
    raise ValueError("truncated varint")


def f_var(fno: int, val: int) -> bytes:
    return enc_varint(fno << 3) + enc_varint(val)


def f_bytes(fno: int, data: bytes | str) -> bytes:
    raw = data.encode("utf-8") if isinstance(data, str) else data
    return enc_varint((fno << 3) | 2) + enc_varint(len(raw)) + raw


def iter_fields(raw: bytes):
    pos = 0
    while pos < len(raw):
        tag, pos = dec_varint(raw, pos)
        fno, wt = tag >> 3, tag & 0x7
        if wt == 0:
            val, pos = dec_varint(raw, pos)
            yield fno, val
        elif wt == 2:
            ln, pos = dec_varint(raw, pos)
            yield fno, raw[pos : pos + ln]
            pos += ln
        elif wt in (1, 5):
            step = 8 if wt == 1 else 4
            yield fno, raw[pos : pos + step]
            pos += step
        else:
            break


def enc_envelope(corr: int, body_fno: int, body: bytes) -> bytes:
    parts = [f_var(1, corr)] if corr else []
    return b"".join([*parts, f_var(2, int(time.time() * 1000)), f_bytes(3, f_bytes(body_fno, body))])


def dec_envelope(raw: bytes) -> tuple[int, int | None, bytes]:
    corr, bfno, bbytes = 0, None, b""
    for fno, val in iter_fields(raw):
        if fno == 1:
            corr = int(val)
        elif fno == 3:
            for bfn, bv in iter_fields(val):
                bfno, bbytes = bfn, bytes(bv)
                break
    return corr, bfno, bbytes


def dec_sfu_resp(raw: bytes) -> dict:
    for fno, val in iter_fields(raw):
        if fno == 3 and val:
            return json.loads(val.decode("utf-8"))
    return {}


def build_srtp_packet(ssrc: int, seq: int, payload: bytes) -> bytes:
    hdr = struct.pack(">BBHII", 0x91, 0xE0, seq & 0xFFFF, (seq * 960) & 0xFFFFFFFF, ssrc & 0xFFFFFFFF)
    csrc_ext = struct.pack(">IHH", 0x10203040, 0xBEDE, 2) + bytes([0x10, 0x90, 0x20, 0x22, 0, 0, 0, 0])
    return hdr + csrc_ext + payload


def ws_pack(opcode: int, payload: bytes) -> bytes:
    mask, n = os.urandom(4), len(payload)
    if n < 126:
        hdr = bytes([0x80 | opcode, 0x80 | n])
    elif n < 65536:
        hdr = struct.pack(">BBH", 0x80 | opcode, 0xFE, n)
    else:
        hdr = struct.pack(">BBQ", 0x80 | opcode, 0xFF, n)
    return hdr + mask + bytes(b ^ mask[i & 3] for i, b in enumerate(payload))


async def ws_recv_frame(reader: asyncio.StreamReader) -> tuple[int, bytes]:
    b1, b2 = await reader.readexactly(2)
    op, ln = b1 & 0x0F, b2 & 0x7F
    if ln == 126:
        (ln,) = struct.unpack(">H", await reader.readexactly(2))
    elif ln == 127:
        (ln,) = struct.unpack(">Q", await reader.readexactly(8))
    if b2 & 0x80:
        mk = await reader.readexactly(4)
        data = await reader.readexactly(ln)
        return op, bytes(b ^ mk[i & 3] for i, b in enumerate(data))
    return op, await reader.readexactly(ln)


class WsClient:
    def __init__(self, rec: dict):
        self.user_id, self.device_id = rec["user_id"], rec["device_id"]
        self.conv_id, self.token = rec["conversation_id"], rec["access_token"]
        self.reader: asyncio.StreamReader | None = None
        self.writer: asyncio.StreamWriter | None = None
        self.pending: dict[int, asyncio.Future] = {}
        self.corr, self._rx_task, self._lock = 1, None, asyncio.Lock()

    async def connect(self, host: str, port: int, path: str, ssl_ctx: ssl.SSLContext | None) -> None:
        self.reader, self.writer = await asyncio.open_connection(host, port, ssl=ssl_ctx)
        key = base64.b64encode(os.urandom(16)).decode()
        self.writer.write((
            f"GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\n"
            f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        ).encode("ascii"))
        await self.writer.drain()
        raw_hdr = await self.reader.readuntil(b"\r\n\r\n")
        if b"101" not in raw_hdr.split(b"\r\n", 1)[0]:
            raise RuntimeError(f"WS upgrade failed: {raw_hdr[:80]!r}")
        hello = b"".join([f_var(1, 1), f_bytes(2, self.token), f_bytes(3, self.device_id), f_var(4, 3), f_bytes(5, "0.3.0")])
        await self.send_raw(enc_envelope(1, 1, hello))
        while True:
            op, data = await ws_recv_frame(self.reader)
            if op == 2 and dec_envelope(data)[1] == 2:
                break
        self._rx_task = asyncio.create_task(self._pump())

    async def _pump(self) -> None:
        try:
            assert self.reader is not None
            while True:
                op, data = await ws_recv_frame(self.reader)
                if op == 8:
                    break
                if op == 9:
                    await self.send_frame(10, data)
                elif op == 2:
                    corr, bfno, body = dec_envelope(data)
                    fut = self.pending.pop(corr, None)
                    if fut and not fut.done():
                        fut.set_result((bfno, body))
        except Exception:
            pass

    async def send_frame(self, opcode: int, payload: bytes) -> None:
        if self.writer:
            async with self._lock:
                self.writer.write(ws_pack(opcode, payload))
                await self.writer.drain()

    async def send_raw(self, payload: bytes) -> None:
        await self.send_frame(2, payload)

    async def rpc(self, body_fno: int, body: bytes, timeout: float = 5.0) -> tuple[int | None, bytes]:
        self.corr += 1
        c, fut = self.corr, asyncio.get_running_loop().create_future()
        self.pending[c] = fut
        await self.send_raw(enc_envelope(c, body_fno, body))
        return await asyncio.wait_for(fut, timeout=timeout)

    async def sfu_ctrl(self, room_id: str, action: str, join_tok: str = "", params: dict | None = None) -> dict:
        body_json = {"call_join_token": join_tok} if action == "JOIN" and params is None else (params or {})
        jp = json.dumps(body_json).encode("utf-8")
        msg = b"".join([f_bytes(1, room_id), f_bytes(2, action), f_bytes(3, join_tok), f_bytes(4, jp)])
        bfno, bbytes = await self.rpc(64, msg)
        if bfno == 5:
            raise RuntimeError(f"SFU ErrorFrame on {action}")
        return dec_sfu_resp(bbytes)

    async def close(self) -> None:
        if self._rx_task:
            self._rx_task.cancel()
        if self.writer:
            try:
                self.writer.close()
            except Exception:
                pass


@dataclass
class Metrics:
    ws_connected: int = 0
    msgs_sent: int = 0
    p2p_started: int = 0
    sfu_join_ms: list[float] = field(default_factory=list)
    udp_sent: int = 0
    udp_recv: int = 0
    errors: int = 0
    peak_rss_mb: float = 0.0
    peak_cpu_pct: float = 0.0


def post_sfu_token(http_url: str, token: str, call_id: str, conv_id: str) -> tuple[str, str]:
    u = urllib.parse.urlparse(http_url)
    cls = http.client.HTTPSConnection if u.scheme == "https" else http.client.HTTPConnection
    conn = cls(u.hostname, u.port or (443 if u.scheme == "https" else 80), timeout=10)
    body = json.dumps({"conversation_id": conv_id, "can_publish": True, "can_screen_share": False, "ttl_secs": 300})
    conn.request("POST", f"/api/v1/calls/{call_id}/sfu-token", body, {"Authorization": f"Bearer {token}", "Content-Type": "application/json"})
    resp = conn.getresponse()
    raw = resp.read()
    conn.close()
    if resp.status != 200:
        raise RuntimeError(f"sfu-token {resp.status}: {raw[:120]!r}")
    data = json.loads(raw)
    return data["room_id"], data["call_join_token"]


def sample_pid_rss_mb(pid: int) -> float:
    proc_path = f"/proc/{pid}/status"
    if os.path.exists(proc_path):
        with open(proc_path, "r", encoding="utf-8", errors="ignore") as f:
            for line in f:
                if line.startswith("VmRSS:"):
                    return float(line.split()[1]) / 1024.0
    if sys.platform == "win32":
        out = subprocess.check_output(["tasklist", "/FI", f"PID eq {pid}", "/FO", "CSV", "/NH"], text=True)
        for part in out.strip().splitlines():
            cols = [c.strip('"') for c in part.split('","')]
            if len(cols) >= 5:
                kb = re.sub(r"[^\d]", "", cols[4])
                return float(kb) / 1024.0 if kb else 0.0
    return 0.0


def scan_logs_for_pii(paths: list[str]) -> list[str]:
    rxs = [
        ("jwt", re.compile(r"eyJ[A-Za-z0-9_-]{12,}\.[A-Za-z0-9_-]{12,}")),
        ("bearer", re.compile(r"Bearer\s+[A-Za-z0-9._-]{16,}")),
        ("raw_sdp", re.compile(r"v=0\\r\\no=|a=fingerprint:")),
        ("email", re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")),
    ]
    hits = []
    for p in paths:
        if os.path.exists(p):
            with open(p, "r", encoding="utf-8", errors="ignore") as f:
                for idx, line in enumerate(f, 1):
                    hits.extend(f"{p}:{idx}:{k}" for k, rx in rxs if rx.search(line))
    return hits


def bind_udp() -> socket.socket:
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setblocking(False)
    s.bind(("127.0.0.1", 0))
    return s


async def run_sfu_room(room_idx: int, peers: list[WsClient], args: argparse.Namespace, m: Metrics) -> None:
    call_id, conv_id, pub = f"load-sfu-{room_idx}-{uuid.uuid4().hex[:8]}", peers[0].conv_id, peers[0]
    try:
        room_id, pub_tok = await asyncio.to_thread(post_sfu_token, args.http_url, pub.token, call_id, conv_id)
        t0 = time.perf_counter()
        await pub.sfu_ctrl(room_id, "JOIN", pub_tok)
        m.sfu_join_ms.append((time.perf_counter() - t0) * 1000.0)
        pub_sock = bind_udp()
        tr_p = await pub.sfu_ctrl(room_id, "CREATE_TRANSPORT", "", {"direction": "send"})
        sfu_addr = (tr_p["local_ip"], int(tr_p["local_port"]))
        await pub.sfu_ctrl(room_id, "CONNECT_TRANSPORT", "", {"transport_id": tr_p["transport_id"], "remote_ip": "127.0.0.1", "remote_port": pub_sock.getsockname()[1]})
        prod_id = (await pub.sfu_ctrl(room_id, "PRODUCE", "", {"transport_id": tr_p["transport_id"], "kind": "video", "ssrc": 0x5000 + room_idx}))["producer_id"]
        sub_socks = []
        for sub in peers[1:]:
            _, sub_tok = await asyncio.to_thread(post_sfu_token, args.http_url, sub.token, call_id, conv_id)
            ts = time.perf_counter()
            await sub.sfu_ctrl(room_id, "JOIN", sub_tok)
            m.sfu_join_ms.append((time.perf_counter() - ts) * 1000.0)
            ss = bind_udp()
            tr_s = await sub.sfu_ctrl(room_id, "CREATE_TRANSPORT", "", {"direction": "recv"})
            await sub.sfu_ctrl(room_id, "CONNECT_TRANSPORT", "", {"transport_id": tr_s["transport_id"], "remote_ip": "127.0.0.1", "remote_port": ss.getsockname()[1]})
            await sub.sfu_ctrl(room_id, "CONSUME", "", {"transport_id": tr_s["transport_id"], "producer_id": prod_id})
            sub_socks.append(ss)
        deadline, seq = time.monotonic() + min(args.duration, 15.0), 1
        while time.monotonic() < deadline:
            pub_sock.sendto(build_srtp_packet(0x5000 + room_idx, seq, b"LOAD_SRTP_FRAME"), sfu_addr)
            m.udp_sent += 1
            seq += 1
            await asyncio.sleep(0.05)
            for ss in sub_socks:
                while True:
                    try:
                        ss.recvfrom(2048)
                        m.udp_recv += 1
                    except BlockingIOError:
                        break
        pub_sock.close()
        for ss in sub_socks:
            ss.close()
    except Exception:
        m.errors += 1


async def run_load(args: argparse.Namespace) -> int:
    with open(args.tokens_file, "r", encoding="utf-8") as f:
        records = [json.loads(line) for line in f if line.strip()]
    clients = [WsClient(records[i % len(records)]) for i in range(args.connections)]
    u = urllib.parse.urlparse(args.ws_url)
    ssl_ctx = ssl._create_unverified_context() if u.scheme == "wss" and args.insecure else (ssl.create_default_context() if u.scheme == "wss" else None)
    host, port, path = u.hostname or "127.0.0.1", u.port or (443 if u.scheme == "wss" else 80), u.path or "/v1/ws"
    sem, m = asyncio.Semaphore(128), Metrics()

    async def connect_one(c: WsClient) -> None:
        async with sem:
            try:
                await c.connect(host, port, path, ssl_ctx)
                m.ws_connected += 1
            except Exception:
                m.errors += 1

    await asyncio.gather(*(connect_one(c) for c in clients))
    live = [c for c in clients if c.writer is not None]

    async def msg_pump() -> None:
        interval, end, i = 1.0 / max(args.rate, 1.0), time.monotonic() + args.duration, 0
        while time.monotonic() < end and live:
            c = live[i % len(live)]
            i += 1
            msg = b"".join([f_bytes(1, c.conv_id), f_bytes(2, str(uuid.uuid4())), f_var(3, 1), f_bytes(4, "load ping")])
            asyncio.create_task(c.send_raw(enc_envelope(9000 + i, 24, msg)))
            m.msgs_sent += 1
            await asyncio.sleep(interval)

    async def p2p_pump() -> None:
        for i in range(min(args.p2p_calls, len(live) // 2)):
            c, cid = live[i * 2], f"p2p-{i}-{uuid.uuid4().hex[:6]}"
            inv = b"".join([f_bytes(1, cid), f_bytes(2, c.conv_id), f_var(5, 2), f_bytes(6, "v=0")])
            await c.send_raw(enc_envelope(500 + i, 50, inv))
            m.p2p_started += 1

    by_conv: dict[str, list[WsClient]] = {}
    for c in live:
        by_conv.setdefault(c.conv_id, []).append(c)
    groups = [g for g in by_conv.values() if len(g) >= args.sfu_peers_min]
    sfu_tasks = [asyncio.create_task(run_sfu_room(r, groups[r][: args.sfu_peers_max], args, m)) for r in range(min(args.sfu_rooms, len(groups)))]

    async def resource_sampler() -> None:
        t0, c0, end = time.monotonic(), os.times(), time.monotonic() + args.duration
        while time.monotonic() < end:
            m.peak_rss_mb = max(m.peak_rss_mb, sum(sample_pid_rss_mb(p) for p in args.pids))
            t1, c1 = time.monotonic(), os.times()
            cpu = ((c1.user - c0.user + c1.system - c0.system) / (max(t1 - t0, 0.1) * max(os.cpu_count() or 1, 1))) * 100.0
            m.peak_cpu_pct, t0, c0 = max(m.peak_cpu_pct, cpu), t1, c1
            await asyncio.sleep(1.0)

    await asyncio.gather(msg_pump(), p2p_pump(), resource_sampler(), *sfu_tasks)
    await asyncio.gather(*(c.close() for c in live))

    s_lat = sorted(m.sfu_join_ms)
    join_p95 = s_lat[int(0.95 * (len(s_lat) - 1))] if s_lat else 0.0
    pii_hits = scan_logs_for_pii(args.log_files)
    report = {
        "ws_connected": m.ws_connected, "msgs_sent": m.msgs_sent, "p2p_started": m.p2p_started,
        "sfu_joins": len(s_lat), "sfu_join_p95_ms": round(join_p95, 2), "udp_packets_sent": m.udp_sent,
        "udp_packets_received": m.udp_recv, "cluster_peak_rss_mb": round(m.peak_rss_mb, 2),
        "cpu_core_pct": round(m.peak_cpu_pct, 2), "pii_leak_count": len(pii_hits), "errors": m.errors,
    }
    print(json.dumps(report, indent=2))
    budget_ok = m.peak_rss_mb <= args.max_rss_mb and join_p95 <= args.max_join_p95_ms and m.peak_cpu_pct <= args.max_cpu_pct and not pii_hits
    return 1 if (args.require_budgets and not budget_ok) else 0


def parse_args() -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Phase 3 VPS 4 GB SFU+WS+P2P mixed load harness")
    for flg, df, kw in [
        ("--http-url", "http://127.0.0.1:8080", {}), ("--ws-url", "ws://127.0.0.1:8080/v1/ws", {}),
        ("--connections", 5000, {"type": int}), ("--rate", 200.0, {"type": float}),
        ("--p2p-calls", 40, {"type": int}), ("--sfu-rooms", 8, {"type": int}),
        ("--sfu-peers-min", 3, {"type": int}), ("--sfu-peers-max", 16, {"type": int}),
        ("--duration", 30.0, {"type": float}), ("--max-rss-mb", 3000.0, {"type": float}),
        ("--max-join-p95-ms", 2000.0, {"type": float}), ("--max-cpu-pct", 70.0, {"type": float}),
    ]:
        p.add_argument(flg, default=df, **kw)
    p.add_argument("--tokens-file", required=True)
    p.add_argument("--pids", type=int, nargs="*", default=[])
    p.add_argument("--log-files", nargs="*", default=[])
    p.add_argument("--require-budgets", action="store_true")
    p.add_argument("--insecure", action="store_true")
    return p.parse_args()


if __name__ == "__main__":
    raise SystemExit(asyncio.run(run_load(parse_args())))

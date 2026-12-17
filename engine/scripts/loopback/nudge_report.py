#!/usr/bin/env python3
"""Decoder nudge report (engine patch 0022) from pvclient traces (PVCLIENT_TRACE, frame type 2 =
nudge) and, optionally, the engine's per-frame trace (PYROVISION_TIMING_TRACE, nudge=1).

    nudge_report.py [--engine ENGINE_TRACE] [--kbps TARGET] TRACE [TRACE ...]

Per client trace: real frames and nudges received, frame rate and the longest gaps between real
frames (nudges skipped), real and nudge kbps from encoded sizes, nudge size percentiles, each
nudge's delay after its frame, frame numbers lost, simulated losses, IDRs.
With the engine trace (session matched by frame number and RTP timestamp): UDP payload kbps
from the packets sent (1408-byte datagrams: 1392-byte packets plus the 16-byte RTP header, no
encryption, as pvclient asks), and per real frame header -> last packet sent and the packet
queue wait, to compare with a run without nudges.
"""
import argparse
import statistics
import sys

DATAGRAM = 1392 + 16


def pct(v, q):
    s = sorted(v)
    if not s:
        return float("nan")
    return s[min(len(s) - 1, int(round((len(s) - 1) * q / 100.0)))]


def parse_client(path):
    rows = []
    for line in open(path):
        if line.startswith("#"):
            continue
        f = line.split()
        if len(f) < 8:
            continue
        rows.append({"t": float(f[0]), "frame": int(f[1]), "type": int(f[2]), "bytes": int(f[3]),
                     "rtp": int(f[7]), "loss": "LOSS" in f[8:]})
    return rows


def parse_engine(path):
    sessions, cur, last = [], {}, None
    for line in open(path):
        if not line.startswith("kind=rtp "):
            continue
        rec = dict(tok.partition("=")[::2] for tok in line.split()[1:])
        try:
            frame = int(rec["frame"])
        except (KeyError, ValueError):
            continue
        if last is not None and frame <= last:
            sessions.append(cur)
            cur = {}
        last = frame
        r = {"rtp": int(rec.get("rtp", -1)), "nudge": rec.get("nudge") == "1", "idr": rec.get("idr") == "1"}
        for k in ("send_ns", "header_ns", "enqueue_ns", "pop_ns", "bytes", "packets", "wire_bytes"):
            if k in rec and rec[k] not in ("", "none"):
                r[k] = int(rec[k])
        cur[frame] = r
    if cur:
        sessions.append(cur)
    return sessions


def report(path, engine_sessions, target_kbps):
    rows = parse_client(path)
    if len(rows) < 2:
        print(f"== {path}: too few frames")
        return
    real = [r for r in rows if r["type"] != 2]
    nudges = [r for r in rows if r["type"] == 2]
    dur = (rows[-1]["t"] - rows[0]["t"]) / 1e3
    by_frame = {r["frame"]: r for r in rows}
    gaps = [(b["t"] - a["t"]) for a, b in zip(real, real[1:])]
    after = [n["t"] - by_frame[n["frame"] - 1]["t"] for n in nudges if n["frame"] - 1 in by_frame
             and by_frame[n["frame"] - 1]["type"] != 2]
    lost = sum(b["frame"] - a["frame"] - 1 for a, b in zip(rows, rows[1:]) if b["frame"] > a["frame"] + 1)
    real_kbps = sum(r["bytes"] for r in real) * 8 / dur / 1e3
    nudge_kbps = sum(r["bytes"] for r in nudges) * 8 / dur / 1e3
    print(f"== {path.split('/')[-1]}: {dur:.1f} s, {len(real)} frames ({len(real) / dur:.1f} fps), "
          f"{len(nudges)} nudges, {sum(r['type'] == 1 for r in real)} IDR, {lost} frame numbers lost, "
          f"{sum(r['loss'] for r in rows)} simulated losses")
    print(f"   real frames: {real_kbps:.0f} kbps encoded" + (f" ({real_kbps / target_kbps * 100:.1f} % of {target_kbps})" if target_kbps else "")
          + f"; gap p50 {pct(gaps, 50):.2f} p99 {pct(gaps, 99):.2f} max {max(gaps):.2f} ms")
    if nudges:
        nb = [r["bytes"] for r in nudges]
        print(f"   nudges: {nudge_kbps:.1f} kbps encoded; bytes p50 {pct(nb, 50)} p95 {pct(nb, 95)} max {max(nb)}; "
              f"arrived after their frame p50 {pct(after, 50):.2f} p95 {pct(after, 95):.2f} ms; "
              f"real + nudges {real_kbps + nudge_kbps:.0f} kbps")
    if not engine_sessions:
        return
    keys = {(r["frame"], r["rtp"]) for r in rows}
    eng = max(engine_sessions, key=lambda s: sum((f, e["rtp"]) in keys for f, e in s.items()))
    first, last = rows[0]["frame"], rows[-1]["frame"]
    sel = {f: e for f, e in eng.items() if first <= f <= last}
    if not sel:
        print("   engine: no matching session")
        return
    er = [e for e in sel.values() if not e["nudge"]]
    en = [e for e in sel.values() if e["nudge"]]
    # wire_bytes= when the trace has it (engines with short nudge packets), else full packets
    wire = lambda es: sum(e["wire_bytes"] if "wire_bytes" in e else e.get("packets", 0) * DATAGRAM for e in es) * 8 / dur / 1e3
    send = [(e["send_ns"] - e["header_ns"]) / 1e6 for e in er if "header_ns" in e]
    queue = [(e["pop_ns"] - e["enqueue_ns"]) / 1e6 for e in er if "pop_ns" in e]
    print(f"   engine: UDP payload {wire(er):.0f} kbps for frames + {wire(en):.0f} for nudges "
          f"({statistics.mean([e.get('packets', 0) for e in en]) if en else 0:.1f} packets per nudge); "
          f"real frames header->sent p50 {pct(send, 50):.3f} p99 {pct(send, 99):.3f} ms, queue wait p50 {pct(queue, 50):.3f} p99 {pct(queue, 99):.3f} ms")
    if en:
        gap = [(e["send_ns"] - sel[f - 1]["send_ns"]) / 1e6 for f, e in sel.items() if e["nudge"] and f - 1 in sel]
        print(f"   engine: nudge sent after its frame p50 {pct(gap, 50):.2f} p95 {pct(gap, 95):.2f} ms")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--engine")
    ap.add_argument("--kbps", type=int, default=0, help="the encoder bitrate the session asked for")
    ap.add_argument("traces", nargs="+")
    a = ap.parse_args()
    sessions = parse_engine(a.engine) if a.engine else []
    for t in a.traces:
        report(t, sessions, a.kbps)


if __name__ == "__main__":
    sys.exit(main())

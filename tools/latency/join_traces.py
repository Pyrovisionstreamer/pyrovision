#!/usr/bin/env python3
"""Join the engine's per-frame trace with a client's by frame number (latency-measurement.md 3.4).

    join_traces.py --engine ENGINE_TRACE [--pvclient PVCLIENT_TRACE] [--tv FRAMETRACE_CSV]
                   [--sf SF_LATENCY_LOG] [--csv per-frame.csv] [--json summary.json]

Inputs
  --engine   the engine's PYROVISION_TIMING_TRACE file (engine release 7+, patch 0019): one
             "kind=rtp frame=... rtp=... send_ns=... header_ns=... ..." record per frame sent.
             Times are the PC's CLOCK_MONOTONIC (std::chrono::steady_clock) in ns.
  --pvclient a pvclient trace (engine/scripts/test-loopback.sh, PVCLIENT_TRACE): the loopback
             client on the same PC, so its CLOCK_MONOTONIC is the engine's clock.
  --tv       a TV frame trace (ca.pyrovision.tv.stream.FrameTrace CSV, Settings > Advanced >
             Frame trace); its "# hosttime" lines (link GET /v1/time) give the PC clock offset.
  --sf       tools/latency/sf_latency.sh output (SurfaceFlinger --latency samples from the TV):
             the actual present fence per frame, matched on the time the app asked for.

Clocks
  - The library's receive/enqueue times (LiGetMicroseconds, CLOCK_MONOTONIC_RAW from its first
    call) go to CLOCK_MONOTONIC through the "# clock" pairs of each client trace, interpolated
    piecewise linearly (the two clocks drift apart by NTP slewing).
  - TV CLOCK_MONOTONIC to PC CLOCK_MONOTONIC: from the /v1/time samples, each burst (samples
    less than 2 s apart) keeps its smallest-round-trip sample; the offset is interpolated
    linearly between bursts. Error: about +-(path asymmetry)/2.

Stages (ms, per frame; the engine's names in brackets)
  H     capture (screencopy ready) -> frame header           header_ns - raw_ns
  Hq    of which: packet queue wait (encoder -> broadcast)   pop_ns - enqueue_ns
  S     header -> last packet sent (FEC, pacing)             send_ns - header_ns
  N     last packet sent -> frame complete on the client     enqueue (client) - send_ns
  A     first packet -> frame complete on the client          enqueue - receive (client clock only)
  W     frame complete -> handed to the decoder               submit - enqueue (client clock only)
  D     decoder: submit -> output buffer                       output - submit (TV)
  K     output -> releaseOutputBuffer (pacing hold)            release - output (TV)
  P     release -> shown: onFrameRendered, or with --sf the present fence

The frame join key is the frame number; the RTP timestamp must match too, and mismatches are
reported (a trace from another session, or frame numbers that restarted). An engine trace
covering several sessions is split where frame numbers restart, and the session that matches
the client best is used. Decoder nudges (engine patch 0022: engine "nudge=1", TV status "nudge",
pvclient type 2) are near-empty repeats of the frame before them that are never shown: they are
left out of the per-frame rows.
"""
import argparse
import bisect
import json
import math
import re
import statistics
import sys

INT64_MAX = 9223372036854775807
BURST_GAP_NS = 2_000_000_000


# ------------------------------------------------------------------ parsing

def parse_engine(lines):
    """kind=rtp records -> list of sessions, each a dict frame -> record (ints, ns).

    Records naming their session (session=, engine patch 0023) are grouped by it, so two
    clients streaming at once stay apart; restarting frame numbers still start a new session
    (the engine reuses session addresses), and split older records too."""
    sessions, cur, last = [], {}, None
    by_session = {}  # session= value -> [frames dict, last frame]
    for line in lines:
        if not line.startswith("kind=rtp "):
            continue
        rec = {}
        for tok in line.split()[1:]:
            k, _, v = tok.partition("=")
            rec[k] = v
        try:
            frame = int(rec["frame"])
        except (KeyError, ValueError):
            continue
        key = rec.get("session")
        if key is not None:
            entry = by_session.get(key)
            if entry is None or frame <= entry[1]:
                entry = by_session[key] = [{}, frame]
                sessions.append(entry[0])
            entry[1] = frame
            target = entry[0]
        else:
            if last is not None and frame <= last:
                sessions.append(cur)
                cur = {}
            last = frame
            target = cur
        r = {"frame": frame, "rtp": int(rec.get("rtp", -1))}
        for k in ("send_ns", "wall_ns", "header_ns", "host_us10", "enqueue_ns", "pop_ns", "bytes", "packets", "idr", "nudge"):
            if k in rec and rec[k] not in ("", "none"):
                r[k] = int(rec[k])
        if "raw_ns" in rec:
            r["source_ns"], r["source"] = int(rec["raw_ns"]), "capture"
        elif "frame_ns" in rec:
            r["source_ns"], r["source"] = int(rec["frame_ns"]), "frame"
        elif "synthetic_ns" in rec:
            r["source_ns"], r["source"] = int(rec["synthetic_ns"]), "synthetic"
        target[frame] = r
    if cur:
        sessions.append(cur)
    return sessions


def _kv(line):
    return {k: int(v) for k, _, v in (t.partition("=") for t in line.split() if "=" in t)}


def parse_pvclient(lines):
    """-> (frames: dict frame -> record, clock pairs [(li_us, mono_ns)])."""
    frames, pairs = {}, []
    for line in lines:
        if line.startswith("# clock"):
            kv = _kv(line)
            pairs.append((kv["li_us"], kv["mono_ns"]))
            continue
        if line.startswith("#"):
            continue
        f = line.split()
        if len(f) < 4:
            continue
        r = {"frame": int(f[1]), "type": int(f[2]), "bytes": int(f[3]), "client_ns": int(round(float(f[0]) * 1e6))}
        if len(f) >= 8 and f[4] != "LOSS":
            r.update(host_ms=float(f[4]), receive_us=int(f[5]), enqueue_us=int(f[6]), rtp=int(f[7]))
        frames.setdefault(r["frame"], r)
    return frames, pairs


def parse_tv(lines):
    """-> (frames: dict frame -> record, clock pairs, host time samples [(t0, rx, tx, t3)], meta)."""
    frames, pairs, host, meta, cols = {}, [], [], "", None
    for line in lines:
        line = line.rstrip("\n")
        if line.startswith("# pyrovision frametrace"):
            meta = line[len("# pyrovision frametrace"):].strip()
        elif line.startswith("# clock"):
            kv = _kv(line)
            pairs.append((kv["li_us"], kv["mono_ns"]))
        elif line.startswith("# hosttime"):
            kv = _kv(line)
            host.append((kv["t0_ns"], kv["rx_ns"], kv["tx_ns"], kv["t3_ns"]))
        elif line.startswith("#") or not line:
            continue
        elif cols is None:
            cols = line.split(",")
        else:
            v = line.split(",")
            r = {}
            for k, x in zip(cols, v):
                r[k] = x if k == "status" else int(x)
            frames.setdefault(r["frame"], r)
    return frames, pairs, host, meta


def parse_sf(lines):
    """SurfaceFlinger --latency rows -> dict desired_present_ns -> actual_present_ns."""
    out = {}
    for line in lines:
        f = line.split()
        if len(f) != 3 or not all(x.isdigit() for x in f):
            continue
        desired, actual, _ready = (int(x) for x in f)
        if desired == 0 or actual == 0 or actual == INT64_MAX or desired == INT64_MAX:
            continue
        out[desired] = actual
    return out


# ------------------------------------------------------------------ clocks

class Piecewise:
    """Piecewise-linear map through (x, y) points; extrapolates along the end segments (slope 1
    from a single point)."""

    def __init__(self, points):
        pts = sorted(set(points))
        if not pts:
            raise ValueError("no points")
        self.x = [p[0] for p in pts]
        self.y = [p[1] for p in pts]

    def __call__(self, x):
        xs, ys = self.x, self.y
        if len(xs) == 1:
            return ys[0] + (x - xs[0])
        i = bisect.bisect_right(xs, x)
        i = min(max(i, 1), len(xs) - 1)
        x0, x1, y0, y1 = xs[i - 1], xs[i], ys[i - 1], ys[i]
        return y0 + (y1 - y0) * (x - x0) / (x1 - x0)


def li_to_mono(pairs):
    """LiGetMicroseconds -> CLOCK_MONOTONIC ns, from (li_us, mono_ns) pairs."""
    if not pairs:
        return None
    pw = Piecewise([(li * 1000, mono) for li, mono in pairs])
    return lambda li_us: pw(li_us * 1000)


def host_offset(samples):
    """-> (function tv_ns -> host_ns - tv_ns, [(tv_mid, offset, rtt) per burst]) or (None, [])."""
    good = []
    for t0, rx, tx, t3 in samples:
        rtt = (t3 - t0) - (tx - rx)
        if rtt >= 0:
            good.append((t0, rtt, ((rx - t0) + (tx - t3)) / 2, t0 + (t3 - t0) / 2))
    good.sort()
    bursts, cur = [], []
    for s in good:
        if cur and s[0] - cur[-1][0] > BURST_GAP_NS:
            bursts.append(cur)
            cur = []
        cur.append(s)
    if cur:
        bursts.append(cur)
    best = []
    for b in bursts:
        s = min(b, key=lambda s: s[1])
        best.append((s[3], s[2], s[1]))
    if not best:
        return None, []
    if len(best) == 1:
        off = best[0][1]
        return (lambda tv_ns: off), best
    pw = Piecewise([(mid, off) for mid, off, _ in best])
    # between bursts: linear; outside: hold the end value (drift extrapolation is riskier)
    lo, hi = best[0][0], best[-1][0]
    return (lambda tv_ns: pw(min(max(tv_ns, lo), hi))), best


# ------------------------------------------------------------------ join

def pick_session(sessions, client):
    """The engine session with the most (frame, rtp) matches."""
    best, best_n = None, -1
    for s in sessions:
        n = sum(1 for f, r in client.items() if f in s and r.get("rtp") is not None and s[f]["rtp"] == r["rtp"])
        if n > best_n:
            best, best_n = s, n
    return best or {}, max(best_n, 0)


def ms(a, b):
    return (a - b) / 1e6 if a is not None and b is not None else None


def join(engine_sessions, client, kind, to_mono=None, offset=None, sf=None):
    """Per-frame rows (dicts of stage -> ms) and the rtp mismatch count."""
    eng, matched = pick_session(engine_sessions, client) if engine_sessions else ({}, 0)
    rows, mismatches = [], 0
    for frame in sorted(client):
        c = client[frame]
        e = eng.get(frame)
        if (e is not None and e.get("nudge")) or c.get("status") == "nudge" or (kind == "pvclient" and c.get("type") == 2):
            continue
        row = {"frame": frame}
        if e is not None and c.get("rtp") is not None and e["rtp"] != c["rtp"]:
            mismatches += 1
            continue
        recv = enq = None
        if to_mono and c.get("receive_us") is not None:
            recv, enq = to_mono(c["receive_us"]), to_mono(c["enqueue_us"])
        if e is not None:
            if e.get("source") in ("capture", "frame") and "header_ns" in e:
                row["H"] = ms(e["header_ns"], e["source_ns"])
            if "pop_ns" in e:
                row["Hq"] = ms(e["pop_ns"], e["enqueue_ns"])
            if "header_ns" in e:
                row["S"] = ms(e["send_ns"], e["header_ns"])
            row["host_us10"] = e.get("host_us10")
            row["idr"] = e.get("idr")
            if enq is not None:
                host_enq = enq if kind == "pvclient" else (enq + offset(enq) if offset else None)
                if host_enq is not None:
                    row["N"] = ms(host_enq, e["send_ns"])
        if recv is not None:
            row["A"] = ms(enq, recv)
        if kind == "pvclient" and enq is not None:
            row["W"] = ms(c["client_ns"], enq)
        if kind == "tv":
            if enq is not None and c.get("submit_ns"):
                row["W"] = ms(c["submit_ns"], enq)
            if c.get("output_ns") and c.get("submit_ns"):
                row["D"] = ms(c["output_ns"], c["submit_ns"])
            if c.get("release_ns") and c.get("output_ns") and not c.get("status", "").startswith("pw-"):
                row["K"] = ms(c["release_ns"], c["output_ns"])
            present = None
            if sf and c.get("target_ns") and c["target_ns"] in sf:
                present = sf[c["target_ns"]]
                row["P_source"] = "sf"
            elif c.get("rendered_ns"):
                present = c["rendered_ns"]
                row["P_source"] = "rendered"
            if present and c.get("release_ns"):
                row["P"] = ms(present, c["release_ns"])
            row["status"] = c.get("status")
        rows.append(row)
    return rows, mismatches, matched, len(eng)


STAGES = ["H", "Hq", "S", "N", "A", "W", "D", "K", "P"]
TOTAL = ["H", "S", "N", "W", "D", "K", "P"]


def pct(values, q):
    s = sorted(values)
    if not s:
        return math.nan
    k = (len(s) - 1) * q / 100.0
    lo, hi = math.floor(k), math.ceil(k)
    return s[lo] + (s[hi] - s[lo]) * (k - lo)


def summarise(rows):
    out = {}
    for st in STAGES:
        v = [r[st] for r in rows if r.get(st) is not None]
        if v:
            out[st] = {"n": len(v), "mean": statistics.fmean(v), "p50": pct(v, 50), "p95": pct(v, 95),
                       "min": min(v), "max": max(v)}
    complete = [r for r in rows if all(r.get(st) is not None for st in TOTAL if st in out)]
    if complete and any(st in out for st in TOTAL):
        tot = [sum(r[st] for st in TOTAL if st in out) for r in complete]
        out["total"] = {"n": len(tot), "mean": statistics.fmean(tot), "p50": pct(tot, 50), "p95": pct(tot, 95),
                        "min": min(tot), "max": max(tot), "stages": [st for st in TOTAL if st in out]}
    return out


def print_summary(name, summary, file=sys.stdout):
    print("%s:" % name, file=file)
    print("  %-6s %6s %8s %8s %8s %8s %8s" % ("stage", "n", "mean", "p50", "p95", "min", "max"), file=file)
    for st in STAGES + ["total"]:
        s = summary.get(st)
        if s:
            print("  %-6s %6d %8.3f %8.3f %8.3f %8.3f %8.3f" % (st, s["n"], s["mean"], s["p50"], s["p95"], s["min"], s["max"]),
                  file=file)
    if "total" in summary:
        stacked = " + ".join("%s %.2f" % (st, summary[st]["mean"]) for st in summary["total"]["stages"])
        print("  stacked mean: %s = %.2f ms" % (stacked, sum(summary[st]["mean"] for st in summary["total"]["stages"])),
              file=file)


def read_lines(path):
    with open(path) as f:
        return f.read().splitlines()


def run(args, out=sys.stdout):
    engine = parse_engine(read_lines(args.engine)) if args.engine else []
    result = {}
    all_rows = []
    if args.pvclient:
        frames, pairs = parse_pvclient(read_lines(args.pvclient))
        rows, mism, matched, eng_n = join(engine, frames, "pvclient", to_mono=li_to_mono(pairs))
        print("pvclient %s: %d frames, %d clock pairs; engine session %d frames, %d matched on frame+rtp, %d rtp mismatches"
              % (args.pvclient, len(frames), len(pairs), eng_n, matched, mism), file=out)
        s = summarise(rows)
        print_summary("pvclient (loopback: one clock)", s, out)
        result["pvclient"] = {"frames": len(frames), "matched": matched, "rtp_mismatches": mism, "stages": s}
        all_rows += [dict(r, client="pvclient") for r in rows]
    if args.tv:
        frames, pairs, host, meta = parse_tv(read_lines(args.tv))
        off, bursts = host_offset(host)
        sf = parse_sf(read_lines(args.sf)) if args.sf else None
        rows, mism, matched, eng_n = join(engine, frames, "tv", to_mono=li_to_mono(pairs), offset=off, sf=sf)
        print("tv %s (%s): %d frames, %d clock pairs, %d host-time samples in %d bursts%s; engine session %d frames, "
              "%d matched on frame+rtp, %d rtp mismatches"
              % (args.tv, meta, len(frames), len(pairs), len(host), len(bursts),
                 "" if not bursts else " (offset %.3f ms, best rtt %.2f ms)" % (bursts[0][1] / 1e6, min(b[2] for b in bursts) / 1e6),
                 eng_n, matched, mism), file=out)
        if sf is not None:
            print("  SurfaceFlinger: %d present fences, %d frames matched" % (len(sf), sum(1 for r in rows if r.get("P_source") == "sf")),
                  file=out)
        s = summarise(rows)
        print_summary("tv", s, out)
        result["tv"] = {"frames": len(frames), "matched": matched, "rtp_mismatches": mism, "bursts": len(bursts), "stages": s}
        all_rows += [dict(r, client="tv") for r in rows]
    if not args.pvclient and not args.tv and engine:
        rows = [{"frame": f, "H": ms(r.get("header_ns"), r.get("source_ns")) if r.get("source") != "synthetic" else None,
                 "Hq": ms(r.get("pop_ns"), r.get("enqueue_ns")), "S": ms(r.get("send_ns"), r.get("header_ns"))}
                for f, r in engine[-1].items()]
        s = summarise(rows)
        print("engine only, last of %d sessions: %d frames" % (len(engine), len(rows)), file=out)
        print_summary("engine", s, out)
        result["engine"] = {"frames": len(rows), "stages": s}
        all_rows += rows
    if args.csv:
        cols = ["client", "frame"] + STAGES + ["P_source", "host_us10", "idr", "status"]
        with open(args.csv, "w") as f:
            f.write(",".join(cols) + "\n")
            for r in all_rows:
                f.write(",".join("" if r.get(c) is None else ("%.4f" % r[c] if isinstance(r[c], float) else str(r[c]))
                                 for c in cols) + "\n")
    if args.json:
        with open(args.json, "w") as f:
            json.dump(result, f, indent=1)
    return result


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--engine")
    ap.add_argument("--pvclient")
    ap.add_argument("--tv")
    ap.add_argument("--sf")
    ap.add_argument("--csv")
    ap.add_argument("--json")
    args = ap.parse_args(argv)
    if not (args.engine or args.pvclient or args.tv):
        ap.error("give at least one trace")
    run(args)


if __name__ == "__main__":
    main()

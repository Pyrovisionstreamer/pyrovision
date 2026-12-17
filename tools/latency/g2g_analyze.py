#!/usr/bin/env python3
"""Glass-to-glass delay from a high-speed camera video of two screens.

The camera films the PC monitor that is being streamed (the reference) and the TV (or phone)
showing the stream, both running tools/latency/pattern.html. The pattern's marker flips
black/white; this script finds each flip on both screens, pairs them and reports the delay.

    g2g_analyze.py VIDEO [--capture-fps 240] [--csv out.csv] [--check out.png]
                   [--roi-ref x,y,w,h --roi-dut x,y,w,h] [--rs-readout-ms R]
                   [--press presses.txt] [--json out.json]

How it works (pure Python + ffmpeg, no packages):
  1. Timestamps: per-frame pts from the container (ffprobe packets). A slow-motion file
     tagged at 30 fps is rescaled with --capture-fps; without it the script refuses, because
     frame index x 1/240 is wrong for variable-rate phone files.
  2. Regions: ffmpeg builds a per-pixel max-min brightness map over the whole video at
     --grid px width (lagfun). Bright, solid, rectangular blobs are candidates; each is
     traced and the two that behave like a marker (long flat plateaus at two levels, several
     flips) are kept. The one whose flips come first is the reference (the PC). --roi-ref /
     --roi-dut override (pixels of the original video).
  3. Edges: each trace is thresholded with hysteresis; each flip is timed where the
     brightness crosses 50 % between its local before/after plateaus, linearly
     interpolated between camera frames (sub-frame).
  4. Pairing: the global lag is the one that pairs the most same-polarity flips (the
     marker's random 300-700 ms intervals make it unique); each reference flip is then
     paired with the nearest same-polarity flip on the other screen inside +-W.
  5. Output: per-event CSV, and n / mean / sd / p50 / p95 / min / max overall and per
     polarity (LCD rise and fall times differ).

--press FILE: camera frame numbers (or t=<seconds>) of controller presses, one per line,
marked by hand. Each press is paired with the next reference flip (input mode of the
pattern), giving press->PC and press->TV (input-to-photon).
"""
import argparse
import bisect
import csv
import json
import math
import os
import statistics
import subprocess
import sys
import tempfile


def die(msg):
    print("g2g_analyze: " + msg, file=sys.stderr)
    sys.exit(2)


def run(cmd):
    p = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if p.returncode != 0:
        die("command failed: %s\n%s" % (" ".join(cmd), p.stderr.decode(errors="replace")[-2000:]))
    return p.stdout


def read_pgm(path):
    data = open(path, "rb").read()
    fields, pos = [], 0
    while len(fields) < 4:
        while data[pos:pos + 1].isspace():
            pos += 1
        if data[pos:pos + 1] == b"#":
            pos = data.index(b"\n", pos) + 1
            continue
        end = pos
        while not data[end:end + 1].isspace():
            end += 1
        fields.append(data[pos:end])
        pos = end
    if fields[0] != b"P5" or int(fields[3]) > 255:
        die("unexpected PGM from ffmpeg: %s" % path)
    w, h = int(fields[1]), int(fields[2])
    pos += 1
    return w, h, data[pos:pos + w * h]


def percentile(values, q):
    if not values:
        return float("nan")
    s = sorted(values)
    k = (len(s) - 1) * q / 100.0
    lo, hi = math.floor(k), math.ceil(k)
    return s[lo] + (s[hi] - s[lo]) * (k - lo)


def stats(values):
    if not values:
        return {"n": 0}
    return {
        "n": len(values),
        "mean": statistics.fmean(values),
        "sd": statistics.stdev(values) if len(values) > 1 else 0.0,
        "min": min(values),
        "p50": percentile(values, 50),
        "p95": percentile(values, 95),
        "max": max(values),
    }


def fmt_stats(name, s):
    if s["n"] == 0:
        return "%-14s n=0" % name
    return "%-14s n=%-4d mean %6.1f  sd %5.1f  p50 %6.1f  p95 %6.1f  min %6.1f  max %6.1f ms" % (
        name, s["n"], s["mean"], s["sd"], s["p50"], s["p95"], s["min"], s["max"])


# ---------------------------------------------------------------------------------------
# Video access


def probe(video):
    out = json.loads(run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
                          "stream=width,height,avg_frame_rate,r_frame_rate,nb_frames", "-of", "json", video]))
    if not out.get("streams"):
        die("no video stream in %s" % video)
    return out["streams"][0]


def packet_pts(video):
    out = run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "packet=pts_time",
               "-of", "csv=p=0", video]).decode()
    pts = []
    for line in out.split():
        line = line.strip().rstrip(",")
        if line and line != "N/A":
            pts.append(float(line))
    pts.sort()
    return pts


def frame_geometry(video, grid):
    """Size of the decoded, autorotated frame and of the analysis grid."""
    with tempfile.TemporaryDirectory() as d:
        p = os.path.join(d, "f.pgm")
        run(["ffmpeg", "-v", "error", "-i", video, "-frames:v", "1", "-vf", "format=gray", "-y", p])
        fw, fh, _ = read_pgm(p)
    gw = min(grid, fw)
    gh = max(2, round(fh * gw / fw / 2) * 2)
    return fw, fh, gw, gh


def range_map(video, gw, gh):
    """Per-pixel max - min brightness over the whole video, on the analysis grid."""
    with tempfile.TemporaryDirectory() as d:
        p = os.path.join(d, "range.pgm")
        vf = ("scale=%d:%d:flags=area,format=gray,split[a][b];[a]lagfun=decay=1[mx];"
              "[b]negate,lagfun=decay=1,negate[mn];[mx][mn]blend=all_mode=difference" % (gw, gh))
        run(["ffmpeg", "-v", "error", "-i", video, "-filter_complex", vf, "-fps_mode", "passthrough",
             "-update", "1", "-y", p])
        w, h, data = read_pgm(p)
    if (w, h) != (gw, gh):
        die("range map size %dx%d, expected %dx%d" % (w, h, gw, gh))
    return data


def traces(video, gw, gh, rois):
    """Mean brightness of each ROI (grid coordinates x0, y0, x1, y1) for every frame."""
    cmd = ["ffmpeg", "-v", "error", "-i", video, "-map", "0:v:0", "-fps_mode", "passthrough",
           "-vf", "scale=%d:%d:flags=area,format=gray" % (gw, gh), "-f", "rawvideo", "-"]
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE)
    size = gw * gh
    out = [[] for _ in rois]
    areas = [max(1, (r[2] - r[0]) * (r[3] - r[1])) for r in rois]
    while True:
        buf = proc.stdout.read(size)
        if len(buf) < size:
            break
        for i, (x0, y0, x1, y1) in enumerate(rois):
            s = 0
            for y in range(y0, y1):
                o = y * gw
                s += sum(buf[o + x0:o + x1])
            out[i].append(s / areas[i])
    proc.wait()
    if proc.returncode != 0:
        die("ffmpeg decode failed")
    return out


def decoded_pts(video):
    """Presentation time of every decoded frame, as ffmpeg decodes them (edit lists applied)."""
    out = run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
               "frame=best_effort_timestamp_time", "-of", "csv=p=0", video]).decode()
    return [float(x.strip().rstrip(",")) for x in out.split() if x.strip().rstrip(",") not in ("", "N/A")]


def frame_times(video, n, capture_fps, allow_low_fps):
    pts = decoded_pts(video)
    if len(pts) != n:
        packets = packet_pts(video)
        pts = packets if len(packets) == n else None
    if pts is None:
        st = probe(video)
        num, den = (st.get("avg_frame_rate") or "0/1").split("/")
        nominal = float(num) / float(den) if float(den) else 0
        if not capture_fps and nominal < 100 and not allow_low_fps:
            die("the container runs at %.1f fps (slow-motion tag?): pass --capture-fps 240" % nominal)
        fps = capture_fps or nominal
        if not fps:
            die("no frame rate; pass --capture-fps")
        print("warning: no per-frame timestamps match the %d decoded frames; using frame index / %.2f fps" % (n, fps),
              file=sys.stderr)
        return [i / fps for i in range(n)], nominal, fps
    t0 = pts[0]
    pts = [p - t0 for p in pts]
    dts = [b - a for a, b in zip(pts, pts[1:]) if b > a]
    nominal = 1.0 / statistics.median(dts) if dts else 0
    scale = 1.0
    if capture_fps:
        if abs(nominal - capture_fps) / capture_fps > 0.05:
            scale = nominal / capture_fps
            print("note: container runs at %.2f fps, capture at %.2f fps: timestamps scaled by %.4f"
                  % (nominal, capture_fps, scale), file=sys.stderr)
    elif nominal < 100 and not allow_low_fps:
        die("the container runs at %.1f fps. A slow-motion file is often stored at 30 fps playback: "
            "pass --capture-fps 240 (or the real rate), or --allow-low-fps for a real-time video" % nominal)
    return [p * scale for p in pts], nominal, nominal / scale


# ---------------------------------------------------------------------------------------
# Region detection


def components(rmap, gw, gh, thr):
    seen = bytearray(gw * gh)
    comps = []
    for start in range(gw * gh):
        if seen[start] or rmap[start] < thr:
            continue
        stack = [start]
        seen[start] = 1
        area, x0, y0, x1, y1 = 0, gw, gh, 0, 0
        while stack:
            p = stack.pop()
            area += 1
            y, x = divmod(p, gw)
            x0, x1, y0, y1 = min(x0, x), max(x1, x), min(y0, y), max(y1, y)
            for q in (p - 1 if x > 0 else -1, p + 1 if x < gw - 1 else -1, p - gw, p + gw):
                if 0 <= q < gw * gh and not seen[q] and rmap[q] >= thr:
                    seen[q] = 1
                    stack.append(q)
        bw, bh = x1 - x0 + 1, y1 - y0 + 1
        comps.append({"area": area, "bbox": (x0, y0, x1 + 1, y1 + 1), "fill": area / (bw * bh)})
    return comps


def inner(bbox, frac=0.25):
    x0, y0, x1, y1 = bbox
    dx, dy = int((x1 - x0) * frac), int((y1 - y0) * frac)
    x0, y0, x1, y1 = x0 + dx, y0 + dy, x1 - dx, y1 - dy
    return (x0, y0, max(x1, x0 + 1), max(y1, y0 + 1))


def marker_score(trace):
    """How much a trace looks like the marker: two flat levels, several flips."""
    lo, hi = percentile(trace, 5), percentile(trace, 95)
    span = hi - lo
    if span < 8:
        return 0.0, 0
    near = sum(1 for v in trace if v < lo + 0.2 * span or v > hi - 0.2 * span) / len(trace)
    flips = len(hysteresis(trace, lo, hi))
    return near, flips


# ---------------------------------------------------------------------------------------
# Edge timing


def hysteresis(trace, lo, hi, low=0.3, high=0.7):
    span = hi - lo
    state = None
    edges = []
    for i, v in enumerate(trace):
        u = (v - lo) / span
        if state is None:
            if u > high:
                state = 1
            elif u < low:
                state = 0
            continue
        if state == 0 and u > high:
            state = 1
            edges.append((i, 1))
        elif state == 1 and u < low:
            state = 0
            edges.append((i, -1))
    return edges


def edges_timed(trace, times, min_hold_s=0.1):
    lo, hi = percentile(trace, 5), percentile(trace, 95)
    raw = hysteresis(trace, lo, hi)
    # drop flips that undo themselves faster than any marker state (glitches, reflections)
    clean = []
    for e in raw:
        if clean and times[e[0]] - times[clean[-1][0]] < min_hold_s and e[1] != clean[-1][1]:
            clean.pop()
            continue
        clean.append(e)
    out = []
    n = len(trace)
    for k, pol in clean:
        tk = times[k]
        before = [trace[j] for j in range(max(0, k - 40), k) if 0.020 <= tk - times[j] <= 0.080]
        after = [trace[j] for j in range(k, min(n, k + 40)) if 0.020 <= times[j] - tk <= 0.080]
        if not before:
            before = [trace[max(0, k - 3)]]
        if not after:
            after = [trace[min(n - 1, k + 2)]]
        b, a = statistics.median(before), statistics.median(after)
        if a == b:
            continue
        u = lambda j: (trace[j] - b) / (a - b)
        best = None
        for j in range(max(1, k - 12), min(n, k + 3)):
            if u(j - 1) < 0.5 <= u(j):
                if best is None or abs(j - k) < abs(best - k):
                    best = j
        if best is None:
            best = k
            frac = 0.0
        else:
            u0, u1 = u(best - 1), u(best)
            frac = (0.5 - u0) / (u1 - u0)
        t = times[best - 1] + frac * (times[best] - times[best - 1]) if best > 0 else times[best]
        out.append({"t": t, "pol": pol, "frame": k, "contrast": abs(a - b) / (hi - lo)})
    return out


# ---------------------------------------------------------------------------------------
# Pairing


def best_lag(ref, dut, max_lag=1.0, tol=0.020, step=0.001):
    by_pol = {1: sorted(e["t"] for e in dut if e["pol"] == 1), -1: sorted(e["t"] for e in dut if e["pol"] == -1)}
    best = (-1, 0.0)
    nsteps = int(max_lag / step)
    for s in range(-nsteps, nsteps + 1):
        lag = s * step
        hits = 0
        for e in ref:
            ts = by_pol[e["pol"]]
            i = bisect.bisect_left(ts, e["t"] + lag - tol)
            if i < len(ts) and ts[i] <= e["t"] + lag + tol:
                hits += 1
        if hits > best[0] or (hits == best[0] and abs(lag) < abs(best[1])):
            best = (hits, lag)
    return best[1], best[0]


def pair(ref, dut, lag, window):
    cands = []
    for i, e in enumerate(ref):
        for j, f in enumerate(dut):
            if f["pol"] == e["pol"] and abs(f["t"] - (e["t"] + lag)) <= window:
                cands.append((abs(f["t"] - (e["t"] + lag)), i, j))
    cands.sort()
    used_i, used_j, pairs = set(), set(), {}
    for _, i, j in cands:
        if i in used_i or j in used_j:
            continue
        used_i.add(i)
        used_j.add(j)
        pairs[i] = j
    return pairs


# ---------------------------------------------------------------------------------------


def parse_box(s, fw, fh, gw, gh):
    x, y, w, h = (float(v) for v in s.split(","))
    sx, sy = gw / fw, gh / fh
    return (int(x * sx), int(y * sy), max(int(x * sx) + 1, int((x + w) * sx)), max(int(y * sy) + 1, int((y + h) * sy)))


def write_check(video, path, t, boxes, fw, fh, gw, gh):
    sx, sy = fw / gw, fh / gh
    draws = []
    for (x0, y0, x1, y1), color in boxes:
        draws.append("drawbox=x=%d:y=%d:w=%d:h=%d:color=%s:t=3" % (
            x0 * sx, y0 * sy, max(1, (x1 - x0) * sx), max(1, (y1 - y0) * sy), color))
    run(["ffmpeg", "-v", "error", "-ss", "%.3f" % t, "-i", video, "-frames:v", "1", "-vf", ",".join(draws), "-y", path])


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("video")
    ap.add_argument("--capture-fps", type=float, help="the camera's real frame rate (e.g. 240) when the file is tagged otherwise")
    ap.add_argument("--allow-low-fps", action="store_true", help="accept a real-time video under 100 fps")
    ap.add_argument("--grid", type=int, default=480, help="analysis width in pixels (default 480)")
    ap.add_argument("--roi-ref", help="x,y,w,h of the reference (PC) marker, video pixels")
    ap.add_argument("--roi-dut", help="x,y,w,h of the device-under-test (TV) marker, video pixels")
    ap.add_argument("--ref-side", choices=["auto", "left", "right", "top", "bottom"], default="auto",
                    help="where the reference screen is in the picture (default: whichever flips first)")
    ap.add_argument("--max-lag", type=float, default=1000, help="largest delay searched, ms (default 1000)")
    ap.add_argument("--window", type=float, default=150, help="pairing window around the global lag, ms (default 150)")
    ap.add_argument("--rs-readout-ms", type=float, default=0.0,
                    help="camera rolling-shutter readout time top->bottom; corrects for the markers' height difference")
    ap.add_argument("--press", help="file of press frame numbers (or t=<s>) for input-to-photon")
    ap.add_argument("--csv", help="per-event CSV")
    ap.add_argument("--json", help="summary JSON")
    ap.add_argument("--check", help="PNG of a frame with the detected regions drawn (green = reference, red = TV)")
    a = ap.parse_args()

    fw, fh, gw, gh = frame_geometry(a.video, a.grid)
    if a.roi_ref or a.roi_dut:
        if not (a.roi_ref and a.roi_dut):
            die("give both --roi-ref and --roi-dut")
        rois = [parse_box(a.roi_ref, fw, fh, gw, gh), parse_box(a.roi_dut, fw, fh, gw, gh)]
        tr = traces(a.video, gw, gh, rois)
        chosen = [(rois[0], tr[0]), (rois[1], tr[1])]
        fixed_roles = True
    else:
        rmap = range_map(a.video, gw, gh)
        top = percentile(list(rmap), 99.5)
        if top < 30:
            die("nothing in the video changes brightness (max-min %.0f): is the pattern running?" % top)
        # The cutoff is relative to the brightest swing (usually the PC); a dimmer TV needs a
        # lower one. Noise blobs that pass a low cutoff fail marker_score.
        tried = []
        for frac in (0.5, 0.25, 0.15):
            comps = [c for c in components(rmap, gw, gh, top * frac) if c["area"] >= 12 and c["fill"] >= 0.5]
            comps.sort(key=lambda c: c["area"] * c["fill"], reverse=True)
            comps = comps[:8]
            tried = [inner(c["bbox"]) for c in comps]
            if len(comps) < 2:
                continue
            tr = traces(a.video, gw, gh, tried)
            scored = []
            for c, r, t in zip(comps, tried, tr):
                near, flips = marker_score(t)
                if near >= 0.8 and flips >= 4:
                    scored.append((c["area"] * near, r, t))
            scored.sort(key=lambda s: s[0], reverse=True)
            if len(scored) >= 2:
                break
        else:
            sx, sy = fw / gw, fh / gh
            for i, r in enumerate(tried):
                print("candidate %d: %d,%d,%d,%d" % (i, r[0] * sx, r[1] * sy, (r[2] - r[0]) * sx, (r[3] - r[1]) * sy),
                      file=sys.stderr)
            if a.check:
                write_check(a.video, a.check, 0, [(r, "yellow") for r in tried], fw, fh, gw, gh)
                print("candidates drawn in yellow in %s" % a.check, file=sys.stderr)
            die("fewer than two regions behave like the marker; read the boxes off a frame "
                "(--check draws the candidates) and pass --roi-ref/--roi-dut x,y,w,h")
        chosen = [(scored[0][1], scored[0][2]), (scored[1][1], scored[1][2])]
        fixed_roles = False
        if a.ref_side != "auto":
            fixed_roles = True
            key = {"left": lambda c: c[0][0], "right": lambda c: -c[0][0],
                   "top": lambda c: c[0][1], "bottom": lambda c: -c[0][1]}[a.ref_side]
            chosen.sort(key=key)

    n = len(chosen[0][1])
    times, container_fps, capture_fps = frame_times(a.video, n, a.capture_fps, a.allow_low_fps)
    ev = [edges_timed(t, times) for _, t in chosen]
    if len(ev[0]) < 2 or len(ev[1]) < 2:
        die("too few flips found (%d, %d)" % (len(ev[0]), len(ev[1])))
    lag, hits = best_lag(ev[0], ev[1], a.max_lag / 1000.0)
    if lag < 0 and not fixed_roles:
        chosen.reverse()
        ev.reverse()
        lag = -lag
    (ref_roi, _), (dut_roi, _) = chosen
    rs = 0.0
    if a.rs_readout_ms:
        ycen = lambda r: (r[1] + r[3]) / 2.0 / gh
        rs = (ycen(dut_roi) - ycen(ref_roi)) * a.rs_readout_ms / 1000.0
    pairs = pair(ev[0], ev[1], lag, a.window / 1000.0)

    rows = []
    for i, e in enumerate(ev[0]):
        j = pairs.get(i)
        f = ev[1][j] if j is not None else None
        rows.append({
            "event": i, "polarity": "rise" if e["pol"] == 1 else "fall",
            "ref_t_s": round(e["t"], 6), "ref_frame": e["frame"],
            "dut_t_s": round(f["t"], 6) if f else "", "dut_frame": f["frame"] if f else "",
            "delay_ms": round((f["t"] - e["t"] + rs) * 1000, 3) if f else "",
            "ref_contrast": round(e["contrast"], 2), "dut_contrast": round(f["contrast"], 2) if f else "",
        })
    delays = [r["delay_ms"] for r in rows if r["delay_ms"] != ""]
    rise = [r["delay_ms"] for r in rows if r["delay_ms"] != "" and r["polarity"] == "rise"]
    fall = [r["delay_ms"] for r in rows if r["delay_ms"] != "" and r["polarity"] == "fall"]

    sx, sy = fw / gw, fh / gh
    box = lambda r: [round(r[0] * sx), round(r[1] * sy), round((r[2] - r[0]) * sx), round((r[3] - r[1]) * sy)]
    print("video        %s: %dx%d, %d frames, container %.2f fps, capture %.2f fps, %.1f s"
          % (a.video, fw, fh, n, container_fps, capture_fps, times[-1]))
    print("regions      reference (PC) %s, TV %s  (x,y,w,h in video pixels)" % (box(ref_roi), box(dut_roi)))
    print("flips        reference %d, TV %d; global lag %.1f ms (%d/%d flips agree); paired %d"
          % (len(ev[0]), len(ev[1]), lag * 1000, hits, len(ev[0]), len(delays)))
    if rs:
        print("rolling      %+.2f ms added for the markers' height difference" % (rs * 1000))
    unpaired = len(ev[0]) - len(delays)
    if unpaired:
        print("warning      %d reference flips have no TV flip within +-%.0f ms of the lag" % (unpaired, a.window))
    low = [r for r in rows if r["dut_contrast"] != "" and r["dut_contrast"] < 0.5]
    if low:
        print("warning      %d TV flips with under 50%% of the usual contrast (glare? exposure?)" % len(low))
    print(fmt_stats("delay", stats(delays)))
    print(fmt_stats("  rise", stats(rise)))
    print(fmt_stats("  fall", stats(fall)))

    summary = {"video": a.video, "frames": n, "container_fps": container_fps, "capture_fps": capture_fps,
               "roi_ref": box(ref_roi), "roi_dut": box(dut_roi), "lag_ms": lag * 1000,
               "flips_ref": len(ev[0]), "flips_dut": len(ev[1]), "rs_correction_ms": rs * 1000,
               "delay": stats(delays), "rise": stats(rise), "fall": stats(fall)}

    if a.press:
        presses = []
        for line in open(a.press):
            line = line.split("#")[0].strip()
            if not line:
                continue
            if line.startswith("t="):
                presses.append(float(line[2:]))
            else:
                k = int(float(line))
                presses.append(times[min(max(k, 0), n - 1)])
        ref_t = [e["t"] for e in ev[0]]
        p_ref, p_dut = [], []
        for p in sorted(presses):
            i = bisect.bisect_left(ref_t, p)
            if i < len(ref_t) and ref_t[i] - p < 1.0:
                p_ref.append((ref_t[i] - p) * 1000)
                if rows[i]["dut_t_s"] != "":
                    p_dut.append((rows[i]["dut_t_s"] - p + rs) * 1000)
                rows[i]["press_t_s"] = round(p, 6)
        print(fmt_stats("press->PC", stats(p_ref)))
        print(fmt_stats("press->TV", stats(p_dut)))
        summary["press_to_ref"] = stats(p_ref)
        summary["press_to_dut"] = stats(p_dut)

    if a.csv:
        fields = ["event", "polarity", "ref_t_s", "ref_frame", "dut_t_s", "dut_frame", "delay_ms",
                  "ref_contrast", "dut_contrast"] + (["press_t_s"] if a.press else [])
        with open(a.csv, "w", newline="") as f:
            w = csv.DictWriter(f, fieldnames=fields, extrasaction="ignore")
            w.writeheader()
            w.writerows(rows)
    if a.json:
        with open(a.json, "w") as f:
            json.dump(summary, f, indent=1)
    if a.check:
        write_check(a.video, a.check, times[n // 2] * (capture_fps / container_fps if container_fps else 1),
                    [(ref_roi, "green"), (dut_roi, "red")], fw, fh, gw, gh)


if __name__ == "__main__":
    main()

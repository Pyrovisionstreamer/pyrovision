"""Edge timing, pairing and statistics shared by the latency analysers.

Windows are in seconds, so a trace may come from a 240 fps camera or a sensor at several kHz.
"""
import bisect
import collections
import math
import statistics

# A sample on the end of a window counts, although ffprobe rounds its timestamps to 1 us.
TIME_EPS_S = 2e-6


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


def envelope(trace, times, window_s):
    """Centred moving maximum over window_s, which removes a PWM backlight's dark phases.

    A window of at least one PWM period is needed. A rise moves earlier and a fall later by
    about window_s / 2, so only the mean over both polarities is unbiased.
    """
    half = window_s / 2 + TIME_EPS_S
    out = []
    top = collections.deque()  # indices in the window, values falling
    nxt = 0
    for t in times:
        while nxt < len(trace) and times[nxt] <= t + half:
            while top and trace[top[-1]] <= trace[nxt]:
                top.pop()
            top.append(nxt)
            nxt += 1
        while times[top[0]] < t - half:
            top.popleft()
        out.append(trace[top[0]])
    return out


def span(times, start, end):
    return range(bisect.bisect_left(times, start - TIME_EPS_S), bisect.bisect_right(times, end + TIME_EPS_S))


def nearest(times, t, first, last):
    """Index in first..last of the sample closest to t."""
    j = bisect.bisect_left(times, t, first, last + 1)
    if j > last or (j > first and t - times[j - 1] <= times[j] - t):
        j -= 1
    return j


def edges_timed(trace, times, min_hold_s=0.1, plateau_s=(0.020, 0.080), search_s=(-0.050, 0.0084),
                fallback_s=(-0.0125, 0.0083), pwm_window_s=0.0, channel="the"):
    """Marker flips, each timed where it crosses 50 % between its own before/after plateaus.

    times must be sorted. plateau_s is the distance from the hysteresis edge to the samples that
    make a plateau; fallback_s places the single sample used where there are none. The crossing
    is searched over search_s around the edge. The defaults are the frame windows the accuracy
    table in docs/design/latency-measurement.md was measured with at 240 fps. A panel that needs
    more than about 60 ms to settle never reaches its plateau, and its flips are timed wrong.
    channel names the trace in errors.
    """
    if len(trace) != len(times):
        raise ValueError("%s trace has %d samples and %d times" % (channel, len(trace), len(times)))
    if pwm_window_s > 0:
        trace = envelope(trace, times, pwm_window_s)
    lo, hi = percentile(trace, 5), percentile(trace, 95)
    if not hi > lo:
        raise ValueError("%s trace is flat: its 5th and 95th percentiles are both %g" % (channel, lo))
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
    near, far = plateau_s
    for k, pol in clean:
        tk = times[k]
        before = [trace[j] for j in span(times, tk - far, tk - near) if near <= tk - times[j] <= far]
        after = [trace[j] for j in span(times, tk + near, tk + far) if near <= times[j] - tk <= far]
        if not before:
            before = [trace[nearest(times, tk + fallback_s[0], 0, k - 1)]]
        if not after:
            after = [trace[nearest(times, tk + fallback_s[1], k, n - 1)]]
        b, a = statistics.median(before), statistics.median(after)
        if a == b:
            continue
        u = lambda j: (trace[j] - b) / (a - b)
        best = None
        for j in span(times, tk + search_s[0], tk + search_s[1]):
            if j > 0 and u(j - 1) < 0.5 <= u(j):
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


def centred_lag(ref, dut, max_lag=1.0, tol=0.020):
    """(lag, hits): the median delay of the flips that best_lag matches, and its hit count.

    Of the lags that match equally many flips best_lag returns the one nearest 0, up to tol
    short of the real one. A window centred there would drop late flips.
    """
    lag, hits = best_lag(ref, dut, max_lag, tol)
    near = pair(ref, dut, lag, tol)
    return statistics.median(dut[j]["t"] - ref[i]["t"] for i, j in near.items()) if near else lag, hits


def pair_rows(ref_events, dut_events, max_lag_s=1.0, window_s=0.150, rs_s=0.0, lag_hits=None):
    """Pair the flips of two screens: (rows, lag_s, hits, unpaired), one row per reference flip.

    rs_s is added to every delay, not to lag_s (rolling-shutter correction). lag_hits is
    centred_lag's result when the caller already has it; max_lag_s is then unused. Events
    without a frame or contrast get "" there.

    With flips a steady T apart, flips of one polarity are 2T apart, and a wrong event can fit:
      - the lag is off by 2T if the reference's first and the device's last flips are lost,
        three or more in all; two are enough, on either side, for a delay over T;
      - one pair is wrong if a flip is 2T - window_s or more off the lag and the flip it
        lands near is lost.
    At the pattern's shortest interval, 300 ms, that is a delay over 300 ms and, with the
    default window, a flip 450 ms off. Random intervals don't have the first limit.
    """
    lag, hits = lag_hits or centred_lag(ref_events, dut_events, max_lag_s)
    pairs = pair(ref_events, dut_events, lag, window_s)
    rows = []
    for i, e in enumerate(ref_events):
        j = pairs.get(i)
        f = dut_events[j] if j is not None else None
        rows.append({
            "event": i, "polarity": "rise" if e["pol"] == 1 else "fall",
            "ref_t_s": round(e["t"], 6), "ref_frame": e.get("frame", ""),
            "dut_t_s": round(f["t"], 6) if f else "", "dut_frame": f.get("frame", "") if f else "",
            "delay_ms": round((f["t"] - e["t"] + rs_s) * 1000, 3) if f else "",
            "ref_contrast": round(e["contrast"], 2) if "contrast" in e else "",
            "dut_contrast": round(f["contrast"], 2) if f and "contrast" in f else "",
        })
    return rows, lag, hits, len(ref_events) - len(pairs)

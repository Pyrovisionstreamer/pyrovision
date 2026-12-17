#!/usr/bin/env python3
"""Drive live bitrate changes as the paired headless client and measure what they cost.

  bitrate_probe.py drive <client state dir> <events file> <interval s> <kbps> [<kbps> ...]
      calls GET /bitrate?bitrate=<kbps> on the test instance's client-certificate HTTPS port,
      one value every <interval> seconds, and writes one line per call to <events file>:
      CLOCK_MONOTONIC ms when the request was sent, kbps asked, HTTP status, bitrate applied

  bitrate_probe.py calls <client state dir> <events file> <schedule>
      mid-stream calls as the client, each at its time in seconds after this starts, e.g.
      10:caps,20:bitrate=20000,30:fail0: caps = GET /api/abr/capabilities, bitrate=<kbps> =
      GET /bitrate?bitrate=<kbps>, fail0 = GET /bitrate?bitrate=0 and failneg = GET
      /bitrate?bitrate=-1 (both answered 400 for their argument), failbad = GET
      /bitrate?bitrate=abc (NOT a failure on this engine: its number parser reads "abc" as 5451
      and answers 200; kept to show it). Times rise strictly. One line per call in
      <events file>: CLOCK_MONOTONIC ms when it was sent, the call, its status (the XML
      status_code for /bitrate, the HTTP status for capabilities; http<code> for an HTTP error,
      error for no answer) and what was applied (/bitrate's bitrate; capabilities'
      seamless_runtime_bitrate codecs, comma-separated, or -). A bad schedule exits 2.

  bitrate_probe.py analyze <pvclient trace> [<events file>]
      reads the per-frame trace that pvclient writes with PVCLIENT_TRACE and reports, for each
      bitrate change, the longest frame gap in the 2 s after it, whether an IDR followed and
      how big it was; and for each simulated loss (PVCLIENT_LOSS_EVERY), whether the engine
      answered with an IDR (no RFI) or kept sending P-frames (RFI)

Both clocks are CLOCK_MONOTONIC (Python's time.monotonic and pvclient's clock_gettime), so the
two files line up. The identity is the one pv_launch.py wrote to <state>/identity.
"""
import json
import os
import re
import ssl
import statistics
import sys
import time
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET

HTTPS = 'https://127.0.0.1:48984'
UID = '0123456789ABCDEF'
WINDOW_MS = 2000


def drive(state, events_path, interval, values):
    ctx = ssl.create_default_context()
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE
    ctx.load_cert_chain(f'{state}/identity/cert.pem', f'{state}/identity/key.pem')
    with open(events_path, 'w') as out:
        for i, kbps in enumerate(values):
            t = time.monotonic() * 1e3
            try:
                with urllib.request.urlopen(f'{HTTPS}/bitrate?uniqueid={UID}&bitrate={kbps}', context=ctx, timeout=10) as r:
                    root = ET.fromstring(r.read())
                status, applied = root.get('status_code'), root.findtext('bitrate')
            except Exception as e:  # noqa: BLE001 - recorded, the run goes on
                status, applied = 'error', type(e).__name__
            out.write(f'{t:.3f} {kbps} {status} {applied}\n')
            out.flush()
            print(f'bitrate {kbps} -> {status} {applied}', flush=True)
            if i + 1 < len(values):
                time.sleep(interval)


CALL_RE = re.compile(r'(\d+(?:\.\d+)?):(caps|fail0|failneg|failbad|bitrate=(\d+))')


def parse_calls(text):
    """'10:caps,20:bitrate=20000,30:fail0' -> [(10.0, 'caps', None), (20.0, 'bitrate', 20000), (30.0, 'fail0', None)].
    Raises ValueError on anything else: empty items, times that don't rise strictly, a kbps
    outside 1-500000 (fail0 and failneg are the failing calls)."""
    calls = []
    if not text:
        raise ValueError('empty schedule')
    for item in text.split(','):
        m = CALL_RE.fullmatch(item)
        if not m:
            raise ValueError(f'{item!r}: each call is <seconds>:caps, :bitrate=<kbps>, :fail0, :failneg or :failbad')
        at = float(m.group(1))
        if calls and at <= calls[-1][0]:
            raise ValueError(f'{item!r}: the times rise strictly')
        if m.group(3) is not None:
            kbps = int(m.group(3))
            if not 1 <= kbps <= 500000:
                raise ValueError(f'{item!r}: kbps from 1 to 500000 (fail0 and failneg are the failing calls)')
            calls.append((at, 'bitrate', kbps))
        else:
            calls.append((at, m.group(2), None))
    return calls


def call_label(kind, arg):
    return f'bitrate={arg}' if kind == 'bitrate' else kind


def call_once(ctx, kind, arg):
    """(status, applied) of one call"""
    if kind == 'caps':
        url = f'{HTTPS}/api/abr/capabilities?uniqueid={UID}'
    else:
        value = {'bitrate': arg, 'fail0': 0, 'failneg': -1, 'failbad': 'abc'}[kind]
        url = f'{HTTPS}/bitrate?uniqueid={UID}&bitrate={value}'
    try:
        with urllib.request.urlopen(url, context=ctx, timeout=10) as r:
            body = r.read()
            code = r.status
    except urllib.error.HTTPError as e:
        return f'http{e.code}', '-'
    except Exception as e:  # noqa: BLE001 - recorded, the run goes on
        return 'error', type(e).__name__
    if kind == 'caps':
        try:
            codecs = json.loads(body).get('seamless_runtime_bitrate') or []
        except ValueError:
            return str(code), 'unparsed'
        return str(code), ','.join(codecs) or '-'
    try:
        root = ET.fromstring(body)
    except ET.ParseError:
        return f'http{code}', 'unparsed'
    return root.get('status_code') or f'http{code}', root.findtext('bitrate') or '-'


def calls(state, events_path, schedule):
    ctx = ssl.create_default_context()
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE
    ctx.load_cert_chain(f'{state}/identity/cert.pem', f'{state}/identity/key.pem')
    start = time.monotonic()
    with open(events_path, 'w') as out:
        for at, kind, arg in schedule:
            wait = start + at - time.monotonic()
            if wait > 0:
                time.sleep(wait)
            t = time.monotonic() * 1e3
            status, applied = call_once(ctx, kind, arg)
            out.write(f'{t:.3f} {call_label(kind, arg)} {status} {applied}\n')
            out.flush()
            print(f'{call_label(kind, arg)} -> {status} {applied}', flush=True)


def read_trace(path):
    frames = []
    for line in open(path):
        p = line.split()
        if len(p) >= 4 and not line.startswith('#'):  # '# clock' pairs since engine release 7
            if p[2] == '2':
                continue  # a decoder nudge (patch 0022): not a frame of the stream's cadence
            # LOSS is the last column (after host_ms receive_us enqueue_us rtp since release 7)
            frames.append((float(p[0]), int(p[1]), int(p[2]), int(p[3]), p[-1] == 'LOSS'))
    return frames


def analyze(trace_path, events_path=None):
    frames = read_trace(trace_path)
    if len(frames) < 2:
        sys.exit('trace has fewer than two frames')
    events = []
    if events_path and os.path.exists(events_path):
        for line in open(events_path):
            p = line.split()
            events.append((float(p[0]), p[1], p[2], p[3]))

    times = [f[0] for f in frames]
    gaps = [b - a for a, b in zip(times, times[1:])]
    p_sizes = [f[3] for f in frames if f[2] == 0]
    idr_count = sum(1 for f in frames if f[2] == 1)
    print(f'frames={len(frames)} over {(times[-1] - times[0]) / 1e3:.1f} s, IDRs={idr_count}, '
          f'gap median={statistics.median(gaps):.1f} ms p99={sorted(gaps)[int(len(gaps) * 0.99)]:.1f} ms max={max(gaps):.1f} ms, '
          f'P-frame median={statistics.median(p_sizes) if p_sizes else 0:.0f} B')

    def window(t0, ms=WINDOW_MS):
        before = [f for f in frames if f[0] < t0]
        inside = [f for f in frames if t0 <= f[0] < t0 + ms]
        return (before[-1] if before else None), inside

    def max_gap(t0, ms=WINDOW_MS):
        last, inside = window(t0, ms)
        seq = ([last] if last else []) + inside
        mg = max((b[0] - a[0] for a, b in zip(seq, seq[1:])), default=float('nan'))
        skipped = sum(max(0, b[1] - a[1] - 1) for a, b in zip(seq, seq[1:]))
        return mg, skipped, inside

    def kbps_between(t_from, t_to):
        # P-frames only: an IDR after a change is a one-off spike, not the new rate
        size = sum(f[3] for f in frames if t_from <= f[0] < t_to and f[2] == 0)
        return size * 8 / (t_to - t_from)

    if events:
        print('\nbitrate changes (2 s after the request; control = the 2 s before it; '
              'rate = P-frame kbit/s from 0.5 to 2.5 s after):')
        print('  kbps    status  max_gap_ms  control_gap_ms  frames_skipped  first_idr_ms  idr_bytes  rate_kbps')
        max_gaps, controls, idrs = [], [], 0
        for t0, kbps, status, applied in events:
            mg, skipped, inside = max_gap(t0)
            cg, _, _ = max_gap(t0 - WINDOW_MS)
            idr = next((f for f in inside if f[2] == 1), None)
            if idr:
                idrs += 1
            max_gaps.append(mg)
            controls.append(cg)
            print(f'  {kbps:>6}  {status:>6}  {mg:10.1f}  {cg:14.1f}  {skipped:14d}  '
                  f'{(idr[0] - t0) if idr else float("nan"):12.1f}  {idr[3] if idr else "-":>9}  '
                  f'{kbps_between(t0 + 500, t0 + 2500):9.0f}')
        print(f'  summary: {len(events)} changes, IDR after {idrs}, max gap median={statistics.median(max_gaps):.1f} ms '
              f'max={max(max_gaps):.1f} ms; control windows median={statistics.median(controls):.1f} ms '
              f'max={max(controls):.1f} ms')

    losses = [f for f in frames if f[4]]
    if losses:
        answered_idr = 0
        delays = []
        for f in losses:
            _, inside = window(f[0], 500)
            idr = next((g for g in inside if g[2] == 1), None)
            if idr:
                answered_idr += 1
                delays.append(idr[0] - f[0])
        print(f'\nsimulated losses: {len(losses)}, answered with an IDR within 500 ms: {answered_idr}'
              + (f' (median {statistics.median(delays):.1f} ms after)' if delays else '')
              + f', without one (RFI or nothing): {len(losses) - answered_idr}')


if __name__ == '__main__':
    if len(sys.argv) >= 5 and sys.argv[1] == 'drive':
        drive(sys.argv[2], sys.argv[3], float(sys.argv[4]), sys.argv[5:])
    elif len(sys.argv) == 5 and sys.argv[1] == 'calls':
        try:
            schedule = parse_calls(sys.argv[4])
        except ValueError as e:
            print(f'bitrate_probe.py calls: {e}', file=sys.stderr)
            sys.exit(2)
        calls(sys.argv[2], sys.argv[3], schedule)
    elif len(sys.argv) >= 3 and sys.argv[1] == 'analyze':
        analyze(sys.argv[2], sys.argv[3] if len(sys.argv) > 3 else None)
    else:
        sys.exit(__doc__)

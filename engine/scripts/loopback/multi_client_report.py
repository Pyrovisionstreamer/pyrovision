#!/usr/bin/env python3
"""Per-phase report of a multi_client.sh run.

  multi_client_report.py <out dir> [engine PYROVISION_TIMING_TRACE file]

Per client (pvclient traces): frame rate, frame gaps, Mbps received and the host latency in
the frame headers. Per engine frame (kind=rtp records; over 150 kB is PyroWave): the shared
video packet queue wait (pop - enqueue) and send time (send - pop). The first 1.5 s of each
phase are skipped. All times are CLOCK_MONOTONIC.
"""
import statistics as st
import sys
import os

R = sys.argv[1]
engine_trace = sys.argv[2] if len(sys.argv) > 2 else None
phases = []
for line in open(f'{R}/phases.txt'):
    t, name = line.split(' ', 1)
    phases.append((float(t), name.strip()))
phases.append((1e18, 'end'))


def client(name):
    path = f'{R}/trace-{name}.txt'
    if not os.path.exists(path):
        return []
    out = []
    for line in open(path):
        if line.startswith('#'):
            continue
        p = line.split()
        out.append((float(p[0]), int(p[3]), float(p[4])))
    return out


def pct(v, q):
    v = sorted(v)
    return v[min(len(v) - 1, int(q * len(v)))] if v else float('nan')


names = sorted(f[len('trace-'):-len('.txt')] for f in os.listdir(R) if f.startswith('trace-') and f.endswith('.txt'))
for name in names:
    fr = client(name)
    print(f'== client {name}')
    for (t0, ph), (t1, _) in zip(phases, phases[1:]):
        sel = [f for f in fr if t0 + 1500 <= f[0] < t1]  # skip 1.5 s after a phase change
        if len(sel) < 10:
            continue
        dur = (sel[-1][0] - sel[0][0]) / 1e3
        gaps = [b[0] - a[0] for a, b in zip(sel, sel[1:])]
        mbps = sum(f[1] for f in sel) * 8 / dur / 1e6
        host = [f[2] for f in sel if f[2] > 0]
        print(f'  {ph[:44]:44s} fps={len(sel)/dur:5.1f} gap p50={pct(gaps,.5):5.1f} p99={pct(gaps,.99):5.1f} max={max(gaps):6.1f} ms  '
              f'{mbps:6.1f} Mbps  host_ms avg={st.mean(host) if host else 0:4.2f} p99={pct(host,.99):5.2f}')

if engine_trace and os.path.exists(engine_trace):
    # kind=rtp records; CLOCK_MONOTONIC ns (= python monotonic)
    recs = []
    for line in open(engine_trace):
        if 'kind=rtp' not in line:
            continue
        kv = dict(x.split('=', 1) for x in line.split() if '=' in x)
        try:
            recs.append((int(kv['pop_ns']) / 1e6, (int(kv['pop_ns']) - int(kv['enqueue_ns'])) / 1e6,
                         (int(kv['send_ns']) - int(kv['pop_ns'])) / 1e6, int(kv['bytes']), int(kv['packets'])))
        except (KeyError, ValueError):
            pass
    print('== engine (frames split by size: >150 kB = PyroWave)')
    for (t0, ph), (t1, _) in zip(phases, phases[1:]):
        sel = [r for r in recs if t0 + 1500 <= r[0] < t1]
        for label, part in (('small', [r for r in sel if r[3] <= 150000]), ('large', [r for r in sel if r[3] > 150000])):
            if len(part) < 10:
                continue
            q = [r[1] for r in part]
            s = [r[2] for r in part]
            print(f'  {ph[:44]:44s} {label}: n={len(part):5d} queue wait p50={pct(q,.5):5.2f} p99={pct(q,.99):5.2f} max={max(q):6.2f} ms; '
                  f'send p50={pct(s,.5):5.2f} p99={pct(s,.99):5.2f} ms; bytes p50={pct([r[3] for r in part],.5)}')

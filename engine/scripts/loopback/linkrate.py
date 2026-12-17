#!/usr/bin/env python3
"""The link-rate (N6) loopback arms: plan them, run them on test instances, summarize them.

  linkrate.py plan [--repeats N] [--h1-repeats N] [--arms A,H1,...] [--configs n6,off,observe]
                   [--engine E] [--baseline-engine E] [--json]
      the runnable plan: per repeat, every instance (engine x config) and the arms it runs, each
      with its engine config lines, pvclient binary and environment, call schedule and duration;
      the totals and an estimate of the time it takes
  linkrate.py run --engine <worktree>/engine [--baseline-engine <worktree>/engine] [--out <dir>]
                  [--output DP-2] [--repeats N] [--h1-repeats N] [--arms ...] [--configs ...]
      runs the plan under the heavy lock (it refuses otherwise): per instance
      `pv-instance start --engine E --encoder vaapi --conf-extra <config lines>`, one registration
      per engine (an identity in <engine>/work/loopback/linkrate-client), then per arm pv_launch.py,
      pvclient (this engine's work/loopback/build*), the calls (bitrate_probe.py calls), GET
      /api/stats and /api/session every second, and the engine log's lines; `pv-instance stop`.
      One JSON line per run is appended to <out>/results.jsonl (default
      ~/Work/.scratch/linkrate/<time>), the client's trace and log next to it. Run it as
        pv-lock run --keep-display --timeout 3h -- <engine>/scripts/test-loopback.sh linkrate \\
          --output DP-2 --baseline-engine <release 41 worktree>/engine --out <dir>
      (capture = wlr needs the display; the output must show motion: check p_median_bytes)
  linkrate.py summarize <results.jsonl> [--json]
      per arm x engine x config: runs, loops, cuts, latch states seen, final kbps, wire vs link,
      and each arm's expectation (design n6-link-rate.md section 7) as PASS, FAIL or n.a.

Configs ("off" is both off, as the design says):
  n6       link_rate = adaptive, wifi_pacing = adaptive
  off      link_rate = off,      wifi_pacing = off
  observe  link_rate = observe,  wifi_pacing = adaptive
The baseline engine (release 41, --baseline-engine) runs the TV-like arms D-D4 under n6.

--arms takes the arms' names; B, Q and H1 also take their variants (B256 and B1024; Q and QN;
H1 and H1L): "=H1" is H1 alone.

Every run: encoder vaapi, HEVC (video formats 0x100), PVCLIENT_WIDTH=1920 PVCLIENT_HEIGHT=1080,
PVCLIENT_BITRATE 40000 unless the arm says otherwise, an output with motion.

A loop (summarize, from the run's client trace): an interval of the session in which
  (a) the client received no frame for 2 s or more: between two frames, from the connection's
      start to the first frame, or from the last frame to the session's end (the client's
      duration after the connection started, its "connection terminated" time, or the first
      /api/session sample that no longer lists the session, whichever comes first); or
  (b) the client asked for a keyframe 3 or more times (the library's requests and loss reports,
      pvclient's "# idr_request" and "# loss_report" trace lines) and no keyframe came for 1 s or
      more from the first of those asks (the asks counted are those since the last keyframe
      received).
Intervals that overlap or lie less than 2 s apart are one loop. A run without the client's
"stopped" summary, without a frame or with a failed connection stage is invalid: it counts in
the err column and in no verdict. A session that terminated fails the arms that expect nothing
to happen. The engine log's keyframe requests (IDX_REQUEST_IDR_FRAME) and "IDR storm" warnings
are recorded beside it, not counted: their clock is the wall clock, the client's is
CLOCK_MONOTONIC, and the rule is about the client's own requests.
"""
import argparse
import json
import math
import os
import re
import signal
import ssl
import statistics
import subprocess
import sys
import threading
import time
import urllib.request

sys.dont_write_bytecode = True  # python3 -I ignores PYTHONDONTWRITEBYTECODE
HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)  # python3 -I leaves the script's folder out
import bitrate_probe  # noqa: E402

TOOL_ENGINE = os.path.dirname(os.path.dirname(HERE))  # the engine whose pvclient builds run
API = 'https://127.0.0.1:48990'
CODEC_MASK = '0x100'  # HEVC
COMMON_ENV = {'PVCLIENT_WIDTH': '1920', 'PVCLIENT_HEIGHT': '1080', 'PVCLIENT_BITRATE': '40000'}
GAP_MS = 2000.0  # a loop: no frame for this long
ASK_LOOP = 3  # a loop: this many asks ...
ASK_LOOP_MS = 1000.0  # ... and no keyframe for this long after the first
MERGE_MS = 2000.0  # loops closer than this are one
# Arm N (0178): latch triggers for a client without reports, and how soon after connection start
# the latch shows in a sample (240 frames at 60 fps, plus the 1 s sampling and the start)
STARTUP_TRIGGER = 'the client asked again at the start for keyframes that were sent'
N_TRIGGERS = {STARTUP_TRIGGER, 'the client asked again for a keyframe that was sent'}
N_LATCH_MS = 6000.0
RUN_OVERHEAD_S = 15  # launch, connection and teardown per run (the estimate)
INSTANCE_OVERHEAD_S = 30  # start, ready, stop per instance (the estimate)

CONFIGS = {
    'n6': ('link_rate = adaptive', 'wifi_pacing = adaptive'),
    'off': ('link_rate = off', 'wifi_pacing = off'),
    'observe': ('link_rate = observe', 'wifi_pacing = adaptive'),
}
CONFIG_ORDER = ['n6', 'off', 'observe']

# Design section 7's loopback arms. client: the pvclient build (stock = the engine's library,
# nofec = no FEC reports, pyro = the TV's library, keys possible). link_mbps: the bottleneck's
# rate, for wire vs link. repeats: 'h1' = --h1-repeats (10), else --repeats.
_B = {'PVCLIENT_BITRATE': '80000'}
ARMS = [
    dict(name='A', what='stock, no bottleneck', client='stock', env={}, duration=40,
         configs=('n6', 'off')),
    dict(name='H1', what='stock behind 100:256 at 40 Mbps, N6 against off', client='stock',
         env={'PVCLIENT_BOTTLENECK': '100:256'}, duration=60, configs=('n6', 'off'), repeats='h1',
         link_mbps=100),
    dict(name='H1L', what='H1 with a keyframe every 15 s (PVCLIENT_LOSS_EVERY=15)', client='stock',
         env={'PVCLIENT_BOTTLENECK': '100:256', 'PVCLIENT_LOSS_EVERY': '15'}, duration=60,
         configs=('n6', 'off'), link_mbps=100),
    dict(name='B256', what='stock behind 40:256 at 80 Mbps', client='stock',
         env={'PVCLIENT_BOTTLENECK': '40:256', **_B}, duration=60, configs=('n6', 'off'), link_mbps=40),
    dict(name='B1024', what='stock behind 40:1024 at 80 Mbps', client='stock',
         env={'PVCLIENT_BOTTLENECK': '40:1024', **_B}, duration=60, configs=('n6', 'off'), link_mbps=40),
    dict(name='C', what='stock, the bottleneck 100 -> 20 -> 100 Mbps (256 KiB)', client='stock',
         env={'PVCLIENT_BOTTLENECK': '100:256', 'PVCLIENT_BOTTLENECK_STEPS': '100@0,20@20,100@40'},
         duration=75, configs=('n6', 'off'), link_mbps=20),
    dict(name='D', what='TV-like, route wired', client='pyro', env={'PVCLIENT_ROUTE': 'wired,0,0'}, duration=40,
         configs=('n6',), baseline=True),
    dict(name='D2', what='TV-like, route wifi', client='pyro', env={'PVCLIENT_ROUTE': 'wifi,0,0'}, duration=40,
         configs=('n6',), baseline=True),
    dict(name='D3', what='TV-like, link only (100 Mbps)', client='pyro', env={'PVCLIENT_LINK_MBPS': '100'}, duration=40,
         configs=('n6',), baseline=True),
    dict(name='D4', what='TV-like, nudge only', client='pyro', env={'PVCLIENT_NUDGE': '1'}, duration=40,
         configs=('n6',), baseline=True),
    dict(name='E', what='stock behind 40:256 at 80 Mbps: capabilities, /bitrate, failed /bitrate',
         client='stock', env={'PVCLIENT_BOTTLENECK': '40:256', **_B},
         calls='15:caps,25:bitrate=20000,35:fail0,40:failneg', duration=55, configs=('n6',), link_mbps=40),
    dict(name='G', what='stock, 1 in 200 video datagrams lost (PVCLIENT_DROP=200)', client='stock',
         env={'PVCLIENT_DROP': '200'}, duration=40, configs=('n6',)),
    dict(name='H', what='TV-like library with no keys', client='pyro', env={}, duration=40, configs=('n6',)),
    dict(name='N', what='no FEC reports, behind 40:256 at 80 Mbps', client='nofec',
         env={'PVCLIENT_BOTTLENECK': '40:256', **_B}, duration=60, configs=('n6',), link_mbps=40),
    dict(name='Q', what='decoder re-ask (PVCLIENT_DECODE_QUEUE=15), no bottleneck, with reports',
         client='stock', env={'PVCLIENT_DECODE_QUEUE': '15'}, duration=60, configs=('n6',)),
    dict(name='QN', what='decoder re-ask (PVCLIENT_DECODE_QUEUE=15), no bottleneck, no reports',
         client='nofec', env={'PVCLIENT_DECODE_QUEUE': '15'}, duration=60, configs=('n6',)),
    dict(name='O', what='B256 under link_rate = observe', client='stock',
         env={'PVCLIENT_BOTTLENECK': '40:256', **_B}, duration=60, configs=('observe',), link_mbps=40),
]
ARM_NAMES = [a['name'] for a in ARMS]
# Design arm names covering several runs here; "=<name>" picks the name alone
ARM_ALIASES = {'B': ['B256', 'B1024'], 'Q': ['Q', 'QN'], 'H1': ['H1', 'H1L']}
CLIENT_BUILDS = {'stock': 'build', 'nofec': 'build-nofec', 'pyro': 'build-pyro', 'pyro-nofec': 'build-pyro-nofec'}


class LinkrateError(Exception):
    pass


# ---------------------------------------------------------------- the plan


def _split(text, known, what):
    if text is None:
        return list(known)
    items = [x.strip() for x in text.split(',') if x.strip()]
    bad = [x for x in items if x not in known]
    if bad or not items:
        raise LinkrateError(f'unknown {what}: {",".join(bad) or "(none)"}; known: {",".join(known)}')
    return items


def expand_arms(text):
    if text is None:
        return list(ARM_NAMES)
    out = []
    for item in [x.strip() for x in text.split(',') if x.strip()]:
        if item.startswith('='):
            names = [item[1:]]
        else:
            names = ARM_ALIASES.get(item, [item])
        bad = [n for n in names if n not in ARM_NAMES]
        if bad:
            raise LinkrateError(f'unknown arms: {",".join(bad)}; known: {",".join(ARM_NAMES)} '
                                f'(B, Q and H1 take their variants; =H1 is H1 alone)')
        out += [n for n in names if n not in out]
    if not out:
        raise LinkrateError('no arms given')
    return out


def make_plan(repeats=3, h1_repeats=10, arms=None, configs=None):
    """The runs, interleaved: repeat 1 runs every instance (engine x config) with its arms, then
    repeat 2, ...; even repeats take the instances and their arms in reverse order, so no config
    always runs first. Returns a list of groups: {repeat, engine, config, conf_lines, runs}."""
    if repeats < 1 or h1_repeats < 1:
        raise LinkrateError('repeats are at least 1')
    arm_names = expand_arms(arms)
    config_names = _split(configs, CONFIG_ORDER, 'configs')
    chosen = [a for a in ARMS if a['name'] in arm_names]
    instances = [('test', c) for c in CONFIG_ORDER if c in config_names]
    if 'n6' in config_names and any(a.get('baseline') for a in chosen):
        instances.append(('baseline', 'n6'))
    total_repeats = max([h1_repeats if a.get('repeats') == 'h1' else repeats for a in chosen] or [0])
    groups, index = [], 0
    for r in range(1, total_repeats + 1):
        order = instances if r % 2 else list(reversed(instances))
        for engine, config in order:
            runs = []
            arm_order = chosen if r % 2 else list(reversed(chosen))
            for a in arm_order:
                n = h1_repeats if a.get('repeats') == 'h1' else repeats
                if r > n or config not in a['configs']:
                    continue
                if engine == 'baseline' and not a.get('baseline'):
                    continue
                index += 1
                runs.append(run_entry(a, r, engine, config, index))
            if runs:
                groups.append({'repeat': r, 'engine': engine, 'config': config,
                               'conf_lines': list(CONFIGS[config]), 'runs': runs})
    return groups


def run_entry(arm, repeat, engine, config, index):
    if arm.get('calls'):
        bitrate_probe.parse_calls(arm['calls'])  # a bad schedule fails the plan, not the run
    env = dict(COMMON_ENV)
    env.update(arm['env'])
    return {
        'index': index, 'repeat': repeat, 'arm': arm['name'], 'what': arm['what'], 'engine': engine,
        'config': config, 'conf_lines': list(CONFIGS[config]), 'client': arm['client'],
        'binary': os.path.join('work', 'loopback', CLIENT_BUILDS[arm['client']], 'pvclient'),
        'env': env, 'calls': arm.get('calls'), 'duration': arm['duration'],
        'link_mbps': arm.get('link_mbps'), 'codec_mask': CODEC_MASK,
    }


def plan_runs(groups):
    return [r for g in groups for r in g['runs']]


def estimate_s(groups):
    return sum(INSTANCE_OVERHEAD_S + sum(r['duration'] + RUN_OVERHEAD_S for r in g['runs']) for g in groups)


def print_plan(groups, out=sys.stdout):
    runs = plan_runs(groups)
    per_arm = {}
    for r in runs:
        key = (r['arm'], r['engine'], r['config'])
        per_arm[key] = per_arm.get(key, 0) + 1
    est = estimate_s(groups)
    print(f'{len(runs)} runs on {len(groups)} instance starts, about {est / 60:.0f} min '
          f'({INSTANCE_OVERHEAD_S} s per instance and {RUN_OVERHEAD_S} s per run on top of the run times)', file=out)
    print(f'every run: encoder vaapi, video formats {CODEC_MASK} (HEVC), '
          + ' '.join(f'{k}={v}' for k, v in COMMON_ENV.items()) + ' unless the run says otherwise', file=out)
    print('runs per arm: ' + ', '.join(f'{a}/{e}/{c} {n}' for (a, e, c), n in per_arm.items()), file=out)
    for g in groups:
        g_s = INSTANCE_OVERHEAD_S + sum(r['duration'] + RUN_OVERHEAD_S for r in g['runs'])
        print(f'\nrepeat {g["repeat"]}: {g["engine"]} engine, {g["config"]} ({"; ".join(g["conf_lines"])}), '
              f'{len(g["runs"])} runs, about {g_s / 60:.1f} min', file=out)
        for r in g['runs']:
            extra = ' '.join(f'{k}={v}' for k, v in r['env'].items() if COMMON_ENV.get(k) != v)
            print(f'  #{r["index"]:<3} {r["arm"]:<5} {r["duration"]:>3} s  {r["client"]:<6} {extra or "-"}'
                  + (f'  calls {r["calls"]}' if r['calls'] else ''), file=out)


# ---------------------------------------------------------------- run (needs the lock)


def tools_dir(arg=None):
    candidates = [arg] if arg else [os.path.join(os.path.dirname(TOOL_ENGINE), 'tools', 'dev'),
                                    os.path.expanduser('~/Work/pyrovision/tools/dev')]
    for d in candidates:
        if d and os.path.isfile(os.path.join(d, 'pv-instance')) and os.path.isfile(os.path.join(d, 'pvdev_common.py')):
            return os.path.abspath(d)
    raise LinkrateError(f'no tools/dev with pv-instance and pvdev_common.py in {", ".join(c for c in candidates if c)}')


def require_lock(tools):
    """Refuses unless this process holds the heavy lock, checked like pv-instance start (via
    /proc/locks and fdinfo; PV_LOCK_HELD is information only)"""
    if tools not in sys.path:
        sys.path.insert(0, tools)
    import pvdev_common  # noqa: E402
    lock = pvdev_common.lock_path()
    if not pvdev_common.lock_held_by_us(lock):
        raise LinkrateError(f'not under the heavy lock {lock}: run it as pv-lock run --keep-display --timeout 3h -- '
                            f'<engine>/scripts/test-loopback.sh linkrate ...')
    return lock


def not_in_tmp(path):
    real = os.path.realpath(path)
    if real == '/tmp' or real.startswith('/tmp/'):
        raise LinkrateError(f'{path} is under /tmp (wiped on reboot): use a folder under ~/Work/.scratch')
    return real


def preflight(groups, engines):
    problems = []
    for client in sorted({r['client'] for r in plan_runs(groups)}):
        b = os.path.join(TOOL_ENGINE, 'work', 'loopback', CLIENT_BUILDS[client], 'pvclient')
        if not os.access(b, os.X_OK):
            how = {'stock': '', 'nofec': 'PYRO_PVCLIENT_NO_FEC_STATUS=1 ',
                   'pyro': 'PYRO_MCC=<the TV\'s library, under tv/app/src/main/jni> ',
                   'pyro-nofec': 'PYRO_PVCLIENT_NO_FEC_STATUS=1 PYRO_MCC=<the TV\'s library> '}[client]
            problems.append(f'no {client} pvclient at {b}: build it with {how}{TOOL_ENGINE}/scripts/test-loopback.sh build')
    for role in sorted({g['engine'] for g in groups}):
        e = engines.get(role)
        if not e:
            problems.append('the plan runs D-D4 on the baseline: pass --baseline-engine <release 41 worktree>/engine '
                            '(or --arms without D, D2, D3, D4)')
            continue
        for need in ('scripts/test-instance.sh', 'scripts/test-loopback.sh'):
            if not os.path.exists(os.path.join(e, need)):
                problems.append(f'{role} engine {e} has no {need}')
        build_dev = os.path.join(e, 'work', 'build-dev')
        if not os.path.isdir(build_dev) or not any(os.access(os.path.join(build_dev, f), os.X_OK) and
                                                   os.path.isfile(os.path.join(build_dev, f)) for f in os.listdir(build_dev)):
            problems.append(f'{role} engine {e} has no dev build in work/build-dev (scripts/build.sh --dev)')
    if not os.environ.get('WAYLAND_DISPLAY'):
        print('linkrate: warning: no WAYLAND_DISPLAY; capture = wlr needs it (pv-lock run --keep-display)', file=sys.stderr)
    if problems:
        raise LinkrateError('cannot run:\n  ' + '\n  '.join(problems))


def api_get(test_dir, path, timeout=5):
    with open(os.path.join(test_dir, 'pyrovision-control.json')) as f:
        key = json.load(f)['key']
    ctx = ssl.create_default_context()
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE
    req = urllib.request.Request(API + path, headers={'Authorization': f'Bearer {key}'})
    with urllib.request.urlopen(req, context=ctx, timeout=timeout) as r:
        return json.loads(r.read())


SESSION_KEYS = ('link_rate', 'pacing', 'fec', 'control_ping_ms', 'send_refusals')


def sample_once(test_dir):
    t = time.monotonic() * 1e3
    s = {'t_ms': round(t, 1), 'sessions': []}
    try:
        stats = api_get(test_dir, '/api/stats').get('sessions') or []
    except Exception as e:  # noqa: BLE001 - recorded
        s['error'] = f'stats: {type(e).__name__}'
        stats = []
    try:
        sess = api_get(test_dir, '/api/session').get('sessions') or []
    except Exception as e:  # noqa: BLE001 - recorded
        s['error'] = (s.get('error', '') + f' session: {type(e).__name__}').strip()
        sess = []
    for i, st in enumerate(stats):
        row = {k: st.get(k) for k in SESSION_KEYS}
        row.update({k: v for k, v in st.items() if 'bitrate' in k})
        if i < len(sess):
            row.update({k: v for k, v in sess[i].items() if 'bitrate' in k or k in ('state', 'codec')})
        s['sessions'].append(row)
    if not stats:
        for se in sess:
            s['sessions'].append({k: v for k, v in se.items() if 'bitrate' in k or k in ('state', 'codec')})
    return s


LOG_RE = re.compile(r'^\[(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d)\.(\d{3})\]: (\w+): (.*)$')
LOG_PATTERNS = {
    'link_rate': re.compile(r'Link rate:'),
    'idr_storm': re.compile(r'IDR storm'),
    'idr_requested': re.compile(r'IDX_REQUEST_IDR_FRAME'),
    'pacing': re.compile(r'Wi-Fi pacing|Client announced its route|Link pacing'),
    'bitrate': re.compile(r'set runtime bitrate|Applied runtime bitrate|Clamped requested bitrate'),
}
KEEP_LINES = ('link_rate', 'idr_storm', 'pacing', 'bitrate')


def engine_log(test_dir, wall_from, wall_to):
    """Engine log lines between two wall-clock times (by time: the debug log rotates at 2 MB),
    deduplicated across the log and its rotated copies"""
    files = []
    for d, prefix in ((test_dir, 'vibepollo.log'), (os.path.join(test_dir, 'logs'), '')):
        try:
            files += [os.path.join(d, f) for f in sorted(os.listdir(d)) if f.startswith(prefix) and '.log' in f]
        except OSError:
            pass
    seen, counts, lines = set(), {k: 0 for k in LOG_PATTERNS}, {k: [] for k in KEEP_LINES}
    for path in files:
        mine = set()  # a line also in another file is a rotated copy; twice in one file is two
        try:
            with open(path, errors='replace') as f:
                for line in f:
                    m = LOG_RE.match(line.rstrip('\n'))
                    if not m:
                        continue
                    t = time.mktime(time.strptime(m.group(1), '%Y-%m-%d %H:%M:%S')) + int(m.group(2)) / 1e3
                    if not wall_from <= t <= wall_to or line in seen:
                        continue
                    mine.add(line)
                    for k, p in LOG_PATTERNS.items():
                        if p.search(m.group(4)):
                            counts[k] += 1
                            if k in lines and len(lines[k]) < 300:
                                lines[k].append(line.rstrip('\n'))
        except OSError:
            continue
        seen |= mine
    return {'counts': counts, 'lines': lines}


def parse_trace(path):
    """Raw facts of a pvclient trace, input to the loop rule"""
    frames, keyframes, requests, steps, offered = [], [], [], [], []
    asks = reasks = 0
    try:
        f = open(path)
    except OSError:
        return None
    with f:
        for line in f:
            if line.startswith('#'):
                m = re.match(r'# (idr_request|loss_report|step|offered) mono_ms=([\d.]+)(?: (?:mbps|bytes)=([\d.]+))?', line)
                if m and m.group(1) == 'offered':
                    offered.append((float(m.group(2)), int(m.group(3))))
                elif m and m.group(1) == 'step':
                    steps.append({'mono_ms': float(m.group(2)), 'mbps': float(m.group(3))})
                elif m:
                    requests.append((float(m.group(2)), m.group(1)))
                continue
            p = line.split()
            if len(p) < 4:
                continue
            t, ftype, size = float(p[0]), int(p[2]), int(p[3])
            if ftype == 2:
                continue  # a decoder nudge, not a frame of the stream's cadence
            frames.append((t, ftype, size))
            if ftype == 1:
                keyframes.append(t)
            asks += 'ASK' in p[8:]
            reasks += 'REASK' in p[8:]
    times = [x[0] for x in frames]
    gaps = [[round(a, 1), round(b, 1)] for a, b in zip(times, times[1:]) if b - a >= GAP_MS]
    p_sizes = [x[2] for x in frames if x[1] == 0]
    last10 = [x for x in frames if times and x[0] >= times[-1] - 10000]
    span = (last10[-1][0] - last10[0][0]) / 1e3 if len(last10) > 1 else 0
    # the host's offered rate (before the client's drops and queue) over the last 10 s
    wire = None
    if len(offered) > 1:
        end_t, end_b = offered[-1]
        start_t, start_b = next(((t, b) for t, b in offered if t >= end_t - 10000), offered[0])
        if end_t > start_t:
            wire = round((end_b - start_b) * 8 / (end_t - start_t) / 1e3, 2)
    return {
        'wire_mbps_last10': wire,
        'frames': len(frames), 'first_frame_ms': times[0] if times else None, 'last_frame_ms': times[-1] if times else None,
        'gaps': gaps, 'keyframes_ms': [round(k, 1) for k in keyframes],
        'requests_ms': [round(t, 1) for t, _ in requests],
        'idr_requests': sum(1 for _, k in requests if k == 'idr_request'),
        'loss_reports': sum(1 for _, k in requests if k == 'loss_report'),
        'asks': asks, 'reasks': reasks, 'steps': steps,
        'p_median_bytes': statistics.median(p_sizes) if p_sizes else None,
        'rx_mbps_last10': round(sum(x[2] for x in last10) * 8 / span / 1e6, 2) if span else None,
    }


SUMMARY_RE = re.compile(r'(\w+)=(-?\d+)')


def parse_client_log(path):
    out = {'summary': None, 'connection_started_ms': None, 'terminated': [], 'failed': [], 'reask_after_ms': [],
           'steps': [], 'lines': 0}
    try:
        lines = open(path, errors='replace').read().splitlines()
    except OSError:
        return out
    out['lines'] = len(lines)
    for ln in lines:
        if ln.startswith('pvclient: stopped,'):
            out['summary'] = {k: int(v) for k, v in SUMMARY_RE.findall(ln)}
        elif ln.startswith('pvclient: connection started'):
            m = re.search(r'mono_ms=([\d.]+)', ln)
            out['connection_started_ms'] = float(m.group(1)) if m else None
        elif ln.startswith('pvclient: connection terminated'):
            m = re.match(r'pvclient: connection terminated (-?\d+)(?: \(mono_ms=([\d.]+)\))?', ln)
            out['terminated'].append(m.group(1) if m else ln.split()[-1])
            if m and m.group(2) and out.get('terminated_ms') is None:
                out['terminated_ms'] = float(m.group(2))
        elif 'FAILED' in ln:
            out['failed'].append(ln)
        elif ln.startswith('pvclient: decoder queue re-ask'):
            m = re.search(r'([\d.]+) ms after the ask', ln)
            if m:
                out['reask_after_ms'].append(float(m.group(1)))
    out['tail'] = lines[-5:]
    return out


def read_events(path):
    ev = []
    try:
        for line in open(path):
            p = line.split()
            if len(p) >= 4:
                ev.append({'t_ms': float(p[0]), 'call': p[1], 'status': p[2], 'applied': p[3]})
    except OSError:
        pass
    return ev


class Runner:
    def __init__(self, args, groups, engines, tools, out):
        self.args, self.groups, self.engines, self.tools, self.out = args, groups, engines, tools, out
        self.registered = set()
        self.children = []

    def pv_instance(self, *argv, timeout=240):
        cmd = [os.path.join(self.tools, 'pv-instance'), *argv]
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
        with open(os.path.join(self.out, 'pv-instance.log'), 'a') as f:
            f.write(f'$ {" ".join(cmd)}\n{r.stdout}{r.stderr}exit {r.returncode}\n')
        return r

    def test_dir(self, role):
        return os.path.join(self.engines[role], 'work', 'test-instance')

    def client_dir(self, role):
        return os.path.join(self.engines[role], 'work', 'loopback', 'linkrate-client')

    def register(self, role):
        r = self.pv_instance('register', '--dir', self.client_dir(role), '--name', 'Link-rate test client')
        if r.returncode:
            raise LinkrateError(f'pv-instance register failed ({r.returncode}): {(r.stderr or r.stdout).strip()[-400:]}')
        self.registered.add(role)

    def launch(self, role):
        cmd = [sys.executable, '-I', '-B', os.path.join(HERE, 'pv_launch.py'), self.client_dir(role), 'Desktop']
        for attempt in (1, 2):
            r = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
            if r.returncode == 0 and len(r.stdout.split()) == 5:
                return r.stdout.split()
            if attempt == 1 and 'not paired' in (r.stderr + r.stdout):
                self.register(role)
                continue
            raise LinkrateError(f'launch failed: {(r.stderr or r.stdout).strip()[-400:]}')

    def wait_no_session(self, role, limit=20):
        end = time.monotonic() + limit
        while time.monotonic() < end:
            try:
                if not api_get(self.test_dir(role), '/api/session').get('sessions'):
                    return True
            except Exception:  # noqa: BLE001 - the engine may be busy; try again
                pass
            time.sleep(1)
        return False

    def stop_pid(self, proc, grace=10):
        if proc.poll() is None:
            proc.send_signal(signal.SIGTERM)  # pvclient: LiStopConnection and its summary line
            try:
                proc.wait(grace)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(5)

    def one_run(self, run):
        role = run['engine']
        rdir = os.path.join(self.out, f'run-{run["index"]:03d}-{run["arm"]}-{role}-{run["config"]}-r{run["repeat"]}')
        os.makedirs(rdir, exist_ok=True)
        result = {'plan': dict(run, engine_dir=self.engines[role]), 'error': None, 'dir': rdir}
        result['started_wall'] = time.time()
        result['started_mono_ms'] = time.monotonic() * 1e3
        client = calls = None
        samples = []
        try:
            if not self.wait_no_session(role):
                result['note'] = 'a session from before was still listed after 20 s'
            rikey, rikeyid, url, appversion, modes = self.launch(role)
            env = dict(os.environ)
            for k in list(env):
                if k.startswith('PVCLIENT_'):
                    del env[k]
            env.update(run['env'])
            env['PVCLIENT_TRACE'] = os.path.join(rdir, 'trace.txt')
            binary = os.path.join(TOOL_ENGINE, run['binary'])
            with open(os.path.join(rdir, 'pvclient.log'), 'w') as log:
                client = subprocess.Popen([binary, '127.0.0.1', appversion, url, rikey, rikeyid, run['codec_mask'],
                                           str(run['duration']), modes], stdout=log, stderr=subprocess.STDOUT, env=env)
            self.children.append(client)
            if run['calls']:
                with open(os.path.join(rdir, 'calls.log'), 'w') as calls_log:
                    calls = subprocess.Popen([sys.executable, '-I', '-B', os.path.join(HERE, 'bitrate_probe.py'), 'calls',
                                              self.client_dir(role), os.path.join(rdir, 'calls.txt'), run['calls']],
                                             stdout=calls_log, stderr=subprocess.STDOUT)
                self.children.append(calls)
            deadline = time.monotonic() + run['duration'] + 30
            next_t = time.monotonic()
            while client.poll() is None and time.monotonic() < deadline:
                samples.append(sample_once(self.test_dir(role)))
                next_t += 1
                time.sleep(max(0, next_t - time.monotonic()))
            if client.poll() is None:
                result['note'] = (result.get('note', '') + ' pvclient outlived its duration: stopped').strip()
            self.stop_pid(client)
            if calls:
                try:
                    calls.wait(30)
                except subprocess.TimeoutExpired:
                    self.stop_pid(calls, 2)
            result['client_exit'] = client.returncode
        except Exception as e:  # noqa: BLE001 - one failed run is a line, not the end
            result['error'] = f'{type(e).__name__}: {e}'
        finally:
            for p in (client, calls):
                if p is not None:
                    self.stop_pid(p, 3)
                    if p in self.children:
                        self.children.remove(p)
        result['ended_mono_ms'] = time.monotonic() * 1e3
        result['ended_wall'] = time.time()
        result['samples'] = samples
        result['client'] = parse_client_log(os.path.join(rdir, 'pvclient.log'))
        result['trace'] = parse_trace(os.path.join(rdir, 'trace.txt'))
        result['calls'] = read_events(os.path.join(rdir, 'calls.txt'))
        result['engine_log'] = engine_log(self.test_dir(role), result['started_wall'] - 1, result['ended_wall'] + 1)
        return result

    def write(self, result):
        with open(os.path.join(self.out, 'results.jsonl'), 'a') as f:
            f.write(json.dumps(result, sort_keys=True) + '\n')
            f.flush()
            os.fsync(f.fileno())

    def run(self):
        for gi, g in enumerate(self.groups, 1):
            role = g['engine']
            print(f'linkrate: instance {gi}/{len(self.groups)}: repeat {g["repeat"]}, {role} engine, {g["config"]}, '
                  f'{len(g["runs"])} runs', flush=True)
            argv = ['start', '--engine', self.engines[role], '--encoder', 'vaapi', '--test-dir', self.test_dir(role),
                    '--max-life', self.args.max_life]
            if self.args.output:
                argv += ['--output', self.args.output]
            for line in g['conf_lines'] + (self.args.conf_extra or []):
                argv += ['--conf-extra', line]
            started = False
            try:
                r = self.pv_instance(*argv)
                if r.returncode:
                    raise LinkrateError(f'pv-instance start failed ({r.returncode}): {(r.stderr or r.stdout).strip()[-400:]}')
                started = True
                if role not in self.registered:
                    self.register(role)
                for run in g['runs']:
                    res = self.one_run(run)
                    self.write(res)
                    print(f'linkrate: #{run["index"]} {run["arm"]} {role}/{run["config"]}: '
                          + (res['error'] or f'{(res["trace"] or {}).get("frames", 0)} frames'), flush=True)
            except Exception as e:  # noqa: BLE001 - this instance's runs are lines with the error
                done = self.done_indexes()
                for run in g['runs']:
                    if run['index'] not in done:
                        self.write({'plan': dict(run, engine_dir=self.engines[role]), 'error': str(e)})
                print(f'linkrate: {e}', file=sys.stderr, flush=True)
            finally:
                if started:
                    self.pv_instance('stop')

    def done_indexes(self):
        try:
            return {json.loads(ln)['plan']['index'] for ln in open(os.path.join(self.out, 'results.jsonl'))}
        except (OSError, ValueError, KeyError):
            return set()


def cmd_run(args):
    tools = tools_dir(args.tools)
    require_lock(tools)  # first: nothing starts without the lock
    groups = make_plan(args.repeats, args.h1_repeats, args.arms, args.configs)
    engines = {'test': os.path.realpath(args.engine)}
    if args.baseline_engine:
        engines['baseline'] = os.path.realpath(args.baseline_engine)
    preflight(groups, engines)
    out = not_in_tmp(args.out or os.path.expanduser(time.strftime('~/Work/.scratch/linkrate/%Y%m%d-%H%M%S')))
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, 'plan.json'), 'w') as f:
        json.dump({'groups': groups, 'engines': engines, 'argv': sys.argv}, f, indent=1)
    runner = Runner(args, groups, engines, tools, out)

    def on_term(sig, frame):
        raise KeyboardInterrupt  # the finally blocks stop pvclient and the instance

    signal.signal(signal.SIGTERM, on_term)
    print(f'linkrate: {len(plan_runs(groups))} runs, about {estimate_s(groups) / 60:.0f} min; results in {out}/results.jsonl',
          flush=True)
    try:
        runner.run()
    except KeyboardInterrupt:
        for p in list(runner.children):
            runner.stop_pid(p, 3)
        print('linkrate: interrupted', file=sys.stderr)
        return 130
    print(f'linkrate: done; python3 -I {os.path.join(HERE, "linkrate.py")} summarize {out}/results.jsonl')
    return 0


# ---------------------------------------------------------------- summarize


def merge_intervals(intervals, within=MERGE_MS):
    out = []
    for a, b in sorted(intervals):
        if out and a - out[-1][1] < within:
            out[-1][1] = max(out[-1][1], b)
        else:
            out.append([a, b])
    return out


def session_end(run):
    """Session end, the earliest of: the client's duration after connection start, its
    "connection terminated" time, the first sample without the session after one with it, or the
    run's end"""
    cl = run.get('client') or {}
    ends = [run.get('ended_mono_ms')]
    if cl.get('connection_started_ms') is not None:
        ends.append(cl['connection_started_ms'] + run['plan']['duration'] * 1e3)
    ends.append(cl.get('terminated_ms'))
    listed = False
    for s in run.get('samples') or []:
        if s.get('sessions'):
            listed = True
        elif listed and not s.get('error'):
            ends.append(s['t_ms'])
            break
    ends = [e for e in ends if e is not None]
    return min(ends) if ends else None


def run_valid(run):
    """(valid, why not): can the verdicts use the run"""
    if run.get('error'):
        return False, run['error']
    cl = run.get('client') or {}
    if cl.get('summary') is None:
        return False, 'no "stopped" summary from pvclient'
    if cl.get('failed'):
        return False, cl['failed'][0]
    if not (run.get('trace') or {}).get('frames'):
        # Video but no whole frame (the library ends the stream after 10 s without one) is the
        # strongest loop, not a broken run (see 0176). Only a run with no video at all is invalid
        summary = cl.get('summary') or {}
        if cl.get('connection_started_ms') is None or not summary.get('video_datagrams'):
            return False, 'no video received'

    if not [s for s in run.get('samples') or [] if s.get('sessions')]:
        return False, 'no /api/stats sample with the session'
    return True, ''


def loop_intervals(run):
    """The loops of one run (rule in the module docstring)"""
    tr = run.get('trace') or {}
    cl = run.get('client') or {}
    end = run.get('ended_mono_ms')
    started = cl.get('connection_started_ms')
    intervals = [list(g) for g in tr.get('gaps') or []]
    first, last = tr.get('first_frame_ms'), tr.get('last_frame_ms')
    stop = session_end(run)
    if started is not None:
        if first is None:
            if stop is not None and stop - started >= GAP_MS:
                intervals.append([started, stop])
        elif first - started >= GAP_MS:
            intervals.append([started, first])
    if last is not None and stop is not None and stop - last >= GAP_MS:
        intervals.append([last, stop])
    keyframes = sorted(tr.get('keyframes_ms') or [])
    pending = []
    ki = 0
    for t in sorted(tr.get('requests_ms') or []) + [math.inf]:
        # asks since the last keyframe received: a keyframe before t closes the batch
        while ki < len(keyframes) and keyframes[ki] <= t:
            k = keyframes[ki]
            if len(pending) >= ASK_LOOP and k - pending[0] >= ASK_LOOP_MS:
                intervals.append([pending[0], k])
            pending = []
            ki += 1
        if t == math.inf:
            break
        pending.append(t)
    if len(pending) >= ASK_LOOP:
        until = stop if stop is not None else pending[-1]
        if until - pending[0] >= ASK_LOOP_MS:
            intervals.append([pending[0], until])
    return merge_intervals(intervals)


def lr_of(sample):
    s = sample.get('sessions') or []
    return s[0].get('link_rate') if s else None


def session_of(sample):
    s = sample.get('sessions') or []
    return s[0] if s else None


def run_facts(run):
    samples = [s for s in run.get('samples') or [] if s.get('sessions')]
    lrs = [lr_of(s) for s in samples]
    present = [x for x in lrs if x]
    final = present[-1] if present else None
    bitrates = []
    for s in samples:
        se = session_of(s)
        v = se.get('applied_bitrate_kbps', se.get('encoder_bitrate_kbps'))
        if v is not None:
            bitrates.append((s['t_ms'], v))
    decisions = []
    for x in present:
        d = x.get('last_decision')
        if d and (not decisions or (d.get('from_kbps'), d.get('to_kbps'), d.get('kind')) != decisions[-1][:3]):
            decisions.append((d.get('from_kbps'), d.get('to_kbps'), d.get('kind'), d.get('applied')))
    log = (run.get('engine_log') or {}).get('lines', {}).get('link_rate', [])
    n6_lines = [ln for ln in log if "encoder's rate control" not in ln]
    pacing = [((session_of(s).get('pacing') or {}).get('mode')) for s in samples]
    fec_modes = [((session_of(s).get('fec') or {}).get('mode')) for s in samples]
    pings = [session_of(s).get('control_ping_ms') for s in samples if session_of(s).get('control_ping_ms')]
    # the first sample with a cut: its last_decision is the first cut only when it shows one cut
    first_cut = next((x for x in present if (x.get('cuts') or 0) >= 1), None)
    first_cut_ratio = None
    if first_cut and first_cut.get('cuts') == 1:
        d = first_cut.get('last_decision') or {}
        if d.get('from_kbps') and d.get('to_kbps') and d['to_kbps'] < d['from_kbps']:
            first_cut_ratio = d['to_kbps'] / d['from_kbps']
    valid, invalid_why = run_valid(run)
    cl = run.get('client') or {}
    return {
        'valid': valid, 'invalid_why': invalid_why, 'terminated': bool(cl.get('terminated')),
        'wire_mbps': (run.get('trace') or {}).get('wire_mbps_last10'), 'first_cut_ratio': first_cut_ratio,
        'samples': len(samples), 'link_rate_seen': bool(present), 'link_rate_null': bool(samples) and not present,
        'final': final, 'cuts': max((x.get('cuts') or 0 for x in present), default=None),
        'latches': sorted({x.get('latch') for x in present if x.get('latch') not in (None, 'none')}),
        'latch_seen': sorted({x.get('latch') for x in present if x.get('latch')}),
        'triggers': sorted({x.get('latch_trigger') for x in present if x.get('latch_trigger')}),
        'decisions': max((x.get('decisions') or 0 for x in present), default=None),
        'decision_list': decisions, 'bitrates': bitrates,
        'bitrate_changed': len({v for _, v in bitrates}) > 1,
        'n6_lines': n6_lines, 'pacing_mode': max(set(pacing), key=pacing.count) if pacing else None,
        'fec_mode': max(set(fec_modes), key=fec_modes.count) if fec_modes else None,
        'ping_ms': max(set(pings), key=pings.count) if pings else None,
        'loops': loop_intervals(run),
    }


def _verdict(ok, why):
    return ('PASS' if ok else 'FAIL', why)


NA = ('n.a.', '')


def check_group(arm, engine, config, runs, facts, all_groups):
    """(verdict, why) for one arm x engine x config, from design section 7"""
    ok_runs = [(r, f) for r, f in zip(runs, facts) if f['valid']]
    if not ok_runs:
        return ('n.a.', 'no valid run')
    F = [f for _, f in ok_runs]
    R = [r for r, _ in ok_runs]
    if config == 'off' and arm != 'H1':
        return ('n.a.', 'the reference arm')
    if engine == 'baseline':
        return ('n.a.', 'the reference for the N6 build')
    ended = sum(1 for f in F if f['terminated'])
    if ended and (arm in ('A', 'G', 'H', 'Q', 'QN', 'D', 'D2', 'D3', 'D4') or (arm == 'H1' and config == 'n6')):
        return ('FAIL', f'{ended} sessions terminated (nothing was to happen)')
    if arm == 'A':
        bad = [i for i, f in enumerate(F) if (f['cuts'] or 0) or f['bitrate_changed'] or f['latches'] or f['loops']]
        return _verdict(not bad, '0 changes, no latch, no loop' if not bad else f'{len(bad)} runs changed, latched or looped')
    if arm == 'H1' and config == 'n6':
        loops = sum(len(f['loops']) for f in F)
        cuts = sum(f['cuts'] or 0 for f in F)
        return _verdict(loops == 0 and cuts == 0, f'{loops} loops, {cuts} cuts in {len(F)} runs (expected 0 and 0)')
    if arm == 'H1' and config == 'off':
        looped = sum(1 for f in F if f['loops'])
        if len(F) < 10:
            return ('n.a.', f'{looped} of {len(F)} runs looped; the rule needs 10 runs')
        need = max(5, math.ceil(len(F) / 2))
        if looped >= need:
            return ('PASS', f'{looped} of {len(F)} runs looped (at least {need}): the arm separates N6 from off')
        return ('INCONCLUSIVE', f'only {looped} of {len(F)} runs looped (need {need}): the design\'s fallback applies '
                                '(measure the off arm\'s ordinary-frame loss at 100:128, use it if clean, or 20 runs); '
                                'not a failure of N6')
    if arm == 'H1L':
        bad = sum(1 for f in F if len(f['loops']) > 1)
        return _verdict(bad == 0, 'no second loop' if not bad else f'{bad} runs with a second loop')
    if arm in ('B256', 'B1024', 'C', 'N', 'E', 'O') and not any(f['link_rate_seen'] for f in F):
        return ('FAIL', 'no link_rate in /api/stats: N6 is not wired into this session')
    if arm in ('B256', 'B1024'):
        link = R[0]['plan'].get('link_mbps')
        bad, no_wire = [], 0
        for f in F:
            fk = (f['final'] or {}).get('kbps')
            if not f['latches'] or not f['cuts']:
                bad.append(f'latch {f["latches"] or "none"}, cuts {f["cuts"]}')
            if f['wire_mbps'] is None:
                no_wire += 1
            elif f['wire_mbps'] > link * 1.02:
                bad.append(f'wire {f["wire_mbps"]} Mbps over the {link} Mbps link (encoder {fk} kbps)')
        if bad:
            return ('FAIL', '; '.join(bad))
        if no_wire:
            return ('n.a.', f'latch and cuts; the wire rate is missing in {no_wire} runs (a trace without "# offered")')
        return ('PASS', f'latch, cuts, the wire (the last 10 s the host offered) at or under {link} Mbps')
    if arm == 'C':
        bad = []
        for r, f in ok_runs:
            st = (r.get('trace') or {}).get('steps') or []
            low = next((s['mono_ms'] for s in st if s['mbps'] <= 20), None)
            back = next((s['mono_ms'] for s in st if low and s['mono_ms'] > low and s['mbps'] > 20), None)
            if low is None or back is None:
                bad.append('the steps were not seen in the trace')
                continue
            cuts_at = [(s['t_ms'], (lr_of(s) or {}).get('cuts') or 0) for s in r['samples'] if lr_of(s)]
            before = max((c for t, c in cuts_at if t < low), default=0)
            during = max((c for t, c in cuts_at if t < back + 5000), default=0)
            kb = [(s['t_ms'], (lr_of(s) or {}).get('kbps')) for s in r['samples'] if lr_of(s)]
            after = [k for t, k in kb if t >= back and k is not None]
            recovered = bool(after) and after[-1] > min(after)
            if during <= before:
                bad.append('no cut at the drop')
            elif not recovered:
                bad.append(f'no recovery after it (kbps {min(after) if after else None} -> {after[-1] if after else None})')
        return _verdict(not bad, 'cuts at the drop, recovery after' if not bad else '; '.join(bad))
    if arm in ('D', 'D2', 'D3', 'D4'):
        bad = []
        for f in F:
            if f['link_rate_seen'] or f['n6_lines'] or f['bitrate_changed']:
                bad.append(f'N6 present: link_rate {f["final"] is not None}, {len(f["n6_lines"])} N6 lines, '
                           f'bitrate changed {f["bitrate_changed"]}')
        want_ping = 100 if arm == 'D2' else 500
        pings = {f['ping_ms'] for f in F}
        if pings - {want_ping}:
            bad.append(f'control_ping_ms {sorted(pings, key=str)} (expected {want_ping})')
        if bad:
            return ('FAIL', '; '.join(bad))
        base = all_groups.get((arm, 'baseline', 'n6'))
        bf = [x for x in base['facts'] if x['valid']] if base else []
        if not bf:
            return ('n.a.', 'no N6 on this build; no valid baseline run to compare the pacing and FEC modes with')
        mine = ({f['pacing_mode'] for f in F}, {f['fec_mode'] for f in F})
        theirs = ({f['pacing_mode'] for f in bf}, {f['fec_mode'] for f in bf})
        if mine != theirs:
            return ('FAIL', f'pacing/FEC modes {mine} differ from the baseline\'s {theirs}')
        return ('PASS', 'no N6, modes as the baseline')
    if arm == 'E':
        bad = []
        for r, f in ok_runs:
            ev = {e['call']: e for e in r.get('calls') or []}
            if (ev.get('caps') or {}).get('status') != '200':
                bad.append(f'capabilities {ev.get("caps")}')
            b = ev.get('bitrate=20000') or {}
            if b.get('status') != '200' or b.get('applied') != '20000':
                bad.append(f'/bitrate 20000 {b or "missing"}')
            for k in ('fail0', 'failneg'):
                if k in ev and (ev.get(k) or {}).get('status') != '400':
                    bad.append(f'{k} {ev.get(k)}')
            # The client's value is the last /bitrate answered 200 (failbad's "abc" counts: the
            # engine's number parser reads it as 5451)
            accepted = [e for e in r.get('calls') or [] if e['call'].startswith(('bitrate=', 'failbad')) and e.get('status') == '200']
            want = int(accepted[-1]['applied']) if accepted else None
            last = f['bitrates'][-1][1] if f['bitrates'] else None
            if want is not None and last != want:
                bad.append(f'final bitrate {last}, not the client\'s last accepted {want}')
            # Capabilities restores the session's own encoder rate (its first sample: the ANNOUNCE's
            # ask in encoder kbps, e.g. 62988 for 80000 on the wire)
            caps_t = (ev.get('caps') or {}).get('t_ms')
            if caps_t is not None and b.get('t_ms') is not None and f['bitrates']:
                start = f['bitrates'][0][1]
                between = [v for t, v in f['bitrates'] if caps_t + 2000 <= t < b['t_ms']]
                if between and between[-1] != start:
                    bad.append(f'no restore to the session\'s {start} after capabilities ({between[-1]})')
        return _verdict(not bad, 'restore, then the client\'s value; failed calls refused' if not bad else '; '.join(bad))
    if arm == 'G':
        bad = [f for f in F if (f['cuts'] or 0) or f['bitrate_changed']]
        return _verdict(not bad, '0 changes' if not bad else f'{len(bad)} runs changed the bitrate')
    if arm == 'H':
        bad = [f for f in F if not f['link_rate_seen']]
        return _verdict(not bad, 'as stock (N6 wired)' if not bad else f'{len(bad)} runs without link_rate in /api/stats')
    if arm == 'N':
        # 0178: the startup trigger (two requests on the library's 120-frame cadence: 4 s at 60 fps)
        # or 0171's repeated request latches, expected within N_LATCH_MS of connection start. Later,
        # by 0171's repeat, is row 0178's limit (a request off the cadence ends the start: a P-frame
        # came whole): reported, not failed. Ending at 10 s without a whole frame is the row's other
        # stated limit (21 of 64 such streams in the sim)
        bad, unseen, ended, late = [], 0, 0, 0
        for r, f in ok_runs:
            if not set(f['triggers']) & N_TRIGGERS:
                bad.append(f'latch triggers {f["triggers"] or "none"} (expected a startup or repeated request)')
            start = (r.get('client') or {}).get('connection_started_ms') or 0
            latched = next((s['t_ms'] for s in r.get('samples') or [] if (lr_of(s) or {}).get('latch') not in (None, 'none')), None)
            if latched is None:
                bad.append('no latch')
            elif latched - start > N_LATCH_MS:
                if STARTUP_TRIGGER in f['triggers']:
                    bad.append(f'the startup trigger latched {(latched - start) / 1000:.1f} s in (0178: by {N_LATCH_MS / 1000:.0f} s)')
                else:
                    late += 1
            ended += 1 if f['terminated'] else 0
            # Step downs only: a failed probe returns to the last good rate (0170), no 70 % cut
            cuts = [(a, b) for a, b, kind, _ in f['decision_list'] if a and b and b < a and kind == 'step_down']
            if not cuts or not f['cuts']:
                bad.append('no cut')
                continue
            first = f['first_cut_ratio']
            if first is None:
                unseen += 1  # 2+ cuts between two samples: the first was not seen
            elif not 0.45 <= first <= 0.55:
                bad.append(f'first cut to {first:.0%} (expected 50 %)')
            later = [b / a for a, b in cuts[1:]]
            if later and not all(0.65 <= x <= 0.75 for x in later):
                bad.append(f'later cuts to {", ".join(f"{x:.0%}" for x in later)} (expected 70 %)')
        note = f'; {ended} of {len(F)} clients still ended at their 10 s without a frame (row 0178\'s limit)' if ended else ''
        if late:
            note += f'; {late} of {len(F)} latched after {N_LATCH_MS / 1000:.0f} s by 0171\'s repeat (requests off the cadence: row 0178\'s limit)'
        if bad:
            return ('FAIL', '; '.join(bad) + note)
        if unseen:
            return ('n.a.', f'latch by {N_LATCH_MS / 1000:.0f} s and cuts; the first cut was not sampled alone in {unseen} runs' + note)
        return ('PASS', f'latch by {N_LATCH_MS / 1000:.0f} s (startup or repeated request), a cut to 50 %, then 70 %' + note)
    if arm in ('Q', 'QN'):
        bad, invalid = [], 0
        for r, f in ok_runs:
            after = (r.get('client') or {}).get('reask_after_ms') or []
            if not after:
                bad.append('no re-ask made')
            invalid += sum(1 for x in after if x >= 500)
            if f['latches'] or (f['cuts'] or 0):
                bad.append(f'latch {f["latches"]}, cuts {f["cuts"]}')
        if bad == ['no re-ask made'] * len(bad) and bad:
            return ('n.a.', 'the client made no re-ask (still content or no keyframe answer?)')
        why = 'no latch, no cut' if not bad else '; '.join(bad)
        if invalid:
            why += f' ({invalid} re-asks came 500 ms or more after their ask: not a decoder queue to the host)'
        return _verdict(not bad, why)
    if arm == 'O':
        bad = []
        for f in F:
            if not f['decisions']:
                bad.append('no decision recorded')
            if f['bitrate_changed'] or any(applied for *_, applied in f['decision_list']):
                bad.append('a decision was applied')
        return _verdict(not bad, f'decisions {[f["decisions"] for f in F]}, none applied (one per episode)'
                        if not bad else '; '.join(bad))
    return NA


def summarize(results):
    groups = {}
    for run in results:
        p = run['plan']
        g = groups.setdefault((p['arm'], p['engine'], p['config']), {'runs': [], 'facts': []})
        g['runs'].append(run)
        g['facts'].append(run_facts(run) if not run.get('error') else
                          {'valid': False, 'invalid_why': run['error'], 'samples': 0, 'loops': [], 'cuts': None,
                           'latches': [], 'final': None})
    rows = []
    order = {n: i for i, n in enumerate(ARM_NAMES)}
    for key in sorted(groups, key=lambda k: (order.get(k[0], 99), k[1] != 'test', CONFIG_ORDER.index(k[2]) if k[2] in CONFIG_ORDER else 9)):
        arm, engine, config = key
        g = groups[key]
        F = [f for f in g['facts'] if f['valid']]
        finals = [(f['final'] or {}).get('kbps') for f in F if f.get('final')]
        wires = [f['wire_mbps'] for f in F if f.get('wire_mbps') is not None]
        link = g['runs'][0]['plan'].get('link_mbps')
        verdict, why = check_group(arm, engine, config, g['runs'], g['facts'], groups)
        rows.append({
            'arm': arm, 'engine': engine, 'config': config, 'runs': len(g['runs']),
            'errors': sum(1 for f in g['facts'] if not f['valid']),
            'invalid': sorted({f['invalid_why'] for f in g['facts'] if not f['valid']}),
            'loops': sum(len(f['loops']) for f in F), 'runs_looping': sum(1 for f in F if f['loops']),
            'cuts': sum(f['cuts'] or 0 for f in F), 'latches': sorted({x for f in F for x in f.get('latch_seen', [])}),
            'final_kbps': statistics.median(finals) if finals else None,
            'wire_mbps': statistics.median(wires) if wires else None,
            'link_mbps': link,
            'p_median_bytes': statistics.median([r['trace']['p_median_bytes'] for r in g['runs']
                                                 if (r.get('trace') or {}).get('p_median_bytes')] or [0]),
            'verdict': verdict, 'why': why,
        })
    return rows


def print_summary(rows, out=sys.stdout):
    print(f'{"arm":<6}{"engine":<9}{"config":<8}{"runs":>5}{"err":>4}{"loops":>7}{"cuts":>6}  {"latch states":<28}'
          f'{"enc kbps":>9}{"wire":>7}{"link":>6}  verdict', file=out)
    for r in rows:
        fk = '-' if r['final_kbps'] is None else f'{r["final_kbps"]:.0f}'
        wk = '-' if r['wire_mbps'] is None else f'{r["wire_mbps"]:.1f}'
        lk = '-' if r['link_mbps'] is None else f'{r["link_mbps"]:g}'
        loops = f'{r["loops"]}/{r["runs_looping"]}'
        print(f'{r["arm"]:<6}{r["engine"]:<9}{r["config"]:<8}{r["runs"]:>5}{r["errors"]:>4}{loops:>7}{r["cuts"]:>6}  '
              f'{",".join(r["latches"]) or "-":<28}{fk:>9}{wk:>7}{lk:>6}  {r["verdict"]}: {r["why"]}', file=out)
        if r['invalid']:
            print(f'{"":<6}invalid runs: {"; ".join(r["invalid"])}', file=out)
    still = [r for r in rows if r['p_median_bytes'] and r['p_median_bytes'] < 2000]
    if still:
        print('\nwarning: median P-frame under 2 KB in ' + ', '.join(f'{r["arm"]}/{r["config"]}' for r in still)
              + ': the captured output may be still (a still desktop proves nothing)', file=out)
    print('\nloops: total/runs with one; a loop is 2 s without a frame, or 3+ keyframe asks with none for 1 s '
          '(linkrate.py docstring). enc kbps: the controller\'s final encoder rate (link_rate.kbps, median); '
          'wire: Mbps the host offered over the run\'s last 10 s (before the client\'s queue); link: the queue\'s Mbps',
          file=out)


def cmd_summarize(args):
    results = []
    with open(args.results) as f:
        for n, line in enumerate(f, 1):
            line = line.strip()
            if line:
                try:
                    results.append(json.loads(line))
                except ValueError as e:
                    raise LinkrateError(f'{args.results}:{n}: not JSON ({e})')
    rows = summarize(results)
    if args.json:
        json.dump(rows, sys.stdout, indent=1)
        print()
    else:
        print_summary(rows)
    return 1 if any(r['verdict'] == 'FAIL' for r in rows) else 0


def main(argv):
    ap = argparse.ArgumentParser(prog='linkrate.py', description=__doc__.split('\n')[0],
                                 formatter_class=argparse.RawDescriptionHelpFormatter, epilog=__doc__)
    sub = ap.add_subparsers(dest='sub', required=True)
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument('--repeats', type=int, default=3, help='repeats of every arm but H1 (default 3)')
    common.add_argument('--h1-repeats', type=int, default=10, help='repeats of H1 (default 10, the design\'s rule)')
    common.add_argument('--arms', help='comma-separated: ' + ','.join(ARM_NAMES))
    common.add_argument('--configs', help='comma-separated: ' + ','.join(CONFIG_ORDER))
    common.add_argument('--baseline-engine', help='release 41 (main d7b8ef09): <worktree>/engine, for D-D4')
    p = sub.add_parser('plan', parents=[common])
    p.add_argument('--engine', help='the N6 build (shown only)')
    p.add_argument('--json', action='store_true')
    p = sub.add_parser('run', parents=[common])
    p.add_argument('--engine', required=True, help='the N6 build: <worktree>/engine (work/build-dev)')
    p.add_argument('--out', help='results folder (default ~/Work/.scratch/linkrate/<time>)')
    p.add_argument('--output', help='the output the instance captures (pv-instance --output), e.g. DP-2')
    p.add_argument('--conf-extra', action='append', help='another config line for every instance (repeatable)')
    p.add_argument('--max-life', default='60m', help='pv-instance --max-life per instance (default 60m)')
    p.add_argument('--tools', help='tools/dev (default: this worktree\'s, else ~/Work/pyrovision/tools/dev)')
    p = sub.add_parser('summarize')
    p.add_argument('results')
    p.add_argument('--json', action='store_true')
    args = ap.parse_args(argv)
    try:
        if args.sub == 'plan':
            groups = make_plan(args.repeats, args.h1_repeats, args.arms, args.configs)
            if args.json:
                json.dump(groups, sys.stdout, indent=1)
                print()
            else:
                print(f'engines: test {args.engine or TOOL_ENGINE}; baseline {args.baseline_engine or "(--baseline-engine, needed by run for D-D4)"}')
                print_plan(groups)
            return 0
        if args.sub == 'run':
            return cmd_run(args)
        return cmd_summarize(args)
    except LinkrateError as e:
        print(f'linkrate: {e}', file=sys.stderr)
        return 2


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))

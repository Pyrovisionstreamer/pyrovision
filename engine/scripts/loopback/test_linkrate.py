#!/usr/bin/env python3
"""Unit tests of the link-rate loopback tooling: linkrate.py (plan, loop rule, expectations, the lock
gate), bitrate_probe.py's calls schedule and pvclient's parsers (pvclient --selftest, when built).
No engine, instance, stream or network.

  python3 -I -B -m unittest discover -s engine/scripts/loopback -p 'test_linkrate.py'
  python3 -I -B engine/scripts/loopback/test_linkrate.py
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True  # python3 -I ignores PYTHONDONTWRITEBYTECODE
HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)  # python3 -I leaves the script's folder out
import bitrate_probe  # noqa: E402
import linkrate  # noqa: E402

ENGINE = os.path.dirname(os.path.dirname(HERE))
SCRATCH = os.environ.get('TMPDIR') or os.path.expanduser('~/Work/.scratch')


# ---------------------------------------------------------------- synthetic runs


def frames_every(t0, t1, step=16.7):
    out, t = [], t0
    while t < t1:
        out.append(t)
        t += step
    return out


def make_run(arm='H1', config='n6', engine='test', duration=60, gaps=(), keyframes=(), requests=(),
             first=1000.0, last=None, started=0.0, end=None, terminated=None, samples=None, calls=None,
             env=None, steps=None, reask_after=None, error=None, link_mbps=100, wire=None, summary=True, frames=3000,
             failed=()):
    if not frames:
        first = None  # no frame: no first or last frame time (as parse_trace gives)
    last = None if not frames else (started + duration * 1000 - 100) if last is None else last
    end = (started + duration * 1000 + 500) if end is None else end
    plan = {'arm': arm, 'config': config, 'engine': engine, 'duration': duration, 'link_mbps': link_mbps,
            'env': env or {'PVCLIENT_BITRATE': '40000'}, 'index': 1, 'repeat': 1}
    return {
        'plan': plan, 'error': error, 'ended_mono_ms': end,
        'client': {'connection_started_ms': started, 'terminated': ['-1'] if terminated is not None else [],
                   'terminated_ms': terminated, 'reask_after_ms': list(reask_after or []), 'failed': list(failed),
                   'summary': {'frames': frames, 'video_datagrams': 1000} if summary else None},
        'trace': {'gaps': [list(g) for g in gaps], 'first_frame_ms': first, 'last_frame_ms': last, 'frames': frames,
                  'wire_mbps_last10': wire,
                  'keyframes_ms': list(keyframes), 'requests_ms': list(requests), 'steps': steps or [],
                  'p_median_bytes': 20000},
        'samples': samples if samples is not None else [sample(1000, lr())],
        'calls': calls or [], 'engine_log': {'lines': {'link_rate': []}, 'counts': {}},
    }


def lr(cuts=0, latch='none', kbps=40000, decisions=0, last_decision=None, trigger=None, delivered=None):
    return {'cuts': cuts, 'latch': latch, 'kbps': kbps, 'decisions': decisions, 'last_decision': last_decision,
            'latch_trigger': trigger, 'delivered_kbps': delivered, 'state': 'full'}


def sample(t, link_rate, bitrate=40000, pacing='none', ping=100, fec_mode=None):
    return {'t_ms': t, 'sessions': [{'link_rate': link_rate, 'pacing': {'mode': pacing}, 'fec': {'mode': fec_mode},
                                     'control_ping_ms': ping, 'encoder_bitrate_kbps': bitrate}]}


def verdict(runs, arm=None, engine='test', config='n6'):
    rows = linkrate.summarize(runs)
    arm = arm or runs[0]['plan']['arm']
    row = next(r for r in rows if (r['arm'], r['engine'], r['config']) == (arm, engine, config))
    return row['verdict'], row['why']


# ---------------------------------------------------------------- the plan


class PlanTest(unittest.TestCase):
    def setUp(self):
        self.groups = linkrate.make_plan()
        self.runs = linkrate.plan_runs(self.groups)

    def count(self, arm, engine='test', config='n6'):
        return sum(1 for r in self.runs if (r['arm'], r['engine'], r['config']) == (arm, engine, config))

    def test_every_arm_is_planned(self):
        planned = {r['arm'] for r in self.runs}
        self.assertEqual(planned, set(linkrate.ARM_NAMES))
        for arm in ('A', 'H1', 'B256', 'B1024', 'C', 'D', 'D2', 'D3', 'D4', 'E', 'G', 'H', 'N', 'Q', 'QN', 'O'):
            self.assertIn(arm, planned)

    def test_h1_runs_ten_times_against_off(self):
        self.assertEqual(self.count('H1', config='n6'), 10)
        self.assertEqual(self.count('H1', config='off'), 10)
        self.assertEqual(self.count('A'), 3)
        self.assertEqual(self.count('B256', config='off'), 3)
        g = linkrate.make_plan(repeats=1, h1_repeats=20)
        self.assertEqual(sum(1 for r in linkrate.plan_runs(g) if r['arm'] == 'H1'), 40)

    def test_interleaved(self):
        # repeat 1 runs every config before any repeat 2 run, and so on
        repeats = [g['repeat'] for g in self.groups]
        self.assertEqual(repeats, sorted(repeats))
        h1 = [(r['repeat'], r['config']) for r in self.runs if r['arm'] == 'H1']
        for rep in range(1, 11):
            self.assertEqual(sorted(c for r, c in h1 if r == rep), ['n6', 'off'])
        self.assertEqual([r['index'] for r in self.runs], list(range(1, len(self.runs) + 1)))

    def test_order_alternates(self):
        firsts = {}
        for g in self.groups:
            firsts.setdefault(g['repeat'], (g['engine'], g['config']))
        self.assertEqual(firsts[1], ('test', 'n6'))
        for rep in range(1, 10):
            self.assertNotEqual(firsts[rep], firsts[rep + 1], rep)
        # H1 alone (repeats 4-10): n6 and off take turns going first
        h1_first = [next(r['config'] for r in self.runs if r['arm'] == 'H1' and r['repeat'] == rep) for rep in range(1, 11)]
        self.assertEqual(h1_first, ['n6', 'off'] * 5)
        # the arms within an instance alternate too
        r1 = [r['arm'] for r in self.groups[0]['runs']]
        g2 = next(g for g in self.groups if g['repeat'] == 2 and (g['engine'], g['config']) == ('test', 'n6'))
        self.assertEqual([r['arm'] for r in g2['runs']], list(reversed(r1)))

    def test_off_is_both_off(self):
        self.assertEqual(linkrate.CONFIGS['off'], ('link_rate = off', 'wifi_pacing = off'))
        for r in self.runs:
            if r['config'] == 'off':
                self.assertEqual(r['conf_lines'], ['link_rate = off', 'wifi_pacing = off'])
        for g in self.groups:
            self.assertEqual(g['conf_lines'], list(linkrate.CONFIGS[g['config']]))
            self.assertTrue(any(line.startswith('link_rate = ') for line in g['conf_lines']))
            self.assertTrue(any(line.startswith('wifi_pacing = ') for line in g['conf_lines']))

    def test_tv_like_arms_run_on_the_baseline_too(self):
        base = [r for r in self.runs if r['engine'] == 'baseline']
        self.assertEqual(sorted({r['arm'] for r in base}), ['D', 'D2', 'D3', 'D4'])
        for arm in ('D', 'D2', 'D3', 'D4'):
            self.assertEqual(self.count(arm, 'baseline'), 3)
            self.assertEqual(self.count(arm, 'test'), 3)
        for r in base:
            self.assertEqual(r['config'], 'n6')
            self.assertEqual(r['client'], 'pyro')
        self.assertFalse([r for r in self.runs if r['engine'] == 'baseline' and r['arm'] not in ('D', 'D2', 'D3', 'D4')])

    def test_arm_settings(self):
        by = {}
        for r in self.runs:
            by.setdefault(r['arm'], r)
        for r in self.runs:
            self.assertEqual(r['env']['PVCLIENT_WIDTH'], '1920')
            self.assertEqual(r['env']['PVCLIENT_HEIGHT'], '1080')
            self.assertEqual(r['codec_mask'], '0x100')
        self.assertEqual(by['H1']['env']['PVCLIENT_BOTTLENECK'], '100:256')
        self.assertEqual(by['H1']['env']['PVCLIENT_BITRATE'], '40000')
        self.assertEqual(by['H1L']['env']['PVCLIENT_LOSS_EVERY'], '15')
        self.assertEqual(by['B256']['env']['PVCLIENT_BOTTLENECK'], '40:256')
        self.assertEqual(by['B1024']['env']['PVCLIENT_BOTTLENECK'], '40:1024')
        self.assertEqual(by['B256']['env']['PVCLIENT_BITRATE'], '80000')
        self.assertEqual(by['C']['env']['PVCLIENT_BOTTLENECK_STEPS'], '100@0,20@20,100@40')
        self.assertEqual(by['D']['env']['PVCLIENT_ROUTE'], 'wired,0,0')
        for arm in ('D', 'D2', 'D3', 'D4', 'H'):  # the design's table gives them no bottleneck
            self.assertNotIn('PVCLIENT_BOTTLENECK', by[arm]['env'])
        self.assertEqual(by['D2']['env']['PVCLIENT_ROUTE'], 'wifi,0,0')
        self.assertIn('PVCLIENT_LINK_MBPS', by['D3']['env'])
        self.assertNotIn('PVCLIENT_ROUTE', by['D3']['env'])
        self.assertEqual(by['D4']['env']['PVCLIENT_NUDGE'], '1')
        self.assertFalse({'PVCLIENT_ROUTE', 'PVCLIENT_LINK_MBPS', 'PVCLIENT_NUDGE'} & set(by['H']['env']))
        self.assertEqual(by['H']['client'], 'pyro')
        self.assertEqual(by['G']['env']['PVCLIENT_DROP'], '200')
        self.assertEqual(by['N']['client'], 'nofec')
        self.assertEqual(by['Q']['client'], 'stock')
        self.assertEqual(by['QN']['client'], 'nofec')
        self.assertEqual(by['Q']['env']['PVCLIENT_DECODE_QUEUE'], '15')
        self.assertNotIn('PVCLIENT_BOTTLENECK', by['Q']['env'])
        self.assertEqual(by['O']['config'], 'observe')
        self.assertEqual(by['O']['env'], by['B256']['env'])
        self.assertTrue(by['E']['calls'])
        self.assertEqual([k for _, k, _ in bitrate_probe.parse_calls(by['E']['calls'])], ['caps', 'bitrate', 'fail0', 'failneg'])
        self.assertEqual(by['E']['env']['PVCLIENT_BOTTLENECK'], '40:256')
        self.assertEqual(by['A']['env'], linkrate.COMMON_ENV)
        self.assertTrue(by['N']['binary'].endswith('build-nofec/pvclient'))
        self.assertTrue(by['D']['binary'].endswith('build-pyro/pvclient'))

    def test_filters(self):
        g = linkrate.make_plan(arms='A,=H1', configs='n6')
        self.assertEqual({(r['arm'], r['config']) for r in linkrate.plan_runs(g)}, {('A', 'n6'), ('H1', 'n6')})
        # the design's names take their variants
        self.assertEqual(linkrate.expand_arms('B'), ['B256', 'B1024'])
        self.assertEqual(linkrate.expand_arms('Q'), ['Q', 'QN'])
        self.assertEqual(linkrate.expand_arms('H1,=Q'), ['H1', 'H1L', 'Q'])
        self.assertEqual(linkrate.expand_arms('D,D2,D3,D4'), ['D', 'D2', 'D3', 'D4'])
        with self.assertRaises(linkrate.LinkrateError):
            linkrate.expand_arms('=B')
        g = linkrate.make_plan(arms='D', configs='off')  # D runs only under n6
        self.assertEqual(linkrate.plan_runs(g), [])
        with self.assertRaises(linkrate.LinkrateError):
            linkrate.make_plan(arms='A,Z')
        with self.assertRaises(linkrate.LinkrateError):
            linkrate.make_plan(configs='fast')
        with self.assertRaises(linkrate.LinkrateError):
            linkrate.make_plan(repeats=0)

    def test_plan_prints(self):
        out = subprocess.run([sys.executable, '-I', '-B', os.path.join(HERE, 'linkrate.py'), 'plan'], capture_output=True,
                             text=True, env=dict(os.environ, PYTHONDONTWRITEBYTECODE='1'))
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertIn(f'{len(self.runs)} runs on {len(self.groups)} instance starts', out.stdout)
        out = subprocess.run([sys.executable, '-I', '-B', os.path.join(HERE, 'linkrate.py'), 'plan', '--json'],
                             capture_output=True, text=True, env=dict(os.environ, PYTHONDONTWRITEBYTECODE='1'))
        self.assertEqual(len(linkrate.plan_runs(json.loads(out.stdout))), len(self.runs))
        out = subprocess.run([sys.executable, '-I', '-B', os.path.join(HERE, 'linkrate.py'), 'plan', '--arms', 'B,Q,D',
                              '--baseline-engine', '/somewhere/engine'], capture_output=True, text=True)
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertIn('baseline /somewhere/engine', out.stdout)
        out = subprocess.run([sys.executable, '-I', '-B', os.path.join(HERE, 'linkrate.py'), 'plan', '--arms', 'Z'],
                             capture_output=True, text=True)
        self.assertEqual(out.returncode, 2)
        self.assertIn('unknown arms: Z', out.stderr)


# ---------------------------------------------------------------- the loop rule


class LoopRuleTest(unittest.TestCase):
    def loops(self, **kw):
        return linkrate.loop_intervals(make_run(**kw))

    def test_clean_run(self):
        self.assertEqual(self.loops(), [])

    def test_a_gap_of_two_seconds(self):
        self.assertEqual(self.loops(gaps=[(10000, 12000)]), [[10000, 12000]])
        self.assertEqual(self.loops(gaps=[]), [])  # the trace keeps only gaps of 2 s or more

    def test_gaps_less_than_two_seconds_apart_are_one_loop(self):
        self.assertEqual(self.loops(gaps=[(10000, 12500), (13500, 16000)]), [[10000, 16000]])
        self.assertEqual(len(self.loops(gaps=[(10000, 12500), (15000, 17500)])), 2)

    def test_start_and_end(self):
        self.assertEqual(self.loops(first=2500), [[0.0, 2500]])
        self.assertEqual(self.loops(first=1999), [])
        self.assertEqual(self.loops(last=50000), [[50000, 60000]])  # no frame for the last 10 s
        self.assertEqual(self.loops(last=50000, terminated=50500), [])  # the session ended with the last frame
        self.assertEqual(self.loops(last=50000, terminated=55000), [[50000, 55000]])  # it died 5 s after it
        # the session no longer listed: its end
        gone = [sample(1000, lr()), sample(51000, lr()), {'t_ms': 51500, 'sessions': []}]
        self.assertEqual(self.loops(last=50000, samples=gone), [])
        gone[2]['t_ms'] = 53000
        self.assertEqual(self.loops(last=50000, samples=gone), [[50000, 53000]])
        self.assertEqual(self.loops(first=None, last=None), [[0.0, 60000.0]])  # never a frame

    def test_asks_without_a_keyframe(self):
        # three asks, the keyframe 1.2 s after the first: a loop
        self.assertEqual(self.loops(requests=[10000, 10100, 10200], keyframes=[11200]), [[10000, 11200]])
        # answered within 1 s: no loop
        self.assertEqual(self.loops(requests=[10000, 10100, 10200], keyframes=[10500]), [])
        # two asks only: no loop
        self.assertEqual(self.loops(requests=[10000, 10900], keyframes=[12000]), [])
        # asks split by a keyframe don't add up
        self.assertEqual(self.loops(requests=[10000, 10100, 10300, 10400], keyframes=[10200, 12000]), [])
        # asks never answered, until the end
        self.assertEqual(self.loops(requests=[50000, 50100, 50200], keyframes=[1000]), [[50000, 60000.0]])

    def test_ask_loops_and_gaps_merge(self):
        got = self.loops(gaps=[(10000, 12500)], requests=[9900, 10000, 10050], keyframes=[12500])
        self.assertEqual(got, [[9900, 12500]])


# ---------------------------------------------------------------- the expectations


class ExpectationTest(unittest.TestCase):
    def test_h1_off_needs_five_of_ten_loops(self):
        runs = [make_run(config='off', gaps=[(10000, 13000)] if i < 5 else []) for i in range(10)]
        self.assertEqual(verdict(runs, config='off')[0], 'PASS')
        runs = [make_run(config='off', gaps=[(10000, 13000)] if i < 4 else []) for i in range(10)]
        v, why = verdict(runs, config='off')
        self.assertEqual(v, 'INCONCLUSIVE')
        self.assertIn('100:128', why)
        runs = [make_run(config='off', gaps=[(10000, 13000)]) for i in range(9)]
        self.assertEqual(verdict(runs, config='off')[0], 'n.a.')

    def test_h1_n6_no_loop_no_cut(self):
        self.assertEqual(verdict([make_run() for _ in range(10)])[0], 'PASS')
        runs = [make_run() for _ in range(9)] + [make_run(gaps=[(10000, 13000)])]
        self.assertEqual(verdict(runs)[0], 'FAIL')
        runs = [make_run(samples=[sample(1000, lr(cuts=1))])]
        self.assertEqual(verdict(runs)[0], 'FAIL')

    def test_h1l_no_second_loop(self):
        self.assertEqual(verdict([make_run(arm='H1L', gaps=[(10000, 13000)])])[0], 'PASS')
        self.assertEqual(verdict([make_run(arm='H1L', gaps=[(10000, 13000), (30000, 33000)])])[0], 'FAIL')

    def test_a_no_change_no_latch(self):
        self.assertEqual(verdict([make_run(arm='A')])[0], 'PASS')
        bad = make_run(arm='A', samples=[sample(1000, lr()), sample(2000, lr(latch='provisional'))])
        self.assertEqual(verdict([bad])[0], 'FAIL')
        bad = make_run(arm='A', samples=[sample(1000, lr()), sample(2000, lr(), bitrate=30000)])
        self.assertEqual(verdict([bad])[0], 'FAIL')
        self.assertEqual(verdict([make_run(arm='A', config='off')], config='off')[0], 'n.a.')

    def test_missing_data_is_never_a_pass(self):
        self.assertEqual(verdict([make_run(arm='A', samples=[])])[0], 'n.a.')
        self.assertEqual(verdict([make_run(arm='A', error='launch failed')])[0], 'n.a.')
        self.assertEqual(verdict([make_run(arm='A', summary=False)])[0], 'n.a.')
        nothing = make_run(arm='A', frames=0)
        nothing['client']['summary']['video_datagrams'] = 0  # no video reached the client at all
        self.assertEqual(verdict([nothing])[0], 'n.a.')
        # video but no frame (0176's loopback): a valid run, one long loop, never a PASS
        self.assertNotEqual(verdict([make_run(arm='A', frames=0)])[0], 'PASS')
        self.assertEqual(verdict([make_run(arm='A', failed=['pvclient: stage RTSP handshake FAILED 1'])])[0], 'n.a.')
        rows = linkrate.summarize([make_run(arm='A'), make_run(arm='A', summary=False)])
        self.assertEqual((rows[0]['runs'], rows[0]['errors'], rows[0]['verdict']), (2, 1, 'PASS'))

    def test_a_dead_session_is_no_pass(self):
        # the connection ended 5 s in: its stall to the end counts, and nothing-happens arms fail
        dead = make_run(last=5000, terminated=20000)
        self.assertEqual(len(linkrate.loop_intervals(dead)), 1)
        self.assertEqual(verdict([dead])[0], 'FAIL')
        self.assertEqual(verdict([make_run(arm='A', terminated=59000)])[0], 'FAIL')
        off = [make_run(config='off', last=5000, terminated=20000) for _ in range(10)]
        self.assertEqual(verdict(off, config='off')[0], 'PASS')  # each of them looped

    def test_b_latch_cuts_under_the_link(self):
        cut = [sample(1000, lr(kbps=80000)), sample(9000, lr(cuts=2, latch='sustained', kbps=34000))]
        self.assertEqual(verdict([make_run(arm='B256', link_mbps=40, wire=39.5, samples=cut)])[0], 'PASS')
        # the wire, not the encoder's rate, is what must fit the link
        self.assertEqual(verdict([make_run(arm='B256', link_mbps=40, wire=43.0, samples=cut)])[0], 'FAIL')
        self.assertEqual(verdict([make_run(arm='B256', link_mbps=40, wire=None, samples=cut)])[0], 'n.a.')
        nolatch = make_run(arm='B256', link_mbps=40, wire=30, samples=[sample(9000, lr(cuts=1, kbps=30000))])
        self.assertEqual(verdict([nolatch])[0], 'FAIL')
        absent = make_run(arm='B256', link_mbps=40, wire=30, samples=[sample(9000, None)])
        self.assertEqual(verdict([absent])[0], 'FAIL')

    def test_c_cuts_at_the_drop_and_recovers(self):
        steps = [{'mono_ms': 20000, 'mbps': 20}, {'mono_ms': 40000, 'mbps': 100}]
        samples = [sample(10000, lr()), sample(25000, lr(cuts=1, kbps=17000)), sample(45000, lr(cuts=1, kbps=17000)),
                   sample(70000, lr(cuts=1, kbps=30000))]
        self.assertEqual(verdict([make_run(arm='C', steps=steps, samples=samples)])[0], 'PASS')
        flat = [sample(10000, lr()), sample(25000, lr(cuts=1, kbps=17000)), sample(70000, lr(cuts=1, kbps=17000))]
        self.assertEqual(verdict([make_run(arm='C', steps=steps, samples=flat)])[0], 'FAIL')
        none = [sample(10000, lr()), sample(70000, lr())]
        self.assertEqual(verdict([make_run(arm='C', steps=steps, samples=none)])[0], 'FAIL')

    def tv(self, engine, arm='D', ping=500, link_rate=None, pacing='link'):
        return make_run(arm=arm, engine=engine, samples=[sample(1000, link_rate, ping=ping, pacing=pacing)])

    def test_d_against_the_baseline(self):
        runs = [self.tv('test'), self.tv('baseline')]
        self.assertEqual(verdict(runs)[0], 'PASS')
        self.assertEqual(verdict(runs, engine='baseline')[0], 'n.a.')
        runs = [self.tv('test', arm='D2', ping=100, pacing='wifi'), self.tv('baseline', arm='D2', ping=100, pacing='wifi')]
        self.assertEqual(verdict(runs)[0], 'PASS')
        self.assertEqual(verdict([self.tv('test', arm='D2', ping=500), self.tv('baseline', arm='D2')])[0], 'FAIL')
        self.assertEqual(verdict([self.tv('test', pacing='wifi'), self.tv('baseline')])[0], 'FAIL')
        self.assertEqual(verdict([self.tv('test', link_rate=lr()), self.tv('baseline')])[0], 'FAIL')
        self.assertEqual(verdict([self.tv('test')])[0], 'n.a.')  # nothing to compare with
        self.assertEqual(verdict([self.tv('test', link_rate=lr())])[0], 'FAIL')  # N6 present needs no baseline
        lines = self.tv('test')
        lines['engine_log']['lines']['link_rate'] = ['[2026-11-11 10:00:00.000]: Info: Link rate: 127.0.0.1 pace latch: ...']
        self.assertEqual(verdict([lines, self.tv('baseline')])[0], 'FAIL')

    def test_e_restore_then_the_clients_value(self):
        calls = [{'t_ms': 15000, 'call': 'caps', 'status': '200', 'applied': 'hevc'},
                 {'t_ms': 25000, 'call': 'bitrate=20000', 'status': '200', 'applied': '20000'},
                 {'t_ms': 35000, 'call': 'fail0', 'status': '400', 'applied': '0'},
                 {'t_ms': 40000, 'call': 'failneg', 'status': '400', 'applied': '0'}]
        # The session's own rate is its first sample (62988 encoder kbps for an 80000 wire ask)
        samples = [sample(5000, lr(), bitrate=62988), sample(10000, lr(cuts=1, kbps=31038), bitrate=31038),
                   sample(20000, lr(cuts=1), bitrate=62988), sample(30000, lr(cuts=1), bitrate=20000),
                   sample(50000, lr(cuts=1), bitrate=20000)]
        env = {'PVCLIENT_BITRATE': '80000'}
        self.assertEqual(verdict([make_run(arm='E', calls=calls, samples=samples, env=env)])[0], 'PASS')
        stuck = samples[:2] + [sample(20000, lr(cuts=1), bitrate=31038)] + samples[3:]
        self.assertEqual(verdict([make_run(arm='E', calls=calls, samples=stuck, env=env)])[0], 'FAIL')
        bad = [dict(c, status='200') if c['call'] == 'fail0' else c for c in calls]
        self.assertEqual(verdict([make_run(arm='E', calls=bad, samples=samples, env=env)])[0], 'FAIL')
        # 0176's loopback: the engine's number parser takes /bitrate?bitrate=abc as 5451 (200),
        # so 5451 is the client's value and the final bitrate
        lenient = calls[:3] + [{'t_ms': 40000, 'call': 'failbad', 'status': '200', 'applied': '5451'}]
        after = samples[:4] + [sample(50000, lr(cuts=1), bitrate=5451)]
        self.assertEqual(verdict([make_run(arm='E', calls=lenient, samples=after, env=env)])[0], 'PASS')
        self.assertEqual(verdict([make_run(arm='E', calls=lenient, samples=samples, env=env)])[0], 'FAIL')

    def test_g_and_h(self):
        self.assertEqual(verdict([make_run(arm='G')])[0], 'PASS')
        self.assertEqual(verdict([make_run(arm='G', samples=[sample(1, lr(cuts=1))])])[0], 'FAIL')
        self.assertEqual(verdict([make_run(arm='H')])[0], 'PASS')
        self.assertEqual(verdict([make_run(arm='H', samples=[sample(1, None)])])[0], 'FAIL')

    def test_n_latch_on_a_repeat_then_50_and_70(self):
        trig = 'the client asked again for a keyframe that was sent'
        cut1 = {'kind': 'step_down', 'from_kbps': 80000, 'to_kbps': 40000, 'applied': True}
        cut2 = {'kind': 'step_down', 'from_kbps': 40000, 'to_kbps': 28000, 'applied': True}
        samples = [sample(1000, lr(latch='provisional', trigger=trig)),
                   sample(5000, lr(cuts=1, latch='provisional', trigger=trig, last_decision=cut1)),
                   sample(9000, lr(cuts=2, latch='sustained', trigger=trig, last_decision=cut2))]
        self.assertEqual(verdict([make_run(arm='N', samples=samples)])[0], 'PASS')
        other = [sample(s['t_ms'], dict(lr_, latch_trigger='three frames arrived incomplete within two seconds'))
                 for s in samples for lr_ in [s['sessions'][0]['link_rate']]]
        self.assertEqual(verdict([make_run(arm='N', samples=other)])[0], 'FAIL')
        deep = [sample(5000, lr(cuts=1, latch='provisional', trigger=trig,
                                last_decision=dict(cut1, to_kbps=20000)))]
        self.assertEqual(verdict([make_run(arm='N', samples=deep)])[0], 'FAIL')
        # two cuts between two samples: the first was never seen alone
        unseen = [sample(1000, lr(latch='provisional', trigger=trig)),
                  sample(9000, lr(cuts=2, latch='sustained', trigger=trig, last_decision=cut2))]
        self.assertEqual(verdict([make_run(arm='N', samples=unseen)])[0], 'n.a.')
        # 0176's loopback: a failed probe returns to the last good rate (85 % here), no E4 cut
        back = {'kind': 'probe_failed', 'from_kbps': 36322, 'to_kbps': 31038, 'applied': True}
        probe = samples[:2] + [sample(9000, lr(cuts=1, latch='provisional', trigger=trig, last_decision=back))]
        self.assertEqual(verdict([make_run(arm='N', samples=probe)])[0], 'PASS')
        wrong = samples[:2] + [sample(9000, lr(cuts=2, latch='provisional', trigger=trig, last_decision=dict(back, kind='step_down')))]
        self.assertEqual(verdict([make_run(arm='N', samples=wrong)])[0], 'FAIL')

    def test_n_0178_the_startup_trigger_latches_by_6_s(self):
        trig = 'the client asked again at the start for keyframes that were sent'
        cut1 = {'kind': 'step_down', 'from_kbps': 62988, 'to_kbps': 31038, 'applied': True}
        samples = [sample(1000, lr()), sample(5000, lr(latch='provisional', trigger=trig)),
                   sample(7000, lr(cuts=1, latch='provisional', trigger=trig, last_decision=cut1))]
        self.assertEqual(verdict([make_run(arm='N', samples=samples)])[0], 'PASS')
        # release 44 run-014: the repeated request only 10.9 s in; a request off the library's
        # cadence ends the start, so this is row 0178's limit: reported, not failed
        late = [sample(1000, lr()), sample(10900, lr(latch='provisional', trigger='the client asked again for a keyframe that was sent')),
                sample(11900, lr(cuts=1, latch='provisional', last_decision=cut1,
                                 trigger='the client asked again for a keyframe that was sent'))]
        v, why = verdict([make_run(arm='N', samples=late)])
        self.assertEqual(v, 'PASS')
        self.assertIn('1 of 1 latched after 6 s', why)
        # a late startup trigger is wrong (it fires on the second request on the cadence)
        slow = [sample(1000, lr()), sample(8000, lr(latch='provisional', trigger=trig)),
                sample(9000, lr(cuts=1, latch='provisional', trigger=trig, last_decision=cut1))]
        v, why = verdict([make_run(arm='N', samples=slow)])
        self.assertEqual(v, 'FAIL')
        self.assertIn('the startup trigger latched 8.0 s in', why)
        # run-068: no latch at all
        self.assertEqual(verdict([make_run(arm='N', samples=[sample(1000, lr()), sample(9000, lr())], terminated=10000)])[0], 'FAIL')
        # row 0178's limit: latched and cut in time, but the client still ended at 10 s: reported
        v, why = verdict([make_run(arm='N', samples=samples, terminated=10000)])
        self.assertEqual(v, 'PASS')
        self.assertIn("1 of 1 clients still ended", why)

    def test_a_run_whose_client_got_video_but_no_frame_is_one_long_loop(self):
        # 0176's loopback: video arrived (half lost in the queue), no frame completed, the library
        # ended the stream at 10 s: valid, a loop; a client that received no video at all is invalid
        run = make_run(arm='H1', config='off', frames=0, first=None, last=None, duration=10)
        facts = linkrate.run_facts(run)
        self.assertTrue(facts['valid'])
        self.assertEqual(len(linkrate.loop_intervals(run)), 1)
        dead = make_run(arm='H1', config='off', frames=0, first=None, last=None, duration=10)
        dead['client']['summary']['video_datagrams'] = 0
        self.assertFalse(linkrate.run_facts(dead)['valid'])

    def test_q_no_latch_no_cut(self):
        self.assertEqual(verdict([make_run(arm='Q', reask_after=[300, 310])])[0], 'PASS')
        _, why = verdict([make_run(arm='QN', reask_after=[300, 700])])
        self.assertIn('500 ms or more', why)
        self.assertEqual(verdict([make_run(arm='Q', reask_after=[300], samples=[sample(1, lr(latch='provisional'))])])[0], 'FAIL')
        self.assertEqual(verdict([make_run(arm='Q', reask_after=[])])[0], 'n.a.')

    def test_o_decides_without_applying(self):
        d = {'kind': 'cut', 'from_kbps': 80000, 'to_kbps': 40000, 'applied': False}
        good = make_run(arm='O', config='observe', samples=[sample(1000, lr(decisions=1, last_decision=d), bitrate=80000)])
        self.assertEqual(verdict([good], config='observe')[0], 'PASS')
        applied = make_run(arm='O', config='observe',
                           samples=[sample(1000, lr(decisions=1, last_decision=dict(d, applied=True)), bitrate=80000)])
        self.assertEqual(verdict([applied], config='observe')[0], 'FAIL')
        none = make_run(arm='O', config='observe', samples=[sample(1000, lr(), bitrate=80000)])
        self.assertEqual(verdict([none], config='observe')[0], 'FAIL')

    def test_summarize_cli(self):
        os.makedirs(SCRATCH, exist_ok=True)
        with tempfile.NamedTemporaryFile('w', suffix='.jsonl', dir=SCRATCH, delete=False) as f:
            for _ in range(2):
                f.write(json.dumps(make_run(arm='A')) + '\n')
            f.write(json.dumps(make_run(arm='G', samples=[sample(1, lr(cuts=1))])) + '\n')
        try:
            out = subprocess.run([sys.executable, '-I', '-B', os.path.join(HERE, 'linkrate.py'), 'summarize', f.name],
                                 capture_output=True, text=True, env=dict(os.environ, PYTHONDONTWRITEBYTECODE='1'))
            self.assertEqual(out.returncode, 1, out.stderr)  # a FAIL
            self.assertRegex(out.stdout, r'(?m)^A\s+test\s+n6\s+2\s+0\s+0/0\s+0 .*PASS')
            self.assertRegex(out.stdout, r'(?m)^G\s+test\s+n6\s+1 .*FAIL')
        finally:
            os.unlink(f.name)


# ---------------------------------------------------------------- run's raw facts and its lock gate


class RunPartsTest(unittest.TestCase):
    def write(self, text):
        os.makedirs(SCRATCH, exist_ok=True)
        f = tempfile.NamedTemporaryFile('w', dir=SCRATCH, delete=False)
        f.write(text)
        f.close()
        self.addCleanup(os.unlink, f.name)
        return f.name

    def test_parse_trace(self):
        lines = ['# pvclient trace: ...', '# clock mono_ns=1 li_us=2']
        t = 1000.0
        for i in range(200):
            ftype = 1 if i in (0, 150) else 0
            extra = ' ASK' if i == 100 else ' REASK' if i == 120 else ''
            lines.append(f'{t:.3f} {i} {ftype} 30000 1.0 1 2 3{extra}')
            t += 3000 if i == 50 else 16.7
        lines.insert(60, '# idr_request mono_ms=4000.000')
        lines.insert(61, '# loss_report mono_ms=4001.000 frames=5-5')
        lines.insert(62, '# step mono_ms=4002.000 mbps=20 at_s=20')
        lines.insert(63, '# offered mono_ms=1000.000 bytes=0')
        lines.insert(64, '# offered mono_ms=6000.000 bytes=25000000')
        lines.insert(65, '# offered mono_ms=16000.000 bytes=75000000')
        lines.append(f'{t:.3f} 999 2 500 1.0 1 2 3')  # a nudge
        tr = linkrate.parse_trace(self.write('\n'.join(lines) + '\n'))
        self.assertEqual(tr['frames'], 200)
        self.assertEqual(len(tr['gaps']), 1)
        self.assertEqual(len(tr['keyframes_ms']), 2)
        self.assertEqual((tr['idr_requests'], tr['loss_reports']), (1, 1))
        self.assertEqual((tr['asks'], tr['reasks']), (1, 1))
        self.assertEqual(tr['steps'], [{'mono_ms': 4002.0, 'mbps': 20.0}])
        self.assertEqual(tr['p_median_bytes'], 30000)
        self.assertEqual(tr['wire_mbps_last10'], 40.0)  # 50 MB over the last 10 s

    def test_parse_client_log(self):
        log = self.write('pvclient: connection started (mono_ms=1234.500)\n'
                         'pvclient: connection terminated -102 (mono_ms=5000.250)\n'
                         'pvclient: decoder queue re-ask 1: 15 frames after the keyframe, 312.4 ms after the ask\n'
                         'pvclient: stopped, frames=3000 nudges=0 video_datagrams=9 dropped=2 queue_dropped=2 '
                         'idr_requests=4 loss_reports=1 asks=2 reasks=1 reasks_late=0\n')
        c = linkrate.parse_client_log(log)
        self.assertEqual(c['connection_started_ms'], 1234.5)
        self.assertEqual(c['reask_after_ms'], [312.4])
        self.assertEqual(c['summary']['frames'], 3000)
        self.assertEqual(c['summary']['reasks'], 1)
        self.assertEqual(c['terminated'], ['-102'])
        self.assertEqual(c['terminated_ms'], 5000.25)

    def test_engine_log_by_time(self):
        import time as _t
        d = tempfile.mkdtemp(dir=SCRATCH)
        self.addCleanup(shutil.rmtree, d)
        base = _t.mktime((2026, 11, 11, 10, 0, 0, 0, 0, -1))
        with open(os.path.join(d, 'vibepollo.log'), 'w') as f:
            f.write('[2026-11-11 09:59:58.000]: Info: Link rate: before\n'
                    '[2026-11-11 10:00:01.000]: Info: Link rate: 127.0.0.1 pace latch: every frame paced\n'
                    '[2026-11-11 10:00:02.000]: Debug: type [IDX_REQUEST_IDR_FRAME]\n'
                    '[2026-11-11 10:00:03.000]: Warning: IDR storm: the client asks ...\n'
                    '[2026-11-11 10:00:03.000]: Warning: IDR storm: the client asks ...\n'
                    '[2026-11-11 10:00:20.000]: Info: Link rate: after\n')
        os.makedirs(os.path.join(d, 'logs'))
        shutil.copy(os.path.join(d, 'vibepollo.log'), os.path.join(d, 'logs', 'vibepollo-20261111-100000-000.log'))
        got = linkrate.engine_log(d, base, base + 10)
        self.assertEqual(got['counts']['link_rate'], 1)  # the rotated copy is not counted again
        self.assertEqual(got['counts']['idr_requested'], 1)
        self.assertEqual(got['counts']['idr_storm'], 2)  # twice in one file is twice
        self.assertEqual(len(got['lines']['link_rate']), 1)

    def test_run_refuses_without_the_lock(self):
        tools = linkrate.tools_dir()
        lock = self.write('')
        env = dict(os.environ, PV_LOCK=lock, PYTHONDONTWRITEBYTECODE='1')
        out = subprocess.run([sys.executable, '-I', '-B', os.path.join(HERE, 'linkrate.py'), 'run', '--engine', ENGINE,
                              '--tools', tools, '--out', os.path.join(SCRATCH, 'linkrate-never')],
                             capture_output=True, text=True, env=env, timeout=60)
        self.assertEqual(out.returncode, 2)
        self.assertIn('not under the heavy lock', out.stderr)
        self.assertFalse(os.path.exists(os.path.join(SCRATCH, 'linkrate-never')))

    def test_test_loopback_has_the_mode(self):
        with open(os.path.join(ENGINE, 'scripts', 'test-loopback.sh')) as f:
            text = f.read()
        self.assertIn('linkrate) shift; exec python3 -I "$engine_dir/scripts/loopback/linkrate.py" run --engine "$engine_dir"', text)
        self.assertIn('test-loopback.sh linkrate', text)


# ---------------------------------------------------------------- the parsers of the other tools


class CallsParserTest(unittest.TestCase):
    def test_valid(self):
        self.assertEqual(bitrate_probe.parse_calls('10:caps,20:bitrate=20000,30:fail0,40.5:failbad'),
                         [(10.0, 'caps', None), (20.0, 'bitrate', 20000), (30.0, 'fail0', None), (40.5, 'failbad', None)])
        self.assertEqual(bitrate_probe.parse_calls('0:caps'), [(0.0, 'caps', None)])

    def test_invalid(self):
        for bad in ('', '10:caps,', 'caps', '10:capz', '10:bitrate=', '10:bitrate=0', '10:bitrate=abc', '10:bitrate=600000',
                    '-1:caps', '10:caps,10:fail0', '20:caps,10:fail0', '10 :caps', '10:caps;20:fail0', 'inf:caps', '1e1:caps'):
            with self.assertRaises(ValueError, msg=bad):
                bitrate_probe.parse_calls(bad)

    def test_cli_exits_2(self):
        out = subprocess.run([sys.executable, '-I', '-B', os.path.join(HERE, 'bitrate_probe.py'), 'calls', 'x', 'y', '10:nope'],
                             capture_output=True, text=True, env=dict(os.environ, PYTHONDONTWRITEBYTECODE='1'))
        self.assertEqual(out.returncode, 2)
        self.assertIn('each call is', out.stderr)


class PvclientSelftest(unittest.TestCase):
    """pvclient's own parsers (PVCLIENT_BOTTLENECK_STEPS, PVCLIENT_DECODE_QUEUE): each built pvclient
    runs them on fixed inputs"""

    def test_selftest(self):
        found = 0
        for build in ('build', 'build-nofec', 'build-pyro', 'build-pyro-nofec'):
            b = os.path.join(ENGINE, 'work', 'loopback', build, 'pvclient')
            if not os.access(b, os.X_OK):
                continue
            found += 1
            with self.subTest(build=build):
                out = subprocess.run([b, '--selftest'], capture_output=True, text=True, timeout=30)
                self.assertEqual(out.returncode, 0, out.stdout + out.stderr)
                self.assertIn('pvclient selftest: OK', out.stdout)
        if not found:
            self.skipTest('no pvclient built (engine/scripts/test-loopback.sh build)')

    def test_bad_input_exits_2(self):
        b = os.path.join(ENGINE, 'work', 'loopback', 'build', 'pvclient')
        if not os.access(b, os.X_OK):
            self.skipTest('no pvclient built (engine/scripts/test-loopback.sh build)')
        args = [b, '127.0.0.1', '7.1.431.-1', 'rtsp://127.0.0.1:49010', '00' * 16, '1', '0x100', '1']
        for var, value in (('PVCLIENT_BOTTLENECK_STEPS', '100@5'), ('PVCLIENT_BOTTLENECK_STEPS', '100@0,20@20,'),
                           ('PVCLIENT_DECODE_QUEUE', '0'), ('PVCLIENT_DECODE_QUEUE', '15:0')):
            with self.subTest(var=var, value=value):
                out = subprocess.run(args, capture_output=True, text=True, timeout=30, env={var: value})
                self.assertEqual(out.returncode, 2, out.stderr)
                self.assertIn(var, out.stderr)


if __name__ == '__main__':
    unittest.main()

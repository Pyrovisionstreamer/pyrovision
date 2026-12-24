#!/usr/bin/env python3
"""Tests of perfetto_capture.sh, perfetto_frames.py and fetch-trace-processor.sh. No device and no
download: adb is a fake, and the traces are synthetic.

    python3 tools/latency/test_perfetto.py

The SQL runs on synthetic traces only where fetch-trace-processor.sh has cached the binary; those
tests are skipped elsewhere. With CI set they fail instead.
"""
import contextlib
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
FRAMES = os.path.join(HERE, "perfetto_frames.py")
CAPTURE = os.path.join(HERE, "perfetto_capture.sh")
FETCH = os.path.join(HERE, "fetch-trace-processor.sh")
MS = 1_000_000
BOOT = 5_000_000_000_000
MONO = 1_400_000_000_000  # the TV slept for an hour
APP = 100

HEADERS = {"clocks": "snapshot_id,boottime_ns,monotonic_ns", "counters": "ts,upid,process,counter,frame",
           "health": "kind,name,value"}
CLOCKS = [(0, BOOT, MONO)]
HEALTH = [("info", "buffer_bytes", 33554432), ("info", "surfaceflinger_slices", 240)]


def counters(frame, release_ms, submit_ms=None, upid=2):
    """pv.submit and pv.release of one frame, in ms after the clock snapshot."""
    rows = [(BOOT + int(release_ms * MS), upid, "ca.pyrovision.tv", "pv.release", frame)]
    if submit_ms is not None:
        rows.insert(0, (BOOT + int(submit_ms * MS), upid, "ca.pyrovision.tv", "pv.submit", frame))
    return rows


# ---- a trace file, by hand: python has no protobuf in its standard library. Field numbers are
# from Perfetto v60.0 protos/perfetto/trace/perfetto_trace.proto.

def varint(n):
    out = b""
    while n > 127:
        out += bytes([n & 127 | 128])
        n >>= 7
    return out + bytes([n])


def msg(*fields):
    out = b""
    for number, value in fields:
        if isinstance(value, int):
            out += varint(number << 3) + varint(value)
        else:
            value = value.encode() if isinstance(value, str) else value
            out += varint(number << 3 | 2) + varint(len(value)) + value
    return out


def packet(*fields):
    return msg((1, msg((10, 1), *fields)))


def clock_packet(boot, mono):
    return packet((8, boot), (6, msg((1, msg((1, 6), (2, boot))), (1, msg((1, 3), (2, mono))))))


def process_packet(*processes):
    return packet((2, msg(*[(1, msg((1, pid), (2, 1), (3, name))) for pid, name in processes])))


def atrace_packet(*events, lost=False):
    """(ms, pid, text) as the atrace library writes them, in one CPU's ftrace bundle."""
    rows = [(2, msg((1, BOOT + int(ms * MS)), (2, pid), (3, msg((2, text + "\n"))))) for ms, pid, text in events]
    return packet((1, msg((1, 0), *rows, *([(3, 1)] if lost else []))))


def stats_packet(*buffer):
    return packet((35, msg((1, msg((12, 1 << 25), *buffer)), (15, 1))))


def app_events(*frames, pid=APP):
    return [e for frame, submit, release in frames
            for e in ((submit, pid, f"C|{pid}|pv.submit|{frame}"), (release, pid, f"C|{pid}|pv.release|{frame}"))]


PROCESSES = process_packet((APP, "ca.pyrovision.tv"), (50, "/system/bin/surfaceflinger"))
SF_EVENTS = [(1, 50, "E|50"), (2, 50, "B|50|onMessageInvalidate"), (3, 50, "E|50")]


def stream_trace(snapshot=clock_packet(BOOT, MONO), stats=stats_packet(), lost=False, more=b""):
    """100 frames."""
    frames = [(812 + i, 110 + 1.5 * i, 111 + 1.5 * i) for i in range(100)]
    return (snapshot + PROCESSES
            + atrace_packet(*SF_EVENTS, *app_events(*frames), lost=lost) + more + stats)


class Temp(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.dir)

    def path(self, name, data=None):
        p = os.path.join(self.dir, name)
        if data is not None:
            with open(p, "wb") as f:
                f.write(data if isinstance(data, bytes) else data.encode())
        return p

    def frames(self, *args):
        return subprocess.run([sys.executable, FRAMES, *args], capture_output=True, text=True)

    def refused(self, r, code, text):
        self.assertEqual(r.returncode, code, r.stdout + r.stderr)
        self.assertIn(text, r.stderr)
        self.assertNotIn("Traceback", r.stderr)
        self.assertEqual(r.stdout, "")


class FramesFromQueryResults(Temp):
    @staticmethod
    def steady(frames=100):
        """Counters of so many frames, 10 ms each."""
        return [c for f in range(frames) for c in counters(f, 20 * f + 10, 20 * f)]

    def query(self, *args, **tables):
        """perfetto_frames.py on trace_processor's CSV output."""
        tables = {"clocks": CLOCKS, "counters": self.steady(), "health": HEALTH, **tables}
        for name, rows in tables.items():
            text = '"' + HEADERS[name].replace(",", '","') + '"\n'
            text += "".join(",".join(str(x) if isinstance(x, int) else f'"{x}"' for x in row) + "\n" for row in rows)
            if rows is not None:
                self.path(name + ".csv", text)
        return self.frames("trace-not-read", "--query-results", self.dir, *args)

    def ok(self, *args, **tables):
        r = self.query(*args, **tables)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_summary(self):
        frames = [c for f in range(120) for c in counters(f, 20 * f + (12 if f < 100 else 30), 20 * f)]
        self.assertEqual(self.ok(counters=sorted(frames)), "120 frames, 120 with a pv.submit, 120 with a pv.release; "
                         "submit to release p50 12.00 p95 30.00 ms (n=120)\n")

    def test_too_few_frames(self):
        self.ok(counters=self.steady(100))
        self.refused(self.query(counters=self.steady(99)), 1, "only 99 frames have both a pv.submit and a pv.release, at least 100")
        # Those with one of the two don't count
        self.refused(self.query(counters=self.steady(99) + counters(99, 2000, 1990)[:1]), 1, "only 99 frames")

    def test_percentiles_of_100_frames(self):
        # frame n takes n ms
        frames = [c for f in range(1, 101) for c in counters(f, 2 * f, f)]
        self.assertIn("submit to release p50 51.00 p95 95.00 ms (n=100)", self.ok(counters=sorted(frames)))

    def test_no_snapshot_exit_2(self):
        self.refused(self.query(clocks=[]), 2, "no clock snapshot")

    def test_sleep_during_the_capture_is_an_error(self):
        # snapshot jitter is fine, a jump between the clocks is not
        self.ok(clocks=[(0, BOOT, MONO), (1, BOOT + 10**10, MONO + 10**10 + 40_000)])
        self.refused(self.query(clocks=[(0, BOOT, MONO), (1, BOOT + 10**10, MONO + 10**9)]), 1, "slept")

    def test_no_app_counters_exit_3(self):
        text = "no pv.submit/pv.release counters: is it the debug build, with its frame trace on"
        self.refused(self.query(counters=[]), 3, text)
        self.refused(self.query(counters=counters(812, 120)), 3, text)  # one of the two is not enough

    def test_allow_no_app_counters(self):
        r = self.query("--allow-no-app-counters", counters=[])
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "240 SurfaceFlinger slices, 1 clock snapshots\n")

    def test_lost_data_is_an_error(self):
        lost = HEALTH + [("lost", "ftrace_cpu_has_data_loss", 2)]
        self.refused(self.query(health=lost), 1, "ftrace_cpu_has_data_loss 2")
        self.refused(self.query("--allow-no-app-counters", counters=[], health=lost), 1, "ftrace_cpu_has_data_loss 2")
        self.refused(self.query(health=[("info", "buffer_bytes", 0), HEALTH[1]]), 1, "no buffer statistics")

    def test_two_streams_are_an_error(self):
        self.refused(self.query(counters=counters(812, 120, 110) + counters(9, 121, 111, upid=7)), 1, "two processes")
        self.refused(self.query(counters=counters(812, 120, 110) + counters(1, 220, 210)), 1, "more than one stream")
        self.refused(self.query(counters=counters(812, 120, 110) + counters(812, 220, 210)), 1, "more than one stream")

    def early(self, frames, bad):
        """The counters of so many frames, the first `bad` of them released 1 ms before their submit."""
        rows = [c for f in range(frames) for c in counters(f, 20 * f + (-1 if f < bad else 10), 20 * f)]
        return self.query(counters=sorted(rows))

    def test_a_release_before_its_submit_is_left_out(self):
        for frames, bad in ((100, 1), (300, 3)):
            r = self.early(frames, bad)
            self.assertEqual((r.returncode, r.stdout), (0, (
                f"{frames} frames, {frames} with a pv.submit, {frames} with a pv.release; submit to release p50 10.00 "
                f"p95 10.00 ms (n={frames - bad}); {bad} left out: released before the submit\n")), r.stderr)
        at_once = [c for f in range(100) for c in counters(f, 20 * f, 20 * f)]
        self.assertNotIn("left out", self.ok(counters=at_once))

    def test_too_many_releases_before_the_submit(self):
        for frames, bad in ((1, 1), (99, 1), (100, 2), (300, 4)):
            self.refused(self.early(frames, bad), 1, f"{bad} of {frames} frames were released before their submit")

    def test_one_sided_frames_do_not_raise_the_limit(self):
        rows = counters(0, -1, 0) + [counters(f, 0, 20 * f)[0] for f in range(1, 200)]  # no release
        self.refused(self.query(counters=sorted(rows)), 1, "released before their submit")

    def test_a_frame_without_a_release(self):
        text = self.ok(counters=self.steady() + counters(100, 2010, 2000)[:1])
        self.assertEqual(text, "101 frames, 101 with a pv.submit, 100 with a pv.release; submit to release p50 10.00 p95 10.00 ms (n=100)\n")
        self.refused(self.query(counters=counters(812, 120) + counters(813, 137, 127)[:1]), 1, "no frame has both")

    def test_the_log(self):
        self.ok("--log", self.path("tp.log", "old"))
        self.assertFalse(os.path.exists(self.path("tp.log")))
        trace = self.path("t.pftrace", "a trace")
        self.refused(self.frames(trace, "--log", trace), 2, "is the trace itself")
        with open(trace) as f:
            self.assertEqual(f.read(), "a trace")

    def test_no_trace(self):
        self.refused(self.frames(self.path("no.pftrace")), 1, "no.pftrace")

    def test_broken_query_results(self):
        self.query()
        os.remove(self.path("health.csv"))
        self.refused(self.frames("t", "--query-results", self.dir), 1, "health.csv")
        self.path("health.csv", "| kind | name | value |\n")
        self.refused(self.frames("t", "--query-results", self.dir), 1, "health.csv")


def trace_processor():
    r = subprocess.run(["bash", FETCH, "--path"], capture_output=True, text=True)
    return r.stdout.strip() if r.returncode == 0 else None


@unittest.skipUnless(trace_processor() or os.environ.get("CI"), "trace_processor_shell is not cached (fetch-trace-processor.sh)")
class FramesFromTrace(Temp):
    def trace(self, data, *args):
        return self.frames(self.path("t.pftrace", data), *args)

    def test_stream(self):
        r = self.trace(stream_trace(), "--log", self.path("tp.log"))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "100 frames, 100 with a pv.submit, 100 with a pv.release; submit to release p50 1.00 p95 1.00 ms (n=100)\n")
        self.assertTrue(os.path.exists(self.path("tp.log")))

    def test_no_markers(self):
        data = clock_packet(BOOT, MONO) + PROCESSES + atrace_packet(*SF_EVENTS) + stats_packet()
        self.refused(self.trace(data), 3, "no pv.submit/pv.release counters")
        r = self.trace(data, "--allow-no-app-counters")
        self.assertEqual((r.returncode, r.stdout), (0, "1 SurfaceFlinger slices, 1 clock snapshots\n"), r.stderr)

    def test_no_snapshot(self):
        self.refused(self.trace(stream_trace(snapshot=b"")), 2, "no clock snapshot")

    def test_lost_data(self):
        self.refused(self.trace(stream_trace(lost=True)), 1, "ftrace_cpu_has_data_loss")
        # chunks_overwritten, chunks_discarded, trace_writer_packet_loss, patches_failed
        for field, name in ((3, "chunks_overwritten"), (18, "chunks_discarded"), (19, "packet_loss"), (6, "patches_failed")):
            self.refused(self.trace(stream_trace(stats=stats_packet((field, 5)))), 1, name)
        self.refused(self.trace(stream_trace(stats=b"")), 1, "no buffer statistics")

    def test_a_file_that_was_cut_short(self):
        # trace_processor reads these without a word
        whole = stream_trace()
        for data in (whole[:-3], whole[:len(whole) // 2], b"", b"not a trace\n"):
            self.refused(self.trace(data), 1, "not a complete Perfetto trace")

    def test_two_streams(self):
        other = process_packet((200, "ca.pyrovision.tv.debug")) + atrace_packet(*app_events((5, 111, 121), pid=200))
        self.refused(self.trace(stream_trace(more=other)), 1, "two processes")
        again = atrace_packet(*app_events((1, 300, 310)))
        self.refused(self.trace(stream_trace(more=again)), 1, "more than one stream")


class WithoutTraceProcessor(Temp):
    def test_the_sql_tests_can_not_be_skipped_in_ci(self):
        env = {k: v for k, v in os.environ.items() if k != "CI"}
        env["XDG_CACHE_HOME"] = self.path("empty")
        for ci, code, text in (({}, 0, "OK (skipped=1)"), ({"CI": "true"}, 1, "no trace_processor_shell")):
            r = subprocess.run([sys.executable, os.path.abspath(__file__), "FramesFromTrace.test_stream"],
                               env={**env, **ci}, capture_output=True, text=True)
            self.assertEqual(r.returncode, code, r.stderr)
            self.assertIn(text, r.stderr)


PIDFILE = "data/local/tmp/pv-perfetto.pid"
SLOW = 'touch "$D/running"; sleep 30 & wait'


class CaptureScript(Temp):
    """The fake adb runs the device's shell commands with /data in the test's folder. As on a device,
    they are not killed with the adb client."""

    def start(self, *args, perfetto="", pull='cp "$2" "$3"', shell="", adb=True):
        for folder in ("bin", "data/misc/perfetto-traces", "data/local/tmp"):
            os.makedirs(self.path(folder), exist_ok=True)
        with contextlib.suppress(FileNotFoundError):
            os.remove(self.path("running"))  # an earlier run's
        fake = self.path("fake-adb", f"""#!/bin/bash
D={self.dir}
echo "$*" >> "$D/calls"
set -- "${{@//\\/data\\/misc/$D/data/misc}}"
set -- "${{@//\\/data\\/local/$D/data/local}}"
case $1 in
  shell)
    {shell}
    PATH=$D/bin:$PATH setsid bash -c "${{*:2}}" <&0 &
    wait $! ;;
  pull) {pull} ;;
  *) echo "unexpected: $*" >&2; exit 9 ;;
esac
""")
        os.chmod(fake, 0o755)
        if perfetto is not None:
            self.path("bin/perfetto", f"""#!/bin/bash
D={self.dir}
echo $$ > "$D/session"
trap 'exit 0' TERM
cat > "$D/config"
while [[ $1 != -o ]]; do shift; done
echo trace > "$2"
{perfetto}
""")
            os.chmod(self.path("bin/perfetto"), 0o755)
        env = {k: v for k, v in os.environ.items() if k != "ADB"}
        if adb:
            env["ADB"] = fake
        p = subprocess.Popen(["bash", CAPTURE, *(args or (self.path("t.pftrace"),))], env=env, stdin=subprocess.DEVNULL,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True,
                             preexec_fn=lambda: signal.signal(signal.SIGINT, signal.SIG_DFL))
        self.addCleanup(self.stop_all, p)
        return p

    def stop_all(self, p):
        if p.poll() is None:
            os.killpg(p.pid, signal.SIGKILL)
        p.communicate()
        if self.session_runs():
            os.killpg(int(self.read("session")), signal.SIGKILL)

    def finish(self, p):
        out, err = p.communicate(timeout=20)
        return subprocess.CompletedProcess(p.args, p.returncode, out, err)

    def capture(self, *args, **fake):
        return self.finish(self.start(*args, **fake))

    def read(self, name):
        with open(self.path(name)) as f:
            return f.read()

    def session_runs(self):
        """Dead but not reaped counts as ended: the first process of a CI job's container, a sleep, never
        reaps an orphan, and a signal to it still succeeds."""
        try:
            with open(f"/proc/{int(self.read('session'))}/stat") as f:
                return f.read().rpartition(")")[2].split()[0] not in "ZX"
        except (FileNotFoundError, ProcessLookupError):
            return False

    def wait_until(self, what, why):
        end = time.monotonic() + 10
        while not what():
            self.assertLess(time.monotonic(), end, why)
            time.sleep(0.02)

    def nothing_left(self):
        self.wait_until(lambda: not self.session_runs(), "the recording still runs on the device")
        self.assertEqual([f for _, _, files in os.walk(self.path("data")) for f in files], [])
        self.assertEqual([f for f in os.listdir(self.dir) if f.startswith("t.pftrace")], [])

    def test_capture(self):
        r = self.capture(self.path("t.pftrace"), "7")
        self.assertEqual(r.returncode, 0, r.stderr)
        with open(os.path.join(HERE, "perfetto", "atrace.pbtxt")) as f:
            self.assertEqual(self.read("config"), f.read().replace("duration_ms: 20000", "duration_ms: 7000"))
        self.assertIn("duration_ms: 7000", self.read("config"))
        self.assertEqual(self.read("t.pftrace"), "trace\n")
        os.remove(self.path("t.pftrace"))
        self.nothing_left()

    def test_capture_no_perfetto_exit_4(self):
        text = "perfetto unavailable on this device: use sf_latency.sh"
        for broken in ({"perfetto": None}, {"pull": "echo 'adb: error: Permission denied' >&2; exit 1"}, {"pull": ':> "$3"'}):
            self.path("t.pftrace", "an earlier trace")
            r = self.capture(**broken)
            self.assertEqual(r.returncode, 4, r.stderr)
            self.assertIn(text, r.stderr)
            self.nothing_left()

    def test_capture_failure_is_not_unavailable(self):
        self.path("t.pftrace", "an earlier trace")
        r = self.capture(perfetto="echo 'Failed to connect to the traced service'; exit 1")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("Failed to connect", r.stderr)
        self.assertNotIn("pull", self.read("calls"))
        self.nothing_left()

    def test_a_lost_connection_stops_the_session(self):
        drop = 'if [[ $* == *"exec perfetto"* ]]; then trap "exit 1" USR1; (until [[ -e $D/running ]]; do sleep 0.02; done; kill -USR1 $$) & fi'
        r = self.capture(perfetto=SLOW, shell=drop)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.nothing_left()

    def test_a_signal_stops_the_session(self):
        for sig, code in ((signal.SIGINT, 130), (signal.SIGTERM, 143), (signal.SIGHUP, 129)):
            for send in (os.killpg, os.kill):  # a terminal signals the group, a supervisor may not
                with self.subTest(sig=sig, send=send.__name__):
                    p = self.start(perfetto=SLOW)
                    self.wait_until(lambda: os.path.exists(self.path("running")), "the recording did not start")
                    send(p.pid, sig)
                    r = self.finish(p)
                    self.assertEqual(r.returncode, code, r.stderr)
                    self.nothing_left()

    def bystander(self):
        p = subprocess.Popen(["sleep", "60"])
        self.addCleanup(p.wait)
        self.addCleanup(p.kill)
        return p

    def test_a_stale_pid_file_kills_nobody(self):
        other = self.bystander()
        os.makedirs(self.path("data/local/tmp"))
        self.path(PIDFILE, f"{other.pid}\n")
        r = self.capture(shell='if [[ $* == *"exec perfetto"* ]]; then exit 1; fi')
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIsNone(other.poll())
        self.nothing_left()

    def test_a_reused_pid_is_not_killed(self):
        other = self.bystander()
        r = self.capture(perfetto=f'echo {other.pid} > "$D/{PIDFILE}"')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIsNone(other.poll())
        os.remove(self.path("t.pftrace"))
        self.nothing_left()

    def test_files_beside_the_output_are_kept(self):
        for pull in ('cp "$2" "$3"', "exit 1"):
            for name in ("t.pftrace.log", "t.pftrace.part"):
                self.path(name, "the user's")
            self.capture(pull=pull)
            for name in ("t.pftrace.log", "t.pftrace.part"):
                self.assertEqual(self.read(name), "the user's")
                os.remove(self.path(name))
            if os.path.exists(self.path("t.pftrace")):
                os.remove(self.path("t.pftrace"))
            self.nothing_left()

    def test_an_unreachable_device_keeps_the_exit_code(self):
        r = self.capture(shell="echo 'error: device offline' >&2; exit 1")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("device offline", r.stderr)

    def test_capture_needs_adb_named(self):
        self.path("t.pftrace", "an earlier trace")
        r = self.capture(adb=False)
        self.assertEqual(r.returncode, 2)
        self.assertIn("set ADB", r.stderr)
        self.assertFalse(os.path.exists(self.path("t.pftrace")))
        self.assertEqual(self.capture(self.path("t"), "0").returncode, 2)


class FetchScript(Temp):
    def fetch(self, *args, curl="exit 9"):
        self.path("curl", f"#!/bin/bash\necho called >> {self.dir}/curl-calls\n{curl}\n")
        os.chmod(self.path("curl"), 0o755)
        env = dict(os.environ, XDG_CACHE_HOME=self.path("cache"), PATH=self.dir + os.pathsep + os.environ["PATH"])
        return subprocess.run(["bash", FETCH, *args], env=env, capture_output=True, text=True)

    def test_path_never_downloads(self):
        self.assertEqual(self.fetch("--path").returncode, 1)
        self.assertFalse(os.path.exists(self.path("curl-calls")))

    def test_wrong_hash_leaves_nothing(self):
        r = self.fetch(curl='while [ "$1" != -o ]; do shift; done; echo evil > "$2"')
        self.assertEqual(r.returncode, 1)
        self.assertIn("pinned SHA-256", r.stderr)
        self.assertEqual([f for _, _, files in os.walk(self.path("cache")) for f in files], [])
        self.assertEqual(self.fetch("--path").returncode, 1)

    def test_a_changed_binary_is_never_used(self):
        folder = os.path.join(self.dir, "cache", "pyrovision", "trace_processor", "v60.0")
        os.makedirs(folder)
        binary = self.path(os.path.join(folder, "trace_processor_shell"), f"#!/bin/bash\ntouch {self.dir}/ran\n")
        os.chmod(binary, 0o755)
        r = self.fetch("--path")
        self.assertEqual((r.returncode, r.stdout), (1, ""))
        self.assertIn("pinned SHA-256", r.stderr)
        self.fetch()  # downloads it again
        self.assertTrue(os.path.exists(self.path("curl-calls")))
        env = dict(os.environ, XDG_CACHE_HOME=self.path("cache"))
        r = subprocess.run([sys.executable, FRAMES, self.path("t", stream_trace())], env=env,
                           capture_output=True, text=True)
        self.refused(r, 1, "pinned SHA-256")
        self.assertFalse(os.path.exists(self.path("ran")))


if __name__ == "__main__":
    unittest.main()

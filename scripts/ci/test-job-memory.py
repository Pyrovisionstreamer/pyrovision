#!/usr/bin/env python3
"""Tests of scripts/ci/job-memory.sh: the job resource monitor (memory, CPU) never fails a job and
leaves nothing.

    scripts/ci/test-job-memory.py

The script starts a background sampler of the cgroup's anon memory and CPU early in each of the
seven heavy jobs and reports as their last step (if: always()); see
docs/handoff/2026-11-22-ubuntu-5900xt.md, "The memory monitor". The tests run it against made-up
cgroup folders (PYROVISION_CGROUP_ROOT) and their own state folder (PV_JOB_MEMORY_DIR): cgroup v2
files, none, a v1 layout, garbage, report without start, start twice. They check that every run
exits 0; the sampler keeps the highest anon and the most cores of an interval; report prints CPU
used since start against cpu.max (a quota, none, no file, cpu.stat alone), stops the sampler and
removes its folder; the sampler ends after its time and when its folder goes; report doesn't wait
3 s for a zombie sampler and never kills a process that took over its pid; and the seven jobs
start the sampler right after checkout and end with the report step. No root; nothing written
outside a temporary folder.
"""

import ctypes
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SCRIPT = os.path.join(REPO, "scripts", "ci", "job-memory.sh")
WORKFLOWS = os.path.join(REPO, ".gitea", "workflows")
# (workflow file, job): the jobs the hand-off names
JOBS = [("engine.yml", "build"), ("engine.yml", "host"), ("engine.yml", "package"), ("engine.yml", "test"),
        ("release.yml", "engine"), ("host-app.yml", "build"), ("host-app.yml", "bundle"),
        ("host-app.yml", "headless"), ("fuzz.yml", "native"), ("fuzz.yml", "engine-asan"), ("fuzz.yml", "rust"),
        ("fuzz.yml", "jvm")]
START_STEP = """\
      - name: Memory sampler
        run: bash "$GITHUB_WORKSPACE/scripts/ci/job-memory.sh" start || true
"""
LAST_STEP = """\
      - name: Memory of this job
        if: always()
        run: bash "$GITHUB_WORKSPACE/scripts/ci/job-memory.sh" report || true
"""
SUMMARY = re.compile(r"^job-memory: peak=(\S+) anon=(\S+) anon_max=(\S+) samples=(\d+) oom_kill=(\S+)$", re.M)
CPU = re.compile(r"^job-cpu: usage_usec=(\S+) wall_usec=(\S+) avg_cores=(\S+) peak_cores=(\S+) quota_cores=(\S+) "
                 r"nr_periods=(\S+) nr_throttled=(\S+) throttled_usec=(\S+) intervals=(\d+) hot=(\d+)$", re.M)
CPU_NA = ("n/a",) * 8 + ("0", "0")
failed = 0


def check(ok, what, detail=""):
    global failed
    print(f"  {'ok  ' if ok else 'FAIL'}  {what}{': ' + detail[-600:] if detail and not ok else ''}")
    failed += 0 if ok else 1


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)


def stat(anon, file=1000):
    return f"anon {anon}\nfile {file}\nkernel 5\nshmem 0\n"


class World:
    def __init__(self, tmp, name):
        self.cg = os.path.join(tmp, name, "cgroup")
        self.state = os.path.join(tmp, name, "state")
        os.makedirs(self.cg)

    def env(self, **extra):
        env = dict(os.environ, PYROVISION_CGROUP_ROOT=self.cg, PV_JOB_MEMORY_DIR=self.state,
                   PV_JOB_MEMORY_INTERVAL="0.1")
        env.update(extra)
        return env

    def run(self, what, **extra):
        p = subprocess.run(["bash", SCRIPT, what], env=self.env(**extra), capture_output=True,
                           text=True, timeout=30)
        return p.returncode, p.stdout + p.stderr

    def v2(self, anon=100, peak=5000, oom_kill=0):
        write(os.path.join(self.cg, "memory.peak"), f"{peak}\n")
        write(os.path.join(self.cg, "memory.events"), f"low 0\nhigh 0\nmax 42\noom 1\noom_kill {oom_kill}\noom_group_kill 0\n")
        self.anon(anon)

    def cpu(self, usage, periods=0, throttled=0, throttled_usec=0):
        p = os.path.join(self.cg, "cpu.stat")
        write(p + ".new", f"usage_usec {usage}\nuser_usec {usage}\nsystem_usec 0\nnr_periods {periods}\n"
                          f"nr_throttled {throttled}\nthrottled_usec {throttled_usec}\nnr_bursts 0\n")
        os.replace(p + ".new", p)

    def cpu_max(self, text):
        write(os.path.join(self.cg, "cpu.max"), text)

    def anon(self, value):
        # As the kernel would: the whole file at once
        p = os.path.join(self.cg, "memory.stat")
        write(p + ".new", stat(value))
        os.replace(p + ".new", p)

    def pid(self):
        try:
            return int(open(os.path.join(self.state, "pid")).read().strip())
        except (OSError, ValueError):
            return None

    def wait_for(self, cond, seconds=10):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if cond():
                return True
            time.sleep(0.05)
        return False

    def samples(self):
        try:
            return int(open(os.path.join(self.state, "max")).read().split()[1])
        except (OSError, ValueError, IndexError):
            return 0


def alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    # a zombie is gone for our purpose
    try:
        return open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()[0] != "Z"
    except OSError:
        return False


def summary(out):
    m = SUMMARY.search(out)
    return m.groups() if m else None


def cpu_summary(out):
    m = CPU.search(out)
    return m.groups() if m else None


def test_v2_report_and_sampler(tmp):
    print("cgroup v2: the sampler keeps the highest anon; report stops it and cleans up")
    w = World(tmp, "v2")
    w.v2(anon=100, peak=9_000_000_000, oom_kill=0)
    rc, out = w.run("start")
    check(rc == 0 and "sampling" in out, "start exits 0 and says it samples", out)
    check(w.wait_for(lambda: w.pid() and w.samples() >= 2), "the sampler writes its pid and samples")
    pid = w.pid()
    w.anon(7_000_000_000)
    check(w.wait_for(lambda: open(os.path.join(w.state, "max")).read().startswith("7000000000 ")), "it sees the rise")
    w.anon(300)
    check(w.wait_for(lambda: w.samples() >= 6), "and goes on sampling")
    rc, out = w.run("report")
    check(rc == 0, "report exits 0", out)
    check("memory.peak: 9000000000" in out and "oom_kill 0" in out and "\noom 1" in out and "anon 300" in out
          and "file 1000" in out, "report prints peak, oom, oom_kill, anon and file", out)
    check("oom_group_kill" not in out and "max 42" not in out, "and not the other counters", out)
    s = summary(out)
    check(s is not None and s[0] == "9000000000" and s[1] == "300" and s[2] == "7000000000" and int(s[3]) >= 6
          and s[4] == "0", "the summary line has the sampled maximum", out)
    check("::warning::" not in out, "no warning without an OOM kill", out)
    check(cpu_summary(out) == CPU_NA and "cpu.max: n/a" in out, "no cpu files: the CPU line is n/a", out)
    check(pid is not None and w.wait_for(lambda: not alive(pid), 5), "the sampler is gone after report")
    check(not os.path.exists(w.state), "its folder is removed", str(os.listdir(w.state)) if os.path.exists(w.state) else "")


def test_oom_kill_warns(tmp):
    print("an OOM kill in the job: a warning, still exit 0")
    w = World(tmp, "oom")
    w.v2(oom_kill=3)
    rc, out = w.run("report")
    check(rc == 0 and "oom_kill 3" in out and "::warning::" in out, "warns and exits 0", out)
    s = summary(out)
    check(s is not None and s[4] == "3" and s[2] == "n/a" and s[3] == "0", "summary: oom_kill=3, no sampler", out)


def test_no_files(tmp):
    print("no cgroup files (cgroup v1, another VM): n/a, exit 0, no sampler")
    w = World(tmp, "none")
    rc, out = w.run("start")
    check(rc == 0 and "no sampler" in out, "start exits 0 without a sampler", out)
    check(not os.path.exists(os.path.join(w.state, "pid")), "no sampler started")
    rc, out = w.run("report")
    check(rc == 0 and "memory.peak: n/a" in out, "report exits 0 with n/a", out)
    check(summary(out) == ("n/a", "n/a", "n/a", "0", "n/a"), "summary all n/a", out)
    check(cpu_summary(out) == CPU_NA, "CPU line all n/a", out)


def test_v1_layout(tmp):
    print("a cgroup v1 layout (memory/ folder): n/a, exit 0")
    w = World(tmp, "v1")
    write(os.path.join(w.cg, "memory", "memory.stat"), "rss 5\ncache 6\n")
    write(os.path.join(w.cg, "memory", "memory.max_usage_in_bytes"), "7\n")
    rc1, out1 = w.run("start")
    rc2, out2 = w.run("report")
    check(rc1 == 0 and rc2 == 0 and summary(out2) == ("n/a", "n/a", "n/a", "0", "n/a"), "both exit 0, n/a", out1 + out2)


def test_garbage(tmp):
    print("garbage in the files: ignored, exit 0")
    w = World(tmp, "garbage")
    write(os.path.join(w.cg, "memory.peak"), "lots\n")
    write(os.path.join(w.cg, "memory.events"), "oom_kill many\n\x00\x01\n")
    write(os.path.join(w.cg, "memory.stat"), "anon -5\nfile x\n")
    rc1, out1 = w.run("start")
    rc2, out2 = w.run("report")
    check(rc1 == 0 and rc2 == 0, "both exit 0", out1 + out2)
    check(summary(out2) == ("n/a", "n/a", "n/a", "0", "n/a"), "summary all n/a", out2)
    check(cpu_summary(out2) == CPU_NA, "CPU line all n/a", out2)
    w2 = World(tmp, "garbage-cpu")
    write(os.path.join(w2.cg, "cpu.stat"), "usage_usec lots\nnr_periods -1\n\x00\n")
    w2.cpu_max("max\n")
    rc1, out1 = w2.run("start")
    rc2, out2 = w2.run("report")
    check(rc1 == 0 and rc2 == 0 and cpu_summary(out2) == CPU_NA and "cpu.max: n/a" in out2,
          "garbage cpu.stat and a cpu.max without a period: exit 0, n/a", out1 + out2)
    rc, out = w.run("bogus")
    check(rc == 0, "an unknown command exits 0 too", out)


def test_unreadable_state(tmp):
    print("a state folder that can't be made: no sampler, exit 0")
    w = World(tmp, "nostate")
    w.v2()
    blocker = os.path.join(tmp, "nostate", "file")
    write(blocker, "x")
    rc, out = w.run("start", PV_JOB_MEMORY_DIR=os.path.join(blocker, "state"))
    check(rc == 0 and "no sampler" in out, "start exits 0", out)
    rc, out = w.run("report", PV_JOB_MEMORY_DIR=os.path.join(blocker, "state"))
    check(rc == 0 and summary(out) is not None, "report exits 0", out)


def test_start_twice(tmp):
    print("start twice: one sampler")
    w = World(tmp, "twice")
    w.v2()
    w.run("start")
    check(w.wait_for(lambda: w.pid()), "the first sampler runs")
    first = w.pid()
    rc, out = w.run("start")
    check(rc == 0 and "already runs" in out and w.pid() == first, "the second start leaves it", out)
    w.run("report")
    check(w.wait_for(lambda: not alive(first), 5), "report stops it")


def test_ends_by_itself(tmp):
    print("the sampler ends by itself: after its time, and when its folder goes")
    w = World(tmp, "timeout")
    w.v2()
    w.run("start", PV_JOB_MEMORY_MAX_SECONDS="1")
    check(w.wait_for(lambda: w.pid()), "it runs")
    pid = w.pid()
    check(w.wait_for(lambda: not alive(pid), 10), "it ends after PV_JOB_MEMORY_MAX_SECONDS")
    w2 = World(tmp, "gone")
    w2.v2()
    w2.run("start")
    check(w2.wait_for(lambda: w2.pid()), "another runs")
    pid = w2.pid()
    shutil.rmtree(w2.state)
    check(w2.wait_for(lambda: not alive(pid), 10), "it ends when its folder is removed")


def test_cpu(tmp):
    print("CPU: usage, wall and average since start, the most cores of an interval, throttling, cpu.max")
    w = World(tmp, "cpu")
    w.v2()
    w.cpu_max("1000000 100000\n")  # --cpus 10
    w.cpu(5_000_000, periods=100, throttled=1, throttled_usec=1000)
    rc, out = w.run("start")
    check(rc == 0 and "sampling" in out and os.path.exists(os.path.join(w.state, "cpu0")), "start records cpu0", out)
    check(w.wait_for(lambda: w.samples() >= 2), "the sampler samples")
    # 2 s of CPU at once: far above 9 cores over a 0.1 s interval
    w.cpu(7_000_000, periods=150, throttled=31, throttled_usec=2_001_000)
    check(w.wait_for(lambda: w.samples() >= 6), "and goes on")
    rc, out = w.run("report")
    c = cpu_summary(out)
    check(rc == 0 and c is not None, "report prints the CPU line", out)
    if c:
        usage, wall, avg, peak, quota, periods, throttled, tusec, nc, hot = c
        check(usage == "2000000" and periods == "50" and throttled == "30" and tusec == "2000000",
              "usage and throttling are the deltas since start", out)
        check(quota == "10.00" and "cpu.max: 1000000 100000 (10.00 cores)" in out, "cpu.max as cores", out)
        check(wall.isdigit() and 0 < int(wall) < 30_000_000, "wall is the time since start", out)
        check(float(avg) > 0 and abs(float(avg) - 2e6 / int(wall)) < 0.02, "average = usage / wall", out)
        check(float(peak) >= 9 and int(nc) >= 5 and 1 <= int(hot) < int(nc),
              "the peak interval and the intervals above 90% of the quota", out)
    check("30 of 50 periods (60%)" in out and "summed over the CPUs" in out, "the throttled share and time", out)
    check(summary(out) is not None and summary(out)[2] != "n/a", "the memory line is unchanged", out)

    print("CPU: no quota (cpu.max max), and cpu.stat without memory files")
    w = World(tmp, "cpu-noquota")
    w.cpu(1000)
    w.cpu_max("max 100000\n")
    rc, out = w.run("start")
    check(rc == 0 and "sampling" in out, "cpu.stat alone starts the sampler", out)
    check(w.wait_for(lambda: w.samples() == 0 and os.path.exists(os.path.join(w.state, "max"))), "it samples CPU only")
    w.cpu(500_000)
    time.sleep(0.5)
    rc, out = w.run("report")
    c = cpu_summary(out)
    check(rc == 0 and c is not None and c[4] == "max" and c[0] == "499000" and c[9] == "0" and c[3] != "n/a",
          "quota max: no interval is above it, the rest is measured", out)
    check("cpu.max: max 100000 (no quota)" in out, "says there is no quota", out)
    s = summary(out)
    check(s is not None and s[2] == "n/a" and s[3] == "0", "no memory files: anon_max n/a, 0 samples", out)

    print("CPU: report without start prints n/a for the deltas")
    w = World(tmp, "cpu-nostart")
    w.cpu(1000)
    w.cpu_max("200000 100000\n")
    rc, out = w.run("report")
    c = cpu_summary(out)
    check(rc == 0 and c is not None and c[0] == "n/a" and c[1] == "n/a" and c[4] == "2.00", "n/a, the quota still read", out)
    check("no full interval" in out, "says no full interval passed", out)

    print("CPU: an interval of 0 (or below 0.1 s) falls back to 5 s, no busy loop")
    for value in ("0", "0.0", "0.05"):
        w = World(tmp, f"interval-{value}")
        w.v2()
        w.cpu(1000)
        rc, out = w.run("start", PV_JOB_MEMORY_INTERVAL=value)
        check(rc == 0 and w.wait_for(lambda: w.samples() >= 1), f"interval {value}: started", out)
        time.sleep(0.5)
        n = w.samples()
        rc, out = w.run("report", PV_JOB_MEMORY_INTERVAL=value)
        check(rc == 0 and n <= 2 and "cores per 5 s" in out, f"interval {value}: 5 s, {n} samples in 0.5 s", out)


def test_zombie(tmp):
    print("a sampler that is already a zombie: report doesn't wait 3 s for it")
    w = World(tmp, "zombie")
    w.v2()
    # Be the subreaper so the stand-in's zombie stays unreaped, as under a job container's pid 1
    # (tail -f /dev/null)
    libc = ctypes.CDLL(None, use_errno=True)
    libc.prctl(36, 1, 0, 0, 0)  # PR_SET_CHILD_SUBREAPER
    other = subprocess.Popen(["bash", "-c", "trap 'exit 0' TERM; while :; do sleep 0.05; done",
                              "job-memory.sh", "__sample"])
    try:
        os.makedirs(w.state)
        write(os.path.join(w.state, "pid"), f"{other.pid}\n")
        t = time.monotonic()
        rc, out = w.run("report")
        took = time.monotonic() - t
        check(rc == 0 and took < 2, "report returns at once", f"{took:.1f} s; {out}")
        st = open(f"/proc/{other.pid}/stat").read().rsplit(")", 1)[1].split()[0]
        check(st == "Z", "the stand-in was a zombie, not reaped", st)
    finally:
        other.kill()
        other.wait()
        libc.prctl(36, 0, 0, 0, 0)


def test_reused_pid(tmp):
    print("a pid file naming another process: report leaves that process alone")
    w = World(tmp, "reused")
    w.v2()
    other = subprocess.Popen(["sleep", "30"])
    try:
        os.makedirs(w.state)
        write(os.path.join(w.state, "pid"), f"{other.pid}\n")
        rc, out = w.run("report")
        check(rc == 0 and other.poll() is None, "the other process still runs", out)
    finally:
        other.kill()
        other.wait()


def job_text(workflow, job):
    text = open(os.path.join(WORKFLOWS, workflow)).read()
    body = text.split("\njobs:\n", 1)[1]
    m = re.search(rf"^  {re.escape(job)}:\n(.*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)", body, re.S | re.M)
    return m.group(1) if m else ""


def test_workflows():
    print("the jobs: the sampler after their checkout, the same last step")
    for workflow, job in JOBS:
        body = job_text(workflow, job)
        steps = re.split(r"(?m)^(?=      - )", body.split("    steps:\n", 1)[-1])
        # The steps, without comment and blank lines
        steps = ["".join(l + "\n" for l in s.splitlines() if l.strip() and not l.lstrip().startswith("#"))
                 for s in steps]
        steps = [s for s in steps if s.startswith("      - ")]
        check(bool(steps) and steps[-1] == LAST_STEP, f"{workflow} {job}: ends with 'Memory of this job'",
              steps[-1] if steps else "no steps")
        idx = [i for i, s in enumerate(steps) if "actions/checkout@" in s]
        ok = bool(idx) and idx[0] + 1 < len(steps) and steps[idx[0] + 1] == START_STEP
        check(ok, f"{workflow} {job}: starts the sampler right after the checkout")
        check(sum(s == START_STEP for s in steps) == 1, f"{workflow} {job}: one sampler")


def main():
    base = os.environ.get("TMPDIR") or None
    tmp = tempfile.mkdtemp(prefix="test-job-memory-", dir=base)
    try:
        test_v2_report_and_sampler(tmp)
        test_oom_kill_warns(tmp)
        test_no_files(tmp)
        test_v1_layout(tmp)
        test_garbage(tmp)
        test_unreadable_state(tmp)
        test_start_twice(tmp)
        test_ends_by_itself(tmp)
        test_cpu(tmp)
        test_zombie(tmp)
        test_reused_pid(tmp)
        test_workflows()
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print("FAILED" if failed else "all passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())

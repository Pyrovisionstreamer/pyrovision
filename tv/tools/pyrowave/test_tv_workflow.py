#!/usr/bin/env python3
"""The checks of .gitea/workflows/tv-app.yml run, can fail, and done gates on every job but the
GPU runner's and changes. Also which skips tv/tools/test-pyrowave-decode.sh accepts, with a stub for the decode test.
Run: python3 -I tv/tools/pyrowave/test_tv_workflow.py (tv/tools/test-pyrowave-native.sh does)."""
import glob
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile

REPO = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", ".."))
sys.path.insert(0, os.path.join(REPO, "tools", "dev"))
from pvsweep_bot import ADVISORY_CHECKS, path_in, workflow_filter  # noqa: E402

JOB = "pyrowave-host-decode"
GPU_JOB = "pyrowave-gpu"
# The jobs done doesn't need: the GPU runner's, and the one that says whether it runs
OUTSIDE_DONE = {"done", GPU_JOB, "changes"}
# The whole step: anything added to it could turn a failed case green
DECODE_STEP = """\
      - name: Decode on lavapipe
        run: |
          export PV_SCRATCH=$HOME/pv-dev
          tv/tools/test-pyrowave-decode.sh --lavapipe --allow-skip --out "$PV_SCRATCH/host-decode"
"""
GPU_STEP = """\
      - name: Decode on the GPU
        run: |
          export PV_SCRATCH=$HOME/pv-dev
          tv/tools/test-pyrowave-decode.sh --out "$PV_SCRATCH/host-decode"
"""
LAB_STEP = """\
      - name: Lab activity in the debug APK only
        run: |
          tv/tools/check-debug-only.sh "$APP_DIR"/app/build/outputs/apk/release/*.apk "$APP_DIR"/app/build/outputs/apk/debug/*.apk
"""
PROBE_STEP = """\
      - name: GPU probe
        run: |
          fail() { echo "::error::$*"; exit 1; }
          gpus=$(nvidia-smi -L 2>&1) \\
            || fail "nvidia-smi failed: $gpus. After a driver update the host needs a reboot; while it is down, clear PV_GPU_LABEL"
          echo "$gpus"
          [[ $gpus == *'GPU 0:'* ]] || fail "nvidia-smi lists no GPU"
          [[ -s $VK_DRIVER_FILES ]] || fail "no NVIDIA Vulkan ICD at $VK_DRIVER_FILES"
"""
GRADLE_STEP = """\
      - name: Build
        working-directory: ${{ env.APP_DIR }}
        run: |
          rm -f local.properties
          chmod +x gradlew
          ./gradlew --no-daemon --stacktrace $GRADLE_TASKS
"""
SIZE_STEP = """\
      - name: Size budget, licence files and 16 KB pages (release APK)
        run: |
          shopt -s nullglob
          apks=("$APP_DIR"/app/build/outputs/apk/release/*.apk)
          (( ${#apks[@]} )) || { echo "::error::no release APK"; exit 1; }
          status=0
          scripts/ci/check-size.sh 'TV APK' "$TV_APK_BUDGET_MB" "${apks[@]}" || status=1
          scripts/ci/check-licences.sh tv "${apks[@]}" || status=1
          python3 -I scripts/ci/check-elf-alignment.py "${apks[@]}" || status=1
          exit $status
"""
PREBUILT_STEP = """\
      - name: Check the checked-in libraries against it
        run: |
          ndk=$(tv/tools/build-pyrowave.sh --print-ndk)
          python3 -I tv/tools/pyrowave/check-prebuilt.py tv/app/src/main/jni/pyrowave-renderer/prebuilt \\
            "$HOME/pv-dev/pyrowave/android" "$ANDROID_HOME/ndk/$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-readelf" --ndk "$ndk"
"""
# The whole job but its needs and RESULTS lines
DONE_JOB = """\
    if: always()
    needs: [%s]
    runs-on: ${{ vars.PV_LIGHT_LABEL || 'ubuntu-latest' }}
    timeout-minutes: 5
    steps:
      - name: Every tv-app job passed
        env:
          RESULTS: >-
%s        run: |
          status=0
          for r in $RESULTS; do
            echo "$r"
            [[ ${r#*=} == success ]] || status=1
          done
          exit $status
"""
ENCODER_SKIP = "the encoder needs subgroups of 16 or more, llvmpipe (LLVM 23.1.5, 256 bits) has 8"


def job_block(text, job):
    """The lines of one job, without comments."""
    m = re.search(rf"^  {re.escape(job)}:\n((?:(?:    .*)?\n)*)", text, re.M)
    return re.sub(r"^\s*#.*\n", "", m.group(1), flags=re.M) if m else ""


def step(job, name):
    """One step of a job_block, with the lines up to the next step."""
    m = re.search(rf"^      - name: {re.escape(name)}\n(?:(?!      - ).*\n)*", job, re.M)
    return m.group(0).rstrip("\n") + "\n" if m else ""


def script(step_text):
    return re.sub(r"^          ", "", step_text.split("        run: |\n", 1)[1], flags=re.M)


def test_dir(prefix):
    """A new folder outside /tmp, where test-pyrowave-decode.sh refuses its --out."""
    base = os.path.realpath(os.environ.get("TMPDIR") or "/tmp")
    if base == "/tmp" or base.startswith("/tmp/"):
        base = os.path.join(os.path.expanduser("~"), ".cache", "pyrovision-tests")
    os.makedirs(base, exist_ok=True)
    return tempfile.mkdtemp(prefix=prefix, dir=base)


AUDIT_STEP = """\
      - name: No GPU wait without a timeout
        run: |
          python3 -I tv/tools/pyrowave/granite_wait_audit.py "$HOME/pv-dev/pyrowave/android/src/pyrowave" \\
            --log "$HOME/pv-dev/pyrowave/granite-waits.txt"
"""


class TvWorkflow(unittest.TestCase):
    def setUp(self):
        with open(os.path.join(REPO, ".gitea", "workflows", "tv-app.yml"), encoding="utf-8") as f:
            self.text = f.read()

    def test_host_decode_job(self):
        self.assertIn(JOB, workflow_filter(self.text)["jobs"])

    def test_it_runs_on_lavapipe_only(self):
        job = job_block(self.text, JOB)
        self.assertEqual(job[job.find("      - name: Decode on lavapipe\n"):].rstrip("\n") + "\n", DECODE_STEP)

    def test_it_can_fail(self):
        self.assertNotRegex(job_block(self.text, JOB), r"(?m)^\s+(- )?[\"']?(continue-on-error|if)[\"']?\s*:")

    def test_the_build_job_installs_patch(self):
        # test_series.py runs the build script up to and past patch(1)
        job = job_block(self.text, "build")
        self.assertIn("! command -v patch > /dev/null", job)
        self.assertRegex(job, r"(?m)^\s+\$sudo apt-get install .* patch\b")

    def test_the_built_source_is_audited(self):
        job = job_block(self.text, "pyrowave")
        self.assertIn(AUDIT_STEP, job)
        self.assertLess(job.find("tv/tools/build-pyrowave.sh --out"), job.find(AUDIT_STEP))

    def test_done_gates_every_job_but_the_gpus(self):
        done = job_block(self.text, "done")
        gated = set(workflow_filter(self.text)["jobs"]) - OUTSIDE_DONE
        self.assertLessEqual({"build", "pyrowave", JOB}, gated)
        needs = re.search(r"^    needs: \[(.*)\]$", done, re.M)
        self.assertEqual(set(re.split(r",\s*", needs.group(1))), gated)
        results = re.findall(r"(?m)^\s+(\S+)=\$\{\{ needs\.(\S+)\.result \}\}$", done)
        self.assertEqual(sorted(results), sorted((j, j) for j in gated))
        self.assertEqual(done.rstrip("\n") + "\n", DONE_JOB % (needs.group(1), "".join(
            f"            {j}=${{{{ needs.{j}.result }}}}\n" for j, _ in results)))

    def test_every_shell_stops_at_a_failure(self):
        # Also a default for the whole workflow, which done would take
        self.assertEqual(set(re.findall(r"(?m)\bshell[\"']?\s*:\s*(.*?)\s*$", self.text)), {"bash"})

    def test_the_checks_keep_their_result(self):
        for job, name, whole in (("build", "Build", GRADLE_STEP),
                                 ("build", "Size budget, licence files and 16 KB pages (release APK)", SIZE_STEP),
                                 ("pyrowave", "Check the checked-in libraries against it", PREBUILT_STEP)):
            with self.subTest(step=name):
                self.assertEqual(step(job_block(self.text, job), name), whole)

    def test_every_job_has_a_time_limit(self):
        for name in workflow_filter(self.text)["jobs"]:
            self.assertRegex(job_block(self.text, name), r"(?m)^    timeout-minutes: [1-9]\d?$", name)

    def test_no_secret_is_named(self):
        self.assertNotRegex(self.text, r"\bsecrets\b")

    def test_a_tv_change_starts_it(self):
        push, pull = (workflow_filter(self.text, event)["paths"] for event in ("push", "pull_request"))
        self.assertEqual(push, pull)
        self.assertIn("tv/**", push)

    def test_done_is_red_unless_every_job_passed(self):
        done = job_block(self.text, "done")
        self.assertRegex(done, r"(?m)^    if: always\(\)$")
        run = script(step(done, "Every tv-app job passed"))
        for result, code in (("success", 0), ("skipped", 1), ("failure", 1), ("cancelled", 1), ("", 1)):
            with self.subTest(result=result):
                env = dict(os.environ, RESULTS="build=success pyrowave=" + result)
                r = subprocess.run(["bash", "-e", "-c", run], env=env, capture_output=True, text=True, timeout=10)
                self.assertEqual(r.returncode, code, r.stdout + r.stderr)

    def test_nothing_hides_a_failure(self):
        for name in workflow_filter(self.text)["jobs"]:
            job = job_block(self.text, name)
            self.assertNotRegex(job, r"(?m)^\s+(- )?[\"']?continue-on-error", name)
            if name not in ("done", GPU_JOB):
                # A job or step that can be skipped leaves done green
                for condition in re.findall(r"(?m)^\s+(?:- )?[\"']?if[\"']?\s*:.*$", job):
                    self.assertRegex(condition, r"^        if: always\(\)( && env\.PYROWAVE_ARTIFACT != '')?$", name)

    def test_the_gpu_job_runs_only_with_the_label(self):
        job = job_block(self.text, GPU_JOB)
        self.assertEqual(re.findall(r"(?m)^\s+(?:- )?[\"']?if[\"']?\s*:.*$", job), [
            "    if: vars.PV_GPU_LABEL != '' && needs.changes.outputs.gpu == 'true'"])
        self.assertIn("    runs-on: ${{ vars.PV_GPU_LABEL || 'ubuntu-latest' }}\n", job)
        self.assertEqual(re.findall(r"(?m)^    needs:.*$", job), ["    needs: changes"])
        # Nor does pv-ci or the sweep bot wait for it
        self.assertIn("tv-app / " + GPU_JOB, ADVISORY_CHECKS)

    def test_the_gpu_job_decodes_on_the_card_and_skips_nothing(self):
        job = job_block(self.text, GPU_JOB)
        self.assertEqual(step(job, "Decode on the GPU"), GPU_STEP)
        self.assertIn("      VK_DRIVER_FILES: /etc/vulkan/icd.d/nvidia_icd.json\n", job)
        self.assertEqual(step(job, "GPU probe"), PROBE_STEP)

    def test_the_gpu_job_uses_the_engines_image(self):
        with open(os.path.join(REPO, ".gitea", "workflows", "engine.yml"), encoding="utf-8") as f:
            images = set(re.findall(r"(?m)^      image: (\S+)$", f.read()))
        self.assertEqual(set(re.findall(r"(?m)^      image: (\S+)$", job_block(self.text, GPU_JOB))), images)

    def test_the_apks_are_checked_for_the_lab_activity(self):
        job = job_block(self.text, "build")
        self.assertEqual(step(job, "Lab activity in the debug APK only"), LAB_STEP)
        self.assertLess(job.find("./gradlew "), job.find(LAB_STEP))


class GpuPaths(unittest.TestCase):
    """The changes job: which runs decode on the GPU. Its step runs on a small repository."""

    def setUp(self):
        with open(os.path.join(REPO, ".gitea", "workflows", "tv-app.yml"), encoding="utf-8") as f:
            self.text = f.read()
        self.job = job_block(self.text, "changes")
        self.run_lines = script(step(self.job, "Files this branch changes"))
        self.patterns = shlex.split(self.run_lines.replace("\\\n", " "))
        self.patterns = self.patterns[self.patterns.index("--out") + 2:]

    def git(self, *args):
        r = subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args], cwd=self.dir, check=True,
                           capture_output=True, text=True, env=dict(os.environ, GIT_CONFIG_GLOBAL="/dev/null"))
        return r.stdout.strip()

    def commit(self, path):
        os.makedirs(os.path.dirname(os.path.join(self.dir, path)), exist_ok=True)
        with open(os.path.join(self.dir, path), "a", encoding="utf-8") as f:
            f.write("x\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", path)
        return self.git("rev-parse", "HEAD")

    def answer(self, before, event="push"):
        out = os.path.join(self.dir, "github-output")
        open(out, "w").close()
        run = re.sub(r"\$\{\{.*?\}\}", before, self.run_lines)
        r = subprocess.run(["bash", "-eo", "pipefail", "-c", run], cwd=self.dir, capture_output=True, text=True, timeout=60,
                           env=dict(os.environ, GITHUB_EVENT_NAME=event, GITHUB_OUTPUT=out))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(out, encoding="utf-8") as f:
            return f.read()

    def test_the_job(self):
        self.assertIn("      gpu: ${{ steps.paths.outputs.gpu }}\n", self.job)
        self.assertIn("        id: paths\n", self.job)
        self.assertIn("          fetch-depth: 0", self.job)
        self.assertIn('--base "${{ github.event.pull_request.base.sha || github.event.before }}"', self.job)

    def test_what_the_decoder_and_renderer_are_made_of(self):
        for pattern in self.patterns:
            self.assertTrue(glob.glob(os.path.join(REPO, pattern), recursive=True), pattern)
            self.assertTrue(path_in(pattern.replace("**", "x"), workflow_filter(self.text)["paths"]), pattern)
        jni = "tv/app/src/main/jni/pyrowave-renderer"
        used = {".gitea/workflows/tv-app.yml", "tv/tools/build-pyrowave.sh", "tv/tools/test-pyrowave-decode.sh",
                "tv/tools/pyrowave/patches/series", "tv/tools/pyrowave/decode_test.cpp"}
        # Every file the renderer includes, from its own folder or beside it
        for name in os.listdir(os.path.join(REPO, jni)):
            if name.endswith((".cpp", ".h")):
                with open(os.path.join(REPO, jni, name), encoding="utf-8") as f:
                    used |= {os.path.normpath(os.path.join(jni, i)) for i in re.findall(r'(?m)^#include "(.*)"', f.read())}
        self.assertIn("tv/app/src/main/jni/moonlight-core/pyrowave_sink.h", used)
        for path in sorted(used):
            self.assertTrue(os.path.isfile(os.path.join(REPO, path)), path)
            self.assertTrue(path_in(path, self.patterns), path)
        for path in ("tv/app/src/main/java/ca/pyrovision/tv/HomeActivity.java", "tv/app/build.gradle",
                     "tv/app/src/main/jni/moonlight-core/pyrowave_bridge.c", "scripts/ci/check-size.sh", "scripts/ci/check-source-text-tests.py"):
            self.assertFalse(path_in(path, self.patterns), path)

    def test_which_runs_decode(self):
        self.dir = test_dir("pv-gpu-paths-")
        self.addCleanup(shutil.rmtree, self.dir)
        self.git("init", "-q", "-b", "main")
        os.makedirs(os.path.join(self.dir, "scripts", "ci"))
        shutil.copy(os.path.join(REPO, "scripts", "ci", "changed-paths.py"), os.path.join(self.dir, "scripts", "ci"))
        self.commit("tv/tools/build-pyrowave.sh")
        main = self.commit("tv/app/A.java")
        self.git("update-ref", "refs/remotes/origin/main", main)
        self.git("checkout", "-q", "-b", "agent/x")
        other = self.commit("tv/app/A.java")
        self.assertEqual(self.answer(main), "gpu=false\n")
        self.assertEqual(self.answer("0" * 40), "gpu=false\n")  # a new branch that left main
        for event in ("schedule", "workflow_dispatch"):
            self.assertEqual(self.answer("", event), "gpu=true\n", event)
        # Can't tell: no main to compare with, and a new branch or a base that isn't there
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        for before in ("0" * 40, "", "1" * 40):
            self.assertEqual(self.answer(before), "gpu=true\n", before)
        self.git("update-ref", "refs/remotes/origin/main", main)
        self.commit("tv/tools/pyrowave/patches/series")
        self.assertEqual(self.answer(other), "gpu=true\n")
        self.commit("tv/app/A.java")
        self.assertEqual(self.answer(self.git("rev-parse", "HEAD~1")), "gpu=true\n")  # an earlier push's file


class LabActivity(unittest.TestCase):
    """The build job's step on small stand-ins for the APKs, with a stub aapt2."""

    def setUp(self):
        self.dir = test_dir("pv-lab-step-")
        self.addCleanup(shutil.rmtree, self.dir)
        aapt2 = os.path.join(self.dir, "sdk", "build-tools", "37.0.0", "aapt2")
        os.makedirs(os.path.dirname(aapt2))
        with open(aapt2, "w", encoding="utf-8") as f:
            f.write("#!/bin/bash\nunzip -p \"$5\" \"$4\"\n")
        os.chmod(aapt2, 0o755)

    def apk(self, kind, manifest, classes, name="app.apk"):
        path = os.path.join(self.dir, "app", "build", "outputs", "apk", kind, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with zipfile.ZipFile(path, "w") as z:
            z.writestr("AndroidManifest.xml", "ca.pyrovision.tv.debuglab.LabStreamActivity" if manifest else "main")
            z.writestr("classes.dex", "main")
            z.writestr("classes2.dex", "Lca/pyrovision/tv/debuglab/LabStreamActivity;" if classes else "main")

    def run_step(self):
        env = dict(os.environ, APP_DIR=self.dir, ANDROID_HOME=os.path.join(self.dir, "sdk"))
        r = subprocess.run(["bash", "-eo", "pipefail", "-c", script(LAB_STEP)], cwd=REPO, env=env,
                           capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout + r.stderr

    def test_only_a_clean_release_and_a_full_debug_apk_pass(self):
        for release in ((0, 0), (1, 0), (0, 1)):
            for debug in ((1, 1), (1, 0), (0, 1)):
                with self.subTest(release=release, debug=debug):
                    self.apk("release", *release)
                    self.apk("debug", *debug)
                    code, out = self.run_step()
                    self.assertEqual(code, 0 if (release, debug) == ((0, 0), (1, 1)) else 1, out)

    def test_a_missing_or_second_apk_fails(self):
        self.assertNotEqual(self.run_step()[0], 0)
        self.apk("debug", 1, 1)
        self.assertNotEqual(self.run_step()[0], 0)
        self.apk("debug", 1, 1, "second.apk")
        self.assertNotEqual(self.run_step()[0], 0)
        os.remove(os.path.join(self.dir, "app/build/outputs/apk/debug/second.apk"))
        self.apk("release", 0, 0)
        self.assertEqual(self.run_step()[0], 0)
        self.apk("release", 0, 0, "second.apk")
        self.assertNotEqual(self.run_step()[0], 0)


class Skips(unittest.TestCase):
    """The script with a stub c++ whose decode_test skips one case."""

    def setUp(self):
        self.dir = test_dir("pv-decode-skips-")
        self.addCleanup(shutil.rmtree, self.dir)
        os.makedirs(os.path.join(self.dir, "host"))
        for name in ("host/libpyrowave-shared.so", "lvp_icd.json"):
            open(os.path.join(self.dir, name), "w").close()
        cxx = os.path.join(self.dir, "c++")
        with open(cxx, "w", encoding="utf-8") as f:
            f.write("""#!/bin/bash
while [[ $1 != -o ]]; do shift; done
cat > "$2" <<'EOF'
#!/bin/bash
name=encode-decode
for a; do case $a in lose|stall) name=fault-$a ;; --own-device) name+=-own ;; --vk11|--vk13-chain|--opt-matrix|--short-block) name=${a#--}; break ;; --check-reference) name=${a#--} ;; esac; done
[[ $name == "$SKIP_CASE" ]] || exit 0
echo "SKIP: $SKIP_REASON"
exit 77
EOF
chmod +x "$2"
""")
        os.chmod(cxx, 0o755)

    def run_script(self, case, reason, *args, allow_skip=True):
        env = dict(os.environ, PATH=self.dir + ":" + os.environ["PATH"], SKIP_CASE=case, SKIP_REASON=reason,
                   VK_DRIVER_FILES=os.path.join(self.dir, "lvp_icd.json"))
        r = subprocess.run([os.path.join(REPO, "tv", "tools", "test-pyrowave-decode.sh"), "--no-build", "--out", self.dir,
                            *(["--allow-skip"] if allow_skip else []), *args],
                           env=env, capture_output=True, text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def test_the_encoder_may_skip(self):
        code, out = self.run_script("encode-decode", ENCODER_SKIP, "--lavapipe")
        self.assertEqual(code, 0, out)
        self.assertIn("SKIP lavapipe: encode-decode: " + ENCODER_SKIP, out)

    def test_no_other_skip_passes_on_lavapipe(self):
        for case, reason in (("check-reference", ENCODER_SKIP), ("vk11", "no shaderInt16"), ("vk11", ENCODER_SKIP),
                             ("vk13-chain", "no shaderInt16"), ("opt-matrix", "no reason"), ("fault-lose", "no reason"),
                             ("fault-stall-own", "no reason"), ("short-block", "no reason"),
                             ("encode-decode", "no Vulkan device"),
                             ("encode-decode", ENCODER_SKIP[:-1] + "0"), ("encode-decode", "")):
            with self.subTest(case=case, reason=reason):
                code, out = self.run_script(case, reason, "--lavapipe")
                self.assertEqual(code, 1, out)
                self.assertIn("FAIL " + case, out)

    def test_no_skip_passes_without_allow_skip(self):
        for args in ((), ("--lavapipe",)):
            with self.subTest(args=args):
                code, out = self.run_script("encode-decode", ENCODER_SKIP, *args, allow_skip=False)
                self.assertEqual(code, 1, out)
                self.assertIn("FAIL encode-decode", out)
                self.assertNotIn("SKIP lavapipe", out)

    def test_other_drivers_are_not_called_lavapipe(self):
        code, out = self.run_script("vk11", "no shaderInt16")
        self.assertEqual(code, 0, out)
        self.assertIn("SKIP vk11: no shaderInt16", out)


if __name__ == "__main__":
    unittest.main()

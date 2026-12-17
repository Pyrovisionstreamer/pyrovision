#!/usr/bin/env python3
"""Tests of scripts/ci/sccache.sh: every job gets its own sccache server.

    scripts/ci/test-sccache.py

Jobs on a runner share its network, so sccache's default server on 127.0.0.1:4226 served every
concurrent Host job and wrote one job's outputs into another's container ("Failed to write
dep-info", run 1959). The script gives each job a Unix socket in a new folder of its own temp
folder (SCCACHE_SERVER_UDS), passes it to later steps through $GITHUB_ENV, and starts the job's
one server on it with no idle timeout (compiles starting at once with no server would each
start one). The tests run the real script with stand-ins for curl, sudo, install and sccache
(which records the socket it was given): no network, no sccache, no root, nothing written
outside a temporary folder.

The jobs also share the toolchain volume, so the tests run scripts/ci/rust.sh with stand-in rustup
and cargo: each job's later steps get its own RUST_VERSION through RUSTUP_TOOLCHAIN, not another
job's default; and a copy pointed at its own folder instead of /ccache checks that two jobs install
one at a time, set no default there, and that a lock wait that runs out says so.
"""

import fcntl
import hashlib
import os
import re
import subprocess
import sys
import tarfile
import tempfile

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SCRIPT = os.path.join(REPO, "scripts", "ci", "sccache.sh")
RUST_SCRIPT = os.path.join(REPO, "scripts", "ci", "rust.sh")
WORKFLOW = os.path.join(REPO, ".gitea", "workflows", "host-app.yml")
VERSION = "0.0.0"
NAME = f"sccache-v{VERSION}-x86_64-unknown-linux-musl"
failed = 0


def check(ok, what, detail=""):
    global failed
    print(f"  {'ok  ' if ok else 'FAIL'}  {what}{': ' + detail[-600:] if detail and not ok else ''}")
    failed += 0 if ok else 1


def write(path, text, mode=0o755):
    with open(path, "w") as f:
        f.write(text)
    os.chmod(path, mode)


class World:
    def __init__(self, tmp):
        self.tmp = tmp
        self.bin = os.path.join(tmp, "bin")
        os.makedirs(self.bin)
        self.calls = os.path.join(tmp, "sccache-calls")
        self.start_fails = os.path.join(tmp, "start-fails")
        fake = os.path.join(self.bin, "sccache")
        # Stand-in sccache: one line per call, "<first argument>\t<SCCACHE_SERVER_UDS or -unset->
        # \t<SCCACHE_IDLE_TIMEOUT or -unset->\t<SCCACHE_WEBDAV_ENDPOINT or ->"; with start_fails,
        # a server with the shared cache doesn't start
        write(fake, f'#!/bin/bash\nprintf "%s\\t%s\\t%s\\t%s\\n" "$1" "${{SCCACHE_SERVER_UDS--unset-}}" '
                    f'"${{SCCACHE_IDLE_TIMEOUT--unset-}}" "${{SCCACHE_WEBDAV_ENDPOINT:--}}" >> {self.calls}\n'
                    f'[[ $1 == --start-server && -n $SCCACHE_WEBDAV_ENDPOINT && -f {self.start_fails} ]] && exit 2\n'
                    'exit 0\n')
        # The archive stand-in curl "downloads"; the job checks its sha256
        pkg = os.path.join(tmp, "pkg")
        os.makedirs(os.path.join(pkg, NAME))
        write(os.path.join(pkg, NAME, "sccache"), "#!/bin/sh\nexit 0\n")
        self.archive = os.path.join(tmp, f"{NAME}.tar.gz")
        with tarfile.open(self.archive, "w:gz") as t:
            t.add(os.path.join(pkg, NAME), NAME)
        self.sha256 = hashlib.sha256(open(self.archive, "rb").read()).hexdigest()
        write(os.path.join(self.bin, "curl"),
              f'#!/bin/bash\nwhile (( $# )); do [[ $1 == -o ]] && exec cp {self.archive} "$2"; shift; done\nexit 1\n')
        # With or without root (no sudo in a job container), install is a stand-in: nothing reaches
        # /usr/local
        write(os.path.join(self.bin, "sudo"), '#!/bin/bash\nexec "$@"\n')
        write(os.path.join(self.bin, "install"), "#!/bin/bash\nexit 0\n")

    def job(self, name, runner_temp=None, **extra):
        """Runs the script as a job's install step; returns (result, the $GITHUB_ENV lines as a dict)."""
        home = os.path.join(self.tmp, name)
        temp = runner_temp or os.path.join(home, "t")
        os.makedirs(temp, exist_ok=True)
        os.makedirs(os.path.join(home, "tmpdir"), exist_ok=True)
        github_env = os.path.join(home, "github-env")
        open(github_env, "w").close()
        if os.path.exists(self.calls):
            os.unlink(self.calls)
        env = {"PATH": f"{self.bin}:/usr/bin:/bin", "HOME": home, "RUNNER_TEMP": temp, "GITHUB_ENV": github_env,
               "TMPDIR": os.path.join(home, "tmpdir"), "SCCACHE_DIR": os.path.join(home, "ccache", "sccache-host"),
               "SCCACHE_VERSION": VERSION, "SCCACHE_SHA256": self.sha256, **extra}
        r = subprocess.run(["bash", SCRIPT], capture_output=True, text=True, env=env)
        lines = open(github_env).read().splitlines()
        return r, dict(line.split("=", 1) for line in lines if "=" in line), env

    def sccache_calls(self):
        return [line.split("\t") for line in open(self.calls).read().splitlines()] if os.path.exists(self.calls) else []


def private_socket(path, env):
    """Why a socket path is one job's own: what's wrong with it, or ""."""
    if not path:
        return "no SCCACHE_SERVER_UDS in $GITHUB_ENV"
    if not os.path.isabs(path):
        return f"not an absolute path (an abstract socket is in the shared network namespace): {path!r}"
    if len(path.encode()) > 107:
        return f"longer than 107 bytes: {path}"
    folder = os.path.dirname(path)
    if not os.path.isdir(folder):
        return f"its folder doesn't exist: {folder}"
    if os.path.exists(path):
        return f"something is already at the path: {path}"
    if folder.startswith(env["SCCACHE_DIR"]) or folder.startswith("/ccache"):
        return f"on the cache volume, which jobs share: {path}"
    if not (folder.startswith(env["RUNNER_TEMP"] + "/") or folder.startswith(env["TMPDIR"] + "/")):
        return f"not in the job's temp folder: {path}"
    return ""


def main():
    with tempfile.TemporaryDirectory() as tmp:
        w = World(tmp)

        print("No shared cache (the repository variables unset)")
        r, out, env = w.job("plain")
        check(r.returncode == 0, "succeeds", r.stdout + r.stderr)
        check(out.get("RUSTC_WRAPPER") == "sccache", "sccache is the Rust wrapper for the later steps", str(out))
        uds = out.get("SCCACHE_SERVER_UDS", "")
        why = private_socket(uds, env)
        check(not why, "the later steps get a socket of the job's own", why)
        check("SCCACHE_SERVER_PORT" not in out, "and no TCP port", str(out))
        calls = w.sccache_calls()
        check([c[:4] for c in calls] == [["--start-server", uds, "0", "-"]],
              "the job's one server is started on that socket, with no idle timeout", f"{uds} {calls}")
        check(out.get("SCCACHE_IDLE_TIMEOUT") == "0", "a server restarted later has none either", str(out))
        check(uds and uds in r.stdout, "the log names the socket", r.stdout)

        print("Two jobs, even with one temp folder")
        shared = os.path.join(tmp, "one-temp")
        _, a, _ = w.job("a", runner_temp=shared)
        _, b, _ = w.job("b", runner_temp=shared)
        check(a.get("SCCACHE_SERVER_UDS") and b.get("SCCACHE_SERVER_UDS")
              and a["SCCACHE_SERVER_UDS"] != b["SCCACHE_SERVER_UDS"], "each gets its own socket",
              f"{a} {b}")

        print("Shared cache that starts")
        webdav = {"PV_SCCACHE_WEBDAV_ENDPOINT": "http://cache.invalid/sccache/", "PV_SCCACHE_WEBDAV_USERNAME": "ci",
                  "PV_SCCACHE_WEBDAV_PASSWORD": "not-a-secret"}
        r, out, env = w.job("shared", **webdav)
        uds = out.get("SCCACHE_SERVER_UDS", "")
        check(r.returncode == 0 and out.get("SCCACHE_WEBDAV_ENDPOINT") == webdav["PV_SCCACHE_WEBDAV_ENDPOINT"],
              "the later steps get the shared cache", r.stdout + r.stderr + str(out))
        check(not private_socket(uds, env), "and a socket of the job's own", private_socket(uds, env))
        calls = w.sccache_calls()
        check([c[:4] for c in calls] == [["--start-server", uds, "0", webdav["PV_SCCACHE_WEBDAV_ENDPOINT"]]],
              "the server that started with the shared cache is the job's one server, on that socket",
              f"{uds} {calls}")

        print("Shared cache that doesn't start")
        open(w.start_fails, "w").close()
        r, out, env = w.job("fallback", **webdav)
        os.unlink(w.start_fails)
        uds = out.get("SCCACHE_SERVER_UDS", "")
        check(r.returncode == 0 and "::warning::" in r.stdout and "SCCACHE_WEBDAV_ENDPOINT" not in out,
              "a warning and the local cache", r.stdout + r.stderr + str(out))
        calls = w.sccache_calls()
        check(len(calls) == 3 and [c[0] for c in calls] == ["--start-server", "--stop-server", "--start-server"]
              and calls[0][1] == calls[1][1] and not private_socket(calls[0][1], env),
              "the stop goes to the shared server's own socket", f"{calls}")
        # A timed-out shared server may still bind its path later, so the local one gets another
        check(len(calls) == 3 and calls[2][1] == uds and uds != calls[0][1] and not private_socket(uds, env),
              "the local server starts on a new socket of the job's own, the one the later steps get",
              f"{uds} {calls}")
        check(calls[-1][2:4] == ["0", "-"], "with the local cache and no idle timeout", str(calls))

        print("A temp folder too long for a socket path")
        r, out, env = w.job("long", runner_temp=os.path.join(tmp, "x" * 90))
        uds = out.get("SCCACHE_SERVER_UDS", "")
        check(r.returncode == 0 and not private_socket(uds, env) and uds.startswith(env["TMPDIR"] + "/"),
              "the socket goes into $TMPDIR instead", r.stderr + uds)

        print("rust.sh: each job pins its own toolchain")
        # Two jobs, one rustup home, two RUST_VERSIONs. Stand-in rustup keeps a default ("default X"
        # writes, "default" prints); stand-in cargo resolves like rustup's proxies, RUSTUP_TOOLCHAIN
        # first, then the default
        rhome = os.path.join(tmp, "rust")
        cargo_bin = os.path.join(rhome, "cargo", "bin")
        os.makedirs(cargo_bin)
        default = os.path.join(rhome, "rustup", "default")
        write(os.path.join(cargo_bin, "rustup"),
              f'#!/bin/bash\n[[ $1 == default && -n $2 ]] && echo "$2" > {default}\n'
              f'[[ $1 == default && -z $2 && -f {default} ]] && echo "$(cat {default})-x86_64 (default)"\nexit 0\n')
        write(os.path.join(cargo_bin, "cargo"),
              f'#!/bin/bash\necho "cargo for ${{RUSTUP_TOOLCHAIN:-$(cat {default} 2>/dev/null)}}"\n')
        jobs = {}
        for name, version in (("old", "1.1.0"), ("new", "1.2.0")):
            github_env = os.path.join(rhome, f"{name}-env")
            open(github_env, "w").close()
            env = {"PATH": "/usr/bin:/bin", "HOME": rhome, "RUST_VERSION": version, "GITHUB_ENV": github_env,
                   "CARGO_HOME": os.path.join(rhome, "cargo"), "RUSTUP_HOME": os.path.join(rhome, "rustup")}
            r = subprocess.run(["bash", RUST_SCRIPT], capture_output=True, text=True, env=env)
            out = dict(line.split("=", 1) for line in open(github_env).read().splitlines() if "=" in line)
            jobs[name] = (version, out)
            check(r.returncode == 0 and r.stdout.strip() == f"cargo for {version}", f"job {name} installs and runs {version}",
                  r.stdout + r.stderr)
        for name, (version, out) in jobs.items():
            # A later step: the job's $GITHUB_ENV, after the other job set its default
            later = subprocess.run([os.path.join(cargo_bin, "cargo")], capture_output=True, text=True,
                                   env={"PATH": "/usr/bin:/bin", **out})
            check(out.get("RUSTUP_TOOLCHAIN") == version and later.stdout.strip() == f"cargo for {version}",
                  f"job {name}'s later steps keep {version}, whatever the shared default", f"{out} {later.stdout}")

        print("rust.sh on the volume: one install at a time, and no default")
        # A copy with /ccache/ pointed here, so its volume branch runs. Stand-in rustup logs each
        # "toolchain install" start and end (1 s apart)
        script = open(RUST_SCRIPT).read()
        vol = os.path.join(tmp, "vol")
        check(script.count("/ccache/") >= 2, "the script has its volume branch (the lock, the skipped default)",
              "no /ccache/ in rust.sh")
        vol_script = os.path.join(tmp, "rust-vol.sh")
        write(vol_script, script.replace("/ccache/", vol + "/"))
        vbin = os.path.join(vol, "host-cargo", "bin")
        os.makedirs(vbin)
        os.makedirs(os.path.join(vol, "host-rustup"))
        vdefault = os.path.join(vol, "host-rustup", "default")
        trace = os.path.join(vol, "trace")
        write(os.path.join(vbin, "rustup"),
              f'#!/bin/bash\nif [[ $1 == toolchain ]]; then echo "start $3 $(date +%s.%N)" >> {trace}; sleep 1\n'
              f'  echo "end $3 $(date +%s.%N)" >> {trace}; fi\n[[ $1 == default && -n $2 ]] && echo "$2" > {vdefault}\nexit 0\n')
        write(os.path.join(vbin, "cargo"), '#!/bin/bash\necho "cargo for ${RUSTUP_TOOLCHAIN:-none}"\n')

        def vol_job(name, version, path=vol_script):
            github_env = os.path.join(vol, f"{name}-env")
            open(github_env, "w").close()
            env = {"PATH": "/usr/bin:/bin", "HOME": vol, "RUST_VERSION": version, "GITHUB_ENV": github_env,
                   "CARGO_HOME": os.path.join(vol, "host-cargo"), "RUSTUP_HOME": os.path.join(vol, "host-rustup")}
            return subprocess.Popen(["bash", path], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=env)

        runs = [vol_job("one", "1.1.0"), vol_job("two", "1.2.0")]
        outs = [p.communicate()[0] for p in runs]
        check(all(p.returncode == 0 for p in runs) and outs[0].strip() == "cargo for 1.1.0"
              and outs[1].strip() == "cargo for 1.2.0", "two jobs at once each install and run their own version",
              str(outs))
        events = sorted((float(t), kind) for kind, _, t in (line.split() for line in open(trace)))
        check([kind for _, kind in events] == ["start", "end", "start", "end"],
              "their installs don't overlap", open(trace).read())
        check(not os.path.exists(vdefault), "and neither sets the default on the volume", "")
        # Another job holds the lock past the wait (1 s here, 15 minutes in CI)
        short = os.path.join(tmp, "rust-vol-short.sh")
        check(" -w 900 " in script, "the lock waits 900 s", "")
        write(short, script.replace("/ccache/", vol + "/").replace(" -w 900 ", " -w 1 "))
        os.unlink(trace)
        with open(os.path.join(vol, "host-rustup", ".pv-lock"), "w") as held:
            fcntl.flock(held, fcntl.LOCK_EX)
            p = vol_job("late", "1.3.0", short)
            out = p.communicate()[0]
        check(p.returncode != 0 and "::error::" in out and ".pv-lock" in out and not os.path.exists(trace),
              "a wait that runs out fails with an error line, before any install", f"rc {p.returncode}: {out}")

        print("host-app.yml")
        text = open(WORKFLOW).read()
        # Only whole-line comments may name the variables (the script sets them), not code or a
        # trailing comment; a "#" inside a quoted string is not a comment
        code = re.sub(r"(?m)^\s*#.*$", "", text)
        check("SCCACHE_SERVER_UDS" not in code and "SCCACHE_SERVER_PORT" not in code,
              "sets no server address of its own over the script's", "")
        # Chunks per job (a key at two spaces) and per step ("- " at six). $GITHUB_ENV reaches only
        # later steps, so a call in the script's own step (long or short option) would go to
        # 127.0.0.1:4226, another job's server
        for job in re.split(r"\n  (?=[\w-]+:\n)", text.split("\njobs:\n", 1)[1]):
            steps = re.split(r"\n      - ", job)
            setup = [i for i, step in enumerate(steps) if "scripts/ci/sccache.sh" in step]
            asks = [i for i, step in enumerate(steps) if re.search(r"\bsccache\s+-", step)]
            if asks:
                name = job.split(":", 1)[0]
                check(len(setup) == 1 and all(i > setup[0] for i in asks),
                      f"job {name!r} asks sccache only in steps after the one that sets up its server",
                      f"setup in step {setup}, sccache asked in steps {asks}")

    print("passed" if not failed else f"{failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())

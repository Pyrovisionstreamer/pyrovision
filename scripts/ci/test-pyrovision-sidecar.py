#!/usr/bin/env python3
"""Tests of engine/packaging/container/pyrovision-sidecar, the one command beside steam-headless
(docs/design/engine-container.md §5.2).

    scripts/ci/test-pyrovision-sidecar.py

Stand-in docker, udevadm, modprobe, stat (/dev only), ss, id, ip and sleep on PATH; the rule and
boot file paths move into a temporary folder (PYROVISION_SIDECAR_RULES,
PYROVISION_SIDECAR_MODULES). Covers: install (two rule lines, boot file, §5.2 flags with --restart
unless-stopped, steam-headless's PUID/PGID as build args, at most 18 lines with the notice, no
steam-headless password printed), --dry-run (changes nothing), a Sunshine clash on 48989 vs
the engine's own ports, GPU by CDI, no steam-headless container, wrong sha256, no --sha256
(stops; --dry-run still runs), a second install (rule kept, container replaced), pair (and status
false), start after reboot (/dev/uhid root-only until modprobe uhid), extra files in the
package folder, a config volume of another uid, DISPLAY other than :55, udev not applying the
rule, the engine exiting during install, remove vs --purge (boot file kept, then removed). With
a mounted Host: --host-bin and --screen in docker run (and what they refuse), link port 47970
(our container's Host, told by process id, is no clash; the same name elsewhere is), the access
note, a Host slow to answer (install says so, doesn't fail; looks bounded by
PYROVISION_SIDECAR_HOST_LOOKS), the closing text, status, each `tv` verb's docker exec line, exit
codes and a stopped container, beside an unchanged `pair 1234`. No root, no Docker, nothing
outside a temporary folder.
"""

import os
import socket
import subprocess
import sys
import tempfile

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SIDECAR = os.path.join(REPO, "engine", "packaging", "container", "pyrovision-sidecar")
MODULES = "uinput\nuhid\n"
RULE = ('KERNEL=="uinput", SUBSYSTEM=="misc", OPTIONS+="static_node=uinput", GROUP="input", MODE="0660"\n'
        'KERNEL=="uhid", GROUP="input", MODE="0660"\n')
SECRET = "Pw-not-to-print-7731"
failed = 0


def check(ok, what, detail=""):
    global failed
    print(f"  {'ok  ' if ok else 'FAIL'}  {what}{': ' + detail[-900:] if detail and not ok else ''}")
    failed += 0 if ok else 1


def write(path, text, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)
    os.chmod(path, mode)


def read(path):
    try:
        with open(path) as f:
            return f.read()
    except FileNotFoundError:
        return ""


DOCKER = r"""#!/bin/bash
st=$SIDECAR_STATE
printf '%s\n' "docker $*" >>"$st/calls"
fmt=''
args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do
  [[ ${args[i]} == --format ]] && fmt=${args[i+1]}
done
last=${args[-1]}
case $1 in
  info)
    [[ -e $st/no-docker ]] && exit 1
    case $fmt in
      *Runtimes*) cat "$st/runtimes" 2>/dev/null ;;
      *CDISpecDirs*) cat "$st/cdidirs" 2>/dev/null ;;
    esac
    exit 0 ;;
  buildx)
    [[ $2 == version ]] && exit 0
    [[ -e $st/build-fail ]] && { echo "build broke"; exit 1; }
    touch "$st/image"; echo "build log line"; exit 0 ;;
  ps) cat "$st/ps" 2>/dev/null; exit 0 ;;
  inspect)
    if [[ $last == pyrovision-engine ]]; then
      [[ -e $st/engine ]] || exit 1
      case $fmt in
        *State.Running*) cat "$st/engine-running" 2>/dev/null || echo true ;;
        *State.Status*) echo running ;;
        *Config.Env*) cat "$st/engine-env" ;;
        *Mounts*) cat "$st/engine-mounts" 2>/dev/null ;;
      esac
      exit 0
    fi
    [[ $last == "$(cat "$st/steam-name" 2>/dev/null)" ]] || exit 1
    case $fmt in
      *Mounts*) cat "$st/steam-inspect" ;;
      *State.Running*) cat "$st/steam-running" ;;
    esac
    exit 0 ;;
  run)
    touch "$st/engine" "$st/volume"
    printf '%s\n' "$@" | grep -E '^PYROVISION_(ENGINE_PORT|SCREEN)=' >"$st/engine-env" || true
    # The mounts as docker inspect gives them: destination|source
    : >"$st/engine-mounts"
    for ((i = 0; i < ${#args[@]}; i++)); do
      [[ ${args[i]} == -v ]] || continue
      v=${args[i+1]}
      rest=${v#*:}
      printf '%s|%s\n' "${rest%%:*}" "${v%%:*}" >>"$st/engine-mounts"
    done
    echo 0123abcd; exit 0 ;;
  rm) rm -f "$st/engine"; exit 0 ;;
  exec)
    if [[ $3 == pyrovision-container && $4 == pin ]]; then
      cat "$st/pin-answer" 2>/dev/null || echo '{"status":true}'
      exit 0
    fi
    if [[ $3 == pyrovision-container && $4 == pair ]]; then
      echo "stand-in Host: pair ${*:5}"
      [[ -e $st/pair-fail ]] && exit "$(cat "$st/pair-fail")"
      exit 0
    fi
    [[ -e $st/engine-down ]] && exit 1
    if [[ $3 == pyrovision-container && $4 == status ]]; then
      echo "pyrovision-container: engine: answers on 127.0.0.1:47990"
      grep -qs '^/opt/pyrovision-host/pyrovision-headless|' "$st/engine-mounts" || { echo "pyrovision-container: Host: not mounted"; exit 0; }
      # host-down: no answer at all; host-down-looks: none for that many looks; host-noexec: the
      # container can't run the file (its status still exits 0)
      if [[ -e $st/host-noexec ]]; then
        echo "pyrovision-container: Host: /opt/pyrovision-host/pyrovision-headless is not an executable file (the engine runs alone)"
        exit 0
      fi
      n=$(cat "$st/host-down-looks" 2>/dev/null || echo 0)
      if [[ -e $st/host-down ]] || ((n > 0)); then
        ((n > 0)) && echo $((n - 1)) >"$st/host-down-looks"
        echo "pyrovision-container: Host: no answer to status"
        exit 1
      fi
      echo "pyrovision-container: Host:"
      echo '{"paired": 0}'
    fi
    exit 0 ;;
  top)
    [[ $2 == pyrovision-engine && -e $st/engine ]] || exit 1
    echo PID
    cat "$st/engine-pids" 2>/dev/null
    exit 0 ;;
  image)
    [[ $2 == inspect ]] && { [[ -e $st/image ]]; exit; }
    rm -f "$st/image"; exit 0 ;;
  volume)
    if [[ $2 == inspect ]]; then
      [[ -e $st/volume ]] || exit 1
      [[ -n $fmt ]] && echo /var/lib/docker/volumes/pyrovision-config/_data
      exit 0
    fi
    rm -f "$st/volume"; exit 0 ;;
  logs|stop|start|update) exit 0 ;;
esac
echo "stand-in docker: unexpected $*" >&2
exit 9
"""

STAT = r"""#!/bin/bash
st=$SIDECAR_STATE
path=${!#}
if [[ $path == /var/lib/docker/* ]]; then cat "$st/volume-uid" 2>/dev/null || echo 1000; exit 0; fi
if [[ $path != /dev/* ]]; then exec /usr/bin/env -u SIDECAR_STATE "$REAL_STAT" "$@"; fi
f="$st/dev-${path#/dev/}"
[[ -e $f ]] || { echo "stat: cannot statx '$path'" >&2; exit 1; }
read -r mode group gid <"$f"
case $2 in
  %a) echo 600 ;;
  '%A %G') echo "$mode $group" ;;
  %g) echo "$gid" ;;
esac
"""

UDEVADM = r"""#!/bin/bash
st=$SIDECAR_STATE
printf '%s\n' "udevadm $*" >>"$st/calls"
# A change event applies the rule only to a device whose module is loaded (mod-NAME)
if [[ $1 == trigger && ! -e $st/udev-broken ]]; then
  for d in uinput uhid; do
    [[ -e $st/mod-$d ]] && grep -qs "KERNEL==\"$d\"" "$PYROVISION_SIDECAR_RULES" && echo "crw-rw---- input 104" >"$st/dev-$d"
  done
fi
exit 0
"""

# Loading a module adds its device; the add event applies any rule
MODPROBE = r"""#!/bin/bash
st=$SIDECAR_STATE
printf '%s\n' "modprobe $*" >>"$st/calls"
[[ -e $st/mod-$1 ]] && exit 0
touch "$st/mod-$1"
if [[ ! -e $st/udev-broken ]] && grep -qs "KERNEL==\"$1\"" "$PYROVISION_SIDECAR_RULES"; then
  echo "crw-rw---- input 104" >"$st/dev-$1"
else
  echo "crw------- root 0" >"$st/dev-$1"
fi
"""


def setup(tmp, label):
    base = os.path.join(tmp, label)
    st, bindir = os.path.join(base, "state"), os.path.join(base, "bin")
    os.makedirs(st)
    write(os.path.join(bindir, "docker"), DOCKER, 0o755)
    write(os.path.join(bindir, "stat"), STAT, 0o755)
    write(os.path.join(bindir, "udevadm"), UDEVADM, 0o755)
    write(os.path.join(bindir, "modprobe"), MODPROBE, 0o755)
    write(os.path.join(bindir, "ss"), '#!/bin/bash\n[[ -e $SIDECAR_STATE/ss-fail ]] && exit 1\ncat "$SIDECAR_STATE/ss" 2>/dev/null\nexit 0\n', 0o755)
    write(os.path.join(bindir, "id"), "#!/bin/bash\necho 0\n", 0o755)
    write(os.path.join(bindir, "ip"), "#!/bin/bash\necho '1.1.1.1 via 192.0.2.1 dev eth0 src 192.0.2.10 uid 0'\n", 0o755)
    write(os.path.join(bindir, "sleep"), "#!/bin/bash\nexit 0\n", 0o755)
    # steam-headless (a compose container), its X socket folder with X55, its environment
    xdir = os.path.join(base, "sockets", ".X11-unix")
    os.makedirs(xdir)
    sock = socket.socket(socket.AF_UNIX)
    sock.bind(os.path.join(xdir, "X55"))
    sock.close()
    write(os.path.join(st, "steam-name"), "stack-steam-headless-1\n")
    write(os.path.join(st, "steam-running"), "true\n")
    write(os.path.join(st, "ps"), "stack-steam-headless-1|my-local-image:latest|steam-headless\nother|nginx|\n")
    write(os.path.join(st, "steam-inspect"),
          f"M|/home/default|{base}/home\nM|/tmp/.X11-unix/|{xdir}/\n"
          f"E|PUID=1000\nE|PGID=1000\nE|DISPLAY=:55\nE|USER_PASSWORD={SECRET}\nE|SUNSHINE_PASS={SECRET}\n"
          "E|ENABLE_SUNSHINE=false\n")
    write(os.path.join(st, "runtimes"), "io.containerd.runc.v2 nvidia runc\n")
    # uinput loaded (no rule yet); /dev/uhid is the root-only boot node, module not loaded:
    # only modprobe uhid applies the rule to it
    write(os.path.join(st, "dev-uinput"), "crw------- root 0\n")
    write(os.path.join(st, "mod-uinput"), "")
    write(os.path.join(st, "dev-uhid"), "crw------- root 0\n")
    pkgdir = os.path.join(base, "pkg")
    pkg = os.path.join(pkgdir, "pyrovision-2:0.2.4-6-x86_64.pkg.tar.zst")
    write(pkg, "not a real package\n")
    rules = os.path.join(base, "etc", "60-pyrovision-input.rules")
    modules = os.path.join(base, "etc", "pyrovision.conf")
    os.makedirs(os.path.dirname(rules))
    env = dict(os.environ, PATH=bindir + os.pathsep + os.environ["PATH"], SIDECAR_STATE=st,
               PYROVISION_SIDECAR_RULES=rules, PYROVISION_SIDECAR_MODULES=modules, PYROVISION_SIDECAR_WAIT="6",
               REAL_STAT=subprocess.run(["sh", "-c", "command -v stat"], capture_output=True, text=True).stdout.strip())
    return {"st": st, "env": env, "pkg": pkg, "rules": rules, "modules": modules, "xdir": xdir, "base": base}


def run(t, *args, confirm=True, sha=True):
    # Tests pass --yes unless confirm=False, and the package's own --sha256 unless sha=False
    if args and args[0] == "install" and "--dry-run" not in args:
        if sha and "--sha256" not in args:
            h = "0" * 64
            if os.path.exists(args[1]):
                h = subprocess.run(["sha256sum", args[1]], capture_output=True, text=True).stdout.split()[0]
            args = (*args, "--sha256", h)
        if confirm:
            args = (*args, "--yes")
    r = subprocess.run(["bash", SIDECAR, *args], env=t["env"], capture_output=True, text=True, timeout=60,
                       stdin=subprocess.DEVNULL)
    return r.returncode, r.stdout + r.stderr


def calls(t, prefix):
    return [c for c in read(os.path.join(t["st"], "calls")).splitlines() if c.startswith(prefix)]


def test_notice(tmp):
    t = setup(tmp, "notice")
    rc, out = run(t, "install", t["pkg"], confirm=False)
    check(rc != 0, "install without a terminal and without --yes stops", out)
    check("Pyrovision sidecar setup, as root:" in out and t["modules"] in out, "install says first what it will do, the boot file too", out)
    check("add --yes" in out, "the stop says how to go on", out)
    check(not calls(t, "docker run ") and not calls(t, "docker buildx build ") and not os.path.exists(t["rules"])
          and not os.path.exists(t["modules"]),
          "nothing is changed before the answer", read(os.path.join(t["st"], "calls")))
    rc, out = run(t, "install", t["pkg"], "--dry-run")
    check(rc == 0 and "Pyrovision sidecar setup," in out and "Type yes" not in out,
          "the dry run shows the notice without asking", out)


def test_install(tmp):
    t = setup(tmp, "happy")
    rc, out = run(t, "install", t["pkg"])
    runs = calls(t, "docker run ")
    builds = calls(t, "docker buildx build ")
    check(rc == 0, "install passes", out)
    check(read(t["rules"]) == RULE, "the rule holds exactly the two lines of §5.2", read(t["rules"]))
    check(calls(t, "modprobe") == ["modprobe uinput", "modprobe uhid"],
          "modprobe uinput and uhid, though /dev/uhid was there", str(calls(t, "modprobe")))
    check(calls(t, "udevadm control --reload") != []
          and calls(t, "udevadm trigger") == ["udevadm trigger --sysname-match=uinput --sysname-match=uhid"]
          and calls(t, "udevadm settle") != [], "udev reloaded, uinput and uhid triggered, settled", str(calls(t, "udevadm")))
    check(read(t["modules"]) == MODULES and "Boot file written" in out, "the boot file loads uinput and uhid", read(t["modules"]))
    want = (f"--name pyrovision-engine --runtime nvidia --network host --ipc host -v {t['xdir']}:/tmp/.X11-unix "
            "-v pyrovision-config:/config --device /dev/uinput --device /dev/uhid --group-add 104 "
            "--restart unless-stopped pyrovision-engine:local")
    check(len(runs) == 1 and runs[0] == "docker run -d " + want, "docker run with the flags of §5.2", "\n".join(runs))
    check(len(builds) == 1 and f"--build-context package={os.path.dirname(t['pkg'])}" in builds[0]
          and "--build-arg PUID=1000 --build-arg PGID=1000" in builds[0] and "-t pyrovision-engine:local" in builds[0],
          "the image is built from the package's folder with steam-headless's PUID and PGID", "\n".join(builds))
    check(calls(t, "docker exec pyrovision-engine pyrovision-container status") != [], "waits on the engine's status")
    lines = out.splitlines()
    check(len(lines) <= 18, f"at most 18 lines, 3 of them the notice ({len(lines)})", out)
    check(SECRET not in out, "nothing of steam-headless's passwords is printed")
    check("192.0.2.10" in out and ":48989" not in out and " pair <PIN>" in out, "says to add the PC and to pair", out)
    check(not any("rm " in c for c in calls(t, "docker ")), "no container to replace the first time")

    # Second install: the rule is left alone, the container is replaced
    before = os.stat(t["rules"]).st_mtime_ns
    before_mod = os.stat(t["modules"]).st_mtime_ns
    os.remove(os.path.join(t["st"], "calls"))
    rc, out = run(t, "install", t["pkg"])
    check(rc == 0 and "already in place" in out and "Container replaced" in out, "a second install passes", out)
    check(os.stat(t["rules"]).st_mtime_ns == before and read(t["rules"]) == RULE, "the rule is not written again")
    check(os.stat(t["modules"]).st_mtime_ns == before_mod and read(t["modules"]) == MODULES,
          "the boot file is not written again")
    check(calls(t, "udevadm") == [], "no udev reload the second time", str(calls(t, "udevadm")))
    check(calls(t, "docker rm -f pyrovision-engine") != [] and len(calls(t, "docker run ")) == 1,
          "the old container is removed and a new one started")

    # pair
    rc, out = run(t, "pair", "1234")
    check(rc == 0 and "PIN sent" in out and calls(t, "docker exec pyrovision-engine pyrovision-container pin 1234 Shield") != [],
          "pair 1234: pin with the name Shield", out)
    rc, out = run(t, "pair", "4321", "--name", "Living room")
    check(rc == 0 and calls(t, "docker exec pyrovision-engine pyrovision-container pin 4321 Living room") != [],
          "pair --name", out)
    rc, out = run(t, "pair", "12a4")
    check(rc != 0 and "4 digits" in out, "a bad PIN is refused", out)
    write(os.path.join(t["st"], "pin-answer"), '{"status": false}\n')
    rc, out = run(t, "pair", "1234")
    check(rc != 0 and "no pairing request is waiting" in out and "PIN sent" not in out,
          "pair: the engine answers status false, so it stops", out)
    os.remove(os.path.join(t["st"], "pin-answer"))
    rc, out = run(t, "status")
    check(rc == 0 and "Port: 47989" in out and f"Boot file: {t['modules']}" in out, "status", out)

    # start after a reboot: /dev/uhid root-only again, module not loaded
    write(os.path.join(t["st"], "dev-uhid"), "crw------- root 0\n")
    os.remove(os.path.join(t["st"], "mod-uhid"))
    os.remove(os.path.join(t["st"], "calls"))
    rc, out = run(t, "start")
    check(rc == 0 and "modprobe uhid" in calls(t, "modprobe") and calls(t, "docker start pyrovision-engine") != []
          and read(os.path.join(t["st"], "dev-uhid")).startswith("crw-rw---- input") and "engine is up" in out,
          "start after a reboot loads uhid, then starts the engine", out)
    check(calls(t, "docker update --restart unless-stopped pyrovision-engine") != [],
          "start gives an older install's container the restart policy", "\n".join(calls(t, "docker")))
    write(os.path.join(t["st"], "engine-down"), "")
    write(os.path.join(t["st"], "engine-running"), "false\n")
    rc, out = run(t, "start")
    check(rc != 0 and "engine stopped" in out, "start: the engine stops, so it says so", out)
    os.remove(os.path.join(t["st"], "engine-down"))
    os.remove(os.path.join(t["st"], "engine-running"))

    # PUID changed: the config volume belongs to the old uid
    write(os.path.join(t["st"], "volume-uid"), "99\n")
    os.remove(os.path.join(t["st"], "calls"))
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "belongs to uid 99" in out and "--purge" in out and calls(t, "docker buildx build") == [],
          "a config volume of another uid: stops before the build", out)
    os.remove(os.path.join(t["st"], "volume-uid"))

    # remove keeps the rule and the volume; --purge removes them
    rc, out = run(t, "remove")
    check(rc == 0 and os.path.exists(t["rules"]) and os.path.exists(t["modules"]) and os.path.exists(os.path.join(t["st"], "volume"))
          and not os.path.exists(os.path.join(t["st"], "engine")) and not os.path.exists(os.path.join(t["st"], "image"))
          and "Kept" in out and "--purge" in out, "remove: container and image gone, rule, boot file and volume kept", out)
    rc, out = run(t, "install", t["pkg"])
    check(rc == 0, "install again after remove", out)
    rc, out = run(t, "remove", "--purge")
    check(rc == 0 and not os.path.exists(t["rules"]) and not os.path.exists(t["modules"])
          and not os.path.exists(os.path.join(t["st"], "volume"))
          and not os.path.exists(os.path.join(t["st"], "engine")) and "until the next reboot" in out,
          "remove --purge: rule, boot file and volume gone too", out)
    rc, out = run(t, "start")
    check(rc != 0, "start with no container stops", out)
    # after --purge, remove names no rule and no boot file
    rc, out = run(t, "install", t["pkg"])
    os.remove(t["rules"])
    os.remove(t["modules"])
    rc, out = run(t, "remove")
    check(rc == 0 and "Kept the volume" in out and "input rule" not in out and "boot file" not in out,
          "remove does not claim a rule or boot file that is not there", out)


def test_dry_run(tmp):
    t = setup(tmp, "dry")
    rc, out = run(t, "install", t["pkg"], "--dry-run")
    check(rc == 0, "dry run passes", out)
    check(not os.path.exists(t["rules"]) and not os.path.exists(t["modules"]), "dry run writes no rule and no boot file")
    check("not checked" in out, "dry run without --sha256: runs, says the package is not checked", out)
    check(calls(t, "modprobe") == [] and calls(t, "udevadm") == [], "dry run runs no modprobe or udevadm")
    check(calls(t, "docker run") == [] and calls(t, "docker buildx build") == [] and calls(t, "docker rm") == []
          and calls(t, "docker exec") == [], "dry run builds and starts nothing")
    for what in ("would run: printf", "would run: modprobe uinput", "would run: modprobe uhid", "would run: udevadm trigger",
                 "would run: docker buildx build", "would run: docker run -d --name pyrovision-engine",
                 f"> {t['modules']}"):
        check(what in out, f"dry run prints '{what}'", out)


def test_clash(tmp):
    t = setup(tmp, "clash")
    write(os.path.join(t["st"], "ss"),
          'tcp LISTEN 0 4096 0.0.0.0:47989 0.0.0.0:* users:(("sunshine",pid=77,fd=12))\n'
          'udp UNCONN 0 0 0.0.0.0:47998 0.0.0.0:* users:(("sunshine",pid=77,fd=14))\n')
    rc, out = run(t, "install", t["pkg"])
    runs = calls(t, "docker run ")
    check(rc == 0 and len(runs) == 1 and "-e PYROVISION_ENGINE_PORT=48989 " in runs[0], "Sunshine's ports: port 48989", out)
    check("192.0.2.10:48989" in out and "ENABLE_SUNSHINE=false" in out, "says to add the PC as address:48989", out)
    check(len(out.splitlines()) <= 18, "at most 18 lines, 3 of them the notice", out)
    rc, out = run(t, "status")
    check("Port: 48989" in out, "status names port 48989", out)

    # Sunshine on but not listening yet: still a clash
    t = setup(tmp, "clash-env")
    write(os.path.join(t["st"], "steam-inspect"),
          read(os.path.join(t["st"], "steam-inspect")).replace("ENABLE_SUNSHINE=false", "ENABLE_SUNSHINE=true"))
    rc, out = run(t, "install", t["pkg"])
    runs = calls(t, "docker run ")
    check(rc == 0 and runs and "PYROVISION_ENGINE_PORT=48989" in runs[0], "ENABLE_SUNSHINE=true: port 48989", out)

    # Our own engine on the ports is no clash
    t = setup(tmp, "own")
    write(os.path.join(t["st"], "ss"),
          'tcp LISTEN 0 4096 0.0.0.0:47989 0.0.0.0:* users:(("pyrovision-engi",pid=5,fd=3))\n')
    rc, out = run(t, "install", t["pkg"])
    runs = calls(t, "docker run ")
    check(rc == 0 and runs and "PYROVISION_ENGINE_PORT" not in runs[0], "the engine's own ports are no clash", out)

    # Both bases taken: stop with the fix
    t = setup(tmp, "both")
    write(os.path.join(t["st"], "ss"),
          'tcp LISTEN 0 4096 0.0.0.0:47989 0.0.0.0:* users:(("sunshine",pid=77,fd=12))\n'
          'tcp LISTEN 0 4096 [::]:48989 [::]:* users:(("other",pid=78,fd=12))\n')
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "ENABLE_SUNSHINE=false" in out and calls(t, "docker run") == [], "both port bases taken: stops", out)


def test_display_and_x(tmp):
    t = setup(tmp, "display")
    write(os.path.join(t["st"], "steam-inspect"),
          read(os.path.join(t["st"], "steam-inspect")).replace("DISPLAY=:55", "DISPLAY=:1"))
    rc, out = run(t, "install", t["pkg"])
    runs = calls(t, "docker run ")
    check(rc == 0 and runs and "-e DISPLAY=:1 " in runs[0] and "X1 yet" in out,
          "steam-headless on :1: DISPLAY=:1 passed, X1 looked for", out)
    t = setup(tmp, "xgone")
    write(os.path.join(t["st"], "steam-inspect"),
          read(os.path.join(t["st"], "steam-inspect")).replace(t["xdir"], os.path.join(t["base"], "gone")))
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "is not on this PC" in out and not os.path.exists(t["rules"]),
          "an X socket folder missing on the PC: stops", out)
    t = setup(tmp, "udevbroken")
    write(os.path.join(t["st"], "udev-broken"), "")
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "not crw-rw---- group input" in out and calls(t, "docker buildx build") == [],
          "udev does not apply the rule: stops before the build", out)
    t = setup(tmp, "enginedies")
    write(os.path.join(t["st"], "engine-down"), "")
    write(os.path.join(t["st"], "engine-running"), "false\n")
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "engine stopped" in out, "the engine exits while install waits: stops and says so", out)
    t = setup(tmp, "noss")
    write(os.path.join(t["st"], "ss-fail"), "")
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "ss can't" in out and calls(t, "docker buildx build") == [], "ss fails: stops", out)


def test_host(tmp):
    """install --host-bin/--screen, the link port, the tv verbs and status with a mounted Host."""
    t = setup(tmp, "host")
    hb = os.path.join(t["base"], "hostbin", "pyrovision-headless")
    write(hb, "#!/bin/sh\nexit 0\n", 0o755)
    # install mounts the real path (readlink -f); the temporary folder may be a link
    real = os.path.realpath(hb)
    dest = "/opt/pyrovision-host/pyrovision-headless"

    def forget_calls():
        if os.path.exists(os.path.join(t["st"], "calls")):
            os.remove(os.path.join(t["st"], "calls"))
    write(os.path.join(t["st"], "host-down"), "")
    rc, out = run(t, "install", t["pkg"], "--host-bin", hb, "--screen", "1920x1080@59.94")
    runs = calls(t, "docker run ")
    check(rc == 0 and len(runs) == 1
          and runs[0].endswith(f" -v {real}:{dest}:ro -e PYROVISION_SCREEN=1920x1080@59.94 pyrovision-engine:local"),
          "install --host-bin --screen: the Host mounted read-only, PYROVISION_SCREEN passed", out + "\n".join(runs))
    check("engine is up" in out, "a Host that doesn't answer yet does not fail install (the engine answers)", out)
    check(real in out.splitlines()[1], "the notice names the Host", out)
    os.remove(os.path.join(t["st"], "host-down"))
    rc, out = run(t, "install", t["pkg"], "--host-bin", hb)
    check(rc == 0 and " pair <PIN>" in out and "Pyrovision TV app" in out and "192.0.2.10" in out
          and " tv approve <code>" in out and "not answering" not in out,
          "the closing text names Moonlight (pair <PIN>) and the Pyrovision TV app (tv approve <code>)", out)
    check(len(out.splitlines()) <= 20, f"with a Host: at most 20 lines ({len(out.splitlines())})", out)
    rc, out = run(t, "status")
    check(f"Pyrovision Host: mounted from {real}" in out, "status: the Host is mounted, from where", out)
    for args, want in ((("tv", "list"), "pair list"), (("tv", "approve", "1234"), "pair approve 1234"),
                       (("tv", "deny", "4321"), "pair deny 4321")):
        forget_calls()
        rc, out = run(t, *args)
        check(rc == 0 and calls(t, "docker exec ") == [f"docker exec pyrovision-engine pyrovision-container {want}"]
              and f"stand-in Host: {want}" in out, f"{' '.join(args)}: docker exec ... pyrovision-container {want}",
              out + "\n".join(calls(t, "docker exec")))
    for args in (("tv", "approve", "12a4"), ("tv", "approve"), ("tv", "deny", "12345"), ("tv", "list", "x"), ("tv",),
                 ("tv", "pair", "1234")):
        forget_calls()
        rc, out = run(t, *args)
        check(rc != 0 and calls(t, "docker exec") == [], f"{' '.join(args)}: refused", out)
    for code in ("1", "2"):
        write(os.path.join(t["st"], "pair-fail"), code + "\n")
        rc, out = run(t, "tv", "approve", "1234")
        check(rc == int(code) and "did not do it" in out and f"exit {code}" in out and "stand-in Host: pair approve 1234" in out,
              f"tv approve: the Host answers {code}, passed on with its answer", out)
    os.remove(os.path.join(t["st"], "pair-fail"))
    rc, out = run(t, "tv", "approve", "12a4")
    check(rc == 3 and "4 digits" in out, "tv approve 12a4: the script's refusal exits 3", out)
    rc, out = run(t, "tv", "approve")
    check(rc == 2, "tv approve without a code: the usage, exit 2", out)
    # A stopped container: its own message, not the Host's
    write(os.path.join(t["st"], "engine-running"), "false\n")
    forget_calls()
    rc, out = run(t, "tv", "approve", "1234")
    check(rc == 3 and "is stopped" in out and " start" in out and "did not do it" not in out
          and calls(t, "docker exec") == [], "tv approve on a stopped container: says so, exit 3", out)
    os.remove(os.path.join(t["st"], "engine-running"))
    # Moonlight's pair is unchanged beside a Host
    forget_calls()
    rc, out = run(t, "pair", "1234")
    check(rc == 0 and calls(t, "docker exec ") == ["docker exec pyrovision-engine pyrovision-container pin 1234 Shield"],
          "pair 1234 is still Moonlight's PIN", out + "\n".join(calls(t, "docker exec")))
    # The dry run shows the mount
    rc, out = run(t, "install", t["pkg"], "--host-bin", hb, "--dry-run")
    check(rc == 0 and f"-v {real}:{dest}:ro" in out and "PYROVISION_SCREEN" not in out,
          "dry run with --host-bin prints the mount", out)
    # A relative --host-bin becomes the absolute path (a relative -v source would be a volume name)
    r = subprocess.run(["bash", SIDECAR, "install", t["pkg"], "--host-bin", "hostbin/pyrovision-headless", "--dry-run"],
                       env=t["env"], cwd=t["base"], capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
    check(r.returncode == 0 and f"-v {real}:{dest}:ro" in r.stdout, "a relative --host-bin is mounted by its absolute path",
          r.stdout + r.stderr)

    # Our container's Host on 47970 (second install, told by process id) is no clash; the same
    # name outside it is
    write(os.path.join(t["st"], "ss"),
          'tcp LISTEN 0 4096 0.0.0.0:47970 0.0.0.0:* users:(("pyrovision-head",pid=6,fd=9))\n')
    write(os.path.join(t["st"], "engine-pids"), "5\n6\n")
    rc, out = run(t, "install", t["pkg"], "--host-bin", hb)
    check(rc == 0 and "Container replaced" in out, "our own container's Host on 47970: no clash", out)
    for what, pids, running in (("another process of that name", "5\n7\n", None),
                                ("ours, but the container is stopped", "5\n6\n", "false\n")):
        write(os.path.join(t["st"], "engine-pids"), pids)
        if running:
            write(os.path.join(t["st"], "engine-running"), running)
        forget_calls()
        rc, out = run(t, "install", t["pkg"], "--host-bin", hb)
        check(rc != 0 and "TCP 47970" in out and "by pyrovision-head" in out and calls(t, "docker run") == [],
              f"47970 held by pyrovision-head, {what}: a clash", out)
        if running:
            os.remove(os.path.join(t["st"], "engine-running"))
    # A listener with no process in ss is a clash; the refusal says how to go on if it is our Host
    write(os.path.join(t["st"], "ss"), 'tcp LISTEN 0 4096 0.0.0.0:47970 0.0.0.0:*\n')
    write(os.path.join(t["st"], "engine-pids"), "5\n6\n")
    forget_calls()
    rc, out = run(t, "install", t["pkg"], "--host-bin", hb)
    check(rc != 0 and "TCP 47970" in out and f"run: {SIDECAR} stop," in out and calls(t, "docker run") == [],
          "47970 held by a listener with no process id: a clash, and the way on", out)
    write(os.path.join(t["st"], "ss"),
          'tcp LISTEN 0 4096 0.0.0.0:47970 0.0.0.0:* users:(("pyrovision-head",pid=6,fd=9))\n')
    os.remove(os.path.join(t["st"], "engine-pids"))
    # No container: pyrovision-headless run by hand
    os.remove(os.path.join(t["st"], "engine"))
    forget_calls()
    rc, out = run(t, "install", t["pkg"], "--host-bin", hb)
    check(rc != 0 and "by pyrovision-head" in out and calls(t, "docker run") == [],
          "47970 held by pyrovision-head with no container of ours: a clash", out)
    write(os.path.join(t["st"], "engine"), "")
    write(os.path.join(t["st"], "ss"),
          'tcp LISTEN 0 4096 0.0.0.0:47970 0.0.0.0:* users:(("pyrovision",pid=8,fd=9))\n')
    forget_calls()
    rc, out = run(t, "install", t["pkg"], "--host-bin", hb)
    check(rc != 0 and "TCP 47970" in out and "by pyrovision" in out and calls(t, "docker run") == [],
          "47970 held by another program: stops before the container", out)
    rc, out = run(t, "install", t["pkg"])
    check(rc == 0 and calls(t, "docker run ") and f"{dest}" not in calls(t, "docker run ")[-1],
          "without --host-bin, 47970 in use doesn't matter", out)
    check("Pyrovision TV app" not in out, "without a Host the closing text names Moonlight only", out)
    rc, out = run(t, "tv", "list")
    check(rc == 3 and "no Pyrovision Host" in out and "--host-bin" in out, "tv without a Host says how to add it, exit 3", out)
    write(os.path.join(t["st"], "engine-running"), "false\n")
    rc, out = run(t, "tv", "list")
    check(rc == 3 and "no Pyrovision Host" in out, "tv without a Host, container stopped: still the no-Host message", out)
    os.remove(os.path.join(t["st"], "engine-running"))
    rc, out = run(t, "status")
    check("Pyrovision Host: not mounted" in out, "status: no Host mounted", out)
    os.remove(os.path.join(t["st"], "engine"))
    rc, out = run(t, "tv", "list")
    check(rc == 3 and "no pyrovision-engine container" in out, "tv without a container: says so, exit 3", out)

    # What --host-bin and --screen refuse, before anything is run
    t = setup(tmp, "hostrefuse")
    hb = os.path.join(t["base"], "hostbin", "pyrovision-headless")
    write(hb, "#!/bin/sh\nexit 0\n", 0o755)
    noexec = os.path.join(t["base"], "hostbin", "noexec")
    write(noexec, "x\n", 0o644)
    colon = os.path.join(t["base"], "a:b", "pyrovision-headless")
    write(colon, "#!/bin/sh\n", 0o755)
    for what, extra, msg in (
            ("a folder", ("--host-bin", os.path.dirname(hb)), "not an executable file"),
            ("a file that isn't executable", ("--host-bin", noexec), "not an executable file"),
            ("a missing file", ("--host-bin", hb + "-none"), "not an executable file"),
            ("a path with ':'", ("--host-bin", colon), "':'"),
            ("--screen without --host-bin", ("--screen", "1920x1080"), "--host-bin"),
            ("--screen 1920*1080", ("--host-bin", hb, "--screen", "1920*1080"), "WIDTHxHEIGHT"),
            ("--screen 0x1080", ("--host-bin", hb, "--screen", "0x1080"), "1 to 16384"),
            ("--screen 20000x1080", ("--host-bin", hb, "--screen", "20000x1080"), "1 to 16384"),
            ("--screen 1920x1080@0", ("--host-bin", hb, "--screen", "1920x1080@0"), "rate"),
            ("--screen 1920x1080@1000.5", ("--host-bin", hb, "--screen", "1920x1080@1000.5"), "rate"),
            ("--screen 1920x1080@abc", ("--host-bin", hb, "--screen", "1920x1080@abc"), "WIDTHxHEIGHT"),
            ("--screen 1920x1080@", ("--host-bin", hb, "--screen", "1920x1080@"), "WIDTHxHEIGHT")):
        if os.path.exists(os.path.join(t["st"], "calls")):
            os.remove(os.path.join(t["st"], "calls"))
        rc, out = run(t, "install", t["pkg"], *extra)
        check(rc != 0 and msg in out and read(os.path.join(t["st"], "calls")) == "" and not os.path.exists(t["rules"]),
              f"--host-bin/--screen refuses {what}, before anything runs", out)
    for good in ("1920x1080", "3840X2160@120", "1280x720@1000", "1920x1080@59.94"):
        rc, out = run(t, "install", t["pkg"], "--host-bin", hb, "--screen", good, "--dry-run")
        check(rc == 0 and f"PYROVISION_SCREEN={good}" in out, f"--screen {good} is taken", out)
    # A Host file executable only by another user is not refused (root's -x would pass; mode counts)
    other = os.path.join(t["base"], "hostbin", "groupx")
    write(other, "#!/bin/sh\n", 0o610)
    rc, out = run(t, "install", t["pkg"], "--host-bin", other, "--dry-run")
    check(rc == 0 and "not an executable file" not in out, "--host-bin with only a group execute bit is not refused", out)
    # The container user (PUID/PGID) looks unable to run the file: a note, install goes on, and
    # its Host check reports the Host that doesn't come up
    write(os.path.join(t["st"], "steam-inspect"),
          read(os.path.join(t["st"], "steam-inspect")).replace("PUID=1000", "PUID=99").replace("PGID=1000", "PGID=100"))
    if os.getuid() != 99 and os.getgid() != 100:
        os.chmod(hb, 0o750)
        write(os.path.join(t["st"], "host-noexec"), "")
        rc, out = run(t, "install", t["pkg"], "--host-bin", hb)
        check(rc == 0 and "Note: by its owner" in out and "(99:100)" in out and "750" in out and "chmod 755" in out
              and calls(t, "docker run ") != [],
              "a Host that looks not runnable by the container's user: a note, install goes on", out)
        check("not answering yet" in out and "tv approve <code>" in out.split("not answering yet")[1]
              and "The container says: Host: /opt/pyrovision-host/pyrovision-headless is not an executable file" in out
              and "starts the Host again" not in out and "run install again" in out.split("not answering yet")[1]
              and "Pyrovision TV app: pick this PC" not in out,
              "... and the end of install says the Host doesn't answer (a status exit 0 isn't taken for it)", out)


def test_host_check(tmp):
    """install --host-bin: what it says when the Host answers late, or not at all."""
    t = setup(tmp, "hostchk")
    hb = os.path.join(t["base"], "hostbin", "pyrovision-headless")
    write(hb, "#!/bin/sh\nexit 0\n", 0o755)
    looks = lambda: len(calls(t, "docker exec pyrovision-engine pyrovision-container status"))

    # Not up for 3 looks (the first is wait_engine's), up on the next: the usual closing text
    write(os.path.join(t["st"], "host-down-looks"), "3\n")
    rc, out = run(t, "install", t["pkg"], "--host-bin", hb)
    check(rc == 0 and "Pyrovision TV app: pick this PC" in out and "not answering" not in out and looks() == 4,
          f"the Host answers on the third look after the engine: ready text ({looks()} status calls)", out)

    # Never up: exit 0 (engine up), the caveat, both commands, bounded looks
    os.remove(os.path.join(t["st"], "calls"))
    write(os.path.join(t["st"], "host-down"), "")
    t["env"]["PYROVISION_SIDECAR_HOST_LOOKS"] = "4"
    rc, out = run(t, "install", t["pkg"], "--host-bin", hb)
    after = out.split("not answering yet")[-1]
    check(rc == 0 and "The engine is up." in out and "The Pyrovision Host is not answering yet" in out
          and " status" in after and " logs" in after and " pair <PIN>" in out,
          "the Host never answers: exit 0, the engine is up, the Host is not, status and logs named", out)
    check("Pyrovision TV app: pick this PC" not in out and "Once status shows" in out,
          "... and the TV steps only under that caveat", out)
    check("The container says: Host: no answer to status" in out and "starts the Host again on its own" in out,
          "... with the container's own word on the Host, and that it restarts it", out)
    check(looks() == 1 + 4, f"... after a bounded number of looks (1 + 4: {looks()})", out)
    check(len(out.splitlines()) <= 20, f"... in at most 20 lines ({len(out.splitlines())})", out)


def test_cdi(tmp):
    t = setup(tmp, "cdi")
    cdi = os.path.join(t["base"], "cdi")
    write(os.path.join(cdi, "nvidia.yaml"), "kind: nvidia.com/gpu\ndevices:\n- name: all\n")
    write(os.path.join(t["st"], "runtimes"), "io.containerd.runc.v2 runc\n")
    write(os.path.join(t["st"], "cdidirs"), f"{os.path.join(t['base'], 'none')} {cdi}\n")
    rc, out = run(t, "install", t["pkg"])
    runs = calls(t, "docker run ")
    check(rc == 0 and runs and "--device nvidia.com/gpu=all" in runs[0] and "--runtime" not in runs[0],
          "no nvidia runtime, a CDI spec: --device nvidia.com/gpu=all", out)
    t = setup(tmp, "nogpu")
    write(os.path.join(t["st"], "runtimes"), "runc\n")
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "NVIDIA Container Toolkit" in out and calls(t, "docker buildx build") == [],
          "neither: stops with the fix", out)


def test_refusals(tmp):
    t = setup(tmp, "nosteam")
    write(os.path.join(t["st"], "ps"), "other|nginx|\n")
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "no steam-headless container" in out and "--steam-container" in out
          and not os.path.exists(t["rules"]) and calls(t, "docker buildx build") == [],
          "no steam-headless container: stops before changing anything", out)
    write(os.path.join(t["st"], "steam-name"), "games\n")
    rc, out = run(t, "install", t["pkg"], "--steam-container", "games")
    check(rc == 0, "--steam-container names it", out)

    t = setup(tmp, "stopped")
    write(os.path.join(t["st"], "steam-running"), "false\n")
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "is not running" in out, "steam-headless stopped: stops", out)

    t = setup(tmp, "nox")
    write(os.path.join(t["st"], "steam-inspect"), "E|PUID=99\n")
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "X socket" in out, "no X socket folder in steam-headless's mounts: stops", out)

    t = setup(tmp, "sha")
    rc, out = run(t, "install", t["pkg"], "--sha256", "0" * 64)
    check(rc != 0 and "sha256 is wrong" in out and not os.path.exists(t["rules"]), "a wrong sha256 stops it", out)
    good = subprocess.run(["sha256sum", t["pkg"]], capture_output=True, text=True).stdout.split()[0]
    rc, out = run(t, "install", t["pkg"], "--sha256", good.upper())
    check(rc == 0 and "not checked" not in out, "the right sha256 passes", out)

    t = setup(tmp, "nosha")
    rc, out = run(t, "install", t["pkg"], sha=False)
    check(rc != 0 and len(out.splitlines()) == 1 and "--sha256" in out and "Pyrovision page" in out
          and read(os.path.join(t["st"], "calls")) == "" and not os.path.exists(t["rules"]),
          "no --sha256: one line on how to get it, nothing run", out)

    t = setup(tmp, "twopkg")
    write(os.path.join(os.path.dirname(t["pkg"]), "pyrovision-debug-2:0.2.4-6-x86_64.pkg.tar.zst"), "x\n")
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "folder of its own" in out, "two packages in the folder: stops", out)
    t = setup(tmp, "otherfile")
    write(os.path.join(os.path.dirname(t["pkg"]), ".ssh", "id_ed25519"), "x\n")
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "other files" in out and calls(t, "docker buildx build") == [],
          "another file in the package's folder: stops (the build would take it along)", out)

    t = setup(tmp, "missing")
    rc, out = run(t, "install", os.path.join(t["base"], "nope", "pyrovision-1-x86_64.pkg.tar.zst"))
    check(rc != 0 and "can't read the package" in out, "a missing package: stops", out)

    t = setup(tmp, "notroot")
    write(os.path.join(t["base"], "bin", "id"), "#!/bin/bash\necho 1000\n", 0o755)
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "as root" in out, "not root: stops", out)

    t = setup(tmp, "buildfail")
    write(os.path.join(t["st"], "build-fail"), "")
    rc, out = run(t, "install", t["pkg"])
    check(rc != 0 and "build broke" in out and calls(t, "docker run") == [], "a failed build shows its last lines", out)


def main():
    with tempfile.TemporaryDirectory(prefix="pv-sidecar-test-") as tmp:
        print("the notice and the yes question:")
        test_notice(tmp)
        print("pyrovision-sidecar install, pair, status, remove:")
        test_install(tmp)
        print("pyrovision-sidecar install --dry-run:")
        test_dry_run(tmp)
        print("ports beside Sunshine:")
        test_clash(tmp)
        print("display, X folder, udev, engine exit, ss:")
        test_display_and_x(tmp)
        print("the mounted Host, its link port and the tv verbs:")
        test_host(tmp)
        test_host_check(tmp)
        print("the GPU:")
        test_cdi(tmp)
        print("what install refuses:")
        test_refusals(tmp)
    print("all passed" if not failed else f"{failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())

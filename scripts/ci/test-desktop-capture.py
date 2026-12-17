#!/usr/bin/env python3
"""Tests of scripts/ci/desktop-capture.sh classify: the KDE desktop jobs' frames verdict.

    scripts/ci/test-desktop-capture.py

desktop-kde-deb runs Debian 13's KWin 6.3.6, whose --virtual backend dies by SIGSEGV on NVIDIA once
the DMA-BUF screencast streams. With KWIN_KNOWN_SEGV=6.3.6 that case passes as KNOWN, only when the
engine's native NVENC encoder started after the launch. The classifier gets the files stream()
leaves (status.txt, engine-session.log, compositor.log, pvclient.log), cut from CI logs: job 8886
(run 3904, the known crash after the encoder started), job 8855 (run 3887, same crash, no native
device: the probe's encoder lines precede the launch, so the session log lacks them), job 8887
(run 3904, Fedora, 298 frames). The engine crash, refused launch and early KWin crash are those
logs edited as the comments say. Last, the workflow: only desktop-kde-deb sets KWIN_KNOWN_SEGV, no
desktop job has continue-on-error, and desktop-kde-debtesting exists and is not in done's needs.
Writes only to a temporary folder.
"""

import os
import re
import subprocess
import sys
import tempfile

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SCRIPT = os.path.join(REPO, "scripts", "ci", "desktop-capture.sh")
WORKFLOW = os.path.join(REPO, ".gitea", "workflows", "linux-packages.yml")
KNOWN = "KNOWN: KWin 6.3.6 virtual backend segfault on NVIDIA (Debian 13); encoder started"

# job 8886 (run 3904): the compositor's screencast lines and the engine's session lines
COMPOSITOR_STREAMING = """\
kwin_scene_opengl: Invalid framebuffer status:  "GL_FRAMEBUFFER_INCOMPLETE_ATTACHMENT"
kwin_screencast: "Virtual-0" state changed unconnected  ->  connecting
kwin_screencast: "Virtual-0" stream created, drm format: "AR24 little-endian (0x34325241)" with DMA-BUF: true
kwin_screencast: "Virtual-0" state changed connecting  ->  paused
kwin_screencast: "Virtual-0" Stream format found, defining buffers
kwin_screencast: "Virtual-0" announcing stream params. with dmabuf: true
kwin_screencast: "Virtual-0" state changed paused  ->  streaming
"""
# job 8811 (run 3887): KWin's GL errors only, no screencast yet
COMPOSITOR_BEFORE_STREAM = """\
kwin_scene_opengl: Invalid framebuffer status:  "GL_FRAMEBUFFER_INCOMPLETE_ATTACHMENT"
kwin_scene_opengl: 0x502: GL_INVALID_OPERATION error generated. <image> and <target> are incompatible
"""
ENGINE_8886 = """\
[2026-11-30 01:17:57.700]: Info: [kwingrab] stream created, PipeWire node 42
[2026-11-30 01:17:57.700]: Info: [kwingrab] Screencasting output name Virtual-0 position 0x0 resolution 1920x1080
[2026-11-30 01:17:57.713]: Info: Creating encoder [h264_nvenc]
[2026-11-30 01:17:57.852]: Info: NvEnc: driver supports up to API 13.0, compiled SDK 13.0
[2026-11-30 01:17:57.871]: Info: NvEnc: created encoder H.264 P1 api=13.0 two-pass rfi engines=1 split-frame=n/a
[2026-11-30 01:17:57.874]: Info: NvEnc: experimental native CUDA backend initialized
[2026-11-30 01:17:57.882]: Debug: NvEnc: idr frame 1
[2026-11-30 01:17:58.747]: Warning: [pipewire] PipeWire stream disconnected. Forcing session reset.
[2026-11-30 01:17:58.872]: Error: [kwingrab] cannot connect to Wayland display: pv-wayland
"""
PVCLIENT_8886 = """\
pvclient: stage RTSP handshake starting
pvclient: video setup format=0x1 1280x720@30
pvclient: connection started (mono_ms=196355688.364)
pvclient: LiStartConnection=0
pvclient: frames=1 bytes=1368 nudges=0 nudge_bytes=0 last=1 type=1 idr_requests=0 loss_reports=0 video_bytes=4224
pvclient: stopped, frames=1 nudges=0 idr_requests=0 loss_reports=0 video_bytes=4224
"""
# job 8855 (run 3887): after the launch, the native device fails; KWin streams, then SIGSEGV
ENGINE_8855 = """\
[2026-11-30 00:35:50.606]: Info: Video encoder bitrate is [7308kbps] (wire ask 10000 kbps less the FEC, audio and overhead reserves)
[2026-11-30 00:35:50.629]: Info: [kwingrab] stream created, PipeWire node 42
[2026-11-30 00:35:50.647]: Info: Creating encoder [h264_nvenc]
[2026-11-30 00:35:50.747]: Info: Creating encoder [h264_nvenc]
[2026-11-30 00:35:50.947]: Info: Creating encoder [h264_nvenc]
[2026-11-30 00:35:50.948]: Error: NvEnc: native device creation failed 3 times; ending the stream without changing encoder implementations
"""
PVCLIENT_8855 = """\
pvclient: connection started (mono_ms=1.0)
pvclient: LiStartConnection=0
pvclient: stopped, frames=0 nudges=0 idr_requests=0 loss_reports=0 video_bytes=0
"""
# A refused launch: the RTSP handshake fails, so no stream and no encoder (not recorded: made from 8886)
PVCLIENT_REFUSED = """\
pvclient: stage RTSP handshake starting
pvclient: stage RTSP handshake failed (error 404)
pvclient: LiStartConnection=-1
"""
ENGINE_REFUSED = """\
[2026-11-30 01:17:57.690]: Error: launch refused: no such app
"""


def status(frames=1, need=60, kwin="6.3.6", known="6.3.6", compositor="exit 139", engine="running"):
    return (f"frames={frames}\nneed={need}\nkwin={kwin}\nknown={known}\n"
            f"compositor={compositor}\nengine={engine}\n")


def known_case(**kw):
    files = {"status.txt": status(), "engine-session.log": ENGINE_8886,
             "compositor-session.log": COMPOSITOR_STREAMING, "pvclient.log": PVCLIENT_8886}
    files.update(kw)
    return files


def classify(files):
    with tempfile.TemporaryDirectory() as d:
        for name, text in files.items():
            if text is not None:
                with open(os.path.join(d, name), "w") as f:
                    f.write(text)
        r = subprocess.run(["bash", SCRIPT, "classify", d], capture_output=True, text=True, timeout=30)
    return r.returncode, r.stdout.strip()


CASES = [
    # name, files, expect exit 0, stdout must equal / start with
    ("known crash after the encoder started (8886)", known_case(), True, KNOWN),
    ("enough frames, Fedora KWin 6.8.3 (8887)",
     known_case(**{"status.txt": status(frames=298, kwin="6.8.3", known="", compositor="running")}), True, "pass"),
    ("no encoder: native device failed, then the KWin crash (8855)",
     {"status.txt": status(frames=0), "engine-session.log": ENGINE_8855,
      "compositor-session.log": COMPOSITOR_STREAMING, "pvclient.log": PVCLIENT_8855}, False, "fail:"),
    ("no encoder: an empty session log (only the probe's lines, before the launch)",
     known_case(**{"engine-session.log": ""}), False, "fail:"),
    ("engine crash: the engine died by SIGSEGV too (8886, engine changed)",
     known_case(**{"status.txt": status(engine="exit 139")}), False, "fail:"),
    ("engine crash: the engine exited 1 (8886, engine changed)",
     known_case(**{"status.txt": status(engine="exit 1")}), False, "fail:"),
    ("launch refused: no connection, no stream, no encoder",
     {"status.txt": status(frames=0, compositor="running"), "engine-session.log": ENGINE_REFUSED,
      "compositor-session.log": COMPOSITOR_BEFORE_STREAM, "pvclient.log": PVCLIENT_REFUSED}, False, "fail:"),
    ("launch refused: pvclient never connected, all else as 8886",
     known_case(**{"pvclient.log": PVCLIENT_REFUSED}), False, "fail:"),
    ("KWin crash before the stream (8811's compositor log)",
     known_case(**{"compositor-session.log": COMPOSITOR_BEFORE_STREAM}), False, "fail:"),
    ("KWin streamed only before the launch (whole compositor.log has it, the session part not)",
     known_case(**{"compositor.log": COMPOSITOR_STREAMING, "compositor-session.log": COMPOSITOR_BEFORE_STREAM}),
     False, "fail:"),
    ("no frame reached the client, all else as 8886 (NVENC created but never encoded)",
     known_case(**{"status.txt": status(frames=0)}), False, "fail:"),
    ("KWin aborted (exit 134), not SIGSEGV",
     known_case(**{"status.txt": status(compositor="exit 134")}), False, "fail:"),
    ("KWin still running with few frames",
     known_case(**{"status.txt": status(compositor="running")}), False, "fail:"),
    ("same crash without KWIN_KNOWN_SEGV (another job)",
     known_case(**{"status.txt": status(known="")}), False, "fail:"),
    ("same crash on KWin 6.7.4 (Debian testing)",
     known_case(**{"status.txt": status(kwin="6.7.4")}), False, "fail:"),
    ("KWin version unread (a Qt warning taken for it, job 9193), all else as 8886",
     known_case(**{"status.txt": status(kwin="destroyed")}), False, "fail:"),
    ("no status.txt", known_case(**{"status.txt": None}), False, "fail:"),
]


def jobs(text):
    # the workflow's jobs (two-space keys under jobs:), comment lines dropped: name -> text
    body = text.split("\njobs:\n", 1)[1]
    body = re.sub(r"(?m)^\s*#.*\n", "", body)  # comments are not settings
    parts = re.split(r"(?m)^  ([A-Za-z0-9_-]+):\n", body)
    return dict(zip(parts[1::2], parts[2::2]))


def main():
    failed = 0
    for name, files, ok, want in CASES:
        rc, out = classify(files)
        good = (rc == 0) == ok and (out == want if want != "fail:" else out.startswith(want))
        print(f"{'ok  ' if good else 'FAIL'} {name}: exit {rc}, {out}")
        failed += not good

    wf = jobs(open(WORKFLOW).read())
    checks = [
        ("KWIN_KNOWN_SEGV only in desktop-kde-deb",
         [j for j, t in wf.items() if "KWIN_KNOWN_SEGV" in t] == ["desktop-kde-deb"]),
        ("desktop-kde-deb sets KWIN_KNOWN_SEGV to 6.3.6",
         re.search(r"KWIN_KNOWN_SEGV: '6\.3\.6'", wf.get("desktop-kde-deb", "")) is not None),
        ("no desktop job has continue-on-error",
         not any("continue-on-error" in t for j, t in wf.items() if j.startswith("desktop-"))),
        ("desktop-kde-debtesting installs debian-testing on a pinned forky image",
         "install debian-testing kde packages" in wf.get("desktop-kde-debtesting", "")
         and re.search(r"image: debian:forky-\d{8}@sha256:[0-9a-f]{64}\n", wf.get("desktop-kde-debtesting", ""))
         is not None),
        ("desktop-kde-debtesting is not in done's needs",
         "desktop-" not in re.search(r"needs: \[([^\]]*)\]", wf.get("done", "needs: []")).group(1)),
    ]
    for name, good in checks:
        print(f"{'ok  ' if good else 'FAIL'} {name}")
        failed += not good
    print(f"test-desktop-capture: {'all passed' if not failed else f'{failed} failed'}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())

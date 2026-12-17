#!/usr/bin/env python3
"""Windows VM check of the engine's start-up: service start, requested and crash restarts, stream
start on a cold display helper, a restart under a stream, and the tray. Written for engine
patches 0187 and 0188 and the tray-off build (VM task 0036); run it on the installed build
(before), then on the new one (after), into the same DIR.

  python windows-vm-check.py --phase before|after --out DIR
  python windows-vm-check.py --phase start-reboot-before|start-install|start-reboot --out DIR

Run from an elevated shell on the VM, in the console user's session. Standard library only;
openssl (MSYS2 UCRT64 or Git for Windows) must be on PATH; objdump is used if present. Writes
DIR/<phase>.json after every check (a failing check goes under "errors" and the rest still
run), DIR/<phase>-*.txt engine log extracts, and prints the JSON.

before / after (end the Host first so it can't restart the engine mid-timing; closing its
window only hides it in the tray, so `taskkill /F /IM pyrovision.exe`):
A   service start: Stop-Service, Start-Service, timed to the API's first HTTP answer (any
    status). 5 runs.
A2  requested restart: POST /api/restart (the Host's Restart engine), timed until the API
    answers with the old engine process gone. 3 runs, 65 s apart. A bind error in the new
    engine's log fails it.
A3  crash: the engine killed (TerminateProcess, exit code 1), timed the same way. 2 runs, 65 s
    apart, to stay outside Vibepollo's crash-loop guard (30 s wait after 3 exits within a
    minute of their starts).
B   stream start: a client identity registered through the one-pairing API, then 3 cold
    launches of Desktop (display helper not running before each): the /launch round trip,
    then /cancel. pipe_ready_ms comes from "Display helper control pipe ready after N ms."
    (patch 0188) in the phase's engine logs.
A2b restart during a stream: /launch Desktop (creates the virtual display), POST /api/restart,
    then on the new engine one more /launch and /cancel. Passes only if the first launch
    answered 200 and the monitor count rose before the restart (else it fails: nothing was
    tested), the second launch answers 200, the monitor count is back to its start, and the
    new engine logs no Error/Fatal line absent from DIR/before.json (without it, none at all).
C   tray: engine imports Shell_NotifyIcon?, assets\\images\\*.ico installed?, a "TRAY" window
    owned by the engine?, "System tray created" in the engine log?
The client identity is unpaired at the end.

start-install / start-reboot / start-reboot-before (3 minutes or more after the install or
boot, Host running or not; start-reboot-before is the baseline on the installed build): the
current engine log's Error/Fatal lines (minus DIR/start-reboot-before.json's, if present), the
engine processes, and whether the previous engine log began after this service process
started, meaning an engine exited and was restarted; its last 60 lines show why. No previous
log is "unknown" with the reason, not a pass.

Engine logs: config\\logs\\engine-<stamp>.log, one per engine start (release 50 and later);
else config\\engine.log and engine.log.backup. DIR/<phase>-engine-log.txt keeps the Display
helper and tray lines of every engine log written during the phase.
"""
import argparse
import ctypes
import datetime
import json
import os
import pathlib
import re
import shutil
import ssl
import statistics
import subprocess
import sys
import tempfile
import time
import traceback
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET

SERVICE = 'PyrovisionEngine'
SERVICE_EXE = 'pyrovision-service.exe'
ENGINE_EXE = 'pyrovision-engine.exe'
HELPER_EXE = 'sunshine_display_helper.exe'
HOST_EXE = 'pyrovision.exe'
UID = '0123456789ABCDEF'
NOCHECK = ssl._create_unverified_context()
SYNCHRONIZE = 0x00100000
SM_CMONITORS = 80
BAD_LINE = re.compile(r'\]: (Error|Fatal): ')
BIND_ERROR = re.compile(r'bind|address already in use|in use by another', re.I)
kernel32 = ctypes.windll.kernel32
user32 = ctypes.windll.user32
kernel32.OpenProcess.restype = ctypes.c_void_p  # a HANDLE, not an int
kernel32.OpenProcess.argtypes = [ctypes.c_uint32, ctypes.c_bool, ctypes.c_uint32]
kernel32.WaitForSingleObject.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
kernel32.CloseHandle.argtypes = [ctypes.c_void_p]


def ps(command):
    return subprocess.run(['powershell', '-NoProfile', '-NonInteractive', '-Command', command],
                          capture_output=True, text=True)


def engine_dir():
    out = subprocess.run(['sc', 'qc', SERVICE], capture_output=True, text=True).stdout
    m = re.search(r'BINARY_PATH_NAME\s*:\s*"?([^"\r\n]+?\.exe)', out, re.I)
    if not m:
        sys.exit(f'service {SERVICE} not found:\n{out}')
    svc = pathlib.Path(m.group(1))  # <dir>\tools\pyrovision-service.exe
    for d in (svc.parent, svc.parent.parent):
        if (d / ENGINE_EXE).is_file():
            return d
    sys.exit(f'{ENGINE_EXE} not found next to or above {svc}')


def control_file(d):
    f = d / 'config' / 'pyrovision-control.json'  # the Host's default (win_engine.rs control_file)
    if not f.is_file():
        sys.exit(f'{f} not found: the service may name another config (sc qc {SERVICE})')
    return f


def pids(image):
    out = subprocess.run(['tasklist', '/FI', f'IMAGENAME eq {image}', '/FO', 'CSV', '/NH'],
                         capture_output=True, text=True).stdout
    return [int(r.split('","')[1]) for r in out.splitlines() if r.startswith(f'"{image}"')]


def api_answers(port):
    try:
        urllib.request.urlopen(f'https://127.0.0.1:{port}/', context=NOCHECK, timeout=0.25)
        return True
    except urllib.error.HTTPError:
        return True  # any status is an answer
    except Exception:  # noqa: BLE001 - refused, reset, timed out: not up yet
        return False


def open_engine():
    """A wait handle on the running engine, to tell when it is gone."""
    live = pids(ENGINE_EXE)
    if not live:
        raise RuntimeError('engine not running')
    h = kernel32.OpenProcess(SYNCHRONIZE, False, live[0])
    if not h:
        raise RuntimeError(f'OpenProcess({live[0]}) failed')
    return h


def wait_api(port, t0, old=None, limit_s=60):
    """ms from t0 until the API answers (with the process behind handle old gone, when given)."""
    while time.perf_counter() - t0 < limit_s:
        if (old is None or kernel32.WaitForSingleObject(old, 0) == 0) and api_answers(port):
            ms = round((time.perf_counter() - t0) * 1000)
            if old is not None:
                kernel32.CloseHandle(old)
            return ms
        time.sleep(0.01)
    if old is not None:
        kernel32.CloseHandle(old)
    return None


def log_files(d):
    """The engine's logs, oldest first (see the module docstring; the stamp sorts by time)."""
    logs = sorted((d / 'config' / 'logs').glob('engine-*.log'))
    return logs or [f for f in (d / 'config' / 'engine.log.backup', d / 'config' / 'engine.log') if f.exists()]


def read_file(f):
    return f.read_text(encoding='utf-8', errors='replace').lstrip('\ufeff')


def read_log(d, back=0):
    """The running engine's log (back=0) or the log of the engine start `back` runs before it."""
    logs = log_files(d)
    return read_file(logs[-1 - back]) if len(logs) > back else ''


def phase_logs(d, since):
    """(name, text) of every engine log written to since `since` (time.time()), oldest first."""
    return [(f.name, read_file(f)) for f in log_files(d) if f.stat().st_mtime >= since]


def without_time(line):
    return re.sub(r'^\[[^\]]*\]: ', '', line)


def new_against(lines, baseline):
    """The lines whose text (timestamp aside) is not among `baseline`'s."""
    known = {without_time(l) for l in baseline}
    return [l for l in lines if without_time(l) not in known]


def load_json(path):
    try:
        return json.loads(path.read_text())
    except Exception:  # noqa: BLE001 - no baseline file, or not JSON: no baseline
        return {}


def keep_start_log(d, out, tag):
    """Save the new engine's first 300 lines and the previous run's last 60; return the
    bind-error lines among the first."""
    head = read_log(d).splitlines()[:300]
    tail = read_log(d, 1).splitlines()[-60:]
    (out / f'{tag}.txt').write_text('== previous run, last lines\n' + '\n'.join(tail) +
                                    '\n== this run, first lines\n' + '\n'.join(head), encoding='utf-8')
    return [l for l in head if BAD_LINE.search(l) and BIND_ERROR.search(l)]


def stop_service():
    r = ps(f'Stop-Service {SERVICE} -Force')
    if r.returncode:
        raise RuntimeError(f'Stop-Service failed: {r.stderr}')
    time.sleep(3)


def check_service_start(d, out, port, res):
    runs = res.setdefault('service_start_ms', [])
    for i in range(5):
        stop_service()
        t0 = time.perf_counter()
        r = ps(f'Start-Service {SERVICE}')
        if r.returncode:
            raise RuntimeError(f'Start-Service failed: {r.stderr}')
        runs.append(wait_api(port, t0))
        time.sleep(5)
        keep_start_log(d, out, f'{res["phase"]}-A-{i}')
        time.sleep(5)


def post_restart(control):
    c = json.loads(control.read_text())  # a new engine may have a new key
    req = urllib.request.Request(f'https://127.0.0.1:{c["port"]}/api/restart', method='POST', data=b'{}',
                                 headers={'Authorization': f'Bearer {c["key"]}', 'Content-Type': 'application/json'})
    try:
        urllib.request.urlopen(req, context=NOCHECK, timeout=5).read()
    except Exception:  # noqa: BLE001 - the engine may close the connection as it exits
        pass


def check_requested_restart(d, out, control, port, res):
    runs = res.setdefault('requested_restart_ms', [])
    bind = res.setdefault('requested_restart_bind_errors', [])
    for i in range(3):
        time.sleep(65)
        old = open_engine()
        t0 = time.perf_counter()
        post_restart(control)
        runs.append(wait_api(port, t0, old))
        time.sleep(5)
        bind += keep_start_log(d, out, f'{res["phase"]}-A2-{i}')


def check_crash_restart(d, out, port, res):
    runs = res.setdefault('crash_restart_ms', [])
    for i in range(2):
        time.sleep(65)
        old = open_engine()
        pid = pids(ENGINE_EXE)[0]
        t0 = time.perf_counter()
        subprocess.run(['taskkill', '/F', '/PID', str(pid)], capture_output=True)
        runs.append(wait_api(port, t0, old))
        time.sleep(5)
        keep_start_log(d, out, f'{res["phase"]}-A3-{i}')


class Client:
    def __init__(self, control, work):
        self.control, self.work, self.uuid = control, work, None

    def api(self, path, body=None):
        c = json.loads(self.control.read_text())  # a restarted engine may have a new key
        req = urllib.request.Request(f'https://127.0.0.1:{c["port"]}{path}', method='POST' if body is not None else 'GET',
                                     data=None if body is None else json.dumps(body).encode(),
                                     headers={'Authorization': f'Bearer {c["key"]}',
                                              'Content-Type': 'application/json'})
        with urllib.request.urlopen(req, context=NOCHECK, timeout=20) as r:
            return json.loads(r.read() or b'{}')

    def register(self):
        cert, key = self.work / 'cert.pem', self.work / 'key.pem'
        subprocess.run(['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-sha256', '-days', '30',
                        '-subj', '/CN=NVIDIA GameStream Client', '-keyout', str(key), '-out', str(cert)],
                       check=True, capture_output=True)
        ident = self.api('/api/pyrovision/identity')
        out = self.api('/api/pyrovision/clients', {'name': 'VM optaudit timing', 'cert': cert.read_text()})
        self.uuid = out.get('uuid')
        self.ctx = ssl.create_default_context()
        self.ctx.check_hostname = False
        self.ctx.verify_mode = ssl.CERT_NONE
        self.ctx.load_cert_chain(str(cert), str(key))
        self.https = f'https://127.0.0.1:{ident["https_port"]}'
        apps = self.gs(f'/applist?uniqueid={UID}&uuid=3')
        self.app_id = next(a.findtext('ID') for a in apps.findall('App') if a.findtext('AppTitle') == 'Desktop')

    def gs(self, path):
        with urllib.request.urlopen(self.https + path, context=self.ctx, timeout=60) as r:
            return ET.fromstring(r.read())

    def launch(self, n):
        query = urllib.parse.urlencode({
            'uniqueid': UID, 'uuid': str(10 + n), 'appid': self.app_id, 'mode': '1920x1080x60',
            'additionalStates': '1', 'sops': '0', 'rikey': os.urandom(16).hex(),
            'rikeyid': int.from_bytes(os.urandom(2), 'big'), 'localAudioPlayMode': '0',
            'surroundAudioInfo': '196610', 'remoteControllersBitmap': '0', 'gcmap': '0',
            'gcpersist': '0', 'clientRefreshRateX100': '6000'})
        t0 = time.perf_counter()
        launch = self.gs(f'/launch?{query}')
        return {'ms': round((time.perf_counter() - t0) * 1000), 'status': launch.get('status_code'),
                'message': launch.get('status_message')}

    def cancel(self, n):
        self.gs(f'/cancel?uniqueid={UID}&uuid={30 + n}')

    def unpair(self):
        if self.uuid:
            self.api('/api/clients/unpair', {'uuid': self.uuid})


def helper_cold(notes, kill=True):
    for _ in range(40):  # 20 s for the helper to exit after its restore
        if not pids(HELPER_EXE):
            return True
        time.sleep(0.5)
    if kill:
        notes.append('helper still running 20 s after cancel: killed for a cold start')
        subprocess.run(['taskkill', '/F', '/IM', HELPER_EXE], capture_output=True)
        time.sleep(2)
    return False


PIPE_READY = re.compile(r'Display helper control pipe ready after (\d+) ms')


def check_launch(d, client, res):
    runs, notes = res.setdefault('launch', []), res.setdefault('launch_notes', [])
    since = time.time()
    for i in range(3):
        helper_cold(notes)
        runs.append(client.launch(i))
        time.sleep(5)
        client.cancel(i)
        time.sleep(3)
    # patch 0188's line, one per launch on a cold helper; none on a build without the patch
    began = datetime.datetime.fromtimestamp(since)
    res['pipe_ready_ms'] = [int(m.group(1)) for _, text in phase_logs(d, since) for line in text.splitlines()
                            for m in [PIPE_READY.search(line)] if m and (first_timestamp(line) or began) >= began]


def check_restart_during_stream(d, out, control, port, client, res):
    r = res.setdefault('restart_during_stream', {})
    helper_cold(res.setdefault('launch_notes', []))
    time.sleep(5)
    r['monitors_before'] = user32.GetSystemMetrics(SM_CMONITORS)
    r['first_launch'] = client.launch(10)
    time.sleep(8)
    r['monitors_during'] = user32.GetSystemMetrics(SM_CMONITORS)
    old = open_engine()
    t0 = time.perf_counter()
    post_restart(control)
    r['restart_ms'] = wait_api(port, t0, old)
    time.sleep(10)  # the new engine's orphan recovery
    r['second_launch'] = client.launch(11)
    time.sleep(8)
    client.cancel(11)
    r['helper_exited_after_cancel'] = helper_cold([], kill=False)
    time.sleep(10)
    r['monitors_after'] = user32.GetSystemMetrics(SM_CMONITORS)
    text = read_log(d)
    r['new_engine_error_lines'] = [l for l in text.splitlines() if BAD_LINE.search(l)]
    # Lines the before phase also had (an encoder probe's, on this VM) are not this build's
    before = load_json(out / 'before.json').get('restart_during_stream', {}).get('new_engine_error_lines')
    r['error_lines_not_in_before'] = (r['new_engine_error_lines'] if before is None or res['phase'] == 'before'
                                      else new_against(r['new_engine_error_lines'], before))
    (out / f'{res["phase"]}-A2b-engine-log.txt').write_text(text, encoding='utf-8')
    # Fails, never skips, without a stream on its own virtual display to restart under
    r['stream_up_before_restart'] = (r['first_launch']['status'] == '200'
                                     and r['monitors_during'] > r['monitors_before'])
    r['pass'] = (r['stream_up_before_restart'] and r['second_launch']['status'] == '200'
                 and r['monitors_after'] == r['monitors_before'] and not r['error_lines_not_in_before'])


def engine_tray_windows():
    found = []
    engine = set(pids(ENGINE_EXE))
    proc = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)

    def each(hwnd, _):
        name = ctypes.create_unicode_buffer(64)
        user32.GetClassNameW(ctypes.c_void_p(hwnd), name, 64)
        pid = ctypes.c_ulong()
        user32.GetWindowThreadProcessId(ctypes.c_void_p(hwnd), ctypes.byref(pid))
        if name.value == 'TRAY' and pid.value in engine:
            found.append(pid.value)
        return True
    user32.EnumWindows(proc(each), None)
    return found


def check_tray(d, out, res, since):
    exe = d / ENGINE_EXE
    objdump = shutil.which('objdump')
    res['imports_Shell_NotifyIcon'] = ('Shell_NotifyIcon' in subprocess.run(
        [objdump, '-p', str(exe)], capture_output=True, text=True).stdout) if objdump else 'no objdump'
    images = d / 'assets' / 'images'
    res['installed_tray_icons'] = sorted(p.name for p in images.glob('*.ico')) if images.is_dir() else []
    time.sleep(10)  # the tray thread waits for the shell after an engine start
    res['engine_TRAY_windows'] = engine_tray_windows()
    logs = phase_logs(d, since)  # every engine start of this phase, not only the last one
    res['log_system_tray_created'] = any('System tray created' in text for _, text in logs)
    (out / f'{res["phase"]}-engine-log.txt').write_text(
        '\n'.join(f'== {name}\n' + '\n'.join(l for l in text.splitlines() if 'Display helper' in l or 'tray' in l.lower())
                  for name, text in logs), encoding='utf-8')


def process_start(image):
    r = ps(f"(Get-CimInstance Win32_Process -Filter \"Name='{image}'\" | Sort-Object CreationDate | "
           "Select-Object -First 1).CreationDate.ToString('yyyy-MM-dd HH:mm:ss.fff')")
    s = r.stdout.strip()
    return datetime.datetime.strptime(s, '%Y-%m-%d %H:%M:%S.%f') if s else None


def first_timestamp(text):
    m = re.search(r'^\[(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d{3})\]', text, re.M)
    return datetime.datetime.strptime(m.group(1), '%Y-%m-%d %H:%M:%S.%f') if m else None


def check_start(d, out, res):
    text = read_log(d)
    (out / f'{res["phase"]}-engine-log.txt').write_text(text, encoding='utf-8')
    res['engine_processes'] = len(pids(ENGINE_EXE))
    res['error_lines'] = [l for l in text.splitlines() if BAD_LINE.search(l)]
    service_start = process_start(SERVICE_EXE)
    backup = read_log(d, 1)
    previous = first_timestamp(backup)
    # the previous run's end shows why it exited (WM_ENDSESSION, a session change's Ctrl-C, /api/restart)
    res['previous_run_last_lines'] = backup.splitlines()[-60:]
    res['service_started'] = str(service_start)
    res['engine_started'] = str(first_timestamp(text))
    res['previous_run_started'] = str(previous)
    # An earlier run that began after this service process started: an engine exited and was
    # restarted since the install or boot
    if service_start is None or previous is None:
        res['restarted_since_service_start'] = 'unknown'
        res['why_not_passed'] = ('no previous engine log with a timestamp (or no service process start time): '
                                 'nothing to tell an exit and relaunch since the service started from a first run')
    else:
        res['restarted_since_service_start'] = previous >= service_start
    baseline = load_json(out / 'start-reboot-before.json').get('error_lines')
    res['error_lines_not_in_baseline'] = (res['error_lines'] if baseline is None or res['phase'] == 'start-reboot-before'
                                          else new_against(res['error_lines'], baseline))
    res['pass'] = (res['engine_processes'] == 1 and not res['error_lines_not_in_baseline']
                   and res['restarted_since_service_start'] is False)


def median(values):
    ok = [v for v in values if isinstance(v, (int, float))]
    return statistics.median(ok) if ok else None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--phase', choices=['before', 'after', 'start-install', 'start-reboot', 'start-reboot-before'], required=True)
    ap.add_argument('--out', required=True)
    a = ap.parse_args()
    out = pathlib.Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    d = engine_dir()
    res = {'phase': a.phase, 'engine_dir': str(d), 'errors': {}}
    path = out / f'{a.phase}.json'
    if a.phase.startswith('start-'):
        check_start(d, out, res)
        path.write_text(json.dumps(res, indent=2))
        print(json.dumps(res, indent=2))
        return
    if pids(HOST_EXE):
        sys.exit('end the Pyrovision Host first (taskkill /F /IM pyrovision.exe; without /F it stays in the tray): '
                 'it must not restart the engine while it is timed')
    control = control_file(d)
    port = json.loads(control.read_text())['port']
    res['engine_exe_sha256'] = subprocess.run(['certutil', '-hashfile', str(d / ENGINE_EXE), 'SHA256'],
                                              capture_output=True, text=True).stdout.splitlines()[1].strip()

    def save():
        res['service_start_median_ms'] = median(res.get('service_start_ms', []))
        res['requested_restart_median_ms'] = median(res.get('requested_restart_ms', []))
        res['crash_restart_median_ms'] = median(res.get('crash_restart_ms', []))
        res['launch_median_ms'] = median([r['ms'] for r in res.get('launch', []) if r['status'] == '200'])
        path.write_text(json.dumps(res, indent=2))

    phase_start = time.time()
    tmp = tempfile.TemporaryDirectory()
    client = Client(control, pathlib.Path(tmp.name))
    steps = [
        ('A', lambda: check_service_start(d, out, port, res)),
        ('A2', lambda: check_requested_restart(d, out, control, port, res)),
        ('A3', lambda: check_crash_restart(d, out, port, res)),
        ('register', client.register),
        ('B', lambda: check_launch(d, client, res)),
        ('A2b', lambda: check_restart_during_stream(d, out, control, port, client, res)),
        ('C', lambda: check_tray(d, out, res, phase_start)),
        ('unpair', client.unpair),
    ]
    for name, step in steps:
        if name in ('B', 'A2b') and 'register' in res['errors']:
            continue
        try:
            step()
        except Exception:  # noqa: BLE001 - record it, run the other checks
            res['errors'][name] = traceback.format_exc()
        if not pids(ENGINE_EXE):  # a failed step must not leave the engine down for the next
            ps(f'Start-Service {SERVICE}')
            wait_api(port, time.perf_counter())
        save()
    tmp.cleanup()
    print(json.dumps(res, indent=2))


if __name__ == '__main__':
    main()

#!/usr/bin/env python3
"""Quit as the paired headless client: Moonlight's GET /cancel on the engine test instance.

  pv_cancel.py <moonlight state dir> [--when-gone <pid>]

Uses the identity in <state dir>/identity (from pv_launch.py). Prints the engine's answer as
"cancel=<0|1> status=<code> <message>"; exits 1 when the request fails. Since release 9
(patch 0021) a /cancel while another client streams disconnects only this client and the app
keeps running; the last client's /cancel ends the app.

--when-gone <pid> opens the TLS connection first and sends the request the moment process
<pid> (the client's pvclient, sent SIGTERM to stop its stream) exits, as Moonlight sends
/cancel right after stopping its stream; otherwise the handshake delays the request by tens
of ms. Needed when two clients quit within a few ms of each other.
"""
import http.client
import os
import ssl
import sys
import time
import xml.etree.ElementTree as ET

state = sys.argv[1]
when_gone = int(sys.argv[sys.argv.index('--when-gone') + 1]) if '--when-gone' in sys.argv else None
ctx = ssl.create_default_context()
ctx.check_hostname = False
server_pem = f'{state}/identity/server.pem'
if os.path.exists(server_pem):
    ctx.verify_mode = ssl.CERT_REQUIRED
    ctx.load_verify_locations(server_pem)
    ctx.verify_flags |= ssl.VERIFY_X509_PARTIAL_CHAIN
else:
    ctx.verify_mode = ssl.CERT_NONE
ctx.load_cert_chain(f'{state}/identity/cert.pem', f'{state}/identity/key.pem')
UID = '0123456789ABCDEF'  # Moonlight's fixed unique id
try:
    conn = http.client.HTTPSConnection('127.0.0.1', 48984, context=ctx, timeout=20)
    conn.connect()
    def running(pid):
        try:  # a process that exited but was not reaped yet is a zombie (state Z): gone
            return open(f'/proc/{pid}/stat').read().rsplit(')', 1)[1].split()[0] != 'Z'
        except OSError:
            return False
    if when_gone is not None:
        while running(when_gone):
            time.sleep(0.001)
    sent = time.strftime('%H:%M:%S') + f'.{int(time.time() * 1000) % 1000:03d}'
    conn.request('GET', f'/cancel?uniqueid={UID}&uuid=5')
    root = ET.fromstring(conn.getresponse().read())
except Exception as e:  # noqa: BLE001 - report any failure to the caller
    sys.exit(f'cancel failed: {e}')
print(f'sent {sent} ' if when_gone is not None else '', end='')
print(f'cancel={root.findtext("cancel")} status={root.get("status_code")} {root.get("status_message") or ""}'.strip())

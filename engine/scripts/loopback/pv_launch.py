#!/usr/bin/env python3
"""Launch an app on the engine test instance as the paired headless client.

  pv_launch.py <client dir> <app name>

Prints "rikey rikeyid rtsp-url appversion codec-modes", the arguments pvclient needs; exits
1 with the engine's message when the launch is refused. The client identity is registered
without a PIN through the one-pairing API (scripts/test-loopback.sh register:
identity/cert.pem, key.pem and the pinned engine certificate server.pem).
"""
import os
import ssl
import sys
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)  # python3 -I leaves the script's folder out
import pv_urls  # noqa: E402

state, app_name = sys.argv[1], sys.argv[2]

ctx = ssl.create_default_context()
ctx.check_hostname = False
server_pem = f'{state}/identity/server.pem'
if os.path.exists(server_pem):
    # One pairing: pin the engine certificate from GET /api/pyrovision/identity, as the TV
    # does; any other certificate fails the handshake.
    ctx.verify_mode = ssl.CERT_REQUIRED
    ctx.load_verify_locations(server_pem)
    ctx.verify_flags |= ssl.VERIFY_X509_PARTIAL_CHAIN
else:
    ctx.verify_mode = ssl.CERT_NONE
ctx.load_cert_chain(f'{state}/identity/cert.pem', f'{state}/identity/key.pem')
UID = '0123456789ABCDEF'  # Moonlight's fixed unique id
# PYRO_TEST_HOST and PYRO_TEST_PORT pick the instance
HTTP, HTTPS = pv_urls.base_urls(os.environ)


def get(url):
    with urllib.request.urlopen(url, context=ctx if url.startswith('https') else None, timeout=20) as r:
        return ET.fromstring(r.read())


info = get(f'{HTTP}/serverinfo?uniqueid={UID}&uuid=1')
appversion = info.findtext('appversion')
modes = int(info.findtext('ServerCodecModeSupport') or '1')
if get(f'{HTTPS}/serverinfo?uniqueid={UID}&uuid=2').findtext('PairStatus') != '1':
    sys.exit('not paired with the test instance: run scripts/test-loopback.sh register')
apps = get(f'{HTTPS}/applist?uniqueid={UID}&uuid=3')
app = next(a for a in apps.findall('App') if a.findtext('AppTitle') == app_name)
rikey = os.urandom(16).hex()
rikeyid = int.from_bytes(os.urandom(2), 'big')
query = urllib.parse.urlencode({
    'uniqueid': UID, 'uuid': '4', 'appid': app.findtext('ID'), 'mode': '1280x720x60', 'additionalStates': '1',
    'sops': '0', 'rikey': rikey, 'rikeyid': rikeyid, 'localAudioPlayMode': '1',
    'surroundAudioInfo': '196610', 'remoteControllersBitmap': '0', 'gcmap': '0', 'gcpersist': '0',
    'clientRefreshRateX100': '6000',
})
launch = get(f'{HTTPS}/launch?{query}')
if launch.get('status_code') != '200':
    sys.exit(f'launch refused: {launch.get("status_message")}')
print(rikey, rikeyid, launch.findtext('sessionUrl0'), appversion, hex(modes))

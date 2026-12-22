#!/usr/bin/env python3
"""Checks that a running engine lists a waiting client's certificate fingerprint (patch 0260).

    pin-cert-check.py --control <pyrovision-control.json> --http-port <n> --cert <pem>

Starts a Moonlight pairing (GET /pair, phrase=getservercert) with the certificate in <pem>, then
polls GET /api/pin with the control file's key until the request is listed, and compares its
client_cert_sha256 with the SHA-256 of the certificate's DER, computed here from the PEM's base64
body: a third implementation beside the engine's (patch 0260) and the Host's (pairing.rs), so a
format slip on either side shows. Cancels the request with DELETE /api/pin before it exits.
Exit 0 on a match, 1 on a mismatch or no listing within 10 s, 2 on bad arguments. At most six
lines on stdout; the key goes only into a request header, never into output.
"""

import argparse
import base64
import binascii
import hashlib
import json
import secrets
import ssl
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

DEVICE = "pv-pin-gate"
LIST_FOR = 10.0
POLL_EVERY = 0.25


def der_sha256(pem_text):
    """SHA-256 of the first CERTIFICATE block's DER, lower-case hex, or None."""
    body, inside = [], False
    for line in pem_text.splitlines():
        line = line.strip()
        if line == "-----BEGIN CERTIFICATE-----":
            inside = True
        elif line == "-----END CERTIFICATE-----" and inside:
            try:
                return hashlib.sha256(base64.b64decode("".join(body), validate=True)).hexdigest()
            except (binascii.Error, ValueError):
                return None
        elif inside:
            body.append(line)
    return None


def start_pairing(http_port, pem_bytes, done):
    """The client side of getservercert. The engine answers only once the PIN arrives or the
    request is cancelled, so this runs in a thread; its outcome is not part of the check."""
    query = urllib.parse.urlencode({
        "uniqueid": "0123456789ABCDEF",
        "devicename": DEVICE,
        "updateState": "1",
        "phrase": "getservercert",
        "salt": secrets.token_hex(16),
        "clientcert": pem_bytes.hex(),
    })
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{http_port}/pair?{query}", timeout=60) as r:
            r.read()
    except (OSError, urllib.error.URLError):
        pass
    finally:
        done.set()


def api(ctl, method, body=None):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(f"https://127.0.0.1:{int(ctl['port'])}/api/pin", data=data, method=method,
                                 headers={"Authorization": "Bearer " + ctl["key"],
                                          "Content-Type": "application/json"})
    ctx = ssl.create_default_context()
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE  # the engine's own self-signed certificate, on loopback
    with urllib.request.urlopen(req, timeout=5, context=ctx) as r:
        return json.load(r)


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--control", required=True)
    p.add_argument("--http-port", required=True, type=int)
    p.add_argument("--cert", required=True)
    a = p.parse_args()  # exits 2 on bad arguments
    try:
        with open(a.cert, "rb") as f:
            pem = f.read()
        with open(a.control) as f:
            ctl = json.load(f)
        ctl["key"], int(ctl["port"])
    except (OSError, ValueError, KeyError, TypeError) as e:
        print(f"pin-cert: bad arguments: {type(e).__name__} reading {a.cert} or {a.control}")
        return 2
    expected = der_sha256(pem.decode("ascii", "replace"))
    if expected is None:
        print(f"pin-cert: bad arguments: no certificate in {a.cert}")
        return 2

    done = threading.Event()
    threading.Thread(target=start_pairing, args=(a.http_port, pem, done), daemon=True).start()

    entry, why = None, f"the engine listed no pending pairing within {LIST_FOR:.0f} s"
    deadline = time.monotonic() + LIST_FOR
    while time.monotonic() < deadline:
        try:
            listed = api(ctl, "GET").get("pairings", [])
        except (OSError, ValueError, urllib.error.URLError) as e:
            why = f"GET /api/pin failed: {type(e).__name__} {getattr(e, 'code', '')}".rstrip()
            listed = []
        # Only our own request: the cancel below must never end someone else's
        ours = [x for x in listed if isinstance(x, dict) and x.get("name") == DEVICE]
        if ours:
            entry = ours[0]
            break
        if done.is_set():
            why = "the pairing request ended before the engine listed it"
            break
        time.sleep(POLL_EVERY)

    rc = 1
    if entry is None:
        print(f"pin-cert: {why}")
    else:
        pid = str(entry.get("id", ""))
        got = entry.get("client_cert_sha256")
        if got is None:
            print("pin-cert: the engine lists no client_cert_sha256 (engine without patch 0260)")
        elif got == expected:
            print(f"pin-cert: listed {pid[:8]}…, fingerprint {got[:12]} matches")
            rc = 0
        else:
            print(f"pin-cert: listed {pid[:8]}…, fingerprint {str(got)[:12] or '(empty)'} "
                  f"is not the certificate's {expected[:12]}")
        try:
            api(ctl, "DELETE", {"pairing_id": pid})
        except (OSError, ValueError, urllib.error.URLError) as e:
            print(f"pin-cert: DELETE /api/pin failed: {type(e).__name__} {getattr(e, 'code', '')}".rstrip())
    if not done.wait(10):
        print("pin-cert: the pairing request was still waiting 10 s after the cancel")
    return rc


if __name__ == "__main__":
    sys.exit(main())

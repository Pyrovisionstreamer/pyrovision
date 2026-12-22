#!/usr/bin/env python3
"""Checks a running engine's link-identity routes and client digests (patch 0261).

    link-identity-check.py --control <pyrovision-control.json> --cert <fixture pem>

On the API (the control file's port and key): POST /api/pyrovision/link-identity without the key
and with a wrong one gets 401; a malformed entry, a repeat and 9 entries get 400; two digests get
200. The fixture certificate (no key) and a certificate made here with openssl are registered
with POST /api/pyrovision/clients; GET /api/clients/list must give each its cert_sha256, the
SHA-256 of the DER computed here from the PEM. On the GameStream HTTPS port
(GET /api/pyrovision/identity's https_port): GET /pyrovision/link-identity with the registered
certificate must answer the two digests; with no certificate and with an unregistered one it
must not. Unpairs both clients and clears the list before it exits.
Exit 0 when all pass, 1 otherwise, 2 on bad arguments. At most 20 lines on stdout; the key goes
only into request headers, never into output.
"""

import argparse
import base64
import binascii
import hashlib
import json
import os
import ssl
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

POSTED = ["%064x" % 0x1D5, "%064x" % 0xA11CE]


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


def loopback_context(cert=None, key=None):
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE  # the engine's own self-signed certificate, on loopback
    if cert:
        ctx.load_cert_chain(cert, key)
    return ctx


def request(url, method="GET", body=None, key=None, raw=None, ctx=None):
    """(status, text); status 0 and the error's name when there was no HTTP answer."""
    data = raw if raw is not None else (None if body is None else json.dumps(body).encode())
    headers = {"Content-Type": "application/json"}
    if key is not None:
        headers["Authorization"] = "Bearer " + key
    req = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=5, context=ctx or loopback_context()) as r:
            return r.status, r.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode("utf-8", "replace")
    except (OSError, ssl.SSLError) as e:
        return 0, type(e).__name__


def make_cert(folder, name):
    cert, key = os.path.join(folder, name + ".crt"), os.path.join(folder, name + ".key")
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
                    "-subj", "/CN=NVIDIA GameStream Client", "-keyout", key, "-out", cert],
                   check=True, capture_output=True)
    return cert, key


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--control", required=True)
    p.add_argument("--cert", required=True)
    a = p.parse_args()  # exits 2 on bad arguments
    try:
        with open(a.cert) as f:
            fixture = f.read()
        with open(a.control) as f:
            ctl = json.load(f)
        key, api = ctl["key"], f"https://127.0.0.1:{int(ctl['port'])}/api"
    except (OSError, ValueError, KeyError, TypeError) as e:
        print(f"link-identity: bad arguments: {type(e).__name__} reading {a.cert} or {a.control}")
        return 2

    failures = []

    def expect(what, got, want):
        if got != want:
            failures.append(f"{what}: got {got}, want {want}")

    post = f"{api}/pyrovision/link-identity"
    good = {"spki": POSTED}
    expect("POST without the key", request(post, "POST", good)[0], 401)
    expect("POST with a wrong key", request(post, "POST", good, key=key + "x")[0], 401)
    expect("POST an upper-case entry", request(post, "POST", {"spki": [POSTED[0].upper()]}, key=key)[0], 400)
    expect("POST a repeat", request(post, "POST", {"spki": [POSTED[0], POSTED[0]]}, key=key)[0], 400)
    nine = ["%064x" % i for i in range(1, 10)]
    expect("POST 9 entries", request(post, "POST", {"spki": nine}, key=key)[0], 400)
    expect("POST not JSON", request(post, "POST", raw=b"spki", key=key)[0], 400)
    status, text = request(post, "POST", good, key=key)
    expect("POST two digests", (status, text.replace(" ", "")), (200, '{"status":true}'))

    status, text = request(f"{api}/pyrovision/identity", key=key)
    try:
        https = int(json.loads(text)["https_port"])
    except (ValueError, KeyError, TypeError):
        for line in failures[:15] + [f"GET /api/pyrovision/identity: {status}, no https_port"]:
            print(f"link-identity: {line}")
        return 1
    gamestream = f"https://127.0.0.1:{https}/pyrovision/link-identity"

    uuids = []
    with tempfile.TemporaryDirectory() as folder:
        try:
            paired = make_cert(folder, "paired")
            stranger = make_cert(folder, "stranger")
        except (OSError, subprocess.CalledProcessError) as e:
            print(f"link-identity: openssl failed: {type(e).__name__}")
            return 1
        certs = {"pv-link-identity-fixture": fixture}
        with open(paired[0]) as f:
            certs["pv-link-identity-paired"] = f.read()
        for name, pem in certs.items():
            status, text = request(f"{api}/pyrovision/clients", "POST", {"name": name, "cert": pem}, key=key)
            try:
                uuids.append(json.loads(text)["uuid"])
            except (ValueError, KeyError, TypeError):
                failures.append(f"register {name}: {status}")
        status, text = request(f"{api}/clients/list", key=key)
        try:
            listed = {c.get("name"): c.get("cert_sha256") for c in json.loads(text)["named_certs"]}
        except (ValueError, KeyError, TypeError, AttributeError):
            listed = {}
            failures.append(f"GET /api/clients/list: {status}")
        for name, pem in certs.items():
            expect(f"cert_sha256 of {name}", listed.get(name), der_sha256(pem))

        status, text = request(gamestream, ctx=loopback_context(*paired))
        try:
            got = (status, json.loads(text).get("spki"))
        except (ValueError, AttributeError):
            got = (status, text[:40])
        expect("GET with the paired certificate", got, (200, POSTED))
        for what, ctx in (("no certificate", loopback_context()), ("an unregistered certificate", loopback_context(*stranger))):
            status, text = request(gamestream, ctx=ctx)
            if POSTED[0] in text:
                failures.append(f"GET with {what}: answered the list ({status})")

    for uuid in uuids:
        status, text = request(f"{api}/clients/unpair", "POST", {"uuid": uuid}, key=key)
        if status != 200:
            print(f"link-identity: unpair failed: {status}")
    if request(post, "POST", {"spki": []}, key=key)[0] != 200:
        print("link-identity: clearing the list failed")

    for line in failures[:15]:
        print(f"link-identity: {line}")
    if failures:
        return 1
    print(f"link-identity: 401 without the key, 400 for bad bodies, the paired client reads "
          f"{len(POSTED)} digests, others get nothing; cert_sha256 matches for {len(certs)} clients")
    return 0


if __name__ == "__main__":
    sys.exit(main())

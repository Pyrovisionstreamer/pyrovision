#!/usr/bin/env python3
"""Shared test vectors for the encrypted link (link-encryption.md §5, §6, §11).

    link-encryption-vectors.py          write link-encryption-vectors.json beside this script
    link-encryption-vectors.py --check  exit 0 when the file matches what this script computes,
                                        1 when it is missing or differs

The Host (Rust), the TV (Java) and the headless check (Python) test their crypto against the
JSON, so the three can't drift. Stdlib only. Import it by path for the functions below; importing
runs nothing.

JSON format (version 1). Every 32-byte value is 64 lowercase hex characters; "||" is byte
concatenation; labels are ASCII bytes with no terminator.

    {"version": 1,
     "pair":  [{"s", "cert_c", "nh", "nt", "commit", "code"}, ...],
     "proof": [{"token", "s", "cert_c", "nonce", "proof"}, ...],
     "spki":  [{"spki_der_b64", "host_spki"}, ...]}

    s          SHA-256 of the Host's SubjectPublicKeyInfo DER (host_spki), 32 bytes
    cert_c     SHA-256 of the TV's whole client certificate DER, 32 bytes
    nh, nt     the Host's and the TV's pairing nonces, 32 bytes each
    commit     SHA-256("pyrovision pair commit v1" || s || cert_c || nh)
    code       BE32(first 4 bytes of HMAC-SHA256(key = nt || nh,
                    msg = "pyrovision pair code v1" || s || cert_c)) mod 10000,
               as exactly 4 decimal digits with leading zeros ("0427")
    token      the link token as the Host issues it. It is a string: the key is SHA-256 of its
               ASCII bytes (what the Host stores as token_sha256), not of the hex decoded
    nonce      the TV's proof nonce, 32 bytes
    proof      HMAC-SHA256(key = SHA-256(token), msg = "pyrovision link proof v1" || s || cert_c
               || nonce)
    spki_der_b64  a P-256 SubjectPublicKeyInfo, DER, standard base64 with padding
    host_spki     SHA-256 of that DER

Pair case 4 is case 1 seen through a relay: only cert_c differs, so its code must differ.
Pair case 5 is built like cases 1-3 with k = 25; its code "0022" checks the zero padding.
"""

import base64
import hashlib
import hmac
import json
import os
import sys

JSON_PATH = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                         "link-encryption-vectors.json")

# Made once with `openssl ecparam -name prime256v1 -genkey | openssl ec -pubout -outform DER |
# base64 -w0`; the private half was never written to disk. Test data only.
SPKI_DER_B64 = ("MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAECacTwWV7N3wenvca9Eg5fSolVKkmBPPtKvyN47cEMPan"
                "1cX+79jwcd+lCswwT3zQV4mkOnzxgB1GIUyZS4PIIg==")
# id-ecPublicKey with prime256v1, then an uncompressed point: a 91-byte DER
P256_SPKI_PREFIX = bytes.fromhex("3059301306072a8648ce3d020106082a8648ce3d030107034200" "04")


def H(text):
    return hashlib.sha256(text.encode("ascii")).digest()


def commit(s, cert_c, nh):
    return hashlib.sha256(b"pyrovision pair commit v1" + s + cert_c + nh).digest()


def code(s, cert_c, nt, nh):
    mac = hmac.new(nt + nh, b"pyrovision pair code v1" + s + cert_c, hashlib.sha256).digest()
    return "%04d" % (int.from_bytes(mac[0:4], "big") % 10000)


def proof(token, s, cert_c, nonce):
    """token: the token string (str, or its ASCII bytes)."""
    if isinstance(token, str):
        token = token.encode("ascii")
    key = hashlib.sha256(token).digest()
    return hmac.new(key, b"pyrovision link proof v1" + s + cert_c + nonce, hashlib.sha256).digest()


def host_spki(spki_der):
    return hashlib.sha256(spki_der).digest()


def pair_case(s, cert_c, nh, nt):
    return {"s": s.hex(), "cert_c": cert_c.hex(), "nh": nh.hex(), "nt": nt.hex(),
            "commit": commit(s, cert_c, nh).hex(), "code": code(s, cert_c, nt, nh)}


def vectors():
    pair = [pair_case(H(f"vector s {k}"), H(f"vector c {k}"), H(f"vector nh {k}"),
                      H(f"vector nt {k}")) for k in (1, 2, 3)]
    pair.append(pair_case(H("vector s 1"), H("vector c relay"), H("vector nh 1"),
                          H("vector nt 1")))
    assert pair[3]["code"] != pair[0]["code"], "relay case: code equals case 1's"
    k = 25
    pair.append(pair_case(H(f"vector s {k}"), H(f"vector c {k}"), H(f"vector nh {k}"),
                          H(f"vector nt {k}")))
    assert pair[4]["code"] == "0022", "padding case: code is not 0022"

    token = H("vector token 1").hex()
    s, cert_c, nonce = H("vector s 1"), H("vector c 1"), H("vector nonce 1")
    proofs = [{"token": token, "s": s.hex(), "cert_c": cert_c.hex(), "nonce": nonce.hex(),
               "proof": proof(token, s, cert_c, nonce).hex()}]

    der = base64.b64decode(SPKI_DER_B64, validate=True)
    assert len(der) == 91 and der.startswith(P256_SPKI_PREFIX), "SPKI_DER_B64 is not a P-256 SPKI"
    spki = [{"spki_der_b64": SPKI_DER_B64, "host_spki": host_spki(der).hex()}]

    return {"version": 1, "pair": pair, "proof": proofs, "spki": spki}


def render(data):
    return json.dumps(data, indent=2) + "\n"


def main(argv):
    if argv not in ([], ["--check"]):
        print("usage: link-encryption-vectors.py [--check]", file=sys.stderr)
        return 2
    data = vectors()
    text = render(data)
    name = os.path.basename(JSON_PATH)
    summary = (f"vectors: {len(data['pair'])} pair, {len(data['proof'])} proof, "
               f"{len(data['spki'])} spki")
    if not argv:
        with open(JSON_PATH, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        print(f"{summary}: wrote {name}")
        return 0
    try:
        with open(JSON_PATH, encoding="utf-8", newline="") as f:
            current = f.read()
    except FileNotFoundError:
        print(f"{name} missing; run link-encryption-vectors.py")
        return 1
    if current != text:
        print(f"{name} differs from what link-encryption-vectors.py computes; run it")
        return 1
    print(f"{summary}: OK")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

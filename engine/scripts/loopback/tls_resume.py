#!/usr/bin/env python3
"""Check that the engine's client-certificate HTTPS port accepts resumed TLS sessions.

  tls_resume.py <client state dir> [<path>] [tls1.2|tls1.3]

Makes one HTTPS request with the client identity in <state>/identity (as pv_launch.py does),
then a second on a new connection that resumes the TLS session, as Android clients
(OkHttp/Conscrypt with a session cache) do. Prints per request whether the session was reused
and the HTTP status line, or the TLS error. Default path: /serverinfo.
"""
import socket
import ssl
import sys

state = sys.argv[1]
path = sys.argv[2] if len(sys.argv) > 2 else '/serverinfo?uniqueid=0123456789ABCDEF&uuid=9'
version = sys.argv[3] if len(sys.argv) > 3 else 'tls1.2'

ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
ctx.check_hostname = False
ctx.verify_mode = ssl.CERT_NONE
ctx.load_cert_chain(f'{state}/identity/cert.pem', f'{state}/identity/key.pem')
v = ssl.TLSVersion.TLSv1_2 if version == 'tls1.2' else ssl.TLSVersion.TLSv1_3
ctx.minimum_version = ctx.maximum_version = v


def request(session=None):
    raw = socket.create_connection(('127.0.0.1', 48984), timeout=10)
    try:
        s = ctx.wrap_socket(raw, session=session)
        s.sendall(f'GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n'.encode())
        data = b''
        while True:
            chunk = s.recv(65536)
            if not chunk:
                break
            data += chunk
        status = data.split(b'\r\n', 1)[0].decode(errors='replace')
        print(f'{s.version()} reused={s.session_reused} -> {status} ({len(data)} bytes)')
        sess = s.session
        s.close()
        return sess, True
    except (ssl.SSLError, OSError) as e:
        print(f'FAILED: {type(e).__name__}: {e}')
        return None, False


first, ok1 = request()
if first is None:
    sys.exit(1)
_, ok2 = request(first)
sys.exit(0 if ok1 and ok2 else 1)

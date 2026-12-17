#!/usr/bin/env python3
"""Print a base port for a test engine whose span (HTTPS base-5 to RTSP base+21) is free on TCP
and UDP, over IPv4 and, if the host has it, IPv6 (a program bound to IPv6 only holds a port the
IPv4 check misses). Bases are tried in random order from 20000 to 31970, below Linux's ephemeral
range (32768-60999), so no port handed out for port 0 lands in one and concurrent jobs rarely
pick the same base. Exit 1 when no base is free.

Used by engine-portal-token-test.sh, engine-first-restart-test.sh, engine-bind-exit-test.sh,
engine-stop-test.sh and engine-x11-smoke.sh."""
import random
import socket
import sys


def ipv6_available():
    """Whether an IPv6 socket can be bound here (not without IPv6 in the kernel or container)."""
    if not socket.has_ipv6:
        return False
    try:
        with socket.socket(socket.AF_INET6, socket.SOCK_DGRAM) as s:
            s.bind(("::", 0))
    except OSError:
        return False
    return True


# IPv6 sockets are IPv6 only, so they don't clash with this script's own IPv4 ones; a dual-stack
# holder of a port is found by the IPv4 bind
families = [(socket.AF_INET, "0.0.0.0")] + ([(socket.AF_INET6, "::")] if ipv6_available() else [])
bases = list(range(20000, 32000, 30))
random.shuffle(bases)
for base in bases:
    held = []
    try:
        for port in range(base - 5, base + 22):
            for family, address in families:
                for kind in (socket.SOCK_STREAM, socket.SOCK_DGRAM):
                    s = socket.socket(family, kind)
                    held.append(s)
                    if family == socket.AF_INET6:
                        s.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
                    if kind == socket.SOCK_STREAM:
                        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                    s.bind((address, port))
    except OSError:
        continue
    finally:
        for s in held:
            s.close()
    print(base)
    sys.exit(0)
sys.exit(1)

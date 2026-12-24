#!/usr/bin/env python3
"""The pvlat text format: what every latency sensor writes and the analysers read.

UTF-8, lines end in \\n. Line 1 is `# pvlat-<kind> 1`, then `# key=value` lines, a CSV header
and the rows:

  samples   t_s,<ch>[,<ch>]    brightness over time; channels are ref and dut
  events    channel,t_s,pol    flips already timed; pol 1 is a rise, -1 a fall
  delays    event,delay_ms     flips already paired; event numbers increase

`source=` is required. So is `domain.<ch>=` for each channel that has data: it names the clock
behind t_s. The channels of a samples file share t_s, so their domains must match. Times from
different domains can't be subtracted. The domains:

  pc-monotonic:<host8>   CLOCK_MONOTONIC of one PC; pc_domain() gives this machine's
  camera, capture        timestamps in the video, or of the capture device
  device:<id>            the sensor's own clock, not yet aligned

A domain names a kind of clock, and its zero moves: CLOCK_MONOTONIC restarts at every boot, the
other clocks with every recording. So g2g_samples.py pairs two files only if they prove that they
share a clock. With a PC clock, write `boot=` from pc_boot(). When one recording is split into two
files, write the same `recording=` into both: a random id, new for each recording.

Times never go back within a channel, and every number is finite. The last line ends in \\n too:
without it the file was cut short. The writers refuse anything read() would refuse, and replace
the file in one step, so a failed write leaves the old one.

    pvlat.py check FILE...      exit 2 at the first bad file
"""
import argparse
import hashlib
import math
import os
import re
import secrets
import sys
from dataclasses import dataclass

VERSION = "1"
KINDS = ("samples", "events", "delays")
CHANNELS = ("ref", "dut")
SOURCES = ("camera", "photodiode", "capture", "osltt", "synthetic", "flip")
DOMAIN = re.compile(r"pc-monotonic:[0-9a-f]{8}|camera|capture|device:\S+")
# float() alone also takes "4_1", other scripts' digits and a trailing CR
NUMBER = re.compile(r"[+-]?([0-9]+(\.[0-9]*)?|\.[0-9]+)([eE][+-]?[0-9]+)?|[+-]?(nan|inf)")
MAX_T_S = 1e9  # 31 years: a time past it is in ms, us or ns
EVENTS_HEADER = "channel,t_s,pol"
DELAYS_HEADER = "event,delay_ms"
# Containers often have no machine-id, or an empty one. boot_id at least differs per machine.
MACHINE_ID_FILES = ("/etc/machine-id", "/var/lib/dbus/machine-id", "/proc/sys/kernel/random/boot_id")
BOOT_ID_FILE = "/proc/sys/kernel/random/boot_id"


class PvlatError(ValueError):
    pass


@dataclass
class Channel:
    times: list[float]
    values: list[float]


@dataclass
class Capture:
    kind: str
    meta: dict
    channels: dict[str, Channel]  # samples only
    events: list[dict]            # events only: channel, t, pol
    delays: list[float]           # delays only, in ms

    def domain(self, ch) -> str:
        return _domain(self.meta, ch)


def _domain(meta, ch):
    name = meta.get(f"domain.{ch}")
    if name is None:
        raise PvlatError(f"missing meta domain.{ch}=")
    if not DOMAIN.fullmatch(name):
        raise PvlatError(f"unknown clock domain {name!r} for {ch}")
    return name


def _number(text, name, n):
    if not NUMBER.fullmatch(text):
        raise PvlatError(f"line {n}: {name} {text!r} is not a number")
    v = float(text)
    if not math.isfinite(v):
        raise PvlatError(f"line {n}: {name} {text} is not finite")
    return v


def _time(text, last, n):
    t = _number(text, "t_s", n)
    if abs(t) > MAX_T_S:
        raise PvlatError(f"line {n}: t_s {t} is not in seconds")
    if last is not None and t < last:
        raise PvlatError(f"line {n}: t_s {t} < {last}")
    return t


def _read_samples(cap, header, rows, n):
    first, *names = header.split(",")
    if first != "t_s" or not names or len(set(names)) != len(names) or not set(names) <= set(CHANNELS):
        raise PvlatError(f"line {n}: samples header is {header!r}, expected t_s and ref, dut or both")
    for ch in names:
        _domain(cap.meta, ch)
        cap.channels[ch] = Channel([], [])
    if len({cap.domain(ch) for ch in names}) > 1:
        raise PvlatError(f"clock domains differ: ref {cap.domain('ref')}, dut {cap.domain('dut')}")
    t = None
    for n, row in rows:
        t = _time(row[0], t, n)
        for ch, text in zip(names, row[1:]):
            cap.channels[ch].times.append(t)
            cap.channels[ch].values.append(_number(text, ch, n))


def _read_events(cap, rows):
    last = {}
    for n, (ch, t, pol) in rows:
        if ch not in CHANNELS:
            raise PvlatError(f"line {n}: unknown channel {ch!r}")
        if ch not in last:
            _domain(cap.meta, ch)
        last[ch] = _time(t, last.get(ch), n)
        if pol not in ("1", "-1"):
            raise PvlatError(f"line {n}: pol must be 1 or -1, not {pol}")
        cap.events.append({"channel": ch, "t": last[ch], "pol": int(pol)})


def _read_delays(cap, rows):
    last = -1
    for n, (event, delay) in rows:
        if not re.fullmatch(r"[0-9]{1,18}", event):
            raise PvlatError(f"line {n}: event {event!r} is not an integer")
        if int(event) <= last:
            raise PvlatError(f"line {n}: event {event} after {last}, the numbers must increase")
        last = int(event)
        cap.delays.append(_number(delay, "delay_ms", n))


def _parse(text) -> Capture:
    *lines, rest = text.split("\n")
    m = re.fullmatch(r"# pvlat-(\S+) (\S+)", lines[0] if lines else rest)
    if not m:
        raise PvlatError("not a pvlat file: line 1 must be '# pvlat-<kind> 1'")
    kind, version = m.groups()
    if kind not in KINDS:
        raise PvlatError(f"unknown kind {kind!r}")
    if version != VERSION:
        raise PvlatError(f"version {version} is not supported, only {VERSION}")
    if rest:
        raise PvlatError(f"line {len(lines) + 1}: no newline at the end, the file is cut short")

    meta, at = {}, 1
    while at < len(lines) and lines[at].startswith("#"):
        key, eq, value = lines[at][2:].partition("=")
        if not lines[at].startswith("# ") or not eq or not key:
            raise PvlatError(f"line {at + 1}: expected # key=value")
        if key in meta:
            raise PvlatError(f"line {at + 1}: meta {key} is given twice")
        meta[key] = value
        at += 1
    if "source" not in meta:
        raise PvlatError("missing meta source=")
    if meta["source"] not in SOURCES:
        raise PvlatError(f"unknown source {meta['source']!r}")
    if at == len(lines):
        raise PvlatError("no CSV header")

    header, n = lines[at], at + 1
    width = header.count(",") + 1

    def rows():
        for k in range(at + 1, len(lines)):
            row = lines[k].split(",")
            if len(row) != width:
                raise PvlatError(f"line {k + 1}: expected {width} columns, found {len(row)}")
            yield k + 1, row

    cap = Capture(kind, meta, {}, [], [])
    if kind == "samples":
        _read_samples(cap, header, rows(), n)
        return cap
    want = EVENTS_HEADER if kind == "events" else DELAYS_HEADER
    if header != want:
        raise PvlatError(f"line {n}: {kind} header is {header!r}, expected {want}")
    (_read_events if kind == "events" else _read_delays)(cap, rows())
    return cap


def read(path) -> Capture:
    try:
        # newline="\n": a CR stays in the line and is refused where it matters
        with open(path, encoding="utf-8", newline="\n") as f:
            return _parse(f.read())
    except UnicodeDecodeError:
        raise PvlatError(f"{path}: not UTF-8") from None
    except PvlatError as e:
        raise PvlatError(f"{path}: {e}") from None


def _write(path, kind, meta, header, rows):
    meta = {k: str(v) for k, v in meta.items()}
    for k, v in meta.items():
        if not k or "=" in k or "\n" in k + v:
            raise PvlatError(f"meta {k}: a key can't hold '=', and neither part a line break")
    lines = [f"# pvlat-{kind} {VERSION}", *(f"# {k}={v}" for k, v in meta.items()), header, *rows]
    text = "\n".join(lines) + "\n"
    _parse(text)
    try:
        data = text.encode("utf-8")
    except UnicodeEncodeError as e:
        raise PvlatError(f"not writable as UTF-8: {e}") from None
    # realpath: replacing a link would leave the file it names as it was
    path = os.path.realpath(path)
    tmp = f"{path}.{secrets.token_hex(4)}.tmp"
    try:
        with open(tmp, "xb") as f:
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, path)
    except BaseException:
        if os.path.exists(tmp):
            os.unlink(tmp)
        raise


# repr(float) reads back as the same double, so no time or value is rounded.

def write_samples(path, meta, times, channels):
    for ch, values in channels.items():
        if len(values) != len(times):
            raise PvlatError(f"{ch} has {len(values)} values for {len(times)} times")
    _write(path, "samples", meta, ",".join(["t_s", *channels]),
           (",".join(repr(float(v)) for v in row) for row in zip(times, *channels.values())))


def write_events(path, meta, events):
    _write(path, "events", meta, EVENTS_HEADER,
           (f"{e['channel']},{float(e['t'])!r},{e['pol']}" for e in events))


def write_delays(path, meta, delays_ms):
    _write(path, "delays", meta, DELAYS_HEADER, (f"{i},{float(d)!r}" for i, d in enumerate(delays_ms)))


def pc_domain() -> str:
    """The clock domain of this PC's CLOCK_MONOTONIC. The id is hashed, so no file names the machine."""
    override = os.environ.get("PV_MACHINE_ID_FILE")
    paths = (override,) if override else MACHINE_ID_FILES
    for path in paths:
        try:
            with open(path, "rb") as f:
                machine = f.read().strip()
        except OSError:
            continue
        # systemd writes "uninitialized" into an image that has not booted yet
        if machine and machine != b"uninitialized":
            return "pc-monotonic:" + hashlib.sha256(machine).hexdigest()[:8]
    raise PvlatError(f"no machine id in {', '.join(paths)}")


def pc_boot() -> str:
    """The value of `boot=`: which boot of this PC its CLOCK_MONOTONIC belongs to, hashed too."""
    try:
        with open(BOOT_ID_FILE, "rb") as f:
            boot = f.read().strip()
    except OSError:
        boot = b""
    if not boot:
        raise PvlatError(f"no boot id in {BOOT_ID_FILE}")
    return hashlib.sha256(boot).hexdigest()[:8]


def main():
    ap = argparse.ArgumentParser(description="Check pvlat files.")
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("check", help="read each file and report the first bad one").add_argument("files", nargs="+")
    a = ap.parse_args()
    for path in a.files:
        try:
            c = read(path)
        except (PvlatError, OSError) as e:
            print(e, file=sys.stderr)
            return 2
        rows = max([len(c.events), len(c.delays), *(len(ch.times) for ch in c.channels.values())])
        print(f"ok {path} {c.kind} {rows}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

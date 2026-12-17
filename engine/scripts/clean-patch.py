#!/usr/bin/env python3
"""Give engine patch files the project's public form, in place.

    scripts/clean-patch.py FILE...          clean each git format-patch file
    scripts/clean-patch.py --check FILE...  change nothing; exit 1 naming each file that
                                            isn't clean
A file it can't clean (no diff, a date without a time zone) is named, the others are still
done, and the run exits 1.

Run it on what `git format-patch` wrote (README, "Working on a patch"). A clean patch has:
  - the project's author line (PATCH_NAME, PATCH_EMAIL), not the committer's;
  - its date in UTC (the same moment, without the writer's time zone);
  - no co-author or session-link trailer lines (Co-Authored-By:, any <word>-Session: line).
The diff is never changed, so the patched tree stays the same.
"""

import argparse
import email.utils
import re
import sys
from datetime import timezone

PATCH_NAME = "Pyrovision"
PATCH_EMAIL = "pyrovision@users.noreply.github.com"
PATCH_FROM = f"From: {PATCH_NAME} <{PATCH_EMAIL}>"
# Trailers a patch message loses: co-author and session-link lines
TRAILERS = re.compile(r"^(?:Co-Authored-By|[A-Za-z0-9]+-Session):", re.I)


class Problem(Exception):
    pass


def utc_date(value):
    """An RFC 2822 date as the same moment in UTC."""
    date = email.utils.parsedate_to_datetime(value)
    if date.tzinfo is None:
        raise Problem(f"date {value!r} has no time zone")
    return email.utils.format_datetime(date.astimezone(timezone.utc))


def clean(text):
    """The public form: the mail header's From: and Date: and the message's trailer lines
    change; from the first "diff --git" on, nothing does."""
    head, sep, body = text.partition("\ndiff --git ")
    if not sep:
        raise Problem("no diff in the patch")
    out, in_mail_header = [], True
    for line in head.split("\n"):
        bare = line.rstrip("\r")
        cr = line[len(bare):]  # a CRLF patch keeps its line ends
        if in_mail_header and bare == "":
            in_mail_header = False
        if in_mail_header and line.startswith("From: "):
            line = PATCH_FROM + cr
        elif in_mail_header and line.startswith("Date: "):
            line = "Date: " + utc_date(bare[6:]) + cr
        elif not in_mail_header and TRAILERS.match(line):
            continue
        out.append(line)
    return "\n".join(out) + sep + body


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--check", action="store_true", help="change nothing; fail naming each file that isn't clean")
    ap.add_argument("files", nargs="+")
    args = ap.parse_args()
    unclean, failed = [], False
    for path in args.files:
        with open(path, encoding="utf-8", newline="") as f:
            old = f.read()
        try:
            new = clean(old)
        except Problem as e:
            # the run fails at the end
            print(f"error: {path}: {e}", file=sys.stderr)
            failed = True
            continue
        if new == old:
            continue
        if args.check:
            unclean.append(path)
        else:
            with open(path, "w", encoding="utf-8", newline="") as f:
                f.write(new)
            print(f"cleaned {path}")
    for path in unclean:
        print(f"{path}: not clean (run scripts/clean-patch.py on it)", file=sys.stderr)
    return 1 if unclean or failed else 0


if __name__ == "__main__":
    sys.exit(main())

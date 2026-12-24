#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""The app-side edit of moonlight patch 0013, applied to a fork tree (called by
make-moonlight-patch.sh): the +pv.13 build string. 0013's library changes are vendored patches 0022
and 0023.

    moonlight-0013-edit.py TREE
"""
import sys

tree = sys.argv[1]


def edit(rel, old, new):
    path = f"{tree}/{rel}"
    s = open(path, newline="").read()
    assert s.count(old) == 1, f"{rel}: anchor not found once: {old[:60]!r}"
    open(path, "w", newline="").write(s.replace(old, new))


# The build string: this series is +pv.13.
edit("app/app.pro", "6.2.0-daily.196+pv.12", "6.2.0-daily.196+pv.13")

#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""The app-side edits of moonlight patch 0010, applied to a fork tree (called by
make-moonlight-patch.sh): at every decoder creation, a warning in Moonlight's log when the
test-only fault hook's variables (vendored patch 0020) are set; the +pv.10 build string.

    moonlight-0010-edit.py TREE
"""
import sys

tree = sys.argv[1]


def edit(rel, old, new):
    path = f"{tree}/{rel}"
    s = open(path, newline="").read()
    assert s.count(old) == 1, f"{rel}: anchor not found once: {old[:60]!r}"
    open(path, "w", newline="").write(s.replace(old, new))


dec = "app/streaming/video/pyrowave/pyrowavedecoder.cpp"

# Granite prints the hook's banner ("PYROVISION TEST FAULT HOOK ARMED" or "NOT ARMED") on
# stderr, past the C API's null logger; this puts it in Moonlight's log too.
edit(dec, "    impl->savePipelineCacheOnExit = true;\n",
     """    // The test-only fault hook (vendored patch 0020): never set outside a test, so say so loudly.
    for (const char* name : { "PYROWAVE_PV_TEST_LOSE_DEVICE", "PYROWAVE_PV_TEST_STALL_GPU" }) {
        const char* value = getenv(name);
        if (value != nullptr && *value != '\\0') {
            SDL_LogWarn(SDL_LOG_CATEGORY_APPLICATION,
                        "PyroWave TEST FAULT HOOK: %s=%s is set: this decoder's GPU device will be lost or stalled on purpose (vendored patch 0020; stderr says whether the hook is armed)",
                        name, value);
        }
    }
    impl->savePipelineCacheOnExit = true;
""")

# The build string: this series is +pv.10.
edit("app/app.pro", "6.2.0-daily.196+pv.9", "6.2.0-daily.196+pv.10")

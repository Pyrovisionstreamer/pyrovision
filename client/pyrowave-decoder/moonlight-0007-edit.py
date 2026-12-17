#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""The app-side edits of moonlight patch 0007, applied to a fork tree (called by
make-moonlight-patch.sh): log which decode fixes ran, and the +pv.7 build string.

    moonlight-0007-edit.py TREE
"""
import sys

tree = sys.argv[1]


def edit(rel, old, new):
    path = f"{tree}/{rel}"
    s = open(path, newline="").read()
    assert s.count(old) == 1, f"{rel}: anchor not found once: {old[:60]!r}"
    open(path, "w", newline="").write(s.replace(old, new))


# One log line right after "PyroWave decoder ready": release builds' C API null logger
# swallows the decoder's own Granite line. The round-2 scripts match "PyroWave decoder options:".
edit("app/streaming/video/pyrowave/pyrowavedecoder.cpp",
     "#include <algorithm>\n",
     "#include <algorithm>\n#include <cstdlib>\n")
edit("app/streaming/video/pyrowave/pyrowavedecoder.cpp",
     '''#endif

    m_Impl = std::move(impl);
    return true;
}''',
     '''#endif

    // Which of the decode-speed fixes (vendored patch 0015) this decoder uses: asked for by
    // PYROWAVE_PV_OPT (default F0 only), and UNAVAILABLE when one asked for fell back.
    {
        pyrowave_pv_decode_fixes fixes = {};
        pyrowave_decoder_get_pv_decode_fixes(impl->decoder, &fixes);
        auto state = [&](bool requested, bool active, bool fragmentOnly) -> const char* {
            if (!requested) {
                return "off";
            }
            if (active) {
                return "on";
            }
            return fragmentOnly && !fixes.fragment_path ? "n/a (compute path)" : "UNAVAILABLE";
        };
        const char* opt = getenv("PYROWAVE_PV_OPT");
        SDL_LogInfo(SDL_LOG_CATEGORY_APPLICATION,
                    "PyroWave decoder options: F0 %s, F2 %s, F3 %s, payload storage mode %d (PYROWAVE_PV_OPT=%s)",
                    state(fixes.requested_f0, fixes.active_f0, true),
                    state(fixes.requested_f2, fixes.active_f2, false),
                    state(fixes.requested_f3, fixes.active_f3, true),
                    fixes.payload_storage_mode,
                    opt && *opt ? opt : "unset");
    }

    m_Impl = std::move(impl);
    return true;
}''')
# The build string 0004 sets: this series is +pv.7.
edit("app/app.pro", "6.2.0-daily.196+pv.5", "6.2.0-daily.196+pv.7")

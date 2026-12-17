// Pyrovision (moonlight patch 0009): how often a lost PyroWave GPU device may recreate the
// decoder within one streaming session. The decoder (and with it its device) is recreated on
// every loss, so the count lives in the Session and survives the recreate. Header only, no
// dependencies, so client/pyrowave-decoder/check.sh tests it on Linux (reset-limiter-test.cpp).
// SPDX-License-Identifier: GPL-3.0-only
#pragma once

#include <cstdint>

class PyroWaveResetLimiter
{
public:
    static constexpr int kMaxResets = 3;          // per kWindowMs
    static constexpr uint64_t kWindowMs = 60000;
    static constexpr uint64_t kBackoffMs = 2000;  // after the first reset in the window: 2 s, then 4 s

    // A lost device at nowMs (a monotonic clock). Returns how long to wait before sending the
    // reset (0 for the first in the window), or -1: too many in the window, end the stream.
    int64_t onDeviceLost(uint64_t nowMs)
    {
        int recent = 0;
        for (int i = 0; i < kMaxResets; i++) {
            if (m_Valid[i] && nowMs - m_Times[i] < kWindowMs) recent++;
        }
        if (recent >= kMaxResets) return -1;
        // Replace the oldest slot (or an empty one).
        int slot = 0;
        for (int i = 0; i < kMaxResets; i++) {
            if (!m_Valid[i]) { slot = i; break; }
            if (m_Times[i] < m_Times[slot]) slot = i;
        }
        const uint64_t delay = kBackoffMs * uint64_t(recent);
        m_Times[slot] = nowMs + delay;
        m_Valid[slot] = true;
        return int64_t(delay);
    }

private:
    uint64_t m_Times[kMaxResets] = {};
    bool m_Valid[kMaxResets] = {};
};

// Tests pyrowaveresetlimiter.h (moonlight patch 0009's cap on lost-device resets). Run by check.sh.
// SPDX-License-Identifier: GPL-3.0-only
#include "pyrowaveresetlimiter.h"

#include <cstdio>

static int fails = 0;
static void expect(bool ok, const char *what) {
  std::printf("%s: %s\n", ok ? "ok" : "FAIL", what);
  if (!ok) fails++;
}

int main() {
  {
    PyroWaveResetLimiter l;  // three losses in quick succession, then a fourth: the stream ends
    expect(l.onDeviceLost(1000) == 0, "1st loss: reset at once");
    expect(l.onDeviceLost(1100) == 2000, "2nd loss: 2 s backoff");
    expect(l.onDeviceLost(3200) == 4000, "3rd loss: 4 s backoff");
    expect(l.onDeviceLost(7300) == -1, "4th loss within 60 s: end the stream");
    expect(l.onDeviceLost(9000) == -1, "and stays ended within the window");
  }
  {
    PyroWaveResetLimiter l;  // losses far apart never end the stream
    bool ended = false;
    for (int i = 0; i < 20; i++) ended = ended || l.onDeviceLost(uint64_t(i) * 61000) < 0;
    expect(!ended, "one loss a minute, 20 times: always a reset");
  }
  {
    PyroWaveResetLimiter l;  // the window slides
    l.onDeviceLost(0);
    l.onDeviceLost(10000);
    l.onDeviceLost(20000);
    expect(l.onDeviceLost(30000) == -1, "4 losses in 30 s: ended");
    expect(l.onDeviceLost(90000) >= 0, "once the window has passed, a loss resets again");
  }
  std::printf("reset limiter: %s\n", fails ? "FAILED" : "all passed");
  return fails ? 1 : 0;
}

#pragma once

#include <algorithm>
#include <cstdint>
#include <vector>

namespace PyroTiming {

constexpr int64_t kPeriodNs = 16'666'667;
constexpr int64_t kIdleNs = 300'000'000;
constexpr int kBuildDecodes = 1;
constexpr int kWarmUp = 8;
constexpr int64_t kBudgetNs = 10'000'000'000;

inline int64_t nextTick(int64_t lastTick, int64_t elapsedNs, int64_t periodNs = kPeriodNs) {
    if (lastTick < 0) return 0;
    const int64_t next = lastTick + 1;
    if (elapsedNs <= 0 || periodNs <= 0) return next;
    const int64_t due = (elapsedNs + periodNs - 1) / periodNs;
    return std::max(next, due);
}

enum class Step { WarmUp, Timed, Stop };

inline Step nextStep(int warmUpsDone, int timedDone, int warmUps, int timed, int64_t elapsedNs,
                     int64_t budgetNs = kBudgetNs) {
    if (timedDone >= timed) return Step::Stop;
    if (elapsedNs >= budgetNs) return timedDone > 0 ? Step::Stop : Step::Timed;
    return warmUpsDone < warmUps ? Step::WarmUp : Step::Timed;
}

struct PacedRun {
    bool ok = true;
    int warmUps = 0;
    int timed = 0;
    bool capped = false;
    int64_t skippedTicks = 0;
    int64_t elapsedNs = 0;
};

template <class Now, class SleepUntil, class Decode>
PacedRun runPaced(int warmUps, int timed, Now now, SleepUntil sleepUntil, Decode decode, int64_t periodNs = kPeriodNs,
                  int64_t budgetNs = kBudgetNs) {
    PacedRun r;
    const int64_t start = now();
    int64_t lastTick = -1;
    for (;;) {
        const int64_t elapsed = now() - start;
        const Step step = nextStep(r.warmUps, r.timed, warmUps, timed, elapsed, budgetNs);
        if (step == Step::Stop) break;
        const int64_t tick = nextTick(lastTick, elapsed, periodNs);
        r.skippedTicks += tick - lastTick - 1;
        lastTick = tick;
        sleepUntil(start + tick * periodNs);
        if (!decode(step == Step::Timed)) {
            r.ok = false;
            break;
        }
        if (step == Step::Timed) {
            r.timed++;
        } else {
            r.warmUps++;
        }
    }
    r.capped = r.ok && r.timed < timed;
    r.elapsedNs = now() - start;
    return r;
}

struct Summary {
    int64_t median = -1;
    int64_t p95 = -1;
};

inline Summary summarize(std::vector<int64_t> v) {
    Summary s;
    if (v.empty()) return s;
    std::sort(v.begin(), v.end());
    s.median = v[v.size() / 2];
    s.p95 = v[std::min(v.size() - 1, v.size() * 95 / 100)];
    return s;
}

}

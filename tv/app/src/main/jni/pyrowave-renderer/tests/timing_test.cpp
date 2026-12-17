#include "../pyrowave_timing.h"

#include <cstdio>
#include <string>
#include <vector>

using namespace PyroTiming;

static int g_failures = 0;
static int g_checks = 0;
static std::string g_test;

#define CHECK(cond) do { ++g_checks; if (!(cond)) { ++g_failures; \
    std::fprintf(stderr, "FAIL %s:%d [%s] %s\n", __FILE__, __LINE__, g_test.c_str(), #cond); } } while (0)

namespace {

constexpr int64_t kMs = 1'000'000;

void nextTicks() {
    g_test = "nextTick";
    CHECK(nextTick(-1, 0) == 0);
    CHECK(nextTick(-1, 1'000) == 0);
    CHECK(nextTick(-1, kPeriodNs + 1) == 0);
    CHECK(nextTick(0, 4 * kMs) == 1);
    CHECK(nextTick(0, kPeriodNs) == 1);
    CHECK(nextTick(0, kPeriodNs + 1) == 2);
    CHECK(nextTick(0, 19 * kMs) == 2);
    CHECK(nextTick(5, 5 * kPeriodNs + 60 * kMs) == 9);
    CHECK(nextTick(7, 3 * kPeriodNs) == 8);
    CHECK(nextTick(3, -5) == 4);
    CHECK(nextTick(2, 40 * kMs, 0) == 3);
    CHECK(nextTick(0, 3600LL * 1'000'000'000LL) == 216'000);
}

void steps() {
    g_test = "nextStep";
    CHECK(nextStep(0, 0, 6, 30, 0) == Step::WarmUp);
    CHECK(nextStep(5, 0, 6, 30, 0) == Step::WarmUp);
    CHECK(nextStep(6, 0, 6, 30, 0) == Step::Timed);
    CHECK(nextStep(6, 29, 6, 30, 0) == Step::Timed);
    CHECK(nextStep(6, 30, 6, 30, 0) == Step::Stop);
    CHECK(nextStep(0, 0, 0, 30, 0) == Step::Timed);
    CHECK(nextStep(2, 0, 6, 30, kBudgetNs) == Step::Timed);
    CHECK(nextStep(6, 0, 6, 30, kBudgetNs + 1) == Step::Timed);
    CHECK(nextStep(6, 1, 6, 30, kBudgetNs) == Step::Stop);
    CHECK(nextStep(6, 12, 6, 30, kBudgetNs - 1) == Step::Timed);
}

void summaries() {
    g_test = "summarize";
    Summary none = summarize({});
    CHECK(none.median == -1 && none.p95 == -1);
    Summary one = summarize({700});
    CHECK(one.median == 700 && one.p95 == 700);
    Summary two = summarize({900, 100});
    CHECK(two.median == 900 && two.p95 == 900);
    std::vector<int64_t> v;
    for (int i = 30; i >= 1; i--) v.push_back(i * 100);
    Summary s = summarize(v);
    CHECK(s.median == 1600);
    CHECK(s.p95 == 2900);
    std::vector<int64_t> w(30, 4000);
    w[3] = 9000;
    CHECK(summarize(w).p95 == 4000);
    w[17] = 8000;
    CHECK(summarize(w).p95 == 8000);
    std::vector<int64_t> x;
    for (int i = 1; i <= 20; i++) x.push_back(i);
    CHECK(summarize(x).p95 == 20);
}

struct Sim {
    int64_t t = 1'000'000'000;
    int64_t perRead = 2'000;
    std::vector<int64_t> decodeStarts;
    std::vector<bool> timedFlags;
    int64_t scheduleStart() const { return 1'000'000'000 + perRead; }
    bool onTick(size_t i, int64_t tick) const {
        const int64_t late = decodeStarts[i] - (scheduleStart() + tick * kPeriodNs);
        return late >= 0 && late <= 2 * perRead;
    }
};

PacedRun simulate(Sim &sim, int warmUps, int timed, int64_t decodeNs, int failAt = -1, int64_t budgetNs = kBudgetNs) {
    return runPaced(
        warmUps, timed, [&] { return sim.t += sim.perRead; },
        [&](int64_t at) { if (at > sim.t) sim.t = at; },
        [&](bool isTimed) {
            if (int(sim.decodeStarts.size()) == failAt) return false;
            sim.decodeStarts.push_back(sim.t);
            sim.timedFlags.push_back(isTimed);
            sim.t += decodeNs;
            return true;
        },
        kPeriodNs, budgetNs);
}

void pacedFast() {
    g_test = "paced 4 ms";
    Sim sim;
    PacedRun r = simulate(sim, kWarmUp, 30, 4 * kMs);
    CHECK(r.ok && !r.capped);
    CHECK(r.warmUps == 8 && r.timed == 30);
    CHECK(r.skippedTicks == 0);
    CHECK(sim.decodeStarts.size() == 38);
    bool onTicks = true;
    for (size_t i = 0; i < sim.decodeStarts.size(); i++) onTicks &= sim.onTick(i, int64_t(i));
    CHECK(onTicks);
    CHECK(sim.onTick(0, 0));
    CHECK(!sim.timedFlags[7] && sim.timedFlags[8] && sim.timedFlags[37]);
    CHECK(r.elapsedNs >= 37 * kPeriodNs + 4 * kMs && r.elapsedNs <= 37 * kPeriodNs + 4 * kMs + 4 * sim.perRead);
}

void pacedOverrun() {
    g_test = "paced 19 ms";
    Sim sim;
    PacedRun r = simulate(sim, kWarmUp, 30, 19 * kMs);
    CHECK(r.ok && !r.capped && r.timed == 30);
    CHECK(r.skippedTicks == 37);
    bool everyOther = true;
    for (size_t i = 0; i < sim.decodeStarts.size(); i++) everyOther &= sim.onTick(i, int64_t(2 * i));
    CHECK(everyOther);
    bool gaps = true;
    for (size_t i = 1; i < sim.decodeStarts.size(); i++) gaps &= sim.decodeStarts[i] - sim.decodeStarts[i - 1] >= 19 * kMs;
    CHECK(gaps);

    g_test = "paced 60 ms";
    Sim slow;
    PacedRun s = simulate(slow, kWarmUp, 30, 60 * kMs);
    CHECK(s.ok && !s.capped && s.timed == 30 && s.warmUps == 8);
    CHECK(s.skippedTicks == 37 * 3);
    CHECK(s.elapsedNs < 2'600 * kMs);
}

void budget() {
    g_test = "budget 600 ms";
    Sim sim;
    PacedRun r = simulate(sim, kWarmUp, 30, 600 * kMs);
    CHECK(r.ok && r.capped);
    CHECK(r.warmUps == 8);
    CHECK(r.timed >= 1 && r.timed < 30);
    CHECK(r.elapsedNs < kBudgetNs + 600 * kMs + kPeriodNs);

    g_test = "budget edge";
    Sim edge;
    PacedRun e = simulate(edge, kWarmUp, 30, 266 * kMs);
    CHECK(e.ok && !e.capped && e.timed == 30);
    Sim over;
    PacedRun o = simulate(over, kWarmUp, 30, 268 * kMs);
    CHECK(o.ok && o.capped && o.timed < 30);

    g_test = "budget 1.9 s";
    Sim worst;
    PacedRun w = simulate(worst, kWarmUp, 30, 1'900 * kMs);
    CHECK(w.ok && w.capped);
    CHECK(w.warmUps == 6);
    CHECK(w.timed == 1);
    CHECK(w.elapsedNs <= kBudgetNs + 2 * 1'900 * kMs + kPeriodNs);
    CHECK(w.elapsedNs < 15'000 * kMs);

    g_test = "budget hit in warm-up";
    Sim warm;
    PacedRun h = simulate(warm, kWarmUp, 30, 4'000 * kMs);
    CHECK(h.ok && h.capped);
    CHECK(h.warmUps == 3);
    CHECK(h.timed == 1);
    CHECK(warm.timedFlags.back());
}

void failure() {
    g_test = "a decode fails";
    Sim sim;
    PacedRun r = simulate(sim, kWarmUp, 30, 4 * kMs, 10);
    CHECK(!r.ok && !r.capped);
    CHECK(r.warmUps == 8 && r.timed == 2);
    Sim first;
    PacedRun f = simulate(first, kWarmUp, 30, 4 * kMs, 0);
    CHECK(!f.ok && f.warmUps == 0 && f.timed == 0);
}

}

int main() {
    nextTicks();
    steps();
    summaries();
    pacedFast();
    pacedOverrun();
    budget();
    failure();
    std::printf("timing_test: %d checks, %d failures\n", g_checks, g_failures);
    return g_failures == 0 ? 0 : 1;
}

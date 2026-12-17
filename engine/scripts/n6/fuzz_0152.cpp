// review D1: randomized differential of 0152's controller (release 40 vs 0175 headers) at TV values
// (sample_t's new fields left at their defaults, as wifi_pacing_sample leaves them for our TV)
#include "src/pyrovision_wifi_pacing.h"
#include <cstdio>
#include <random>
namespace wp = pyrovision_wifi_pacing;
using namespace std::chrono_literals;
int main(int argc, char **argv) {
  const int seeds = argc > 1 ? std::atoi(argv[1]) : 300;
  unsigned long long hash = 1469598103934665603ull;
  auto mix = [&](long long v) { hash = (hash ^ (unsigned long long) v) * 1099511628211ull; };
  long long changes = 0;
  for (int seed = 1; seed <= seeds; ++seed) {
    std::mt19937_64 rng(seed);
    auto u = [&](double a, double b) { return std::uniform_real_distribution<double>(a, b)(rng); };
    auto chance = [&](double p) { return u(0, 1) < p; };
    wp::controller_t c;
    auto now = wp::clock::time_point {} + std::chrono::seconds(1000 + seed);
    const bool fixed = chance(0.15);
    const bool estimated = chance(0.5);
    int demand = int(u(5000, 90000));
    const int start = estimated ? int(u(20000, 600000)) : 0;
    const int ceiling = chance(0.2) ? int(u(30000, 300000)) : 780000;
    const int bound = chance(0.4) ? int(u(20000, 800000)) : 0;
    const int probe_limit = chance(0.3) ? int(u(20000, 800000)) : 0;
    c.start(now, start, ceiling, bound, probe_limit, estimated, demand, fixed);
    wp::sample_t s;
    double cap = u(demand * 0.5, demand * 4.0);  // kbps the link carries
    double loss_base = chance(0.3) ? u(0, 0.03) : 0;
    int fec = chance(0.5) ? 20 : int(u(5, 50));
    std::uint64_t large = 0, unasked = 0, drops = 0, lost_frames = 0;
    for (int k = 0; k < 2400; ++k) {
      now += std::chrono::milliseconds(int(u(5, 30)));
      if (chance(0.002)) cap = u(demand * 0.3, demand * 4.0);
      if (chance(0.001)) demand = int(u(5000, 90000));
      if (chance(0.001)) fec = int(u(5, 50));
      const int pace = c.pace_kbps();
      const double offered = std::min<double>(pace > 0 ? pace : 1e9, demand * 1.1);
      const double over = offered > cap ? (offered - cap) / offered : 0;
      const double loss = std::min(0.9, loss_base + over + (chance(0.01) ? u(0, 0.3) : 0));
      const auto dt_ms = 20.0;
      const std::uint64_t pk = std::uint64_t(offered * dt_ms / 8 / 1.408 / 1000) + 1;
      s.now = now;
      s.packets += pk;
      s.bytes += pk * 1408;
      s.frames += 1;
      s.lost_packets += std::uint64_t(double(pk) * loss);
      if (loss > 0.2 && chance(0.3)) ++lost_frames;
      s.lost_frames = lost_frames;
      if (chance(0.01)) { ++large; if (chance(0.7)) ++unasked; }
      s.large_frames = large;
      s.unasked_large_frames = unasked;
      if (chance(0.002)) ++drops;
      s.backlog_drops = drops;
      s.rtt_ms = std::uint32_t(4 + over * 200 + u(0, 6));
      s.ack_age_ms = std::uint32_t(u(0, 300));
      s.demand_kbps = demand;
      s.fps = 60;
      s.fec_percent = fec;
#ifdef RD1_SANITY
      s.hold_probes = (k % 200) < 100;
#endif
      if (!c.due(now)) continue;
      const auto ch = c.tick(s);
      const auto sn = c.snapshot(now);
      if (ch) {
        ++changes;
        mix(ch->from_kbps); mix(ch->to_kbps); mix(int(ch->reason));
      }
      for (long long v : {(long long) sn.pace_kbps, (long long) sn.floor_kbps, (long long) sn.home_kbps, (long long) sn.knee_kbps, (long long) sn.probing,
                          (long long) sn.rtt_floor_ms, (long long) (sn.tolerated_loss * 1e6), (long long) sn.hold_ms, (long long) sn.cuts, (long long) sn.raises,
                          (long long) sn.failed_probes, (long long) sn.restores, (long long) sn.send_queue_raises, (long long) sn.home_lowered, (long long) sn.bound_kbps,
                          (long long) sn.probe_bound_kbps, (long long) c.large_pace_kbps(), (long long) c.probe_pending(), (long long) c.cut_under_test(),
                          (long long) c.at_floor(), (long long) c.tests_kept(), (long long) int(sn.last_reason)}) {
        mix(v);
      }
      if (seed <= 3 && ch) std::printf("seed %d t%d %d->%d r%d\n", seed, k, ch->from_kbps, ch->to_kbps, int(ch->reason));
    }
  }
  std::printf("seeds %d changes %lld hash %016llx\n", seeds, changes, hash);
}

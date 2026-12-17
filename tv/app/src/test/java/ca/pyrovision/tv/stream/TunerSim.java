package ca.pyrovision.tv.stream;

import java.util.Random;

final class TunerSim {
    enum Net { GOOD, TYPICAL, BAD, VARIABLE }

    enum Kind { TODAY_RECONNECT, NEW_LIVE, NEW_RECONNECT }

    static final int SECONDS = 3600;
    static final int RECONNECT_OUTAGE_S = 4;

    static final class Result {
        double meanAskMbps, meanEncMbps;
        int changes, outageS, laggyS, samples;
        int finalKbps, lastGoodKbps;
        BitrateTuner tuner;

        double laggyPct() { return 100.0 * laggyS / Math.max(1, samples); }
    }

    static double capacity(Net net, int second) {
        switch (net) {
            case GOOD: return 1.0;
            case TYPICAL: return 0.6;
            case BAD: return 0.3;
            default: return (second / 300) % 2 == 0 ? 1.0 : 0.4;
        }
    }

    static Result run(SweepTraces traces, Net net, Kind kind, long seed, int startKbps) {
        return run(traces, net, kind, seed, startKbps, null);
    }

    static Result run(SweepTraces traces, Net net, Kind kind, long seed, int startKbps,
                      TunerMemory.Entry learned) {
        Random rng = new Random(seed);
        Result r = new Result();
        int ask = startKbps;
        AutoBitrate today = null;
        BitrateTuner tuner = null;
        if (kind == Kind.TODAY_RECONNECT) {
            today = new AutoBitrate(ask, 0);
            today.streamStarted(0);
        } else {
            int ceiling = 0;
            long wait = 0;
            if (learned != null) {
                ask = BitrateTuner.startKbps(BitrateTuner.Profile.HEVC, learned.lastGoodKbps, startKbps, 150000);
                ceiling = learned.ceilingKbps;
                wait = learned.probeWaitMs;
            }
            tuner = new BitrateTuner(BitrateTuner.Profile.HEVC, ask, ceiling, wait, 150000,
                    kind == Kind.NEW_LIVE, 0);
            tuner.streamStarted(0);
        }
        BitrateUnits units = BitrateUnits.forSession(false, ask, 2);
        int outage = 0;
        int lastChange = -100;
        int burstLeft = 0;
        double burstLoss = 0;
        double sumAsk = 0, sumEnc = 0;
        for (int s = 0; s < SECONDS; s++) {
            long now = s * 1000L;
            if (net == Net.BAD) {
                if (burstLeft == 0 && rng.nextDouble() < 1.0 / 120) {
                    burstLeft = 3 + rng.nextInt(6);
                    burstLoss = 2 + rng.nextDouble() * 4;
                }
            }
            double loss = 0;
            if (burstLeft > 0) {
                loss = burstLoss;
                burstLeft--;
            }
            if (outage > 0) {
                outage--;
                r.outageS++;
                if (outage == 0) {
                    if (today != null) {
                        today = new AutoBitrate(ask, now);
                        today.holdOff(now);
                        today.streamStarted(now);
                    } else {
                        tuner = new BitrateTuner(BitrateTuner.Profile.HEVC, ask, tuner.ceilingKbps(),
                                tuner.probeWaitMs(), tuner.maxKbps(), false, now);
                        tuner.streamStarted(now);
                    }
                    lastChange = s;
                }
                continue;
            }
            double eff = ask / 1000.0 / capacity(net, s);
            SweepTraces.Row row = traces.draw(eff, rng);
            double rtt = row.rtt + (s - lastChange == 1 ? 3 : 0);
            double drop = Math.max(row.drop, loss);
            r.samples++;
            sumAsk += ask;
            sumEnc += units.encoderKbps(ask);
            if (rtt >= 10) r.laggyS++;

            int next = 0;
            if (today != null) {
                next = today.onSample(now, rtt, row.var, drop);
            } else {
                BitrateTuner.Decision d = tuner.onSample(now, new BitrateTuner.Sample(rtt, row.var, drop));
                if (d.action != BitrateTuner.Action.NONE) {
                    next = d.askKbps;
                    if (kind == Kind.NEW_LIVE) tuner.changeApplied(now);
                }
            }
            if (next > 0 && next != ask) {
                ask = next;
                r.changes++;
                lastChange = s;
                if (kind != Kind.NEW_LIVE) outage = RECONNECT_OUTAGE_S;
            }
        }
        r.meanAskMbps = sumAsk / Math.max(1, r.samples) / 1000;
        r.meanEncMbps = sumEnc / Math.max(1, r.samples) / 1000;
        r.finalKbps = ask;
        r.lastGoodKbps = tuner != null ? tuner.lastGoodKbps() : 0;
        r.tuner = tuner;
        return r;
    }

    static Result runLearned(SweepTraces traces, Net net, long seed, int startKbps) {
        Result first = run(traces, net, Kind.NEW_LIVE, seed, startKbps);
        BitrateTuner t = first.tuner;
        TunerMemory.Entry e = new TunerMemory.Entry(t.lastGoodKbps(), t.ceilingKbps(), t.probeWaitMs());
        return run(traces, net, Kind.NEW_LIVE, seed + 500, startKbps, e);
    }

    static Result average(SweepTraces traces, Net net, Kind kind, int runs, int startKbps) {
        return average(traces, net, kind, runs, startKbps, false);
    }

    static Result average(SweepTraces traces, Net net, Kind kind, int runs, int startKbps, boolean learned) {
        Result sum = new Result();
        for (int i = 0; i < runs; i++) {
            long seed = 1000L * net.ordinal() + i;
            Result r = learned ? runLearned(traces, net, seed, startKbps) : run(traces, net, kind, seed, startKbps);
            sum.meanAskMbps += r.meanAskMbps / runs;
            sum.meanEncMbps += r.meanEncMbps / runs;
            sum.changes += r.changes;
            sum.outageS += r.outageS;
            sum.laggyS += r.laggyS;
            sum.samples += r.samples;
        }
        sum.changes = Math.round(sum.changes / (float) runs);
        sum.outageS = Math.round(sum.outageS / (float) runs);
        return sum;
    }
}

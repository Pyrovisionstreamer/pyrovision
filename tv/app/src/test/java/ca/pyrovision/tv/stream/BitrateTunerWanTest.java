package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.Random;
import java.util.function.IntToDoubleFunction;

public class BitrateTunerWanTest {
    static final int MAX_KBPS = 50000;

    static final class Path {
        final String name;
        final double baseMs, jitterMs;
        final IntToDoubleFunction capacityMbps;
        final int spikeEveryS;
        final double spikeMs;
        final double bufferMs = 200;
        final boolean totals;

        Path(String name, double baseMs, double jitterMs, IntToDoubleFunction capacityMbps, int spikeEveryS,
             double spikeMs, boolean totals) {
            this.name = name;
            this.baseMs = baseMs;
            this.jitterMs = jitterMs;
            this.capacityMbps = capacityMbps;
            this.spikeEveryS = spikeEveryS;
            this.spikeMs = spikeMs;
            this.totals = totals;
        }
    }

    static final class Run {
        final int[] askKbps;
        final double[] rttMs, lossPct;
        int changes;

        Run(int seconds) {
            askKbps = new int[seconds];
            rttMs = new double[seconds];
            lossPct = new double[seconds];
        }

        double meanAskMbps(int from, int to) {
            double sum = 0;
            for (int s = from; s < to; s++) sum += askKbps[s];
            return sum / (to - from) / 1000;
        }

        int minAskKbps(int from, int to) {
            int min = Integer.MAX_VALUE;
            for (int s = from; s < to; s++) min = Math.min(min, askKbps[s]);
            return min;
        }

        int firstAtOrBelow(int kbps, int from) {
            for (int s = from; s < askKbps.length; s++) if (askKbps[s] <= kbps) return s;
            return -1;
        }

        int congestedSeconds(Path p, int from, int to) {
            int n = 0;
            for (int s = from; s < to; s++) if (rttMs[s] >= p.baseMs + p.jitterMs + 20 || lossPct[s] > 0) n++;
            return n;
        }
    }

    static Run run(Path p, boolean remote, int startKbps, int seconds, long seed) {
        Random rng = new Random(seed);
        BitrateTuner t = new BitrateTuner(BitrateTuner.Profile.HEVC, startKbps, 0, 0, MAX_KBPS, true, remote, 0);
        t.streamStarted(0);
        Run r = new Run(seconds);
        int ask = startKbps;
        int lastChange = -100;
        double queueMbit = 0, prevRtt = p.baseMs;
        for (int s = 0; s < seconds; s++) {
            double cap = p.capacityMbps.applyAsDouble(s);
            double rate = ask / 1000.0;
            queueMbit = Math.max(0, queueMbit + rate - cap);
            double maxQueue = cap * p.bufferMs / 1000;
            double loss = 0;
            if (queueMbit > maxQueue) {
                loss = 100 * (queueMbit - maxQueue) / rate;
                queueMbit = maxQueue;
            }
            boolean spike = p.spikeEveryS > 0 && rng.nextInt(p.spikeEveryS) == 0;
            double rtt = Math.round(p.baseMs + (rng.nextDouble() * 2 - 1) * p.jitterMs + queueMbit / cap * 1000
                    + (spike ? p.spikeMs : 0) + (s - lastChange == 1 ? 3 : 0));
            double var = Math.round(1 + Math.abs(rtt - prevRtt) / 2 + (spike ? 6 : 0));
            prevRtt = rtt;
            r.askKbps[s] = ask;
            r.rttMs[s] = rtt;
            r.lossPct[s] = loss;
            long now = s * 1000L;
            BitrateTuner.Decision d = t.onSample(now, new BitrateTuner.Sample(rtt, var, Math.round(loss * 10) / 10.0,
                    Double.NaN, Double.NaN, Double.NaN, p.totals ? rtt + 10 : Double.NaN));
            if (d.action != BitrateTuner.Action.NONE && d.askKbps != ask) {
                t.changeApplied(now);
                ask = d.askKbps;
                r.changes++;
                lastChange = s;
            }
        }
        return r;
    }

    static final Path STEADY = new Path("35 ms +-3", 35, 3, s -> 80, 90, 20, true);
    static final Path STEADY_NO_TOTALS = new Path("35 ms +-3, no totals", 35, 3, s -> 80, 90, 20, false);
    static final Path STEPS = new Path("60 ms, 30/12/30 Mbps", 60, 3,
            s -> s >= 600 && s < 900 ? 12 : 30, 120, 15, true);

    static final int HOUR = 3600;
    static final int SEEDS = 10;

    private static String row(Path p, boolean remote, Run r) {
        return String.format("%-22s %-6s %8.1f %8.1f %8d %8d%n", p.name, remote ? "remote" : "lan",
                r.meanAskMbps(0, r.askKbps.length), r.minAskKbps(30, r.askKbps.length) / 1000.0, r.changes,
                r.congestedSeconds(p, 0, r.askKbps.length));
    }

    @Test
    public void table() {
        StringBuilder sb = new StringBuilder("\nWAN replay (synthetic, closed loop), seed 1, start 40 Mbps, max 50\n");
        sb.append(String.format("%-22s %-6s %8s %8s %8s %8s%n", "path", "tuner", "ask Mbps", "min Mbps",
                "changes", "queued s"));
        for (Path p : new Path[]{STEADY, STEADY_NO_TOTALS, STEPS}) {
            for (boolean remote : new boolean[]{false, true}) {
                int seconds = p == STEPS ? 2400 : HOUR;
                sb.append(row(p, remote, run(p, remote, 40000, seconds, 1)));
            }
        }
        System.out.println(sb);
    }

    @Test
    public void aSteadyPathNeverCollapses() {
        for (Path p : new Path[]{STEADY, STEADY_NO_TOTALS}) {
            for (long seed = 1; seed <= SEEDS; seed++) {
                Run r = run(p, true, 40000, HOUR, seed);
                String where = p.name + " seed " + seed;
                assertTrue(where + ": min " + r.minAskKbps(0, HOUR), r.minAskKbps(0, HOUR) >= 32000);
                assertTrue(where + ": mean " + r.meanAskMbps(0, HOUR), r.meanAskMbps(0, HOUR) >= 40);
                assertTrue(where + ": changes " + r.changes, r.changes <= 20);
            }
        }
    }

    @Test
    public void aLanTunerOnTheSamePathFallsToTheFloor() {
        Run r = run(STEADY, false, 40000, 300, 1);
        int floorAt = r.firstAtOrBelow(10000, 0);
        assertTrue("reached the floor at " + floorAt, floorAt > 0 && floorAt <= 120);
        assertEquals(10000, r.askKbps[299]);
    }

    @Test
    public void realCongestionStillStepsDownAndItRecovers() {
        for (long seed = 1; seed <= SEEDS; seed++) {
            Run r = run(STEPS, true, 40000, 2400, seed);
            String where = "seed " + seed;
            double before = r.meanAskMbps(300, 600);
            assertTrue(where + ": before " + before, before >= 21 && before <= 30.5);
            int under = r.firstAtOrBelow(12000, 600);
            assertTrue(where + ": under 12 Mbps at " + under, under >= 600 && under <= 645);
            int queued = r.congestedSeconds(STEPS, 645, 900);
            assertTrue(where + ": queued " + queued + " s of 255", queued <= 30);
            int congested = r.askKbps[899];
            assertTrue(where + ": at 15:00 " + congested, congested <= 12000);
            assertTrue(where + ": at 40:00 " + r.askKbps[2399], r.askKbps[2399] >= 16000);
            assertTrue(where + ": after " + r.meanAskMbps(2100, 2400), r.meanAskMbps(2100, 2400) >= 15);
        }
    }
}

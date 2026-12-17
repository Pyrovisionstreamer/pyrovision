package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.BeforeClass;
import org.junit.Test;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

public class BitrateTunerReplayTest {
    private static SweepTraces traces;

    @BeforeClass
    public static void load() throws Exception {
        traces = SweepTraces.load();
    }

    @Test
    public void sweepEncoderRatesMatchTheUnitConversion() {
        for (int mbps : SweepTraces.LEVELS_MBPS) {
            BitrateUnits u = BitrateUnits.forSession(false, mbps * 1000, 2);
            int enc = traces.levels.get(mbps).get(0).encKbps;
            assertEquals("ask " + mbps, enc, u.encoderKbps(mbps * 1000));
            assertEquals("ask " + mbps, mbps * 1000, u.askForEncoder(enc));
        }
    }

    private static Map<Integer, Integer> rampFirstDown() {
        Map<Integer, Integer> first = new LinkedHashMap<>();
        BitrateTuner t = new BitrateTuner(BitrateTuner.Profile.HEVC, 20000, 0, 0, 150000, false, 0);
        t.streamStarted(0);
        long now = 0;
        for (int mbps : SweepTraces.LEVELS_MBPS) {
            first.put(mbps, -1);
            t.changeFailed(mbps * 1000, now);
            t.changeApplied(now);
            int i = 0;
            for (SweepTraces.Row r : traces.levels.get(mbps)) {
                now += 1000;
                i++;
                BitrateTuner.Decision d = t.onSample(now, new BitrateTuner.Sample(r.rtt, r.var, r.drop));
                if (d.action == BitrateTuner.Action.DOWN && first.get(mbps) < 0) first.put(mbps, i);
            }
        }
        return first;
    }

    @Test
    public void rampReplayHoldsUpTo40AndStepsDownFrom60() {
        Map<Integer, Integer> first = rampFirstDown();
        System.out.println("E11 ramp replay, first step down (s into level): " + first);
        for (int mbps : new int[]{20, 30, 40}) {
            assertEquals("no step at " + mbps + " Mbps", -1, (int) first.get(mbps));
        }
        for (int mbps : new int[]{60, 80, 100}) {
            int s = first.get(mbps);
            assertTrue("steps down at " + mbps + " Mbps within 8 s, got " + s, s > 0 && s <= 8);
        }
    }

    @Test
    public void todaysRulesOnTheRampMatchThePlan() {
        AutoBitrate a = new AutoBitrate(20000, 0);
        long now = 0;
        List<String> fired = new ArrayList<>();
        for (int mbps : SweepTraces.LEVELS_MBPS) {
            for (SweepTraces.Row r : traces.levels.get(mbps)) {
                now += 1000;
                if (a.onSample(now, r.rtt, r.var, r.drop) > 0) fired.add(mbps + "@" + now / 1000);
            }
        }
        System.out.println("Today's AutoBitrate on the ramp fires at: " + fired);
        for (String f : fired) assertTrue(f, Integer.parseInt(f.split("@")[0]) >= 50);
    }

    private static final int RUNS = 20;

    private static TunerSim.Result sim(TunerSim.Net net, TunerSim.Kind kind) {
        return TunerSim.average(traces, net, kind, RUNS, AutoBitrate.WIFI_START_KBPS);
    }

    @Test
    public void closedLoopTable() {
        StringBuilder sb = new StringBuilder("\nTuner replay, " + RUNS + " seeded hours per cell, start 40 Mbps\n");
        sb.append(String.format("%-9s %-16s %9s %9s %9s %9s %8s%n",
                "network", "tuner", "ask Mbps", "enc Mbps", "changes/h", "outage s", "rtt>=10"));
        for (TunerSim.Net net : TunerSim.Net.values()) {
            for (TunerSim.Kind kind : TunerSim.Kind.values()) {
                TunerSim.Result r = sim(net, kind);
                sb.append(String.format("%-9s %-16s %9.1f %9.1f %9d %9d %7.1f%%%n", net, kind,
                        r.meanAskMbps, r.meanEncMbps, r.changes, r.outageS, r.laggyPct()));
            }
            TunerSim.Result l = TunerSim.average(traces, net, TunerSim.Kind.NEW_LIVE, RUNS,
                    AutoBitrate.WIFI_START_KBPS, true);
            sb.append(String.format("%-9s %-16s %9.1f %9.1f %9d %9d %7.1f%%%n", net, "NEW_LIVE_2ND_HOUR",
                    l.meanAskMbps, l.meanEncMbps, l.changes, l.outageS, l.laggyPct()));
        }
        System.out.println(sb);
    }

    @Test
    public void liveTunerHasNoOutagesAndFewChanges() {
        for (TunerSim.Net net : TunerSim.Net.values()) {
            TunerSim.Result r = sim(net, TunerSim.Kind.NEW_LIVE);
            assertEquals(net + " outage", 0, r.outageS);
            assertTrue(net + " changes/h " + r.changes, r.changes <= (net == TunerSim.Net.GOOD ? 20 : 30));
            assertTrue(net + " never below the floor", r.meanAskMbps >= 10);
        }
    }

    @Test
    public void liveTunerCarriesAtLeastTodaysBitrate() {
        for (TunerSim.Net net : TunerSim.Net.values()) {
            TunerSim.Result now = sim(net, TunerSim.Kind.TODAY_RECONNECT);
            TunerSim.Result live = sim(net, TunerSim.Kind.NEW_LIVE);
            assertTrue(net + ": live " + live.meanAskMbps + " vs today " + now.meanAskMbps,
                    live.meanAskMbps >= now.meanAskMbps - 0.5);
        }
    }

    @Test
    public void fallbackWithoutProbesIsNoWorseThanToday() {
        for (TunerSim.Net net : TunerSim.Net.values()) {
            TunerSim.Result now = sim(net, TunerSim.Kind.TODAY_RECONNECT);
            TunerSim.Result fb = sim(net, TunerSim.Kind.NEW_RECONNECT);
            assertTrue(net + ": fallback " + fb.meanAskMbps + " vs today " + now.meanAskMbps,
                    fb.meanAskMbps >= now.meanAskMbps - 1.0);
        }
    }

    @Test
    public void aLearnedStartHelpsTheSecondHourOnASlowerLink() {
        TunerSim.Result first = sim(TunerSim.Net.TYPICAL, TunerSim.Kind.NEW_LIVE);
        TunerSim.Result second = TunerSim.average(traces, TunerSim.Net.TYPICAL, TunerSim.Kind.NEW_LIVE, RUNS,
                AutoBitrate.WIFI_START_KBPS, true);
        assertTrue("second hour laggy " + second.laggyPct() + "% vs first " + first.laggyPct() + "%",
                second.laggyPct() <= first.laggyPct());
    }

    @Test
    public void liveTunerRecoversOnAVariableLink() {
        TunerSim.Result now = sim(TunerSim.Net.VARIABLE, TunerSim.Kind.TODAY_RECONNECT);
        TunerSim.Result live = sim(TunerSim.Net.VARIABLE, TunerSim.Kind.NEW_LIVE);
        assertTrue("variable: live " + live.meanAskMbps + " vs today " + now.meanAskMbps,
                live.meanAskMbps > now.meanAskMbps);
    }

    @Test
    public void liveTunerIsNoLaggierThanToday() {
        for (TunerSim.Net net : TunerSim.Net.values()) {
            TunerSim.Result now = sim(net, TunerSim.Kind.TODAY_RECONNECT);
            TunerSim.Result live = sim(net, TunerSim.Kind.NEW_LIVE);
            assertTrue(net + ": laggy " + live.laggyPct() + "% vs today " + now.laggyPct() + "%",
                    live.laggyPct() <= now.laggyPct() + 2.0);
        }
    }
}

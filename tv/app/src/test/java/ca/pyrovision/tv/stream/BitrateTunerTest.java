package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.stream.BitrateTuner.Action;
import ca.pyrovision.tv.stream.BitrateTuner.Decision;
import ca.pyrovision.tv.stream.BitrateTuner.Profile;
import ca.pyrovision.tv.stream.BitrateTuner.Sample;

public class BitrateTunerTest {
    private static final Sample GOOD = new Sample(2, 1, 0);
    private static final Sample HIGH_RTT = new Sample(9, 3, 0);
    private static final Sample LOSS = new Sample(2, 1, 5);

    private long now;
    private BitrateTuner t;

    private BitrateTuner tuner(int start, int ceiling, long wait, boolean probing) {
        now = 0;
        t = new BitrateTuner(Profile.HEVC, start, ceiling, wait, 150000, probing, 0);
        t.streamStarted(0);
        return t;
    }

    private Decision feed(Sample s, int n) {
        for (int i = 0; i < n; i++) {
            now += 1000;
            Decision d = t.onSample(now, s);
            if (d.action != Action.NONE) {
                t.changeApplied(now);
                return d;
            }
        }
        return Decision.NONE;
    }

    private void settle() {
        feed(GOOD, 10);
        assertEquals(2.0, t.baselineMs(), 0.001);
    }

    @Test
    public void warmUpSamplesAreIgnored() {
        tuner(40000, 0, 0, true);
        assertEquals(Action.NONE, feed(HIGH_RTT, 4).action);
    }

    @Test
    public void threeBadOfFourStepDownByAFifth() {
        tuner(40000, 0, 0, true);
        settle();
        Decision d = feed(HIGH_RTT, 3);
        assertEquals(Action.DOWN, d.action);
        assertEquals(32000, d.askKbps);
        assertEquals(32000, t.currentKbps());
    }

    @Test
    public void aRiseUnderTheLatencyBudgetIsNotBad() {
        tuner(40000, 0, 0, true);
        settle();
        Sample under = new Sample(7, 2, 0, Double.NaN, Double.NaN, Double.NaN, 11);
        Decision d = feed(under, 20);
        assertTrue(d.toString(), d.action == Action.NONE || d.action == Action.PROBE);
        assertTrue(t.currentKbps() >= 40000);
    }

    @Test
    public void aRiseOverTheLatencyBudgetStillSteps() {
        tuner(40000, 0, 0, true);
        settle();
        Sample over = new Sample(9, 3, 0, Double.NaN, Double.NaN, Double.NaN, 17);
        assertEquals(Action.DOWN, feed(over, 3).action);
    }

    @Test
    public void aLargeRiseStepsEvenUnderTheBudget() {
        tuner(40000, 0, 0, true);
        settle();
        Sample queue = new Sample(13, 3, 0, Double.NaN, Double.NaN, Double.NaN, 14);
        assertEquals(Action.DOWN, feed(queue, 3).action);
    }

    @Test
    public void lossStepsEvenUnderTheBudget() {
        tuner(40000, 0, 0, true);
        settle();
        feed(GOOD, 10);
        Sample lossy = new Sample(2, 1, 5, Double.NaN, Double.NaN, Double.NaN, 8);
        assertEquals(Action.DOWN, feed(lossy, 4).action);
    }

    private static Sample withTotal(double totalMs) {
        return new Sample(2, 1, 0, Double.NaN, Double.NaN, Double.NaN, totalMs);
    }

    @Test
    public void plentyOfHeadroomProbesSoonerAndBigger() {
        tuner(40000, 0, 0, true);
        settle();
        Decision d = feed(withTotal(9), 40);
        assertEquals(Action.PROBE, d.action);
        assertEquals(46000, d.askKbps);
        assertTrue("probed after " + now + " ms", now <= 45_000);
    }

    @Test
    public void someHeadroomProbesSoonerByTheUsualStep() {
        tuner(40000, 0, 0, true);
        settle();
        Decision d = feed(withTotal(11.5), 40);
        assertEquals(Action.PROBE, d.action);
        assertEquals(44000, d.askKbps);
    }

    @Test
    public void littleHeadroomKeepsTheNormalWait() {
        tuner(40000, 0, 0, true);
        settle();
        assertEquals(Action.NONE, feed(withTotal(13), 100).action);
        assertEquals(Action.PROBE, feed(withTotal(13), 40).action);
    }

    @Test
    public void unknownTotalsKeepTheOldTiming() {
        tuner(40000, 0, 0, true);
        settle();
        assertEquals(Action.NONE, feed(GOOD, 100).action);
        assertTrue(Double.isNaN(t.headroomMs()));
    }

    @Test
    public void aFastSetupKeepsThe15MsCap() {
        tuner(40000, 0, 0, true);
        feed(withTotal(9), 10);
        assertEquals(9.0, t.restingTotalMs(), 0.001);
        assertEquals(15.0, t.latencyTargetMs(), 0.001);
    }

    @Test
    public void aSlowSetupGetsItsRestingTotalPlus10() {
        tuner(40000, 0, 0, true);
        feed(withTotal(18), 10);
        assertEquals(28.0, t.latencyTargetMs(), 0.001);
        Decision d = feed(new Sample(7, 2, 0, Double.NaN, Double.NaN, Double.NaN, 23), 20);
        assertTrue(d.toString(), d.action != Action.DOWN);
    }

    @Test
    public void aSlowSetupStillStepsOverItsBudget() {
        tuner(40000, 0, 0, true);
        feed(withTotal(18), 10);
        assertEquals(Action.DOWN, feed(new Sample(8, 3, 0, Double.NaN, Double.NaN, Double.NaN, 29), 3).action);
    }

    @Test
    public void oneSpikeIsNotAStep() {
        tuner(40000, 0, 0, true);
        settle();
        for (int i = 0; i < 10; i++) {
            assertEquals(Action.NONE, feed(HIGH_RTT, 1).action);
            assertEquals(Action.NONE, feed(GOOD, 2).action);
        }
    }

    @Test
    public void sustainedLossAloneSteps() {
        tuner(40000, 0, 0, true);
        settle();
        feed(GOOD, 10);
        assertEquals(Action.NONE, feed(LOSS, 3).action);
        assertEquals(Action.DOWN, feed(LOSS, 1).action);
    }

    @Test
    public void startUpDropsOnACleanNetworkDoNotStep() {
        tuner(40000, 0, 0, true);
        Sample clean = new Sample(3, 0, 0);
        Sample startup = new Sample(3, 0, 9.6);
        feed(clean, 5);
        for (int i = 0; i < 8; i++) assertEquals(Action.NONE, feed(startup, 1).action);
        assertEquals(Action.NONE, feed(clean, 100).action);
        assertEquals(40000, t.currentKbps());
        AutoBitrate today = new AutoBitrate(40000, 0);
        int stepped = 0;
        long ms = 0;
        for (int i = 0; i < 5; i++) stepped += today.onSample(ms += 1000, 3, 0, 0);
        for (int i = 0; i < 8; i++) stepped += today.onSample(ms += 1000, 3, 0, 9.6);
        assertEquals(30000, stepped);
    }

    @Test
    public void lossAfterAChangeIsTheIdrNotTheNetwork() {
        tuner(40000, 0, 0, true);
        settle();
        feed(GOOD, 10);
        assertEquals(Action.DOWN, feed(HIGH_RTT, 3).action);
        feed(GOOD, 5);
        assertEquals(Action.NONE, feed(new Sample(2, 1, 4), 3).action);
        assertEquals(Action.NONE, feed(GOOD, 20).action);
    }

    @Test
    public void isolatedLossySecondsNeverStep() {
        tuner(40000, 0, 0, true);
        settle();
        feed(GOOD, 10);
        for (int i = 0; i < 20; i++) {
            assertEquals(Action.NONE, feed(LOSS, 1).action);
            assertEquals(Action.NONE, feed(GOOD, 1).action);
        }
    }

    @Test
    public void varianceCountsOnlyWithSomeRttRise() {
        tuner(40000, 0, 0, true);
        settle();
        assertEquals(Action.NONE, feed(new Sample(3, 8, 0), 6).action);
        assertEquals(Action.DOWN, feed(new Sample(4, 8, 0), 3).action);
    }

    @Test
    public void holdOffAfterAStepThenStepsAgainButNeverBelowTheFloor() {
        tuner(13000, 0, 0, true);
        settle();
        assertEquals(10500, feed(HIGH_RTT, 3).askKbps);
        assertEquals(Action.NONE, feed(HIGH_RTT, 5).action);
        assertEquals(10000, feed(HIGH_RTT, 3).askKbps);
        Decision d = feed(HIGH_RTT, 30);
        assertEquals(Action.MODE_DOWN, d.action);
        assertEquals(10000, d.askKbps);
        assertEquals(10000, t.currentKbps());
    }

    @Test
    public void probesAboveTheStartOnlyAfterTwoCleanMinutes() {
        tuner(40000, 0, 0, true);
        settle();
        assertEquals(Action.NONE, feed(GOOD, 100).action);
        Decision d = feed(GOOD, 30);
        assertEquals(Action.PROBE, d.action);
        assertEquals(44000, d.askKbps);
        assertTrue(t.probeActive());
    }

    @Test
    public void aFailedProbeAboveTheCeilingRevertsAtOnceAndDoublesTheWait() {
        tuner(40000, 0, 0, true);
        settle();
        assertEquals(Action.PROBE, feed(GOOD, 130).action);
        assertEquals(44000, t.currentKbps());
        feed(GOOD, 2);
        Decision d = feed(HIGH_RTT, 2);
        assertEquals(Action.REVERT, d.action);
        assertEquals(40000, d.askKbps);
        assertEquals(40000, t.ceilingKbps());
        assertEquals(240_000, t.probeWaitMs());
        assertEquals(Action.NONE, feed(GOOD, 200).action);
        assertEquals(Action.PROBE, feed(GOOD, 60).action);
    }

    @Test
    public void probeWaitDoublesToAtMostFifteenMinutes() {
        tuner(40000, 0, 0, true);
        settle();
        for (int i = 0; i < 3; i++) {
            Decision p = feed(GOOD, 1000);
            assertEquals(Action.PROBE, p.action);
            assertEquals("probe above ceiling", p.reason);
            feed(GOOD, 2);
            assertEquals(Action.REVERT, feed(HIGH_RTT, 2).action);
        }
        assertEquals(BitrateTuner.PROBE_WAIT_MAX_MS, t.probeWaitMs());
    }

    @Test
    public void aSurvivingProbeRaisesTheCeiling() {
        tuner(40000, 0, 0, true);
        settle();
        assertEquals(Action.PROBE, feed(GOOD, 130).action);
        feed(GOOD, 15);
        assertFalse(t.probeActive());
        assertEquals(44000, t.ceilingKbps());
        assertEquals(44000, t.currentKbps());
    }

    @Test
    public void recoversTowardsTheCeilingAfterHalfAMinute() {
        tuner(40000, 0, 0, true);
        settle();
        feed(HIGH_RTT, 3);
        feed(GOOD, 5);
        Decision d = feed(GOOD, 35);
        assertEquals(Action.PROBE, d.action);
        assertEquals(40000, d.askKbps);
    }

    @Test
    public void aStepSoonAfterARaiseAboveTheCeilingLowersItAgain() {
        tuner(40000, 0, 0, true);
        settle();
        feed(GOOD, 130);
        feed(GOOD, 15);
        assertEquals(44000, t.ceilingKbps());
        feed(GOOD, 60);
        assertEquals(Action.DOWN, feed(HIGH_RTT, 3).action);
        assertEquals(40000, t.ceilingKbps());
        assertEquals(240_000, t.probeWaitMs());
    }

    @Test
    public void ceilingRelaxesEveryTenCleanMinutes() {
        tuner(40000, 30000, 900_000, true);
        settle();
        feed(GOOD, 600);
        assertEquals(31500, t.ceilingKbps());
    }

    @Test
    public void withoutProbingItOnlyGoesDown() {
        tuner(40000, 0, 0, false);
        settle();
        assertEquals(Action.NONE, feed(GOOD, 3000).action);
        assertEquals(40000, t.currentKbps());
        assertEquals(Action.DOWN, feed(HIGH_RTT, 3).action);
        assertEquals(Action.NONE, feed(GOOD, 3000).action);
        assertEquals(32000, t.currentKbps());
    }

    @Test
    public void learnedStartIsNinetyPercentOfLastGood() {
        assertEquals(45000, BitrateTuner.startKbps(Profile.HEVC, 50000, 40000, 150000));
        assertEquals(40000, BitrateTuner.startKbps(Profile.HEVC, 0, 40000, 150000));
        assertEquals(30000, BitrateTuner.startKbps(Profile.HEVC, 50000, 40000, 30000));
        assertEquals(10000, BitrateTuner.startKbps(Profile.HEVC, 5000, 40000, 150000));
        assertEquals(80000, BitrateTuner.startKbps(Profile.PYROWAVE, 50000, 100000, 300000));
    }

    @Test
    public void pyroWaveSizesLearnApartWithTheirOwnFloor() {
        ca.pyrovision.tv.pyrowave.PyroModes.Tier p1080 = ca.pyrovision.tv.pyrowave.PyroModes.Tier.P1080;
        ca.pyrovision.tv.pyrowave.PyroModes.Tier p2160 = ca.pyrovision.tv.pyrowave.PyroModes.Tier.P2160;
        assertTrue(Profile.pyrowave(p1080, 80000) == Profile.PYROWAVE);
        assertTrue(Profile.pyrowave(null, 80000) == Profile.PYROWAVE);
        Profile k4 = Profile.pyrowave(p2160, 320000);
        assertEquals("pyrowave@4k", k4.codec);
        assertEquals(320000, k4.floorKbps);
        assertEquals(0.85, k4.downFactor, 1e-9);
        assertTrue(k4.pyrowaveDetectors);
        assertEquals(320000, BitrateTuner.startKbps(k4, 100000, 400000, 500000));
        assertEquals(400000, BitrateTuner.startKbps(k4, 0, 400000, 500000));
        TunerMemory m = new TunerMemory(new ca.pyrovision.tv.settings.MapPrefs());
        m.put("eth", "pyrowave", new TunerMemory.Entry(150000, 160000, 120000));
        assertEquals(0, m.get("eth", k4.codec).ceilingKbps);
        BitrateTuner t = new BitrateTuner(k4, 320000, 0, 0, 500000, true, 0);
        t.streamStarted(0);
        Decision last = Decision.NONE;
        for (long s = 1; s <= 60 && last.action != Action.FALLBACK; s++) {
            last = t.onSample(s * 1000, new Sample(3, 0, 0, 60, 40, 0));
        }
        assertEquals(Action.FALLBACK, last.action);
    }

    @Test
    public void lastGoodIsTheAskAfterAMinuteClean() {
        tuner(30000, 30000, 900_000, true);
        settle();
        assertEquals(0, t.lastGoodKbps());
        feed(GOOD, 60);
        assertEquals(30000, t.lastGoodKbps());
    }

    @Test
    public void aBadStartIsJudgedAgainstTheNominalBaseline() {
        tuner(80000, 0, 0, true);
        feed(HIGH_RTT, 5);
        assertEquals(Action.DOWN, feed(HIGH_RTT, 3).action);
    }

    @Test
    public void networkChangeRelearnsTheBaseline() {
        tuner(40000, 0, 0, true);
        settle();
        t.resetBaseline(now);
        feed(GOOD, 1);
        assertTrue(Double.isNaN(t.baselineMs()));
        feed(new Sample(5, 1, 0), 5);
        assertEquals(5.0, t.baselineMs(), 0.001);
        assertEquals(Action.NONE, feed(new Sample(7, 1, 0), 10).action);
    }

    @Test
    public void engineLimitCapsProbesAndCurrent() {
        tuner(40000, 0, 0, true);
        settle();
        assertEquals(Action.PROBE, feed(GOOD, 130).action);
        t.engineLimit(44000, 42000, now);
        assertEquals(42000, t.currentKbps());
        assertEquals(42000, t.maxKbps());
        assertFalse(t.probeActive());
    }

    @Test
    public void aPacingRejectOfAProbeStaysWhereItWas() {
        tuner(40000, 0, 0, true);
        settle();
        assertEquals(Action.PROBE, feed(GOOD, 130).action);
        t.engineLimit(44000, 0, now);
        assertEquals(40000, t.currentKbps());
        assertEquals(43500, t.maxKbps());
    }

    @Test
    public void pyrowaveDetectsDroppedFramesAndStepsByFifteenPercent() {
        now = 0;
        t = new BitrateTuner(Profile.PYROWAVE, 200000, 0, 0, 400000, true, 0);
        t.streamStarted(0);
        feed(new Sample(2, 1, 0, 60, 60, 0), 10);
        Decision d = feed(new Sample(2, 1, 0, 60, 50, 0), 3);
        assertEquals(Action.DOWN, d.action);
        assertEquals(170000, d.askKbps);
        feed(GOOD, 5);
        assertEquals(Action.DOWN, feed(new Sample(2, 1, 0, 60, 60, 5), 3).action);
    }

    @Test
    public void hevcIgnoresFpsRatios() {
        tuner(40000, 0, 0, true);
        settle();
        assertEquals(Action.NONE, feed(new Sample(2, 1, 0, 60, 30, 10), 10).action);
    }
}

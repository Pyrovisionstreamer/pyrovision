package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class BitrateTunerPacedLinkTest {
    private static final BitrateTuner.Profile HEVC = BitrateTuner.Profile.HEVC;

    private static BitrateTuner tuner(int startKbps) {
        BitrateTuner t = new BitrateTuner(HEVC, startKbps, 0, 0, SessionSettings.MAX_ASK_KBPS, true, false, 0);
        t.pacedLink(true);
        t.streamStarted(0);
        return t;
    }

    private static BitrateTuner.Sample sample(double lossPct, double totalMs) {
        return new BitrateTuner.Sample(2, 0, lossPct, 60, 60, Double.NaN, totalMs);
    }

    private static BitrateTuner.Decision feed(BitrateTuner t, int fromS, int toS, double lossPct, double totalMs) {
        for (int s = fromS; s < toS; s++) {
            BitrateTuner.Decision d = t.onSample(s * 1000L, sample(lossPct, totalMs));
            if (d.action != BitrateTuner.Action.NONE) {
                t.changeApplied(s * 1000L);
                return d;
            }
        }
        return BitrateTuner.Decision.NONE;
    }

    @Test
    public void aGrowingSendQueueStepsDownWithAFlatRoundTrip() {
        BitrateTuner t = tuner(150000);
        assertEquals(BitrateTuner.Action.NONE, feed(t, 0, 30, 0, 8).action);
        assertEquals(8.0, t.restingTotalMs(), 0.01);
        BitrateTuner.Decision d = feed(t, 30, 40, 0, 30);
        assertEquals(BitrateTuner.Action.DOWN, d.action);
        assertEquals(120000, d.askKbps);
    }

    @Test
    public void theQueueRuleNeedsAPacedLink() {
        BitrateTuner t = new BitrateTuner(HEVC, 150000, 0, 0, SessionSettings.MAX_ASK_KBPS, true, false, 0);
        t.streamStarted(0);
        feed(t, 0, 30, 0, 8);
        BitrateTuner.Decision d = feed(t, 30, 40, 0, 30);
        assertTrue(d.toString(), d.action != BitrateTuner.Action.DOWN);
    }

    @Test
    public void aLossThatLeftTheWindowDoesNotDeepenALaterStep() {
        BitrateTuner t = new BitrateTuner(HEVC, 150000, 0, 0, SessionSettings.MAX_ASK_KBPS, false, false, 0);
        t.pacedLink(true);
        t.streamStarted(0);
        feed(t, 0, 30, 0, 8);
        assertEquals(BitrateTuner.Action.NONE, feed(t, 30, 32, 20, 8).action);
        assertEquals(BitrateTuner.Action.NONE, feed(t, 32, 36, 0, 8).action);
        BitrateTuner.Decision d = feed(t, 36, 46, 0, 30);
        assertEquals(BitrateTuner.Action.DOWN, d.action);
        assertEquals(120000, d.askKbps);
    }

    @Test
    public void aTotalUnderTheBudgetIsNotAQueue() {
        BitrateTuner t = tuner(40000);
        feed(t, 0, 30, 0, 8);
        BitrateTuner.Decision d = feed(t, 30, 60, 0, 14);
        assertTrue(d.toString(), d.action != BitrateTuner.Action.DOWN);
    }

    @Test
    public void theFirstLossStepOfAnEpisodeGoesToSeventyPercent() {
        BitrateTuner t = tuner(150000);
        feed(t, 0, 30, 0, 8);
        BitrateTuner.Decision d = feed(t, 30, 40, 20, 8);
        assertEquals(BitrateTuner.Action.DOWN, d.action);
        assertEquals(105000, d.askKbps);
        assertTrue(d.reason, d.reason.contains("loss"));
        d = feed(t, 40, 60, 20, 8);
        assertEquals(BitrateTuner.Action.DOWN, d.action);
        assertEquals(84000, d.askKbps);
    }

    @Test
    public void aLaterEpisodeStepsDeeplyAgain() {
        BitrateTuner t = new BitrateTuner(HEVC, 150000, 0, 0, SessionSettings.MAX_ASK_KBPS, false, false, 0);
        t.pacedLink(true);
        t.streamStarted(0);
        feed(t, 0, 30, 0, 8);
        assertEquals(105000, feed(t, 30, 40, 20, 8).askKbps);
        BitrateTuner.Decision calm = feed(t, 40, 100, 0, 8);
        assertEquals(BitrateTuner.Action.NONE, calm.action);
        BitrateTuner.Decision d = feed(t, 100, 120, 20, 8);
        assertEquals(BitrateTuner.Action.DOWN, d.action);
        assertEquals(73500, d.askKbps);
    }

    @Test
    public void framesTheEngineSkippedCountAsLoss() {
        long[] counters = new long[PacketLoss.COUNT];
        PacketLoss loss = new PacketLoss();
        loss.update(counters);
        counters[PacketLoss.RECEIVED] = 3000;
        counters[PacketLoss.FRAMES_UNSEEN] = 12;
        PacketLoss.Window w = loss.update(counters);
        double pct = w.lossPercent(48);
        assertEquals(20.0, pct, 0.01);
        assertTrue(pct >= BitrateTuner.LOSS_BAD_PCT);
    }
}

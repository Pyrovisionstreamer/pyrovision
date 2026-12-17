package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.stream.BitrateTuner.Action;
import ca.pyrovision.tv.stream.BitrateTuner.Decision;
import ca.pyrovision.tv.stream.BitrateTuner.Profile;
import ca.pyrovision.tv.stream.BitrateTuner.Sample;

public class BitrateTunerBudgetTest {
    private long now;
    private BitrateTuner t;

    private void tuner(int start) {
        now = 0;
        t = new BitrateTuner(Profile.HEVC, start, 0, 0, 150000, true, 0);
        t.streamStarted(0);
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

    private static Sample total(double rtt, double totalMs) {
        return new Sample(rtt, 1, 0, Double.NaN, Double.NaN, Double.NaN, totalMs);
    }

    @Test
    public void aProbeThatOnlySlowsTheDecoderOverTheTargetFails() {
        tuner(40000);
        assertEquals(Action.PROBE, feed(total(2, 9), 40).action);
        assertEquals(46000, t.currentKbps());
        Decision d = feed(total(2, 16), 6);
        assertEquals(Action.REVERT, d.action);
        assertEquals(40000, d.askKbps);
        assertEquals(40000, t.ceilingKbps());
    }

    @Test
    public void aProbeInsideTheTargetSurvives() {
        tuner(40000);
        assertEquals(Action.PROBE, feed(total(2, 9), 40).action);
        assertEquals(Action.NONE, feed(total(2, 14), 15).action);
        assertFalse(t.probeActive());
        assertEquals(46000, t.ceilingKbps());
    }

    @Test
    public void overTheTargetWithoutAProbeIsNotBadByItself() {
        tuner(40000);
        feed(total(2, 9), 10);
        Decision d = feed(total(2, 16), 30);
        assertTrue(d.toString(), d.action != Action.DOWN);
    }

    @Test
    public void aNetworkChangeForgetsTheHeadroom() {
        tuner(40000);
        feed(total(2, 9), 20);
        assertEquals(6.0, t.headroomMs(), 0.001);
        t.resetBaseline(now);
        assertTrue(Double.isNaN(t.headroomMs()));
    }

    @Test
    public void totalsFromBeforeAQuietStretchExpire() {
        tuner(40000);
        feed(total(2, 9), 20);
        assertEquals(6.0, t.headroomMs(), 0.001);
        assertEquals(Action.NONE, feed(new Sample(2, 1, 0), 20).action);
        assertTrue(Double.isNaN(t.headroomMs()));
        Decision d = feed(total(2, 9), 9);
        assertEquals(Action.NONE, d.action);
        assertTrue(Double.isNaN(t.headroomMs()));
    }

    @Test
    public void theTunerGetsNoTotalWithoutTheHostShare() {
        assertEquals(8.0, PerfStats.total(Double.NaN, 3, 5), 0.001);
        assertTrue(Double.isNaN(PerfStats.tunerTotal(Double.NaN, 3, 5)));
        assertEquals(12.0, PerfStats.tunerTotal(4, 3, 5), 0.001);
        assertTrue(Double.isNaN(PerfStats.tunerTotal(4, 3, Double.NaN)));
    }

    @Test
    public void aRiseWithAnUnknownHostStillSteps() {
        tuner(40000);
        feed(total(2, PerfStats.tunerTotal(Double.NaN, 2, 4)), 10);
        Sample rise = total(7, PerfStats.tunerTotal(Double.NaN, 7, 4));
        assertEquals(Action.DOWN, feed(rise, 3).action);

        tuner(40000);
        feed(total(2, PerfStats.total(Double.NaN, 2, 4)), 10);
        Decision d = feed(total(7, PerfStats.total(Double.NaN, 7, 4)), 3);
        assertTrue("the badge's total hid it: " + d, d.action != Action.DOWN);
    }
}

package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

public class AutoBitrateTest {
    private static final long T0 = 100_000;

    private static int feed(AutoBitrate ab, long[] clock, int seconds, double rtt, double var, double loss) {
        int last = 0;
        for (int i = 0; i < seconds; i++) {
            clock[0] += 1000;
            int r = ab.onSample(clock[0], rtt, var, loss);
            if (r != 0) last = r;
        }
        return last;
    }

    @Test
    public void startValue() {
        assertEquals(40000, AutoBitrate.startBitrateKbps(true, 0, 80000));
        assertEquals(40000, AutoBitrate.startBitrateKbps(true, 866, 80000));
        assertEquals(24000, AutoBitrate.startBitrateKbps(true, 72, 80000));
        assertEquals(10000, AutoBitrate.startBitrateKbps(true, 6, 80000));
        assertEquals(80000, AutoBitrate.startBitrateKbps(false, 0, 80000));
    }

    @Test
    public void stepsAreThreeQuartersInWholeMbpsDownToTheFloor() {
        assertEquals(30000, AutoBitrate.stepDown(40000));
        assertEquals(22000, AutoBitrate.stepDown(30000));
        assertEquals(16000, AutoBitrate.stepDown(22000));
        assertEquals(12000, AutoBitrate.stepDown(16000));
        assertEquals(10000, AutoBitrate.stepDown(12000));
        assertEquals(10000, AutoBitrate.stepDown(10000));
    }

    @Test
    public void calmLinkNeverChanges() {
        AutoBitrate ab = new AutoBitrate(40000, T0);
        long[] clock = {T0};
        assertEquals(0, feed(ab, clock, 600, 1.0, 0.5, 0));
        assertEquals(40000, ab.currentKbps());
        assertEquals(1.0, ab.baselineRttMs(), 1e-9);
    }

    @Test
    public void warmupIsIgnored() {
        AutoBitrate ab = new AutoBitrate(40000, T0);
        for (long t = 500; t < 5000; t += 1000) {
            assertEquals(0, ab.onSample(T0 + t, 50, 20, 10));
        }
        assertEquals(40000, ab.currentKbps());
    }

    @Test
    public void risingRttStepsDownOnce() {
        AutoBitrate ab = new AutoBitrate(40000, T0);
        long[] clock = {T0 + 4000};
        feed(ab, clock, 6, 1.5, 0.5, 0);
        assertEquals(0, feed(ab, clock, 3, 12, 5, 0));
        assertEquals(30000, feed(ab, clock, 1, 12, 5, 0));
        assertEquals(30000, ab.currentKbps());
    }

    @Test
    public void singleSpikesDoNotCount() {
        AutoBitrate ab = new AutoBitrate(40000, T0);
        long[] clock = {T0 + 4000};
        feed(ab, clock, 6, 1.5, 0.5, 0);
        for (int i = 0; i < 60; i++) {
            clock[0] += 1000;
            assertEquals(0, ab.onSample(clock[0], i % 3 == 0 ? 15 : 1.5, 0.5, 0));
        }
        assertEquals(40000, ab.currentKbps());
    }

    @Test
    public void varianceAloneOrLossAloneIsBad() {
        AutoBitrate a = new AutoBitrate(40000, T0);
        long[] c1 = {T0 + 4000};
        feed(a, c1, 6, 1.5, 0.5, 0);
        assertEquals(30000, feed(a, c1, 4, 2.0, 12.0, 0));

        AutoBitrate b = new AutoBitrate(40000, T0);
        long[] c2 = {T0 + 4000};
        feed(b, c2, 6, 1.5, 0.5, 0);
        assertEquals(30000, feed(b, c2, 4, 2.0, 0.5, 3.0));
    }

    @Test
    public void cooldownBetweenStepsAndNeverBelowFloor() {
        AutoBitrate ab = new AutoBitrate(16000, T0);
        long[] clock = {T0 + 4000};
        feed(ab, clock, 6, 1.5, 0.5, 0);
        assertEquals(12000, feed(ab, clock, 4, 20, 8, 0));
        assertEquals(0, feed(ab, clock, 29, 20, 8, 0));
        assertEquals(12000, ab.currentKbps());
        assertEquals(10000, feed(ab, clock, 10, 20, 8, 0));
        assertEquals(0, feed(ab, clock, 120, 20, 8, 0));
        assertEquals(AutoBitrate.FLOOR_KBPS, ab.currentKbps());
    }

    @Test
    public void neverRaisesEvenWhenTheLinkRecovers() {
        AutoBitrate ab = new AutoBitrate(40000, T0);
        long[] clock = {T0 + 4000};
        feed(ab, clock, 6, 1.5, 0.5, 0);
        assertEquals(30000, feed(ab, clock, 4, 12, 5, 0));
        assertEquals(0, feed(ab, clock, 600, 0.5, 0.1, 0));
        assertEquals(30000, ab.currentKbps());
        assertEquals(40000, ab.ceilingKbps());
    }

    @Test
    public void badFromTheStartStillStepsDown() {
        AutoBitrate ab = new AutoBitrate(40000, T0);
        long[] clock = {T0 + 4000};
        assertEquals(30000, feed(ab, clock, 4, 14, 6, 0));
    }

    @Test
    public void holdOffDelaysJudging() {
        AutoBitrate ab = new AutoBitrate(30000, T0);
        ab.holdOff(T0);
        long[] clock = {T0};
        assertEquals(0, feed(ab, clock, 29, 14, 6, 0));
        assertEquals(30000, ab.currentKbps());
        assertEquals(22000, feed(ab, clock, 6, 14, 6, 0));
    }

    @Test
    public void healthyFireTvLinkDoesNotStepDown() {
        AutoBitrate ab = new AutoBitrate(40000, T0);
        long connected = T0 + 6000;
        ab.streamStarted(connected);
        long[] clock = {connected};
        assertEquals(0, feed(ab, clock, 600, 3, 4, 0));
        assertEquals(40000, ab.currentKbps());
        assertEquals(3.0, ab.baselineRttMs(), 1e-9);
    }

    @Test
    public void warmupCountsFromTheConnection() {
        AutoBitrate ab = new AutoBitrate(40000, T0);
        long connected = T0 + 8000;
        ab.streamStarted(connected);
        long[] clock = {connected};
        assertEquals(0, feed(ab, clock, 4, 30, 15, 5));
        assertEquals(40000, ab.currentKbps());
        assertEquals(0, feed(ab, clock, 60, 3, 4, 0));
        assertEquals(40000, ab.currentKbps());
    }
}

package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class PacketLossTest {
    static long[] counters(long received, long lost, long recovered, long unrecovered, long unseen) {
        long[] c = new long[PacketLoss.COUNT];
        c[PacketLoss.RECEIVED] = received;
        c[PacketLoss.LOST] = lost;
        c[PacketLoss.RECOVERED] = recovered;
        c[PacketLoss.DATA_UNRECOVERED] = unrecovered;
        c[PacketLoss.FRAMES_UNSEEN] = unseen;
        return c;
    }

    @Test
    public void firstSnapshotIsEmptyThenDeltas() {
        PacketLoss p = new PacketLoss();
        PacketLoss.Window w = p.update(counters(1000, 10, 5, 0, 0));
        assertEquals(0, w.received);
        assertTrue(Double.isNaN(w.lossPercent(60)));
        w = p.update(counters(1990, 20, 9, 1, 0));
        assertEquals(990, w.received);
        assertEquals(10, w.lost);
        assertEquals(4, w.recovered);
        assertEquals(1, w.dataUnrecovered);
        assertEquals(1.0, w.lossPercent(60), 1e-9);
        assertEquals(0.4, w.recoveredPercent(), 1e-9);
    }

    @Test
    public void wrapsAt32Bits() {
        PacketLoss p = new PacketLoss();
        p.update(counters(0xffffff00L, 0xfffffff0L, 0, 0, 0));
        PacketLoss.Window w = p.update(counters(0x00000100L, 0x00000010L, 0, 0, 0));
        assertEquals(0x200, w.received);
        assertEquals(0x20, w.lost);
    }

    @Test
    public void aCounterResetCountsFromZero() {
        PacketLoss p = new PacketLoss();
        p.update(counters(500000, 300, 0, 0, 0));
        PacketLoss.Window w = p.update(counters(3000, 0, 0, 0, 0));
        assertEquals(3000, w.received);
        assertEquals(0, w.lost);
        p.reset();
        assertEquals(0, p.update(counters(9000, 1, 0, 0, 0)).received);
    }

    @Test
    public void tooFewPacketsHaveNoFigure() {
        PacketLoss p = new PacketLoss();
        p.update(counters(0, 0, 0, 0, 0));
        assertTrue(Double.isNaN(p.update(counters(10, 5, 0, 0, 0)).lossPercent(1)));
        assertEquals(50.0, p.update(counters(20, 15, 0, 0, 0)).lossPercent(0), 1e-9);
    }

    @Test
    public void unseenFramesCountAtTheWindowsPacketsPerFrame() {
        PacketLoss p = new PacketLoss();
        p.update(counters(0, 0, 0, 0, 0));
        PacketLoss.Window w = p.update(counters(590, 0, 0, 0, 1));
        assertEquals(100.0 * 10 / 600, w.lossPercent(59), 1e-9);
        assertEquals(0.0, w.lossPercent(0), 1e-9);
    }

    @Test
    public void framesDroppedForALostBlockCountLikeUnseenOnes() {
        PacketLoss p = new PacketLoss();
        p.update(counters(0, 0, 0, 0, 0));
        long[] c = counters(590, 0, 0, 0, 1);
        c[PacketLoss.FRAMES_DROPPED] = 1;
        PacketLoss.Window w = p.update(c);
        assertEquals(1, w.framesDropped);
        double perFrame = 590.0 / 58;
        assertEquals(100.0 * 2 * perFrame / (590 + 2 * perFrame), w.lossPercent(58), 1e-9);
        c[PacketLoss.RECEIVED] = 1180;
        c[PacketLoss.FRAMES_DROPPED] = 1;
        assertEquals(0, p.update(c).framesDropped);
    }

    @Test
    public void tunerUsesPacketLossWhenKnownElseTheFrameEstimate() {
        PerfStats withCounters = new PerfStats(3, 0, 5, 3, 9.6f, 60, 60, 1920, 1080, "d", 1, Float.NaN, 0.0f, 0.0f);
        assertEquals(0.0, withCounters.tunerLossPercent(), 1e-9);
        PerfStats without = new PerfStats(3, 0, 5, 3, 2.5f, 60, 60, 1920, 1080, "d", 1, Float.NaN);
        assertEquals(2.5, without.tunerLossPercent(), 1e-6);
        assertTrue(Float.isNaN(without.packetLossPercent));
    }

    @Test
    public void startupFrameLossNoLongerStepsDownWhenNoPacketIsLost() {
        BitrateTuner t = new BitrateTuner(BitrateTuner.Profile.HEVC, 40000, 0, 0, 60000, true, 0);
        t.streamStarted(0);
        PerfStats warmup = new PerfStats(3, 0, 5, 3, 9.6f, 50, 50, 1920, 1080, "d", 1, Float.NaN, 0.0f, 0.0f);
        for (long ms = 1000; ms <= 40000; ms += 1000) {
            BitrateTuner.Decision d = t.onSample(ms, new BitrateTuner.Sample(warmup.rttMs, warmup.rttVarianceMs,
                    warmup.tunerLossPercent()));
            assertEquals("at " + ms, BitrateTuner.Action.NONE, d.action);
        }
        BitrateTuner t2 = new BitrateTuner(BitrateTuner.Profile.HEVC, 40000, 0, 0, 60000, true, 0);
        t2.streamStarted(0);
        PerfStats lossy = new PerfStats(3, 0, 5, 3, 0f, 60, 60, 1920, 1080, "d", 1, Float.NaN, 2.0f, 2.0f);
        boolean down = false;
        for (long ms = 1000; ms <= 40000 && !down; ms += 1000) {
            down = t2.onSample(ms, new BitrateTuner.Sample(lossy.rttMs, lossy.rttVarianceMs,
                    lossy.tunerLossPercent())).action == BitrateTuner.Action.DOWN;
        }
        assertTrue(down);
    }
}

package ca.pyrovision.tv.pyrowave;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.stream.BitrateTuner;

public class PyroFrameStatsTest {

    @Test
    public void aCleanSecond() {
        PyroFrameStats s = new PyroFrameStats();
        PyroFrameStats.Window w = null;
        for (int i = 0; i <= 60; i++) {
            w = s.onFrame(i * 1000L / 60, i + 1, (char) 26, PyroFrameStats.PRESENTED, false, 0, 1500, 4700);
            if (i < 60) assertNull(w);
        }
        assertNotNull(w);
        assertEquals(61, w.received);
        assertEquals(61, w.presented);
        assertEquals(0, w.lossPercent, 0);
        assertEquals(0, w.damagedPercent, 0);
        assertEquals(61, w.receivedFps, 0.01);
        assertEquals(2.6, w.hostMs, 1e-5);
        assertEquals(4.7, w.gpuDecodeMs, 1e-5);
        assertEquals(4.7, w.decodeMs(), 1e-5);
        assertEquals(1.5, w.cpuMs, 1e-5);
    }

    @Test
    public void damageAndLossAreCounted() {
        PyroFrameStats s = new PyroFrameStats();
        PyroFrameStats.Window w = null;
        int frame = 1;
        for (int i = 0; i < 50; i++) {
            int status = i % 10 == 0 ? PyroFrameStats.DROPPED : PyroFrameStats.PRESENTED;
            boolean partial = i % 5 == 1;
            w = s.onFrame(i * 20L, frame, (char) 0, status, partial, partial ? 3 : 0, 1000, 0);
            frame += i == 25 ? 3 : 1;
        }
        w = s.onFrame(1000, frame, (char) 0, PyroFrameStats.NOT_SHOWN, false, 0, 1000, 0);
        assertNotNull(w);
        assertEquals(51, w.received);
        assertEquals(2, w.missing);
        assertEquals(5, w.dropped);
        assertEquals(10, w.partial);
        assertEquals(1, w.notShown);
        assertEquals(30, w.lostPackets);
        assertEquals(2 * 100f / 53, w.lossPercent, 1e-4);
        assertEquals(15 * 100f / 51, w.damagedPercent, 1e-4);
        assertEquals(45 / 1f, w.renderedFps, 1e-4);
        assertTrue(Float.isNaN(w.hostMs));
        assertTrue(Float.isNaN(w.gpuDecodeMs));
        assertEquals(1.0, w.decodeMs(), 1e-5);
    }

    @Test
    public void errorsAreCountedApart() {
        PyroFrameStats s = new PyroFrameStats();
        s.onFrame(0, 1, (char) 0, PyroFrameStats.ERROR, false, 0, 0, 0);
        s.onFrame(10, 2, (char) 0, PyroFrameStats.ERROR, false, 0, 0, 0);
        assertEquals(2, s.errors());
        s.onFrame(20, 3, (char) 0, PyroFrameStats.SURFACE_LOST, false, 0, 0, 0);
        assertEquals(2, s.errors());
    }

    @Test
    public void theTunersPyroWaveDetectorsSeeTheWindow() {
        BitrateTuner t = new BitrateTuner(BitrateTuner.Profile.PYROWAVE, 100_000, 0, 0, 220_000, true, 0);
        t.streamStarted(0);
        BitrateTuner.Decision d = BitrateTuner.Decision.NONE;
        long now = 6000;
        for (int i = 0; i < 4 && d.action == BitrateTuner.Action.NONE; i++, now += 1000) {
            d = t.onSample(now, new BitrateTuner.Sample(2, 0, 0, 60, 60, 5.0));
        }
        assertEquals(BitrateTuner.Action.DOWN, d.action);
        assertEquals(85_000, d.askKbps);
    }

    @Test
    public void frameSendAveragesEveryFrameThatArrived() {
        PyroFrameStats s = new PyroFrameStats();
        PyroFrameStats.Window w = null;
        int[] statuses = {PyroFrameStats.PRESENTED, PyroFrameStats.NOT_SHOWN, PyroFrameStats.DROPPED};
        for (int i = 0; i <= 60; i++) {
            long sendUs = i % 2 == 0 ? 0 : 6000;
            w = s.onFrame(i * 1000L / 60, i + 1, (char) 0, statuses[i % 3], false, 0, 1500, 4700, sendUs);
        }
        assertNotNull(w);
        assertEquals(30 * 6f / 61, w.frameSendMs, 1e-4);
        PyroFrameStats t = new PyroFrameStats();
        PyroFrameStats.Window u = null;
        for (int i = 0; i <= 60; i++) {
            u = i % 2 == 0 ? t.onFrame(i * 1000L / 60, i + 1, (char) 0, PyroFrameStats.PRESENTED, false, 0, 1500, 4700, -1)
                    : t.onFrame(i * 1000L / 60, i + 1, (char) 0, PyroFrameStats.PRESENTED, false, 0, 1500, 4700);
        }
        assertNotNull(u);
        assertTrue(Float.isNaN(u.frameSendMs));
        PyroFrameStats.Window next = null;
        for (int i = 61; i <= 121 && next == null; i++) {
            next = s.onFrame(i * 1000L / 60, i + 1, (char) 0, PyroFrameStats.PRESENTED, false, 0, 1500, 4700, 2000);
        }
        assertNotNull(next);
        assertEquals(2f, next.frameSendMs, 1e-6);
    }
}

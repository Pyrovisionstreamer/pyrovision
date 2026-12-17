package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class BitrateTunerFallbackTest {
    static final BitrateTuner.Sample BAD = new BitrateTuner.Sample(3, 0, 0, 60, 33, 10.0);
    static final BitrateTuner.Sample CLEAN = new BitrateTuner.Sample(3, 0, 0, 60, 60, 0.0);

    static BitrateTuner.Decision run(BitrateTuner t, long[] now, BitrateTuner.Sample s, int seconds) {
        for (int i = 0; i < seconds; i++) {
            now[0] += 1000;
            BitrateTuner.Decision d = t.onSample(now[0], s);
            if (d.action != BitrateTuner.Action.NONE) {
                if (d.action != BitrateTuner.Action.FALLBACK) t.changeApplied(now[0]);
                return d;
            }
        }
        return BitrateTuner.Decision.NONE;
    }

    @Test
    public void pyroWaveFallsBackAfterTwentyBadSecondsAtTheFloor() {
        BitrateTuner t = new BitrateTuner(BitrateTuner.Profile.PYROWAVE, 100_000, 0, 0, 220_000, true, 0);
        t.streamStarted(0);
        long[] now = {5000};
        assertEquals(85_000, run(t, now, BAD, 30).askKbps);
        assertEquals(80_000, run(t, now, BAD, 30).askKbps);
        long atFloor = now[0];
        BitrateTuner.Decision d = run(t, now, BAD, 60);
        assertEquals(BitrateTuner.Action.FALLBACK, d.action);
        long took = now[0] - atFloor;
        assertTrue("took " + took, took >= BitrateTuner.FALLBACK_AFTER_MS && took <= BitrateTuner.FALLBACK_AFTER_MS + 12_000);
        assertEquals(80_000, t.currentKbps());
    }

    @Test
    public void aCleanSecondAtTheFloorRestartsTheCount() {
        BitrateTuner t = new BitrateTuner(BitrateTuner.Profile.PYROWAVE, 80_000, 0, 0, 220_000, true, 0);
        t.streamStarted(0);
        long[] now = {5000};
        assertEquals(BitrateTuner.Action.NONE, run(t, now, BAD, 15).action);
        run(t, now, CLEAN, 1);
        long restart = now[0];
        BitrateTuner.Decision d = run(t, now, BAD, 60);
        assertEquals(BitrateTuner.Action.FALLBACK, d.action);
        assertTrue(now[0] - restart >= BitrateTuner.FALLBACK_AFTER_MS);
    }

    @Test
    public void hevcNeverFallsBack() {
        BitrateTuner t = new BitrateTuner(BitrateTuner.Profile.HEVC, 10_000, 0, 0, 40_000, true, 0);
        t.streamStarted(0);
        long[] now = {5000};
        BitrateTuner.Sample rttBad = new BitrateTuner.Sample(20, 0, 0);
        for (int i = 0; i < 10; i++) {
            BitrateTuner.Decision d = run(t, now, rttBad, 20);
            assertTrue(d.action != BitrateTuner.Action.FALLBACK);
        }
    }
}

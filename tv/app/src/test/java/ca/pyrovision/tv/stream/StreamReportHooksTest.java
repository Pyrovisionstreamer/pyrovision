package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class StreamReportHooksTest {
    @Test
    public void onlyAStepDownForTroubleIsACut() {
        assertTrue(StreamOverlay.isCut(new BitrateTuner.Decision(BitrateTuner.Action.DOWN, 30_000, "loss"), 40_000));
        assertFalse(StreamOverlay.isCut(new BitrateTuner.Decision(BitrateTuner.Action.REVERT, 40_000, "probe failed"), 48_000));
        assertFalse(StreamOverlay.isCut(new BitrateTuner.Decision(BitrateTuner.Action.PROBE, 48_000, "headroom"), 40_000));
        assertFalse(StreamOverlay.isCut(new BitrateTuner.Decision(BitrateTuner.Action.FALLBACK, 0, "pyrowave"), 40_000));
        assertFalse(StreamOverlay.isCut(new BitrateTuner.Decision(BitrateTuner.Action.DOWN, 40_000, "same"), 40_000));
    }

    @Test
    public void mediaCodecsReportFiguresCoverOneWindow() {
        PerfStats.Second bad = PerfStats.Second.of(60 * 190, 60, 60 * 40, 60, 6, 66, 0, 41, 1.0f);
        PerfStats.Second clean = PerfStats.Second.of(60 * 30, 60, 60 * 5, 60, 0, 60, 0, 60, 1.0f);
        assertEquals(19f, bad.hostMs, 0.01f);
        assertEquals(40f, bad.decodeMs, 0.01f);
        assertEquals(9.09f, bad.lossPercent, 0.01f);
        assertEquals(41f, bad.renderedFps, 0.01f);
        assertEquals(3f, clean.hostMs, 0.01f);
        assertEquals(0f, clean.lossPercent, 0f);
        assertEquals(60f, clean.receivedFps, 0.01f);
        PerfStats.Second empty = PerfStats.Second.of(0, 0, 0, 0, 0, 0, 0, 0, 0f);
        assertTrue(Float.isNaN(empty.hostMs));
        assertTrue(Float.isNaN(empty.decodeMs));
        assertTrue(Float.isNaN(empty.receivedFps));
    }

    @Test
    public void theReportNamesTheVideoFormat() {
        assertEquals("PyroWave", StreamOverlay.reportFormat(true, null));
        assertEquals("HEVC", StreamOverlay.reportFormat(false, "hevc"));
        assertEquals(null, StreamOverlay.reportFormat(false, null));
    }

    @Test
    public void onlyAProbeOrItsRevertIsAnUpwardChange() {
        assertTrue(StreamOverlay.upward(new BitrateTuner.Decision(BitrateTuner.Action.PROBE, 48_000, "headroom")));
        assertTrue(StreamOverlay.upward(new BitrateTuner.Decision(BitrateTuner.Action.REVERT, 40_000, "probe failed")));
        assertFalse(StreamOverlay.upward(new BitrateTuner.Decision(BitrateTuner.Action.DOWN, 30_000, "loss")));
    }
}

package ca.pyrovision.tv.stream;

import org.junit.Test;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class VideoSilenceTest {
    private static final long CHECK = VideoSilence.CHECK_MS, SILENT = VideoSilence.SILENT_MS;

    private static boolean checks(VideoSilence v, long from, long to, boolean watching) {
        boolean any = false;
        for (long t = from; t <= to; t += CHECK) any |= v.check(t, watching);
        return any;
    }

    @Test
    public void nothingBeforeTheFirstVideo() {
        VideoSilence v = new VideoSilence();
        assertFalse(checks(v, 0, 60_000, true));
    }

    @Test
    public void aStillDesktopNeverShowsIt() {
        VideoSilence v = new VideoSilence();
        long t = 1_000;
        for (int i = 0; i < 600; i++, t += 1_100) {
            assertFalse(v.onVideo(t));
            assertFalse(checks(v, t + CHECK, t + 1_100 - 1, true));
        }
        assertFalse(v.shown());
    }

    @Test
    public void aDropShowsItOnceThenVideoClosesIt() {
        VideoSilence v = new VideoSilence();
        v.onVideo(10_000);
        assertFalse(v.check(10_000 + SILENT - 1, true));
        assertTrue(v.check(10_000 + SILENT, true));
        assertTrue(v.shown());
        assertFalse(checks(v, 10_000 + SILENT + CHECK, 30_000, true));
        assertTrue(v.onVideo(30_100));
        assertFalse(v.onVideo(31_100));
        assertFalse(v.shown());
        assertFalse(v.check(31_100 + SILENT - 1, true));
        assertTrue(v.check(31_100 + SILENT, true));
    }

    @Test
    public void notWhileNotWatchingAndCountsFromThere() {
        VideoSilence v = new VideoSilence();
        v.onVideo(1_000);
        assertFalse(checks(v, 1_500, 9_000, false));
        assertFalse(v.check(9_000 + SILENT - CHECK, true));
        assertTrue(v.check(9_000 + SILENT, true));
    }

    @Test
    public void aShortGapDoesNot() {
        VideoSilence v = new VideoSilence();
        v.onVideo(5_000);
        assertFalse(checks(v, 5_500, 7_400, true));
        assertFalse(v.onVideo(7_400));
        assertFalse(checks(v, 7_900, 7_400 + SILENT - 1, true));
    }

    @Test
    public void aSwitchFromAnywhereQuietsItForABoundedTime() {
        VideoSilence v = new VideoSilence();
        v.onVideo(1_000);
        v.quiet(1_500);
        assertFalse(checks(v, 2_000, 5_500, true));
        assertFalse(v.onVideo(5_500));
        assertFalse(checks(v, 6_000, 1_500 + VideoSilence.QUIET_MS + SILENT - CHECK, true));
        assertFalse(v.shown());
    }

    @Test
    public void aSilenceAfterTheQuietStillShowsIt() {
        VideoSilence v = new VideoSilence();
        v.onVideo(1_000);
        v.quiet(1_000);
        long end = 1_000 + VideoSilence.QUIET_MS;
        assertFalse(checks(v, 1_500, end + SILENT - CHECK, true));
        assertTrue(v.check(end + SILENT, true));
    }

    @Test
    public void aLaterSwitchExtendsTheQuiet() {
        VideoSilence v = new VideoSilence();
        v.onVideo(0);
        v.quiet(0);
        v.quiet(4_000);
        long end = 4_000 + VideoSilence.QUIET_MS;
        assertFalse(checks(v, 500, end + SILENT - CHECK, true));
        assertTrue(v.check(end + SILENT, true));
    }
}

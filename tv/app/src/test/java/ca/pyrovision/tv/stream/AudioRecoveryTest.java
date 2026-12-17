package ca.pyrovision.tv.stream;

import org.junit.Test;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class AudioRecoveryTest {
    private static final int RATE = 48_000;
    private static final int SMALL = 480;
    private static final int LARGE = 3840;

    @Test
    public void belowFortyMsAlwaysPlays() {
        for (long held = 0; held <= LARGE; held += 480) {
            assertTrue(AudioRecovery.play(0, held, LARGE, RATE));
            assertTrue(AudioRecovery.play(39, held, LARGE, RATE));
        }
    }

    @Test
    public void aFullTrackKeepsTheOldBound() {
        assertFalse(AudioRecovery.play(40, SMALL, SMALL, RATE));
        assertFalse(AudioRecovery.play(150, LARGE, LARGE, RATE));
    }

    @Test
    public void theBurstAfterAStallRefillsADrainedTrack() {
        assertTrue(AudioRecovery.play(115, 0, LARGE, RATE));
        assertTrue(AudioRecovery.play(70, 1920, LARGE, RATE));
        assertFalse(AudioRecovery.play(120, 0, LARGE, RATE));
        assertFalse(AudioRecovery.play(150, 0, LARGE, RATE));
        assertTrue(AudioRecovery.play(45, 0, SMALL, RATE));
        assertFalse(AudioRecovery.play(50, 0, SMALL, RATE));
    }

    @Test
    public void heldFramesFollowThePlaybackHead() {
        assertEquals(480, AudioRecovery.heldFrames(10_480, 10_000, LARGE));
        assertEquals(0, AudioRecovery.heldFrames(10_000, 10_000, LARGE));
        assertEquals(LARGE, AudioRecovery.heldFrames(100_000, 10_000, LARGE));
        assertEquals(0, AudioRecovery.heldFrames(10_000, 10_000, 0));
        long written = 0x1_0000_0100L;
        assertEquals(0x200, AudioRecovery.heldFrames(written, (int) 0xFFFF_FF00L, LARGE));
    }

    @Test
    public void noTrackFormatNoLateAudio() {
        assertFalse(AudioRecovery.play(60, 0, 0, RATE));
        assertFalse(AudioRecovery.play(60, 0, LARGE, 0));
    }

    @Test
    public void rebuildsAtMostOnceASecond() {
        assertTrue(AudioRecovery.rebuildNow(5_000, -1));
        assertFalse(AudioRecovery.rebuildNow(5_500, 5_000));
        assertFalse(AudioRecovery.rebuildNow(5_999, 5_000));
        assertTrue(AudioRecovery.rebuildNow(6_000, 5_000));
    }
}

package ca.pyrovision.tv.core.binding.video;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

import ca.pyrovision.tv.stream.FrameSend;

public class VideoStatsFrameSendTest {
    private static VideoStats window(long sendUs, int frames) {
        VideoStats v = new VideoStats();
        v.frameSendUs = sendUs;
        v.frameSendFrames = frames;
        v.measurementStartTimestamp = 1;
        return v;
    }

    @Test
    public void twoWindowsAverageOverBoth() {
        VideoStats lastTwo = new VideoStats();
        lastTwo.add(window(60 * 2000, 60));
        lastTwo.add(window(60 * 4000, 60));
        assertEquals(3f, FrameSend.averageMs(lastTwo.frameSendUs, lastTwo.frameSendFrames), 1e-6);
    }

    @Test
    public void copyAndClearCarryTheSums() {
        VideoStats copy = new VideoStats();
        copy.copy(window(5000, 2));
        assertEquals(5000, copy.frameSendUs);
        assertEquals(2, copy.frameSendFrames);
        copy.clear();
        assertEquals(0, copy.frameSendUs);
        assertEquals(0, copy.frameSendFrames);
        assertEquals(Float.NaN, FrameSend.averageMs(copy.frameSendUs, copy.frameSendFrames), 0);
    }
}

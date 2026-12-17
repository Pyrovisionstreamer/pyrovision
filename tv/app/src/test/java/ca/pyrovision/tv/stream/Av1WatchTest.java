package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;

import org.junit.Test;


public class Av1WatchTest {
    @Test
    public void av1InputBuffersFitTheStreamsFrames() {
        assertEquals(2 << 20, Av1Watch.maxInputBytes(1920, 1080, 40_000, 60));
        assertEquals(2 << 20, Av1Watch.maxInputBytes(1280, 720, 20_000, 60));
        assertEquals(3840 * 2160, Av1Watch.maxInputBytes(3840, 2160, 80_000, 60));
        assertEquals(150_000 * 1000 / 8 / 30 * 10, Av1Watch.maxInputBytes(1920, 1080, 150_000, 30));
        assertEquals(32 << 20, Av1Watch.maxInputBytes(7680, 4320, 1_000_000, 1));
        assertEquals(2 << 20, Av1Watch.maxInputBytes(0, 0, 0, 0));
    }
}

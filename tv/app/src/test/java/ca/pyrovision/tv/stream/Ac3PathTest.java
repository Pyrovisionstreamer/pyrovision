package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;

public class Ac3PathTest {
    static class FakeEncoder implements Ac3Path.Encoder {
        int frames;
        int result = 2560;
        boolean closed;
        final List<Short> firstSamples = new ArrayList<>();

        @Override
        public int frameBytes() {
            return 2560;
        }

        @Override
        public int encode(short[] pcm, int offset, byte[] out) {
            assertEquals(Ac3Path.FRAME_SAMPLES * Ac3Path.CHANNELS, pcm.length - offset);
            firstSamples.add(pcm[offset]);
            frames++;
            if (result > 0) {
                out[0] = 0x0B;
                out[1] = 0x77;
            }
            return result;
        }

        @Override
        public void close() {
            closed = true;
        }
    }

    static final class FakeSink implements Ac3Path.Sink {
        int room = Integer.MAX_VALUE;
        int error;
        long bytes;

        @Override
        public int write(byte[] data, int offset, int length) {
            if (error != 0) {
                return error;
            }
            int n = Math.min(room, length);
            bytes += n;
            return n;
        }
    }

    static final class FakeClock implements BoundedAudioWrite.Clock {
        long now;

        @Override
        public long nowMs() {
            return now;
        }

        @Override
        public void sleepMs(long ms) {
            now += ms;
        }
    }

    private final FakeEncoder enc = new FakeEncoder();
    private final FakeSink sink = new FakeSink();
    private final FakeClock clock = new FakeClock();
    private final Ac3Path path = new Ac3Path(enc, sink, clock, 100);

    private static short[] packet(int samples, int start) {
        short[] p = new short[samples * Ac3Path.CHANNELS];
        for (int i = 0; i < samples; i++) {
            p[i * Ac3Path.CHANNELS] = (short) (start + i);
        }
        return p;
    }

    @Test
    public void frameSizes() {
        assertEquals(2560, Ac3Path.frameBytes(640_000, 48_000));
        assertEquals(1792, Ac3Path.frameBytes(448_000, 48_000));
        assertEquals(3840, Ac3Path.frameBytes(640_000, 32_000));
        assertEquals(0, Ac3Path.frameBytes(640_000, 44_100));
        assertEquals(0, Ac3Path.frameBytes(0, 48_000));
        assertEquals(32.0, Ac3Path.frameMs(48_000), 1e-9);
        assertEquals(1536, Ac3Path.FRAME_SAMPLES);
    }

    @Test
    public void addedDelayIsOneFrameFillPlusTheEncoderPadding() {
        assertEquals(37.333, Ac3Path.addedDelayMs(48_000), 0.001);
    }

    @Test
    public void opusPacketsOf240SamplesFillWholeFramesInOrder() {
        int sample = 0;
        for (int i = 0; i < 64; i++) {
            assertTrue(path.play(packet(240, sample), 240 * 6));
            sample += 240;
            assertEquals(sample / 1536, enc.frames);
        }
        assertEquals(10, enc.frames);
        assertEquals(0, path.pendingSamples());
        assertEquals(10, path.framesWritten());
        assertEquals(10L * 2560, sink.bytes);
        for (int f = 0; f < 10; f++) {
            assertEquals((short) (f * 1536), (short) enc.firstSamples.get(f));
        }
        assertNull(path.failure());
    }

    @Test
    public void packetsOf480SamplesCarryTheRemainder() {
        assertTrue(path.play(packet(480, 0), 480 * 6));
        assertTrue(path.play(packet(480, 480), 480 * 6));
        assertTrue(path.play(packet(480, 960), 480 * 6));
        assertEquals(0, enc.frames);
        assertEquals(1440, path.pendingSamples());
        assertTrue(path.play(packet(480, 1440), 480 * 6));
        assertEquals(1, enc.frames);
        assertEquals(1920 - 1536, path.pendingSamples());
        path.dropPending();
        assertEquals(0, path.pendingSamples());
    }

    @Test
    public void encoderErrorFallsBackForTheSession() {
        enc.result = -22;
        assertFalse(path.play(packet(1536, 0), 1536 * 6));
        assertTrue(path.failure(), path.failure().contains("encode failed (-22)"));
        enc.result = 2560;
        assertFalse("stays failed", path.play(packet(1536, 0), 1536 * 6));
        assertEquals(0, sink.bytes);
    }

    @Test
    public void encoderThatThrowsAnErrorFallsBackInsteadOfEndingTheThread() {
        Ac3Path p = new Ac3Path(new FakeEncoder() {
            @Override
            public int encode(short[] pcm, int offset, byte[] out) {
                throw new OutOfMemoryError("test");
            }
        }, sink, clock, 100);
        assertFalse(p.play(packet(1536, 0), 1536 * 6));
        assertTrue(p.failure(), p.failure().contains("OutOfMemoryError"));
    }

    @Test
    public void writeErrorFallsBack() {
        sink.error = -6;
        assertFalse(path.play(packet(1536, 0), 1536 * 6));
        assertTrue(path.failure(), path.failure().contains("write failed (-6)"));
    }

    @Test
    public void slowTrackFinishesTheFrameWithinTheBound() {
        sink.room = 1000;
        assertTrue(path.play(packet(1536, 0), 1536 * 6));
        assertEquals(2560, sink.bytes);
        assertEquals(1, path.framesWritten());
        assertTrue(clock.now < 100);
    }

    @Test
    public void trackThatDoesNotDrainFallsBackAfterTheBound() {
        sink.room = 0;
        assertFalse(path.play(packet(1536, 0), 1536 * 6));
        assertTrue(path.failure(), path.failure().contains("not draining"));
        assertTrue(clock.now >= 100 && clock.now < 110);
    }

    @Test
    public void notSixChannelsIsRefused() {
        assertFalse(path.play(new short[16], 16));
        assertTrue(path.failure().contains("not 6-channel"));
    }

    @Test
    public void closeClosesTheEncoder() {
        path.close();
        assertTrue(enc.closed);
    }
}

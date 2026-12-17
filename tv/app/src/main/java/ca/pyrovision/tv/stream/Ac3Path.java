package ca.pyrovision.tv.stream;

public final class Ac3Path {
    public static final int FRAME_SAMPLES = 1536;
    public static final int CHANNELS = SurroundRoute.AC3_CHANNELS;
    public static final int BIT_RATE = 640_000;
    public static final int ENCODER_DELAY_SAMPLES = 256;

    public interface Encoder {
        int frameBytes();

        int encode(short[] pcm, int offset, byte[] out);

        void close();
    }

    public interface Sink {
        int write(byte[] data, int offset, int length);
    }

    public static int frameBytes(int bitRate, int sampleRate) {
        if (bitRate <= 0 || sampleRate <= 0) {
            return 0;
        }
        long bits = (long) bitRate * FRAME_SAMPLES;
        if (bits % ((long) sampleRate * 16) != 0) {
            return 0;
        }
        return (int) (bits / sampleRate / 8);
    }

    public static double frameMs(int sampleRate) {
        return FRAME_SAMPLES * 1000.0 / sampleRate;
    }

    public static double addedDelayMs(int sampleRate) {
        return (FRAME_SAMPLES + ENCODER_DELAY_SAMPLES) * 1000.0 / sampleRate;
    }

    private final Encoder encoder;
    private final Sink sink;
    private final BoundedAudioWrite.Clock clock;
    private final long maxWaitMs;
    private final short[] acc = new short[FRAME_SAMPLES * CHANNELS];
    private final byte[] frame;
    private int accFill;
    private long framesWritten;
    private String failure;

    public Ac3Path(Encoder encoder, Sink sink, BoundedAudioWrite.Clock clock, long maxWaitMs) {
        this.encoder = encoder;
        this.sink = sink;
        this.clock = clock;
        this.maxWaitMs = maxWaitMs;
        this.frame = new byte[Math.max(encoder.frameBytes(), 3840)];
    }

    public String failure() {
        return failure;
    }

    public long framesWritten() {
        return framesWritten;
    }

    public int pendingSamples() {
        return accFill / CHANNELS;
    }

    public boolean play(short[] pcm, int len) {
        if (failure != null) {
            return false;
        }
        if (len % CHANNELS != 0) {
            return fail("PCM packet of " + len + " samples is not 6-channel");
        }
        int off = 0;
        while (off < len) {
            int n = Math.min(len - off, acc.length - accFill);
            System.arraycopy(pcm, off, acc, accFill, n);
            accFill += n;
            off += n;
            if (accFill == acc.length) {
                accFill = 0;
                if (!encodeAndWrite()) {
                    return false;
                }
            }
        }
        return true;
    }

    public void dropPending() {
        accFill = 0;
    }

    public void close() {
        encoder.close();
    }

    private boolean encodeAndWrite() {
        int size;
        try {
            size = encoder.encode(acc, 0, frame);
        } catch (RuntimeException | LinkageError | OutOfMemoryError e) {
            return fail("AC-3 encode threw " + e);
        }
        if (size < 0) {
            return fail("AC-3 encode failed (" + size + ")");
        }
        if (size == 0) {
            return true;
        }
        int off = 0;
        long deadline = clock.nowMs() + maxWaitMs;
        while (off < size) {
            int n = sink.write(frame, off, size - off);
            if (n < 0) {
                return fail("AC-3 write failed (" + n + ")");
            }
            off += n;
            if (off >= size) {
                break;
            }
            if (clock.nowMs() >= deadline) {
                return fail("AC-3 output is not draining (" + off + " of " + size + " bytes in " + maxWaitMs + " ms)");
            }
            try {
                clock.sleepMs(2);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                return fail("interrupted in an AC-3 write");
            }
        }
        framesWritten++;
        return true;
    }

    private boolean fail(String why) {
        if (failure == null) {
            failure = why;
        }
        return false;
    }
}

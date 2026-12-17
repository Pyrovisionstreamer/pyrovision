package ca.pyrovision.tv.stream;

public final class BoundedAudioWrite {
    public interface Output {
        int write(short[] data, int offset, int length);
    }

    public interface Clock {
        long nowMs();

        void sleepMs(long ms) throws InterruptedException;
    }

    public static final Clock SYSTEM_CLOCK = new Clock() {
        @Override
        public long nowMs() {
            return System.nanoTime() / 1_000_000L;
        }

        @Override
        public void sleepMs(long ms) throws InterruptedException {
            Thread.sleep(ms);
        }
    };

    public enum Result { WRITTEN, DROPPED, ERROR }

    private final Output output;
    private final Clock clock;
    private final long maxWaitMs;
    private boolean stalled;

    public BoundedAudioWrite(Output output, Clock clock, long maxWaitMs) {
        this.output = output;
        this.clock = clock;
        this.maxWaitMs = maxWaitMs;
    }

    public boolean isStalled() {
        return stalled;
    }

    public Result write(short[] data) {
        int off = 0;
        long deadline = clock.nowMs() + maxWaitMs;
        while (off < data.length) {
            int n = output.write(data, off, data.length - off);
            if (n < 0) {
                stalled = true;
                return Result.ERROR;
            }
            off += n;
            if (off >= data.length) {
                break;
            }
            if (clock.nowMs() >= deadline) {
                stalled = true;
                return Result.DROPPED;
            }
            try {
                clock.sleepMs(2);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                stalled = true;
                return Result.DROPPED;
            }
        }
        stalled = false;
        return Result.WRITTEN;
    }
}

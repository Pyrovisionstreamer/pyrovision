package ca.pyrovision.tv.stream;

public final class PacketLoss {
    public static final int RECEIVED = 0, LOST = 1, RECOVERED = 2, DATA_UNRECOVERED = 3,
            FRAMES_UNSEEN = 4, BLOCKS_FAILED = 5, DATA_ANNOUNCED = 6, PARITY_ANNOUNCED = 7,
            FRAMES_DROPPED = 8, COUNT = 9;
    static final long MIN_PACKETS = 20;

    private static final long MASK = 0xffffffffL;

    private final long[] last = new long[COUNT];
    private boolean have;

    public static final class Window {
        public final long received, lost, recovered, dataUnrecovered, framesUnseen, blocksFailed, framesDropped;

        Window(long[] d) {
            received = d[RECEIVED];
            lost = d[LOST];
            recovered = d[RECOVERED];
            dataUnrecovered = d[DATA_UNRECOVERED];
            framesUnseen = d[FRAMES_UNSEEN];
            blocksFailed = d[BLOCKS_FAILED];
            framesDropped = d[FRAMES_DROPPED];
        }

        public double lossPercent(long framesSeen) {
            double sent = received + lost;
            if (sent < MIN_PACKETS) return Double.NaN;
            double unseen = framesSeen > 0 ? (framesUnseen + framesDropped) * (sent / framesSeen) : 0;
            return 100.0 * (lost + unseen) / (sent + unseen);
        }

        public double recoveredPercent() {
            double sent = received + lost;
            return sent < MIN_PACKETS ? Double.NaN : 100.0 * recovered / sent;
        }
    }

    public void reset() {
        have = false;
    }

    public Window update(long[] counters) {
        long[] d = new long[COUNT];
        for (int i = 0; i < COUNT && i < counters.length; i++) {
            long cur = counters[i] & MASK;
            if (have) {
                long delta = (cur - last[i]) & MASK;
                d[i] = delta > (MASK >>> 1) ? cur : delta;
            }
            last[i] = cur;
        }
        have = true;
        return new Window(d);
    }
}

package ca.pyrovision.tv.stream;

public final class ClockSync {
    private ClockSync() {}

    public static long rttNs(long t0, long rx, long tx, long t3) {
        return (t3 - t0) - (tx - rx);
    }

    public static long offsetNs(long t0, long rx, long tx, long t3) {
        return (rx - t0) / 2 + (tx - t3) / 2;
    }

    public static long[] best(long[][] samples, int count) {
        long[] best = null;
        for (int i = 0; i < count; i++) {
            long[] s = samples[i];
            long rtt = rttNs(s[0], s[1], s[2], s[3]);
            if (rtt < 0) continue;
            if (best == null || rtt < best[1]) {
                best = new long[] {offsetNs(s[0], s[1], s[2], s[3]), rtt, s[0] + (s[3] - s[0]) / 2};
            }
        }
        return best;
    }
}

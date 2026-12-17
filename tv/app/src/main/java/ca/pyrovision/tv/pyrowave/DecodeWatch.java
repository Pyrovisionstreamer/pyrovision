package ca.pyrovision.tv.pyrowave;

public final class DecodeWatch {
    public static final double LIMIT_SHARE = 0.9;
    public static final int SECONDS_OVER = 5;
    public static final long WARMUP_MS = 10_000;

    private final double limitMs;
    private long firstMs = -1;
    private int over;

    public DecodeWatch(int fps) {
        this.limitMs = 1000.0 / (fps > 0 ? fps : 60) * LIMIT_SHARE;
    }

    public double limitMs() {
        return limitMs;
    }

    public boolean onSample(long nowMs, double decodeMs) {
        if (firstMs < 0) firstMs = nowMs;
        if (nowMs - firstMs < WARMUP_MS) return false;
        if (!(decodeMs > limitMs)) {
            over = 0;
            return false;
        }
        return ++over >= SECONDS_OVER;
    }
}

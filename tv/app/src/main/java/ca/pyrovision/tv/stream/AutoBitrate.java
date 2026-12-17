package ca.pyrovision.tv.stream;

import java.util.ArrayDeque;

public final class AutoBitrate {
    public static final int WIFI_START_KBPS = 40000;
    public static final int FLOOR_KBPS = 10000;
    public static final double STEP_FACTOR = 0.75;

    static final long WARMUP_MS = 5000;
    static final int BASELINE_SAMPLES = 5;
    static final double RTT_RISE_MS = 5.0;
    static final double NOMINAL_BASELINE_MS = 2.0;
    static final double VARIANCE_BAD_MS = 10.0;
    static final double LOSS_BAD_PERCENT = 1.0;
    static final int WINDOW = 6;
    static final int BAD_NEEDED = 4;
    static final long COOLDOWN_MS = 30000;

    private final int ceilingKbps;
    private int currentKbps;
    private long startMs;
    private long cooldownUntilMs;

    private double baselineRttMs = Double.NaN;
    private int baselineCount;
    private final ArrayDeque<Boolean> window = new ArrayDeque<>();

    public AutoBitrate(int startKbps, long nowMs) {
        this.ceilingKbps = startKbps;
        this.currentKbps = startKbps;
        this.startMs = nowMs;
    }

    public static int startBitrateKbps(boolean onWifi, int linkSpeedMbps, int userKbps) {
        if (!onWifi) {
            return userKbps;
        }
        int start = WIFI_START_KBPS;
        if (linkSpeedMbps > 0) {
            start = Math.min(start, roundToMbps(linkSpeedMbps * 1000 / 3));
        }
        return Math.max(FLOOR_KBPS, start);
    }

    static int roundToMbps(int kbps) {
        return (kbps / 1000) * 1000;
    }

    public static int stepDown(int kbps) {
        int next = roundToMbps((int) (kbps * STEP_FACTOR));
        return Math.max(FLOOR_KBPS, next);
    }

    public void streamStarted(long nowMs) {
        startMs = nowMs;
    }

    public void holdOff(long nowMs) {
        cooldownUntilMs = nowMs + COOLDOWN_MS;
    }

    public int currentKbps() {
        return currentKbps;
    }

    public int ceilingKbps() {
        return ceilingKbps;
    }

    public double baselineRttMs() {
        return baselineRttMs;
    }

    public int onSample(long nowMs, double rttMs, double rttVarianceMs, double lossPercent) {
        if (nowMs - startMs < WARMUP_MS || nowMs < cooldownUntilMs) {
            return 0;
        }

        if (baselineCount < BASELINE_SAMPLES) {
            if (rttVarianceMs < VARIANCE_BAD_MS && lossPercent < LOSS_BAD_PERCENT
                    && rttMs < NOMINAL_BASELINE_MS + RTT_RISE_MS) {
                baselineRttMs = Double.isNaN(baselineRttMs) ? rttMs : Math.min(baselineRttMs, rttMs);
                baselineCount++;
                return 0;
            }
            if (Double.isNaN(baselineRttMs)) {
                baselineRttMs = NOMINAL_BASELINE_MS;
            }
        }

        boolean bad = rttMs >= baselineRttMs + RTT_RISE_MS
                || rttVarianceMs >= VARIANCE_BAD_MS
                || lossPercent >= LOSS_BAD_PERCENT;
        window.addLast(bad);
        while (window.size() > WINDOW) {
            window.removeFirst();
        }

        int badCount = 0;
        for (boolean b : window) {
            if (b) badCount++;
        }
        if (badCount < BAD_NEEDED) {
            return 0;
        }

        int next = stepDown(currentKbps);
        window.clear();
        cooldownUntilMs = nowMs + COOLDOWN_MS;
        if (next >= currentKbps) {
            return 0;
        }
        currentKbps = next;
        return next;
    }
}

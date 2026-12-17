package ca.pyrovision.tv.stream;

import java.util.ArrayDeque;

import ca.pyrovision.tv.pyrowave.PyroModes;

public final class BitrateTuner {

    public static final class Profile {
        public final String codec;
        public final int floorKbps;
        public final double downFactor;
        public final boolean pyrowaveDetectors;

        private Profile(String codec, int floorKbps, double downFactor, boolean pyrowaveDetectors) {
            this.codec = codec;
            this.floorKbps = floorKbps;
            this.downFactor = downFactor;
            this.pyrowaveDetectors = pyrowaveDetectors;
        }

        public static final Profile HEVC = new Profile("hevc", 10000, 0.8, false);
        public static final Profile H264 = new Profile("h264", 10000, 0.8, false);
        public static final Profile AV1 = new Profile("av1", 10000, 0.8, false);
        public static final Profile PYROWAVE = new Profile("pyrowave", 80000, 0.85, true);
        public static Profile pyrowave(ca.pyrovision.tv.pyrowave.PyroModes.Tier tier, int floorKbps) {
            if (tier == null || tier == ca.pyrovision.tv.pyrowave.PyroModes.Tier.P1080) return PYROWAVE;
            return new Profile(tier.codecKey, floorKbps, PYROWAVE.downFactor, true);
        }
    }

    public static final class Sample {
        public final double rttMs, rttVarMs, lossPct, receivedFps, renderedFps, damagedPct;
        public final double totalMs;

        public Sample(double rttMs, double rttVarMs, double lossPct) {
            this(rttMs, rttVarMs, lossPct, Double.NaN, Double.NaN, Double.NaN, Double.NaN);
        }

        public Sample(double rttMs, double rttVarMs, double lossPct,
                      double receivedFps, double renderedFps, double damagedPct) {
            this(rttMs, rttVarMs, lossPct, receivedFps, renderedFps, damagedPct, Double.NaN);
        }

        public Sample(double rttMs, double rttVarMs, double lossPct,
                      double receivedFps, double renderedFps, double damagedPct, double totalMs) {
            this.rttMs = rttMs;
            this.rttVarMs = rttVarMs;
            this.lossPct = lossPct;
            this.receivedFps = receivedFps;
            this.renderedFps = renderedFps;
            this.damagedPct = damagedPct;
            this.totalMs = totalMs;
        }
    }

    public enum Action { NONE, DOWN, PROBE, REVERT, FALLBACK, MODE_DOWN }

    public static final class Decision {
        public static final Decision NONE = new Decision(Action.NONE, 0, "");
        public final Action action;
        public final int askKbps;
        public final String reason;

        Decision(Action action, int askKbps, String reason) {
            this.action = action;
            this.askKbps = askKbps;
            this.reason = reason;
        }

        @Override
        public String toString() {
            return action + (action == Action.NONE ? "" : " " + askKbps + " (" + reason + ")");
        }
    }

    static final long WARMUP_MS = 5000;
    static final long IGNORE_AFTER_CHANGE_MS = 2000;
    static final long HOLD_OFF_MS = 5000;
    static final int BASELINE_SAMPLES = 5;
    static final double MIN_BASELINE_MS = 1.0;
    static final double NOMINAL_BASELINE_MS = 2.0;
    static final double RTT_RISE_MS = 4.0;
    static final double LATENCY_TARGET_MS = 15.0;
    static final double SLOW_SETUP_EXTRA_MS = 10.0;
    static final double RTT_RISE_HARD_MS = 10.0;
    static final double QUEUE_RISE_MS = 10.0;
    static final double LOSS_DOWN_FACTOR = 0.7;
    static final long EPISODE_MS = 60_000;
    static final double HEADROOM_MS = 3.0;
    static final double HEADROOM_BIG_MS = 5.0;
    static final int HEADROOM_SAMPLES = 10;
    static final long HEADROOM_MAX_AGE_MS = 15_000;
    static final int HEADROOM_WAIT_DIVISOR = 4;
    static final long HEADROOM_MIN_WAIT_MS = 30_000;
    static final double PROBE_STEP_BIG = 0.15;
    static final double VAR_BAD_MS = 6.0;
    static final double VAR_RTT_RISE_MS = 2.0;
    static final double LOSS_BAD_PCT = 1.0;
    static final long LOSS_WARMUP_MS = 15_000;
    static final long LOSS_IGNORE_AFTER_CHANGE_MS = 5_000;
    static final double FPS_RATIO_BAD = 0.9;
    static final double DAMAGED_BAD_PCT = 2.0;
    static final int WINDOW = 4;
    static final int BAD_NEEDED = 3;
    static final int BAD_NEEDED_ABOVE_CEILING = 2;
    static final int SPIKES_BREAK_CLEAN = 2;
    public static final long PROBE_WAIT_MS = 120_000;
    public static final long PROBE_WAIT_MAX_MS = 900_000;
    static final long RECOVERY_WAIT_MS = 30_000;
    static final long DELAYED_FAIL_MS = 300_000;
    static final double DELAYED_FAIL_CUT = 0.10;
    static final double PROBE_STEP = 0.10;
    static final int PROBE_MIN_STEP_KBPS = 2000;
    static final long PROBE_FAIL_WINDOW_MS = 10_000;
    static final long RELAX_EVERY_MS = 600_000;
    static final double RELAX_STEP = 0.05;
    static final long LAST_GOOD_AFTER_MS = 60_000;
    static final double LEARNED_START = 0.9;
    static final long FALLBACK_AFTER_MS = 20_000;
    static final long MODE_DOWN_AFTER_MS = 10_000;
    static final int ROUND_KBPS = 500;

    private final Profile profile;
    private boolean probing;
    private final boolean remote;
    private int maxKbps;

    private int currentKbps;
    private int ceilingKbps;
    private long probeWaitMs;
    private final java.util.ArrayDeque<double[]> recentTotals = new java.util.ArrayDeque<>();
    private int lastGoodKbps;

    private long startMs;
    private long ignoreUntilMs;
    private long cleanSinceMs;
    private long lastRelaxMs;

    private double baselineMs = Double.NaN;
    private int baselineCount;
    private long lossIgnoreUntilMs;
    private boolean prevLossy;
    private final double[] calmRtts = new double[BASELINE_SAMPLES];
    private final double[] calmTotals = new double[BASELINE_SAMPLES];
    private int calmTotalCount;
    private double restingTotalMs = Double.NaN;
    private double floorMs = Double.NaN;
    private final ArrayDeque<Boolean> window = new ArrayDeque<>();
    private final ArrayDeque<Boolean> lossWindow = new ArrayDeque<>();
    private boolean pacedLink;
    private long lastDownMs = Long.MIN_VALUE / 2;
    private long lastBadMs = Long.MIN_VALUE / 2;

    private boolean probeActive;
    private boolean probeAboveCeiling;
    private int probeFromKbps;
    private long probeStartMs;
    private int probeBad;
    private long recoveryWaitMs = RECOVERY_WAIT_MS;
    private long lastRaiseMs = Long.MIN_VALUE / 2;
    private int lastRaiseFromKbps;
    private boolean lastRaiseAbove;

    private int changes;
    private long floorBadSinceMs;

    public BitrateTuner(Profile profile, int startKbps, int ceilingKbps, long probeWaitMs,
                        int maxKbps, boolean probing, long nowMs) {
        this(profile, startKbps, ceilingKbps, probeWaitMs, maxKbps, probing, false, nowMs);
    }

    public BitrateTuner(Profile profile, int startKbps, int ceilingKbps, long probeWaitMs,
                        int maxKbps, boolean probing, boolean remote, long nowMs) {
        this.profile = profile;
        this.probing = probing;
        this.remote = remote;
        this.maxKbps = Math.max(profile.floorKbps, maxKbps);
        this.currentKbps = startKbps;
        int c = ceilingKbps > 0 ? ceilingKbps : startKbps;
        this.ceilingKbps = Math.max(profile.floorKbps, Math.min(c, this.maxKbps));
        this.probeWaitMs = probeWaitMs > 0
                ? Math.max(PROBE_WAIT_MS, Math.min(PROBE_WAIT_MAX_MS, probeWaitMs)) : PROBE_WAIT_MS;
        this.startMs = nowMs;
        this.cleanSinceMs = nowMs;
        this.lastRelaxMs = nowMs;
    }

    public static int startKbps(Profile profile, int lastGoodKbps, int defaultKbps, int maxKbps) {
        int start = lastGoodKbps > 0 ? round((int) (lastGoodKbps * LEARNED_START)) : defaultKbps;
        start = Math.min(start, maxKbps);
        return Math.min(PyroModes.ENGINE_MAX_KBPS, Math.max(profile.floorKbps, start));
    }

    public void streamStarted(long nowMs) {
        startMs = nowMs;
        cleanSinceMs = nowMs;
        lastRelaxMs = nowMs;
        clearWindow();
    }

    public void resetBaseline(long nowMs) {
        baselineMs = Double.NaN;
        baselineCount = 0;
        restingTotalMs = Double.NaN;
        calmTotalCount = 0;
        floorMs = Double.NaN;
        recentTotals.clear();
        clearWindow();
        abandonProbe();
        cleanSinceMs = nowMs;
        ignoreUntilMs = Math.max(ignoreUntilMs, nowMs + IGNORE_AFTER_CHANGE_MS);
    }

    public void holdOff(long nowMs, long ms) {
        ignoreUntilMs = Math.max(ignoreUntilMs, nowMs + ms);
        cleanSinceMs = Math.max(cleanSinceMs, nowMs + ms);
    }

    public void disableProbing() {
        probing = false;
        abandonProbe();
    }

    public boolean probing() { return probing; }

    public boolean remote() { return remote; }

    public void changeApplied(long nowMs) {
        ignoreUntilMs = Math.max(ignoreUntilMs, nowMs + IGNORE_AFTER_CHANGE_MS);
        lossIgnoreUntilMs = Math.max(lossIgnoreUntilMs, nowMs + LOSS_IGNORE_AFTER_CHANGE_MS);
        prevLossy = false;
        clearWindow();
    }

    public void engineLimit(int askKbps, int appliedAskKbps, long nowMs) {
        int cap = appliedAskKbps > 0 ? appliedAskKbps : Math.max(profile.floorKbps, askKbps - ROUND_KBPS);
        maxKbps = Math.max(profile.floorKbps, Math.min(maxKbps, cap));
        ceilingKbps = Math.min(ceilingKbps, maxKbps);
        if (appliedAskKbps > 0) {
            currentKbps = maxKbps;
        } else if (probeActive) {
            currentKbps = Math.min(probeFromKbps, maxKbps);
        } else {
            currentKbps = Math.min(currentKbps, maxKbps);
        }
        abandonProbe();
        cleanSinceMs = nowMs;
    }

    public void changeFailed(int kbps, long nowMs) {
        currentKbps = kbps;
        abandonProbe();
        cleanSinceMs = nowMs;
    }

    public int currentKbps() { return currentKbps; }
    public int ceilingKbps() { return ceilingKbps; }
    public int maxKbps() { return maxKbps; }
    public long probeWaitMs() { return probeWaitMs; }
    public int lastGoodKbps() { return lastGoodKbps; }
    public double baselineMs() { return baselineMs; }

    public double restingTotalMs() { return restingTotalMs; }

    public double latencyTargetMs() {
        return restingTotalMs >= LATENCY_TARGET_MS ? restingTotalMs + SLOW_SETUP_EXTRA_MS : LATENCY_TARGET_MS;
    }
    public int changes() { return changes; }

    public long cleanForMs(long nowMs) {
        return Math.max(0, nowMs - cleanSinceMs);
    }

    public long troubleFreeForMs(long nowMs) {
        return Math.max(0, nowMs - Math.max(startMs, lastBadMs));
    }
    public boolean probeActive() { return probeActive; }
    public Profile profile() { return profile; }

    public Decision onSample(long nowMs, Sample s) {
        if (nowMs - startMs < WARMUP_MS || nowMs < ignoreUntilMs) {
            return Decision.NONE;
        }
        learnBaseline(s);
        while (!recentTotals.isEmpty() && nowMs - recentTotals.peekFirst()[0] > HEADROOM_MAX_AGE_MS) {
            recentTotals.removeFirst();
        }
        if (!Double.isNaN(s.totalMs)) {
            recentTotals.addLast(new double[]{nowMs, s.totalMs});
            while (recentTotals.size() > HEADROOM_SAMPLES) recentTotals.removeFirst();
        }
        boolean lossCounts = nowMs - startMs >= LOSS_WARMUP_MS && nowMs >= lossIgnoreUntilMs;
        boolean lossy = lossCounts && s.lossPct >= LOSS_BAD_PCT;
        boolean lossBad = lossy && prevLossy;
        prevLossy = lossy;
        boolean bad = isBad(s, lossBad);
        if (bad) lastBadMs = nowMs;
        window.addLast(bad);
        lossWindow.addLast(lossBad);
        while (window.size() > WINDOW) window.removeFirst();
        while (lossWindow.size() > WINDOW) lossWindow.removeFirst();
        int badCount = 0;
        for (boolean b : window) if (b) badCount++;
        if (badCount >= SPIKES_BREAK_CLEAN) cleanSinceMs = nowMs;

        if (probeActive) {
            if (bad) probeBad++;
            boolean failed = probeAboveCeiling ? probeBad >= BAD_NEEDED_ABOVE_CEILING : badCount >= BAD_NEEDED;
            if (failed) {
                int back = probeFromKbps;
                if (probeAboveCeiling) {
                    ceilingKbps = back;
                    probeWaitMs = Math.min(PROBE_WAIT_MAX_MS, probeWaitMs * 2);
                } else {
                    recoveryWaitMs = Math.min(PROBE_WAIT_MAX_MS, recoveryWaitMs * 2);
                }
                abandonProbe();
                return change(nowMs, Action.REVERT, back, IGNORE_AFTER_CHANGE_MS, "probe failed");
            }
            if (nowMs - probeStartMs >= PROBE_FAIL_WINDOW_MS) {
                if (currentKbps > ceilingKbps) {
                    ceilingKbps = currentKbps;
                    probeWaitMs = Math.max(PROBE_WAIT_MS, probeWaitMs / 2);
                }
                lastRaiseMs = nowMs;
                lastRaiseAbove = probeAboveCeiling;
                lastRaiseFromKbps = probeFromKbps;
                abandonProbe();
            }
            return Decision.NONE;
        }

        if (badCount >= BAD_NEEDED) {
            boolean fromLoss = lossWindow.contains(Boolean.TRUE) && !profile.pyrowaveDetectors
                    && nowMs - lastDownMs >= EPISODE_MS;
            double factor = fromLoss ? Math.min(profile.downFactor, LOSS_DOWN_FACTOR) : profile.downFactor;
            int next = Math.max(profile.floorKbps, round((int) (currentKbps * factor)));
            clearWindow();
            if (next >= currentKbps) {
                ignoreUntilMs = nowMs + HOLD_OFF_MS;
                if (floorBadSinceMs == 0) floorBadSinceMs = nowMs;
                if (profile.pyrowaveDetectors && nowMs - floorBadSinceMs >= FALLBACK_AFTER_MS) {
                    floorBadSinceMs = 0;
                    return new Decision(Action.FALLBACK, currentKbps, "PyroWave at its floor and still bad");
                }
                if (!profile.pyrowaveDetectors && nowMs - floorBadSinceMs >= MODE_DOWN_AFTER_MS) {
                    floorBadSinceMs = 0;
                    return new Decision(Action.MODE_DOWN, currentKbps, "at the bitrate floor and still bad");
                }
                return Decision.NONE;
            }
            floorBadSinceMs = 0;
            if (nowMs - lastRaiseMs < DELAYED_FAIL_MS && lastRaiseFromKbps > 0) {
                if (lastRaiseAbove) {
                    ceilingKbps = Math.max(next, Math.min(ceilingKbps, lastRaiseFromKbps));
                    probeWaitMs = Math.min(PROBE_WAIT_MAX_MS, probeWaitMs * 2);
                } else {
                    recoveryWaitMs = Math.min(PROBE_WAIT_MAX_MS, recoveryWaitMs * 2);
                    if (currentKbps >= ceilingKbps) {
                        ceilingKbps = Math.max(next, round((int) (ceilingKbps * (1 - DELAYED_FAIL_CUT))));
                    }
                }
                lastRaiseFromKbps = 0;
            }
            lastDownMs = nowMs;
            return change(nowMs, Action.DOWN, next, HOLD_OFF_MS, fromLoss ? "3 of 4 bad, loss" : "3 of 4 bad");
        }

        if (bad) return Decision.NONE;
        floorBadSinceMs = 0;
        long clean = nowMs - cleanSinceMs;

        if (clean >= LAST_GOOD_AFTER_MS) lastGoodKbps = currentKbps;

        if (nowMs - Math.max(cleanSinceMs, lastRelaxMs) >= RELAX_EVERY_MS) {
            ceilingKbps = Math.min(maxKbps, Math.max(ceilingKbps, round((int) (ceilingKbps * (1 + RELAX_STEP)))));
            recoveryWaitMs = RECOVERY_WAIT_MS;
            lastRelaxMs = nowMs;
        }

        boolean above = currentKbps >= ceilingKbps;
        long wait = above ? probeWaitMs : recoveryWaitMs;
        double headroom = remote ? Double.NaN : headroomMs();
        if (headroom >= HEADROOM_MS) wait = Math.max(HEADROOM_MIN_WAIT_MS, wait / HEADROOM_WAIT_DIVISOR);
        if (probing && clean >= wait && currentKbps < maxKbps) {
            double up = headroom >= HEADROOM_BIG_MS ? PROBE_STEP_BIG : PROBE_STEP;
            double step = above ? 1 + up : 1 / profile.downFactor;
            int target = round(Math.max((int) (currentKbps * step), currentKbps + PROBE_MIN_STEP_KBPS));
            if (!above) target = Math.min(target, ceilingKbps);
            target = Math.min(target, maxKbps);
            if (target > currentKbps) {
                probeActive = true;
                probeAboveCeiling = above;
                probeFromKbps = currentKbps;
                probeStartMs = nowMs + IGNORE_AFTER_CHANGE_MS;
                probeBad = 0;
                return change(nowMs, Action.PROBE, target, IGNORE_AFTER_CHANGE_MS,
                        above ? "probe above ceiling" : "probe");
            }
        }
        return Decision.NONE;
    }

    public double headroomMs() {
        if (recentTotals.size() < HEADROOM_SAMPLES) return Double.NaN;
        double max = 0;
        for (double[] t : recentTotals) max = Math.max(max, t[1]);
        return latencyTargetMs() - max;
    }

    private Decision change(long nowMs, Action action, int kbps, long ignoreMs, String reason) {
        currentKbps = kbps;
        changes++;
        clearWindow();
        ignoreUntilMs = nowMs + ignoreMs;
        lossIgnoreUntilMs = nowMs + LOSS_IGNORE_AFTER_CHANGE_MS;
        prevLossy = false;
        cleanSinceMs = nowMs + ignoreMs;
        return new Decision(action, kbps, reason);
    }

    private void clearWindow() {
        window.clear();
        lossWindow.clear();
    }

    public void pacedLink(boolean paced) {
        pacedLink = paced;
    }

    private void abandonProbe() {
        probeActive = false;
        probeAboveCeiling = false;
        probeBad = 0;
    }

    private void learnBaseline(Sample s) {
        if (baselineCount >= BASELINE_SAMPLES) return;
        boolean quiet = !(s.rttVarMs >= VAR_BAD_MS) && !(s.lossPct >= LOSS_BAD_PCT);
        boolean calm;
        if (remote) {
            if (quiet && s.rttMs >= 0 && !(s.rttMs >= floorMs)) floorMs = s.rttMs;
            calm = quiet && s.rttMs < floorMs + RTT_RISE_MS;
        } else {
            calm = quiet && s.rttMs < NOMINAL_BASELINE_MS + RTT_RISE_MS;
        }
        if (!calm) return;
        calmRtts[baselineCount++] = Math.max(MIN_BASELINE_MS, s.rttMs);
        if (!Double.isNaN(s.totalMs)) {
            calmTotals[calmTotalCount++] = s.totalMs;
            double[] totals = java.util.Arrays.copyOf(calmTotals, calmTotalCount);
            java.util.Arrays.sort(totals);
            restingTotalMs = totals[(calmTotalCount - 1) / 2];
        }
        double[] sorted = java.util.Arrays.copyOf(calmRtts, baselineCount);
        java.util.Arrays.sort(sorted);
        baselineMs = sorted[(baselineCount - 1) / 2];
    }

    boolean isBad(Sample s, boolean lossBad) {
        double base = Double.isNaN(baselineMs) ? NOMINAL_BASELINE_MS : baselineMs;
        boolean overBudget = remote && Double.isNaN(s.totalMs)
                ? !(s.rttMs < base + SLOW_SETUP_EXTRA_MS)
                : !(s.totalMs < latencyTargetMs());
        if (s.rttMs >= base + RTT_RISE_HARD_MS) return true;
        if (pacedLink && s.totalMs >= latencyTargetMs() && s.totalMs >= restingTotalMs + QUEUE_RISE_MS) return true;
        if (probeActive && s.totalMs >= latencyTargetMs()) return true;
        if (s.rttMs >= base + RTT_RISE_MS && overBudget) return true;
        if (lossBad) return true;
        if (s.rttVarMs >= VAR_BAD_MS && s.rttMs >= base + VAR_RTT_RISE_MS && overBudget) return true;
        if (profile.pyrowaveDetectors) {
            if (s.receivedFps > 0 && s.renderedFps / s.receivedFps < FPS_RATIO_BAD) return true;
            if (s.damagedPct > DAMAGED_BAD_PCT) return true;
        }
        return false;
    }

    static int round(int kbps) {
        return Math.round(kbps / (float) ROUND_KBPS) * ROUND_KBPS;
    }
}

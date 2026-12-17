package ca.pyrovision.tv.report;

import java.util.ArrayDeque;
import java.util.UUID;

public final class ReportRecorder {
    public static final int WINDOW = 30;
    static final long WINDOW_MS = 30_000;
    public static final long WARMUP_MS = 5_000;
    public static final long AUTO_WARMUP_MS = 15_000;
    public static final long AFTER_CHANGE_MS = 5_000;
    public static final long AFTER_CUT_MS = 1_000;
    static final long LONG_FREEZE_MS = 5_000;
    static final long FREEZE_GAP_MS = 1_500;
    static final long MAX_FREEZE_GAP_MS = 8_000;
    static final int MAX_RECOVERY_SECONDS = 10;
    public static final int MIN_SECONDS = 10;
    static final long STUTTER_GAP_MS = 2_500;

    private final ArrayDeque<StutterAnalysis.Sample> ring = new ArrayDeque<>();
    private StutterAnalysis.Result worst;
    private long connectedAtMs = Long.MIN_VALUE;
    private int seconds;
    private int stutters;
    private long lastTroubleMs = Long.MIN_VALUE;
    private long warmupMs = WARMUP_MS, quietUntilMs = Long.MIN_VALUE;
    private boolean failed;
    private final java.util.List<StutterAnalysis.Sample> recoveryGap = new java.util.ArrayList<>();
    private boolean recoveryLossBefore;
    private StutterAnalysis.Sample last;
    private float shownBaseline = Float.NaN;
    private int bitrateCuts = -1;
    private int lowestKbps;
    private int height, fps;
    private String videoFormat, transport;

    private static ReportRecorder current;

    public static synchronized ReportRecorder begin(boolean restarted) {
        if (!restarted || current == null) current = new ReportRecorder();
        return current;
    }

    public static synchronized void end(ReportRecorder r) {
        if (current == r) current = null;
    }

    public void connected(long nowMs, int height, int fps, String videoFormat, String transport, boolean recovery) {
        connectedAtMs = nowMs;
        warmupMs = WARMUP_MS;
        lastTroubleMs = Long.MIN_VALUE;
        flushRecovery(false);
        if (recovery && last != null) {
            long gap = nowMs - last.atMs;
            int missing = (int) Math.max(1, Math.min(MAX_RECOVERY_SECONDS, gap / 1000 - 1));
            recoveryLossBefore = StutterAnalysis.networkVote(last);
            for (int i = 1; i <= missing; i++) {
                StutterAnalysis.Sample f = new StutterAnalysis.Sample(last.atMs + i * 1000L, last.fps);
                f.freezeStart = i == 1;
                f.freezeLong = i == 1 && gap >= LONG_FREEZE_MS;
                recoveryGap.add(f);
            }
        }
        last = null;
        this.height = height;
        this.fps = fps;
        this.videoFormat = videoFormat;
        this.transport = transport;
    }

    public void autoBitrate() {
        if (bitrateCuts < 0) bitrateCuts = 0;
        warmupMs = AUTO_WARMUP_MS;
    }

    public void bitrateChanged(long nowMs, boolean up) {
        quiet(nowMs, up ? AFTER_CHANGE_MS : AFTER_CUT_MS);
    }

    public void quiet(long nowMs) {
        quiet(nowMs, AFTER_CHANGE_MS);
    }

    private void quiet(long nowMs, long ms) {
        quietUntilMs = Math.max(quietUntilMs, nowMs + ms);
    }

    public void fail() {
        failed = true;
    }

    private void flushRecovery(boolean lossAfter) {
        if (recoveryGap.isEmpty()) return;
        StutterAnalysis.Cause why = recoveryLossBefore || lossAfter ? StutterAnalysis.Cause.NETWORK
                : StutterAnalysis.Cause.FREEZE;
        for (StutterAnalysis.Sample f : recoveryGap) {
            f.frozen = why;
            count(f);
        }
        recoveryGap.clear();
    }

    public void bitrateCut(int toKbps) {
        bitrateCuts = Math.max(0, bitrateCuts) + 1;
        if (toKbps > 0 && (lowestKbps == 0 || toKbps < lowestKbps)) lowestKbps = toKbps;
    }

    public void add(StutterAnalysis.Sample s) {
        if (connectedAtMs == Long.MIN_VALUE) return;
        StutterAnalysis.Sample prev = last;
        if (prev != null && s.atMs - prev.atMs < 500) return;
        last = s;
        if (s.atMs - connectedAtMs < warmupMs || s.atMs < quietUntilMs) return;
        flushRecovery(StutterAnalysis.networkVote(s));
        if (prev != null && prev.atMs - connectedAtMs >= warmupMs) addFreeze(prev, s);
        s.shownBaseline = shownBaseline;
        if (StutterAnalysis.judgedRate(s) && StutterAnalysis.valid(s.renderedFps) && !StutterAnalysis.networkVote(s)) {
            float shown = Math.min(1f, s.renderedFps / s.receivedFps);
            shownBaseline = Float.isNaN(shownBaseline) ? shown : shownBaseline * 0.95f + shown * 0.05f;
        }
        count(s);
    }

    private void addFreeze(StutterAnalysis.Sample prev, StutterAnalysis.Sample next) {
        long gap = next.atMs - prev.atMs;
        if (gap <= FREEZE_GAP_MS || gap > MAX_FREEZE_GAP_MS) return;
        if (quietUntilMs > prev.atMs) return;
        if (!StutterAnalysis.valid(prev.receivedFps) || prev.receivedFps < prev.fps * 0.5f) return;
        StutterAnalysis.Cause why = StutterAnalysis.networkVote(next) ? StutterAnalysis.Cause.NETWORK
                : StutterAnalysis.Cause.FREEZE;
        int missing = (int) Math.max(1, Math.round((gap - 1000) / 1000.0));
        for (int i = 1; i <= missing; i++) {
            StutterAnalysis.Sample f = new StutterAnalysis.Sample(prev.atMs + i * 1000L, prev.fps);
            f.frozen = why;
            f.freezeStart = i == 1;
            f.freezeLong = i == 1 && gap >= LONG_FREEZE_MS;
            count(f);
        }
    }

    private void count(StutterAnalysis.Sample s) {
        seconds++;
        while (!ring.isEmpty() && (ring.size() >= WINDOW || s.atMs - ring.peekFirst().atMs >= WINDOW_MS)) {
            ring.removeFirst();
        }
        ring.addLast(s);
        if (StutterAnalysis.trouble(s)) {
            if (lastTroubleMs == Long.MIN_VALUE || s.atMs - lastTroubleMs > STUTTER_GAP_MS) stutters++;
            lastTroubleMs = s.atMs;
            StutterAnalysis.Result r = StutterAnalysis.analyse(ring);
            if (r.worseThan(worst)) worst = r;
        }
    }

    public int seconds() {
        return seconds;
    }

    public int stutters() {
        return stutters;
    }

    public StutterAnalysis.Result worst() {
        return worst;
    }

    public StreamReport finish(long wallMs) {
        if (failed) return null;
        flushRecovery(false);
        StutterAnalysis.Result w = worst;
        if (seconds < MIN_SECONDS || w == null || !w.hasIssues()) return null;
        StreamReport r = new StreamReport();
        r.id = UUID.randomUUID().toString();
        r.endedAtMs = wallMs;
        r.seconds = seconds;
        r.height = height;
        r.fps = fps;
        r.videoFormat = videoFormat;
        r.transport = transport;
        r.cause = w.cause;
        r.freezes = w.freezes;
        r.troubleSeconds = w.troubleSeconds;
        r.windowSeconds = w.samples;
        r.pcMs = w.pcMs;
        r.frameLossPct = w.frameLossPct;
        r.packetLossPct = w.packetLossPct;
        r.repairedPct = w.repairedPct;
        r.jitterMs = w.jitterMs;
        r.rttMs = w.rttMs;
        r.decodeMs = w.decodeMs;
        r.frameSendMs = w.frameSendMs;
        r.notShownPct = w.notShownPct;
        r.wifiMbps = w.wifiMbps;
        r.rssiDbm = w.rssiDbm;
        r.refreshes = w.refreshes;
        r.stutters = stutters;
        r.bitrateCuts = bitrateCuts;
        r.lowestKbps = lowestKbps;
        return r;
    }
}

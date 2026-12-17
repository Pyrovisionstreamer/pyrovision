package ca.pyrovision.tv.report;

import java.util.Collection;

public final class StutterAnalysis {
    private StutterAnalysis() {}

    public enum Cause { NETWORK, PC, DECODE, DISPLAY, FREEZE }

    static final float LOSS_VOTE_PCT = 2f;
    static final float JITTER_VOTE_MIN_MS = 8f;
    static final float PC_VOTE_MIN_MS = 12f;
    static final float PC_VOTE_SHARE = 0.9f;
    static final float DECODE_VOTE_MIN_MS = 25f;
    static final float DECODE_VOTE_FRAMES = 2f;
    static final float GPU_DECODE_SHARE = 0.9f;
    static final float SHOWN_DROP = 0.10f;
    static final float SHOWN_FLOOR = 0.70f;
    static final int FREEZE_MIN_COUNT = 3;
    static final int FREEZE_MIN_SECONDS = 8;
    static final float MAX_JUDGED_FPS = 65f;
    static final float SHOWN_SHARE = 0.85f;
    static final float MIN_RECEIVED_FPS = 10f;
    public static final int MIN_CAUSE_VOTES = 3;
    public static final int MIN_TROUBLE_SECONDS = 4;

    public static final class Sample {
        public final long atMs;
        public final float fps;
        public float pcMs = Float.NaN;
        public float frameLossPct = Float.NaN;
        public float packetLossPct = Float.NaN;
        public float repairedPct = Float.NaN;
        public float damagedPct = Float.NaN;
        public float jitterMs = Float.NaN;
        public float rttMs = Float.NaN;
        public float decodeMs = Float.NaN;
        public float frameSendMs = Float.NaN;
        public float receivedFps = Float.NaN;
        public float renderedFps = Float.NaN;
        public float displayHz = Float.NaN;
        public int wifiMbps;
        public int rssiDbm = Integer.MIN_VALUE;
        public int refreshes = -1;
        public boolean gpuDecode;
        public float shownBaseline = Float.NaN;
        public Cause frozen;
        public boolean freezeStart;
        public boolean freezeLong;

        public Sample(long atMs, float fps) {
            this.atMs = atMs;
            this.fps = fps;
        }

        public float budgetMs() {
            return 1000f / (fps > 0 ? fps : 60f);
        }
    }

    public static boolean knownRssi(int dbm) {
        return dbm > -127 && dbm < 0;
    }

    static boolean valid(float v) {
        return !Float.isNaN(v) && !Float.isInfinite(v) && v >= 0;
    }

    static boolean networkVote(Sample s) {
        if (s.frozen != null) return false;
        boolean frames = valid(s.frameLossPct) && s.frameLossPct >= LOSS_VOTE_PCT
                && !(valid(s.packetLossPct) && s.packetLossPct == 0f);
        boolean damaged = valid(s.damagedPct) && s.damagedPct >= LOSS_VOTE_PCT;
        boolean jitter = valid(s.jitterMs) && s.jitterMs >= Math.max(JITTER_VOTE_MIN_MS, s.budgetMs());
        return frames || damaged || jitter;
    }

    static boolean pcVote(Sample s) {
        return valid(s.pcMs) && s.pcMs >= Math.max(PC_VOTE_MIN_MS, PC_VOTE_SHARE * s.budgetMs());
    }

    static boolean decodeVote(Sample s) {
        if (!valid(s.decodeMs)) return false;
        if (s.gpuDecode) return s.decodeMs >= GPU_DECODE_SHARE * s.budgetMs();
        if (!valid(s.receivedFps) || s.receivedFps < MIN_RECEIVED_FPS) return false;
        return s.decodeMs >= Math.max(DECODE_VOTE_MIN_MS, DECODE_VOTE_FRAMES * s.budgetMs());
    }

    static boolean displayVote(Sample s) {
        if (networkVote(s) || !valid(s.receivedFps) || !valid(s.renderedFps)) return false;
        if (!judgedRate(s)) return false;
        float shown = s.renderedFps / s.receivedFps;
        if (shown < SHOWN_FLOOR) return true;
        if (shown >= SHOWN_SHARE) return false;
        return valid(s.shownBaseline) && shown < s.shownBaseline - SHOWN_DROP;
    }

    static boolean judgedRate(Sample s) {
        if (!valid(s.receivedFps) || s.receivedFps < MIN_RECEIVED_FPS) return false;
        if (valid(s.displayHz) && s.displayHz > 0) return s.receivedFps <= s.displayHz * 1.05f;
        return s.receivedFps <= MAX_JUDGED_FPS;
    }

    static float notShownPct(Sample s) {
        if (!valid(s.receivedFps) || !valid(s.renderedFps) || !judgedRate(s)) return Float.NaN;
        return Math.max(0f, (s.receivedFps - s.renderedFps) * 100f / s.receivedFps);
    }

    public static boolean trouble(Sample s) {
        if (s.frozen != null) return true;
        return networkVote(s) || pcVote(s) || decodeVote(s) || displayVote(s);
    }

    public static final class Result {
        public int samples, troubleSeconds;
        public int freezes, longFreezes;

        boolean freezesCount() {
            return freezes >= FREEZE_MIN_COUNT || votes[Cause.FREEZE.ordinal()] > FREEZE_MIN_SECONDS
                    || longFreezes > 0;
        }
        public final int[] votes = new int[Cause.values().length];
        public Cause cause;
        public float pcMs = Float.NaN, frameLossPct = Float.NaN, packetLossPct = Float.NaN,
                repairedPct = Float.NaN, jitterMs = Float.NaN, rttMs = Float.NaN, decodeMs = Float.NaN,
                notShownPct = Float.NaN, frameSendMs = Float.NaN;
        public int wifiMbps, rssiDbm = Integer.MIN_VALUE;
        public int refreshes = -1;

        public int causeVotes() {
            return cause == null ? 0 : votes[cause.ordinal()];
        }

        public boolean hasIssues() {
            return cause != null && troubleSeconds >= MIN_TROUBLE_SECONDS;
        }

        public boolean worseThan(Result o) {
            if (o == null) return true;
            if (hasIssues() != o.hasIssues()) return hasIssues();
            if (troubleSeconds != o.troubleSeconds) return troubleSeconds > o.troubleSeconds;
            return causeVotes() > o.causeVotes();
        }
    }

    private static float max(float a, float b) {
        if (!valid(b)) return a;
        return valid(a) ? Math.max(a, b) : b;
    }

    public static Result analyse(Collection<Sample> window) {
        Result r = new Result();
        for (Sample s : window) {
            r.samples++;
            if (s.frozen != null) {
                r.votes[s.frozen.ordinal()]++;
                if (s.freezeStart && s.frozen == Cause.FREEZE) r.freezes++;
                if (s.freezeLong && s.frozen == Cause.FREEZE) r.longFreezes++;
                r.troubleSeconds++;
                continue;
            }
            boolean any = false;
            if (networkVote(s)) { r.votes[Cause.NETWORK.ordinal()]++; any = true; }
            if (pcVote(s)) { r.votes[Cause.PC.ordinal()]++; any = true; }
            if (decodeVote(s)) { r.votes[Cause.DECODE.ordinal()]++; any = true; }
            if (displayVote(s)) { r.votes[Cause.DISPLAY.ordinal()]++; any = true; }
            if (any) r.troubleSeconds++;
            r.pcMs = max(r.pcMs, s.pcMs);
            r.frameLossPct = max(r.frameLossPct, valid(s.damagedPct) ? Math.max(s.damagedPct,
                    valid(s.frameLossPct) ? s.frameLossPct : 0f) : s.frameLossPct);
            r.packetLossPct = max(r.packetLossPct, s.packetLossPct);
            r.repairedPct = max(r.repairedPct, s.repairedPct);
            r.jitterMs = max(r.jitterMs, s.jitterMs);
            r.rttMs = max(r.rttMs, s.rttMs);
            r.decodeMs = max(r.decodeMs, s.decodeMs);
            r.frameSendMs = max(r.frameSendMs, s.frameSendMs);
            r.notShownPct = max(r.notShownPct, notShownPct(s));
            if (s.wifiMbps > 0) r.wifiMbps = r.wifiMbps > 0 ? Math.min(r.wifiMbps, s.wifiMbps) : s.wifiMbps;
            if (knownRssi(s.rssiDbm)) {
                r.rssiDbm = r.rssiDbm == Integer.MIN_VALUE ? s.rssiDbm : Math.min(r.rssiDbm, s.rssiDbm);
            }
            if (s.refreshes >= 0) r.refreshes = Math.max(0, r.refreshes) + s.refreshes;
        }
        int best = -1;
        for (Cause c : Cause.values()) {
            int v = r.votes[c.ordinal()];
            if (c == Cause.FREEZE && !r.freezesCount()) continue;
            if (v >= MIN_CAUSE_VOTES && v > best) {
                best = v;
                r.cause = c;
            }
        }
        return r;
    }
}

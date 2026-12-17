package ca.pyrovision.tv.stream;

import ca.pyrovision.tv.link.EngineState;

public final class EngineDownWatch {
    public static final long CONFIRM_MS = 3_000;

    public enum Verdict {
        NONE,
        CONFIRM_LATER,
        SAY
    }

    private long armedAt = -1;
    private long firstDownAt = -1;

    public void arm(long nowMs) {
        armedAt = nowMs;
        firstDownAt = -1;
    }

    public void disarm() {
        armedAt = -1;
        firstDownAt = -1;
    }

    public boolean armed() {
        return armedAt >= 0;
    }

    public boolean watching(long nowMs) {
        if (!armed()) return false;
        return nowMs - armedAt <= StreamEnd.WATCH_MS || firstDownAt >= 0 && nowMs - firstDownAt <= CONFIRM_MS * 2;
    }

    public Verdict onState(EngineState state, long readAtMs) {
        if (!armed() || readAtMs < armedAt) return Verdict.NONE;
        long sinceEnd = readAtMs - armedAt;
        if (state == EngineState.RESTARTING) {
            disarm();
            return Verdict.NONE;
        }
        boolean pendingInTime = firstDownAt >= 0 && readAtMs - firstDownAt <= CONFIRM_MS * 2;
        if (sinceEnd > StreamEnd.WATCH_MS && !pendingInTime) {
            disarm();
            return Verdict.NONE;
        }
        if (state == EngineState.RUNNING) {
            firstDownAt = -1;
            return Verdict.NONE;
        }
        if (!state.down()) return Verdict.NONE;
        if (firstDownAt < 0) {
            firstDownAt = readAtMs;
            return Verdict.CONFIRM_LATER;
        }
        if (readAtMs - firstDownAt < CONFIRM_MS) return Verdict.NONE;
        disarm();
        return Verdict.SAY;
    }
}

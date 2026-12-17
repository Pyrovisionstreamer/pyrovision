package ca.pyrovision.tv.stream;

public final class StreamLeft {
    public static final long MAX_AGE_MS = 12L * 60 * 60 * 1000;

    private static int appId;
    private static long leftAt = -1;

    private StreamLeft() {}

    public enum Check {
        GONE,
        OURS,
        OTHER
    }

    public enum QuitResult {
        ENDED(true),
        GONE(true),
        NOT_OURS(true),
        FAILED(false);

        public final boolean forget;

        QuitResult(boolean forget) {
            this.forget = forget;
        }

        public boolean clearsContinue() {
            return this == ENDED || this == GONE;
        }
    }

    public static QuitResult result(Check check, Boolean streamLive, Boolean quit) {
        switch (check) {
            case GONE:
                return QuitResult.GONE;
            case OTHER:
                return QuitResult.NOT_OURS;
            default:
                if (streamLive == null) return QuitResult.FAILED;
                if (streamLive) return QuitResult.NOT_OURS;
                return Boolean.TRUE.equals(quit) ? QuitResult.ENDED : QuitResult.FAILED;
        }
    }

    public static Check check(int currentGame, long nowMs) {
        if (currentGame == 0) return Check.GONE;
        return leftHere(currentGame, nowMs) ? Check.OURS : Check.OTHER;
    }

    public static synchronized void left(int id, long nowMs) {
        if (id == 0) return;
        appId = id;
        leftAt = nowMs;
    }

    public static synchronized void clear() {
        appId = 0;
        leftAt = -1;
    }

    public static synchronized boolean leftHere(int runningGameId, long nowMs) {
        return leftAt >= 0 && runningGameId != 0 && runningGameId == appId
                && nowMs >= leftAt && nowMs - leftAt <= MAX_AGE_MS;
    }

    public static final long LIVE_GRACE_MS = 5_000;

    public static synchronized void observe(int runningGameId, long entryAtMs, boolean streamLive, long statusAtMs) {
        if (leftAt < 0) return;
        if (entryAtMs > leftAt && runningGameId != appId) clear();
        else if (streamLive && statusAtMs >= leftAt + LIVE_GRACE_MS) clear();
    }
}

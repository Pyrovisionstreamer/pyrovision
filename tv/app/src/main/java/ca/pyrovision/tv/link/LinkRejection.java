package ca.pyrovision.tv.link;

public final class LinkRejection {
    private LinkRejection() {}

    public static final long CONFIRM_MS = 30_000;
    public static final long PAIR_AGAIN_MS = 10 * 60_000;

    public enum Verdict {
        FORGET,
        CHECK_AGAIN,
        KEEP,
        PAIR_AGAIN
    }

    public static Verdict judge(String pairedHostId, String helloId, long msSinceFirst, long msSinceOtherHost,
                                long msSearching) {
        if (helloId == null) return Verdict.KEEP;
        boolean noStoredId = pairedHostId == null || pairedHostId.isEmpty();
        if (noStoredId || pairedHostId.equals(helloId)) {
            return msSinceFirst >= CONFIRM_MS ? Verdict.FORGET : Verdict.CHECK_AGAIN;
        }
        return msSinceOtherHost >= PAIR_AGAIN_MS && msSearching >= PAIR_AGAIN_MS ? Verdict.PAIR_AGAIN : Verdict.KEEP;
    }

    public static long nextCheckMs(int retryAfterSec) {
        return retryAfterSec > 0 ? Math.max(CONFIRM_MS, Math.min(retryAfterSec * 1000L, 10 * 60_000L)) : CONFIRM_MS;
    }
}

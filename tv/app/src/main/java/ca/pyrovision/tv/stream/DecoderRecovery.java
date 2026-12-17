package ca.pyrovision.tv.stream;

public final class DecoderRecovery {
    private DecoderRecovery() {}

    public static final int CLIENT_ERROR_DECODER = -107;

    public static final int REFILL_FRAMES = 600;
    public static final long REFILL_MS = 60_000;
    public static final int CRASH_AFTER = 10;

    public static boolean keepWaiting(boolean recoveryDue, int quiescedFlags, int ownFlag) {
        return recoveryDue && (quiescedFlags & ownFlag) != 0;
    }

    public static boolean refill(long framesOutSinceRecovery, long msSinceRecovery) {
        return framesOutSinceRecovery >= REFILL_FRAMES && msSinceRecovery >= REFILL_MS;
    }

    public static boolean reportsCrash(int totalThisStream) {
        return totalThisStream == CRASH_AFTER;
    }

    public static int grownInputSize(long requiredBytes, int capacity, int previousRequest) {
        if (requiredBytes <= capacity || requiredBytes <= previousRequest || requiredBytes > MAX_INPUT_BYTES) {
            return 0;
        }
        return (int) Math.min(Math.max(requiredBytes, capacity * 2L), MAX_INPUT_BYTES);
    }

    static final int MAX_INPUT_BYTES = 64 * 1024 * 1024;
}

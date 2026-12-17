package ca.pyrovision.tv.stream;

public final class AudioRecovery {
    private AudioRecovery() {}

    public static final int LATE_MS = 40;
    public static final long REBUILD_INTERVAL_MS = 1000;

    public static long heldFrames(long framesWritten, int playbackHeadPosition, int bufferFrames) {
        long held = (framesWritten - (playbackHeadPosition & 0xFFFFFFFFL)) & 0xFFFFFFFFL;
        return Math.max(0, Math.min(held, Math.max(0, bufferFrames)));
    }

    public static boolean play(int pendingNetworkMs, long heldFrames, int bufferFrames, int sampleRate) {
        if (pendingNetworkMs < LATE_MS) {
            return true;
        }
        if (sampleRate <= 0 || bufferFrames <= 0) {
            return false;
        }
        long heldMs = heldFrames * 1000L / sampleRate;
        long bufferMs = (long) bufferFrames * 1000L / sampleRate;
        return pendingNetworkMs + heldMs < bufferMs + LATE_MS;
    }

    public static boolean rebuildNow(long nowMs, long lastRebuildMs) {
        return lastRebuildMs < 0 || nowMs - lastRebuildMs >= REBUILD_INTERVAL_MS;
    }
}

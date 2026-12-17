package ca.pyrovision.tv.stream;

public final class VideoSilence {
    public static final long SILENT_MS = 3_000;
    public static final long CHECK_MS = 500;
    public static final long QUIET_MS = 6_000;

    private long lastVideoAt = -1;
    private boolean shown;
    private long quietUntil = Long.MIN_VALUE;

    public void quiet(long now) {
        quietUntil = Math.max(quietUntil, now + QUIET_MS);
    }

    public boolean onVideo(long now) {
        lastVideoAt = now;
        if (!shown) return false;
        shown = false;
        return true;
    }

    public boolean check(long now, boolean watching) {
        if (lastVideoAt < 0 || shown) return false;
        if (!watching || now < quietUntil) {
            lastVideoAt = Math.max(lastVideoAt, now < quietUntil ? quietUntil : now);
            return false;
        }
        if (now - lastVideoAt < SILENT_MS) return false;
        shown = true;
        return true;
    }

    public boolean shown() {
        return shown;
    }
}

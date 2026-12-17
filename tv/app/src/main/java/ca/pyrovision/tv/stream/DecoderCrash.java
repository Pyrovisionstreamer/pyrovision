package ca.pyrovision.tv.stream;

public final class DecoderCrash {
    private DecoderCrash() {}

    public static final long DISPLAY_WINDOW_MS = 5_000;

    public enum Verdict {
        COUNT,
        STREAM_ENDING,
        DISPLAY_LOST
    }

    public static Verdict classify(boolean streamEnding, boolean television, long nowMs,
                                   long lastDisplayEventMs, boolean displayOff) {
        if (streamEnding) return Verdict.STREAM_ENDING;
        if (television) {
            boolean recent = lastDisplayEventMs >= 0 && nowMs >= lastDisplayEventMs
                    && nowMs - lastDisplayEventMs <= DISPLAY_WINDOW_MS;
            if (displayOff || recent) return Verdict.DISPLAY_LOST;
        }
        return Verdict.COUNT;
    }
}

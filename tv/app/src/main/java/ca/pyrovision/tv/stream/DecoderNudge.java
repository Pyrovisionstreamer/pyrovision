package ca.pyrovision.tv.stream;

import java.util.Locale;
import java.util.concurrent.atomic.AtomicLongArray;

public final class DecoderNudge {
    public static final String MODE_ON = "nudge";
    public static final String MODE_OFF = "no-nudge";
    public static final boolean AUTO_HOLDING_DECODERS = true;
    static final String MSTAR_PREFIX = "OMX.MS.";

    private DecoderNudge() {
    }

    public static boolean holdsFrame(String decoderName) {
        return decoderName != null && decoderName.startsWith(MSTAR_PREFIX);
    }

    public static boolean wanted(String tailMode, String decoderName) {
        String mode = tailMode == null ? "" : tailMode.trim().toLowerCase(Locale.ROOT);
        if (mode.equals(MODE_ON)) {
            return true;
        }
        if (mode.equals(MODE_OFF) || runsExperiment(mode)) {
            return false;
        }
        return AUTO_HOLDING_DECODERS && holdsFrame(decoderName);
    }

    static boolean runsExperiment(String mode) {
        return DecoderTail.forMode(mode, true) != null || DecoderTail.pushFor(mode, true) != null
                || DecoderTail.pushesDuplicate(mode);
    }

    public static float lossPercent(int framesLost, int frames, int nudges) {
        int pictures = frames + nudges;
        return pictures > 0 ? (float) framesLost / pictures * 100 : 0;
    }

    public static final class PtsRing {
        private final AtomicLongArray pts;
        private int next;

        public PtsRing(int size) {
            pts = new AtomicLongArray(size);
            for (int i = 0; i < size; i++) {
                pts.set(i, Long.MIN_VALUE);
            }
        }

        public void add(long ptsUs) {
            pts.set(next, ptsUs);
            next = (next + 1) % pts.length();
        }

        public boolean contains(long ptsUs) {
            for (int i = 0; i < pts.length(); i++) {
                if (pts.get(i) == ptsUs) return true;
            }
            return false;
        }
    }
}

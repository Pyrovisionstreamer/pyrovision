package ca.pyrovision.tv.stream;

public final class BitrateUnits {
    public static final int DEFAULT_FEC_PERCENT = 20;
    public static final int HIGH_AUDIO_THRESHOLD_KBPS = 15000;

    public final boolean pyrowave;
    public final int fecPercent;
    public final int audioKbps;

    public BitrateUnits(boolean pyrowave, int fecPercent, int audioKbps) {
        this.pyrowave = pyrowave;
        this.fecPercent = fecPercent;
        this.audioKbps = audioKbps;
    }

    public static BitrateUnits forSession(boolean pyrowave, int startAskKbps, int channels) {
        boolean hq = startAskKbps >= HIGH_AUDIO_THRESHOLD_KBPS;
        return new BitrateUnits(pyrowave, DEFAULT_FEC_PERCENT, (hq ? 256 : 96) * Math.max(1, channels));
    }

    public int encoderKbps(int askKbps) {
        if (askKbps <= 0) return 0;
        long x = askKbps;
        if (!pyrowave && fecPercent <= 80) {
            x = (long) (x / (100.f / (100 - fecPercent)));
        }
        if (pyrowave) {
            x -= (audioKbps * 3L + 1) / 2;
            x -= 500;
        } else {
            x -= Math.min(audioKbps, x / 5);
            x -= Math.min(500, x / 10);
        }
        return (int) Math.max(1, x);
    }

    public int liveKbps(int askKbps) {
        if (askKbps <= 0) return 0;
        return pyrowave ? askKbps : encoderKbps(askKbps);
    }

    public int askForLive(int liveKbps) {
        if (liveKbps <= 0) return 0;
        return pyrowave ? liveKbps : askForEncoder(liveKbps);
    }

    public int askForEncoder(int encoderKbps) {
        if (encoderKbps <= 0) return 0;
        int lo = 1, hi = Math.max(2, encoderKbps * 2 + 4000);
        while (encoderKbps(hi) < encoderKbps) hi *= 2;
        while (lo < hi) {
            int mid = lo + (hi - lo) / 2;
            if (encoderKbps(mid) >= encoderKbps) hi = mid;
            else lo = mid + 1;
        }
        return lo;
    }
}

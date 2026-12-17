package ca.pyrovision.tv.stream;

import java.util.List;
import java.util.Locale;

public final class DisplayModes {
    private DisplayModes() {}

    public static final class Mode {
        public final int id, width, height;
        public final float hz;

        public Mode(int id, int width, int height, float hz) {
            this.id = id;
            this.width = width;
            this.height = height;
            this.hz = hz;
        }

        @Override
        public String toString() {
            return String.format(Locale.ROOT, "%dx%d@%.2f", width, height, hz);
        }
    }

    public static final String MATCH_STREAM_KEY = "pyro_match_stream_resolution";

    public static Mode matchStream(List<Mode> modes, Mode chosen, int streamWidth, int streamHeight) {
        if (chosen == null) return null;
        if (chosen.width == streamWidth && chosen.height == streamHeight) return chosen;
        Mode best = null;
        for (Mode m : modes) {
            if (m.width != streamWidth || m.height != streamHeight) continue;
            if (Math.round(m.hz) != Math.round(chosen.hz)) continue;
            if (best == null || (exact(m.hz) && !exact(best.hz))) best = m;
        }
        return best != null ? best : chosen;
    }

    static boolean is120(float hz) {
        return Math.round(hz) == 120;
    }

    static boolean exact(float hz) {
        return Math.abs(hz - Math.round(hz)) < 0.02f;
    }

    public static Mode prefer120(List<Mode> modes, Mode chosen, int streamFps, boolean mayReduceRefreshRate) {
        if (chosen == null || mayReduceRefreshRate || streamFps <= 0 || streamFps > 60 || 120 % streamFps != 0) {
            return chosen;
        }
        if (is120(chosen.hz) && exact(chosen.hz)) return chosen;
        Mode best = is120(chosen.hz) ? chosen : null;
        for (Mode m : modes) {
            if (m.width != chosen.width || m.height != chosen.height || !is120(m.hz)) continue;
            if (best == null || (exact(m.hz) && !exact(best.hz))) best = m;
        }
        return best != null ? best : chosen;
    }
}

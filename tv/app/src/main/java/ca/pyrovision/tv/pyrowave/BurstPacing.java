package ca.pyrovision.tv.pyrowave;

import ca.pyrovision.tv.settings.Prefs;

public final class BurstPacing {
    public static final String FILE = "pyro_pacing";

    static final double LOWER_AT = 0.002;
    static final double RELAX_AT = 0.0002;
    static final long MIN_FRAMES = 3600;
    static final long RELAX_FRAMES = 36_000;
    static final int FIRST_PACE_MBPS = 240;
    static final int MIN_PACE_MBPS = 160;
    static final double STEP = 0.67;
    static final int DEFAULT_FROM_MBPS = 400;

    private BurstPacing() {}

    public static int next(int paceMbps, long frames, long partialFrames) {
        if (frames < MIN_FRAMES) return paceMbps;
        double rate = (double) partialFrames / frames;
        if (rate >= LOWER_AT) {
            if (paceMbps == 0) return FIRST_PACE_MBPS;
            return Math.max(MIN_PACE_MBPS, (int) Math.round(paceMbps * STEP / 10.0) * 10);
        }
        if (paceMbps > 0 && rate <= RELAX_AT && frames >= RELAX_FRAMES) {
            int up = (int) Math.round(paceMbps / STEP / 10.0) * 10;
            return up >= DEFAULT_FROM_MBPS ? 0 : up;
        }
        return paceMbps;
    }

    public static final class Counter {
        private double frames;
        private double partial;

        public void add(double receivedFps, double damagedPercent) {
            if (!(receivedFps > 0)) return;
            frames += receivedFps;
            if (damagedPercent > 0) partial += receivedFps * damagedPercent / 100.0;
        }

        public long frames() { return Math.round(frames); }
        public long partialFrames() { return Math.round(partial); }
    }

    public static final class Memory {
        private final Prefs prefs;

        public Memory(Prefs prefs) {
            this.prefs = prefs;
        }

        public int get(String network) {
            if (network == null) return 0;
            try {
                return Math.max(0, Integer.parseInt(prefs.getString(network, "0")));
            } catch (NumberFormatException e) {
                return 0;
            }
        }

        public void put(String network, int paceMbps) {
            if (network != null) prefs.putString(network, Integer.toString(Math.max(0, paceMbps)));
        }

        public int move(String from, String to) {
            return from == null || to == null ? 0 : ca.pyrovision.tv.stream.NetworkKey.moveString(prefs, from, to);
        }
    }
}

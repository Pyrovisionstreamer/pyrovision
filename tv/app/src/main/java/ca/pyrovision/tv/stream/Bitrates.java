package ca.pyrovision.tv.stream;

import ca.pyrovision.tv.link.LinkStore;
import ca.pyrovision.tv.pyrowave.PyroModes;

public final class Bitrates {
    private Bitrates() {}

    private static final int[] NORMAL_KBPS = {
            20000, 30000, 40000, 50000, 60000, 80000, 100000, SessionSettings.MAX_ASK_KBPS};
    private static final int[] PYROWAVE_KBPS = {80000, 100000, 150000, 200000, 300000, 400000, PyroModes.ENGINE_MAX_KBPS};

    public static int[] normal(int saved) {
        return normal(SessionSettings.MAX_ASK_KBPS, saved);
    }

    public static int[] normal(int maxKbps, int saved) {
        return list(NORMAL_KBPS, 0, maxKbps, saved);
    }

    public static int[] pyroWave(int floorKbps, int maxKbps, int saved) {
        return list(PYROWAVE_KBPS, floorKbps, maxKbps, saved);
    }

    private static int[] list(int[] presets, int floorKbps, int maxKbps, int saved) {
        java.util.TreeSet<Integer> out = new java.util.TreeSet<>();
        out.add(LinkStore.BITRATE_AUTO);
        for (int kbps : presets) {
            if (kbps >= floorKbps && kbps <= maxKbps) out.add(kbps);
        }
        out.add(saved);
        return out.stream().mapToInt(Integer::intValue).toArray();
    }

    public static int used(int mode, boolean pyroWave, int floorKbps, int maxKbps) {
        boolean otherFormats = pyroWave ? mode < floorKbps : mode > SessionSettings.MAX_ASK_KBPS;
        if (isAuto(mode) || otherFormats) return LinkStore.BITRATE_AUTO;
        return Math.min(mode, maxKbps);
    }

    public static boolean isAuto(int mode) {
        return mode == LinkStore.BITRATE_AUTO;
    }
}

package ca.pyrovision.tv.stream;

import ca.pyrovision.tv.link.LinkStore;

public final class Bitrates {
    private Bitrates() {}

    public static final int[] PRESETS_KBPS = {
            LinkStore.BITRATE_AUTO, 20000, 30000, 40000, 50000, 60000, 80000, 100000};

    public static boolean isAuto(int mode) {
        return mode == LinkStore.BITRATE_AUTO;
    }
}

package ca.pyrovision.tv.stream;

public final class PadCombos {
    public static final long GUIDE_PRESS_MS = 120;

    public static final long PAD_READY_MS = 1000;

    private PadCombos() {
    }

    public static short withPad(int activeMask, short number) {
        return (short) (activeMask | (1 << number));
    }

    public static boolean hasPad(int activeMask, short number) {
        return (activeMask & (1 << number)) != 0;
    }

    public static short firstPad(int activeMask) {
        int m = activeMask & 0xFFFF;
        return m == 0 ? 0 : (short) Integer.numberOfTrailingZeros(m);
    }
}

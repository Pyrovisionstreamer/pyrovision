package ca.pyrovision.tv.stream;

public final class PadDriverNotice {
    public static final String SERVERINFO_TAG = "PyrovisionPadDriver";

    private boolean noted;
    private boolean padUsed;

    public static boolean pcHasNone(String tagText) {
        return tagText != null && tagText.trim().equals("0");
    }

    public synchronized boolean padUsed(boolean pcHasNone) {
        padUsed = true;
        return noteIfDue(pcHasNone);
    }

    public synchronized boolean pcKnown(boolean pcHasNone) {
        return noteIfDue(pcHasNone);
    }

    private boolean noteIfDue(boolean pcHasNone) {
        if (!padUsed || !pcHasNone || noted) return false;
        noted = true;
        return true;
    }
}

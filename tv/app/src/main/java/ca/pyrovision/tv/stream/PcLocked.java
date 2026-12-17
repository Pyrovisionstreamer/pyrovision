package ca.pyrovision.tv.stream;

public final class PcLocked {
    public static final int LAUNCH_REFUSED = 412;

    private PcLocked() {}

    public static boolean launchRefused(int statusCode) {
        return statusCode == LAUNCH_REFUSED;
    }
}

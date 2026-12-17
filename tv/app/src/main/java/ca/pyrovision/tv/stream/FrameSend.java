package ca.pyrovision.tv.stream;

public final class FrameSend {
    private FrameSend() {}

    public static long frameUs(long firstPacketUs, long lastPacketUs) {
        if (firstPacketUs <= 0 || lastPacketUs <= 0) return -1;
        return Math.max(0, lastPacketUs - firstPacketUs);
    }

    public static float averageMs(long sumUs, int frames) {
        return frames > 0 ? sumUs / 1000f / frames : Float.NaN;
    }

    public static String number(float ms) {
        return LatencyGrade.format(ms);
    }
}

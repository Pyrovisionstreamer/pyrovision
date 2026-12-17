package ca.pyrovision.tv.stream;

public final class Av1Watch {
    private Av1Watch() {}

    public static int maxInputBytes(int width, int height, int bitrateKbps, int fps) {
        long pixels = (long) Math.max(0, width) * Math.max(0, height);
        long tenFrames = fps > 0 ? (long) Math.max(0, bitrateKbps) * 1000 / 8 / fps * 10 : 0;
        long bytes = Math.max(pixels, tenFrames);
        return (int) Math.min(32L << 20, Math.max(2L << 20, bytes));
    }
}

package ca.pyrovision.tv.ui;

public final class TvScale {
    public static final float SMALL = 1.17f;
    public static final float MEDIUM = 1.1f;
    static final double SMALL_BELOW_INCHES = 42;
    static final double MEDIUM_BELOW_INCHES = 49;
    static final float MAX_TEXT_SCALE = 1.3f;

    private static final double MIN_INCHES = 20;
    private static final double MAX_INCHES = 120;
    private static final double MAX_DPI_DIFFERENCE = 0.05;
    private static final float[] PLACEHOLDER_DPI = {160, 213, 240, 320};

    private TvScale() {}

    public static double inches(int modeWidth, int modeHeight, float xdpi, float ydpi, int densityDpi) {
        if (modeWidth <= 0 || modeHeight <= 0 || !(xdpi > 0) || !(ydpi > 0)) return 0;
        if (placeholder(xdpi, densityDpi) || placeholder(ydpi, densityDpi)) return 0;
        if (Math.abs(xdpi - ydpi) > MAX_DPI_DIFFERENCE * Math.min(xdpi, ydpi)) return 0;
        double inches = Math.hypot(modeWidth / xdpi, modeHeight / ydpi);
        return inches >= MIN_INCHES && inches <= MAX_INCHES ? inches : 0;
    }

    public static float forSize(double inches, float fontScale) {
        if (inches <= 0 || inches >= MEDIUM_BELOW_INCHES) return 1f;
        float scale = inches < SMALL_BELOW_INCHES ? SMALL : MEDIUM;
        return fontScale > 0 ? Math.max(1f, Math.min(scale, MAX_TEXT_SCALE / fontScale)) : scale;
    }

    private static boolean placeholder(float dpi, int densityDpi) {
        if (dpi == densityDpi) return true;
        for (float p : PLACEHOLDER_DPI) if (dpi == p) return true;
        return false;
    }
}

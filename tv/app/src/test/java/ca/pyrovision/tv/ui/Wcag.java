package ca.pyrovision.tv.ui;

/** WCAG 2 contrast of the app's colours. */
public final class Wcag {
    private Wcag() {}

    public static double contrast(int a, int b) {
        double la = luminance(a), lb = luminance(b);
        return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
    }

    /** {@code fg} drawn at {@code alpha} over the opaque {@code bg}. */
    public static int over(int fg, int bg, float alpha) {
        int out = 0xFF;
        for (int shift = 16; shift >= 0; shift -= 8) {
            out = out << 8 | Math.round((fg >> shift & 0xFF) * alpha + (bg >> shift & 0xFF) * (1 - alpha));
        }
        return out;
    }

    private static double luminance(int c) {
        return 0.2126 * linear(c >> 16 & 0xFF) + 0.7152 * linear(c >> 8 & 0xFF) + 0.0722 * linear(c & 0xFF);
    }

    private static double linear(int channel) {
        double v = channel / 255.0;
        return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
    }
}

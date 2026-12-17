package ca.pyrovision.tv.stream;

import java.util.Locale;

public enum LatencyGrade {
    GREAT("Great", 0xFF7CF5A8, 0xFF2F5A42, 0xEB15241C),
    OK("OK", 0xFFFFC46B, 0xFF5E4A26, 0xEB241D12),
    LAGGY("Laggy", 0xFFFF6B7A, 0xFF63303A, 0xEB261519),
    UNKNOWN("Measuring", 0xFFC9BECC, 0xFF3A2F40, 0xEB1D171F);

    public static final double GREAT_BELOW_MS = 10.0;
    public static final double OK_BELOW_MS = 20.0;

    public final String label;
    public final int textColor;
    public final int borderColor;
    public final int fillColor;

    LatencyGrade(String label, int textColor, int borderColor, int fillColor) {
        this.label = label;
        this.textColor = textColor;
        this.borderColor = borderColor;
        this.fillColor = fillColor;
    }

    public static LatencyGrade of(double totalMs) {
        if (Double.isNaN(totalMs) || totalMs <= 0) return UNKNOWN;
        if (totalMs < GREAT_BELOW_MS) return GREAT;
        if (totalMs < OK_BELOW_MS) return OK;
        return LAGGY;
    }

    public static String format(double ms) {
        if (Double.isNaN(ms)) return "–";
        if (ms < 10) return String.format(Locale.US, "%.1f", ms);
        return String.format(Locale.US, "%.0f", ms);
    }
}

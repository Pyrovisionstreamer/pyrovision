package ca.pyrovision.tv.stream;

import java.util.Locale;

public final class AmlogicHevc {
    private AmlogicHevc() {}

    static String lower(String decoderName) {
        return decoderName == null ? "" : decoderName.toLowerCase(Locale.ROOT);
    }

    public static boolean isAmlogic(String decoderName) {
        String n = lower(decoderName);
        return n.startsWith("omx.amlogic") || n.startsWith("c2.amlogic");
    }

    public static boolean noHevcRfi(String decoderName) {
        return isAmlogic(decoderName);
    }

    public static boolean omitsLowLatency(String mimeType, String decoderName, boolean fireTv) {
        return "video/hevc".equals(mimeType) && !fireTv && lower(decoderName).startsWith("c2.amlogic");
    }
}

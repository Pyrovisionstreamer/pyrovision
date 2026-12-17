package ca.pyrovision.tv.stream;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Locale;

public final class DecoderTail {
    public static final String FILE = "decoder-tail.txt";

    static final byte[] HEVC_AUD = {0, 0, 0, 1, 0x46, 0x01, 0x50};
    static final byte[] HEVC_RSV10 = {0, 0, 0, 1, 0x14, 0x01, (byte) 0xC0};
    static final byte[] HEVC_U48 = {0, 0, 0, 1, 0x60, 0x01, (byte) 0x80};
    static final byte[] H264_AUD = {0, 0, 0, 1, 0x09, (byte) 0xF0};
    static final byte[] H264_U24 = {0, 0, 0, 1, 0x18, (byte) 0x80};

    private DecoderTail() {
    }

    public static byte[] forMode(String mode, boolean hevc) {
        if (mode == null) {
            return null;
        }
        switch (mode.trim().toLowerCase(Locale.ROOT)) {
            case "aud":
                return (hevc ? HEVC_AUD : H264_AUD).clone();
            case "u48":
                return (hevc ? HEVC_U48 : H264_U24).clone();
            default:
                return null;
        }
    }

    public static byte[] pushFor(String mode, boolean hevc) {
        if (mode == null) {
            return null;
        }
        switch (mode.trim().toLowerCase(Locale.ROOT)) {
            case "push-aud":
                return (hevc ? HEVC_AUD : H264_AUD).clone();
            case "push-empty":
                return new byte[0];
            case "push-rsv":
                return hevc ? HEVC_RSV10.clone() : null;
            default:
                return null;
        }
    }

    public static boolean pushesDuplicate(String mode) {
        return mode != null && mode.trim().toLowerCase(Locale.ROOT).startsWith("push-dup");
    }

    public static long dupOffsetUs(String mode, int fps) {
        String m = mode == null ? "" : mode.trim().toLowerCase(Locale.ROOT);
        return (m.equals("push-dup-mid") || m.equals("push-dup-fr120")) && fps > 0 ? 500_000L / fps : 1;
    }

    public static boolean showsDuplicate(String mode) {
        return mode != null && mode.trim().equalsIgnoreCase("push-dup-show");
    }

    public static int decoderFrameRate(String mode, int fps) {
        return mode != null && mode.trim().equalsIgnoreCase("push-dup-fr120") ? fps * 2 : fps;
    }

    public static String readMode(File dir) {
        if (dir == null) {
            return null;
        }
        File f = new File(dir, FILE);
        if (!f.isFile()) {
            return null;
        }
        try {
            return new String(Files.readAllBytes(f.toPath()), StandardCharsets.US_ASCII).trim();
        } catch (IOException e) {
            return null;
        }
    }

    public static String nalTypes(byte[] data, int length, boolean hevc) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i + 3 < length; i++) {
            if (data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1) {
                int header = data[i + 3] & 0xFF;
                int type = hevc ? (header >> 1) & 0x3F : header & 0x1F;
                if (sb.length() > 0) {
                    sb.append(',');
                }
                sb.append(type);
                i += 3;
            }
        }
        return sb.toString();
    }
}

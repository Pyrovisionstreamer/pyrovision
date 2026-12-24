package ca.pyrovision.tv.stream;

import android.content.Context;
import android.text.SpannableStringBuilder;
import android.text.Spanned;
import android.text.style.ForegroundColorSpan;
import android.text.style.RelativeSizeSpan;

import ca.pyrovision.tv.R;

public final class GpuMemory {
    public static final int LAUNCH_REFUSED = 507;
    public static final int TERMINATED = 0x8007000E;

    private GpuMemory() {}

    public static boolean launchRefused(int statusCode) {
        return statusCode == LAUNCH_REFUSED;
    }

    public static boolean terminated(int errorCode) {
        return errorCode == TERMINATED;
    }

    public static String hostDetail(String statusMessage) {
        if (statusMessage == null) return null;
        for (String sentence : statusMessage.trim().split("(?<=[.!?])\\s+")) {
            for (int i = 0; i < sentence.length(); i++) {
                if (Character.isDigit(sentence.charAt(i))) return sentence;
            }
        }
        return null;
    }

    public static CharSequence message(Context c, String format, String hostDetail) {
        String body = format != null ? c.getString(R.string.pyro_gpu_memory_msg_format, format)
                : c.getString(R.string.pyro_gpu_memory_msg);
        if (hostDetail == null) return body;
        SpannableStringBuilder b = new SpannableStringBuilder(body).append("\n\n");
        int start = b.length();
        b.append(hostDetail);
        b.setSpan(new RelativeSizeSpan(0.85f), start, b.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        b.setSpan(new ForegroundColorSpan(c.getColor(R.color.pyro_text_muted)), start, b.length(),
                Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        return b;
    }
}

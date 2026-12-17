package ca.pyrovision.tv.stream;

import android.content.Context;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;

public final class Pacing {
    public static final String LATENCY = "latency";
    public static final String SMOOTH = "balanced";

    private Pacing() {}

    @SuppressWarnings("deprecation")
    public static String current(Context c) {
        return android.preference.PreferenceManager.getDefaultSharedPreferences(c)
                .getString(PreferenceConfiguration.FRAME_PACING_PREF_STRING, LATENCY);
    }

    @SuppressWarnings("deprecation")
    public static void set(Context c, String value) {
        android.preference.PreferenceManager.getDefaultSharedPreferences(c).edit()
                .putString(PreferenceConfiguration.FRAME_PACING_PREF_STRING, value).apply();
    }

    public static int labelRes(String value) {
        if (value == null) return R.string.pyro_pacing_latency;
        switch (value) {
            case "balanced": return R.string.pyro_pacing_balanced;
            case "cap-fps": return R.string.pyro_pacing_cap;
            case "smoothness": return R.string.pyro_pacing_smooth;
            default: return R.string.pyro_pacing_latency;
        }
    }

    public static boolean isSmooth(String value) {
        return value != null && !LATENCY.equals(value);
    }
}

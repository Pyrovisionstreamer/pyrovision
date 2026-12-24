package ca.pyrovision.tv.link;

import android.app.UiModeManager;
import android.content.Context;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.hardware.display.DisplayManager;
import android.util.DisplayMetrics;
import android.view.Display;

import ca.pyrovision.tv.core.LimeLog;

public final class DeviceKind {
    private static final int TABLET_DP = 600;

    private DeviceKind() {}

    /** "tv", "phone" or "tablet"; null when the screen's size can't be read or it is a Chromebook. */
    static String of(Context context) {
        try {
            if (television(context)) return "tv";
            PackageManager pm = context.getPackageManager();
            if (pm.hasSystemFeature("android.hardware.type.pc") || pm.hasSystemFeature("org.chromium.arc")) return null;
            // Not a Configuration: a split window's is smaller
            Display d = context.getSystemService(DisplayManager.class).getDisplay(Display.DEFAULT_DISPLAY);
            if (d == null) return null;
            DisplayMetrics m = new DisplayMetrics();
            d.getRealMetrics(m);
            return handheld(m.widthPixels, m.heightPixels, m.density);
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: no device kind: " + e);
            return null;
        }
    }

    private static boolean television(Context context) {
        PackageManager pm = context.getPackageManager();
        if (pm.hasSystemFeature(PackageManager.FEATURE_TELEVISION)
                || pm.hasSystemFeature(PackageManager.FEATURE_LEANBACK)
                || pm.hasSystemFeature("amazon.hardware.fire_tv")) return true;
        UiModeManager mode = context.getSystemService(UiModeManager.class);
        return mode != null && mode.getCurrentModeType() == Configuration.UI_MODE_TYPE_TELEVISION;
    }

    static String handheld(int widthPx, int heightPx, float density) {
        int side = Math.min(widthPx, heightPx);
        if (side <= 0 || !(density > 0)) return null;
        return side / density >= TABLET_DP ? "tablet" : "phone";
    }
}

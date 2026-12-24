package ca.pyrovision.tv.ui;

import android.app.Activity;
import android.content.Context;
import android.content.pm.PackageManager;
import android.view.View;
import android.widget.TextView;

import ca.pyrovision.tv.BuildConfig;
import ca.pyrovision.tv.R;

public final class TouchUi {
    public static final String DEBUG_TV_PROP = "debug.pyro.tv";

    private TouchUi() {}

    public static boolean touchOnly(boolean touchscreen, boolean television) {
        return touchscreen && !television;
    }

    public static boolean touchOnly(Context c) {
        if (debugTvStandIn()) return false;
        PackageManager pm = c.getPackageManager();
        return touchOnly(pm.hasSystemFeature(PackageManager.FEATURE_TOUCHSCREEN),
                pm.hasSystemFeature(PackageManager.FEATURE_TELEVISION)
                        || pm.hasSystemFeature(PackageManager.FEATURE_LEANBACK));
    }

    /** Gives a view tapped with a finger at least the touch target's size. */
    public static void fingerSize(TextView t, boolean touch) {
        if (!touch) return;
        int px = t.getResources().getDimensionPixelSize(R.dimen.pyro_touch_target);
        t.setMinHeight(px);
        t.setMinWidth(px);
    }

    public static void backButton(Activity a) {
        if (!touchOnly(a)) return;
        View back = a.findViewById(R.id.back);
        back.setVisibility(View.VISIBLE);
        back.setContentDescription(a.getString(R.string.pyro_back));
        back.setOnClickListener(v -> a.onBackPressed());
    }

    public static boolean debugTvStandIn() {
        return BuildConfig.DEBUG && "1".equals(systemProperty(DEBUG_TV_PROP));
    }

    public static int settingsHint(boolean touch) {
        return touch ? R.string.pyro_settings_hint_touch : R.string.pyro_settings_hint;
    }

    public static int sliderHint(boolean touch) {
        return touch ? R.string.pyro_settings_slider_hint_touch : R.string.pyro_settings_slider_hint;
    }

    public static int renameHint(boolean touch) {
        return touch ? R.string.pyro_menu_rename_hint_touch : R.string.pyro_menu_rename_hint;
    }

    public static int quitHelp(boolean touch) {
        return touch ? R.string.pyro_menu_quit_help_touch : R.string.pyro_menu_quit_help;
    }

    public static int quitSharedMsg(boolean touch) {
        return touch ? R.string.pyro_quit_shared_msg_touch : R.string.pyro_quit_shared_msg;
    }

    public static int quitSharedMsgUnnamed(boolean touch) {
        return touch ? R.string.pyro_quit_shared_msg_unnamed_touch : R.string.pyro_quit_shared_msg_unnamed;
    }

    public static int helpStreamMenu(boolean touch) {
        return touch ? R.string.pyro_help_stream_menu_touch : R.string.pyro_help_stream_menu;
    }

    public static boolean alwaysShowHelp(boolean touch) {
        return touch;
    }

    public static boolean streamMenuButton(boolean touch, boolean tvControlsShown) {
        return touch && !tvControlsShown;
    }

    public static boolean onScreenKeyboardRow(boolean touch) {
        return touch;
    }

    private static String systemProperty(String name) {
        try {
            Class<?> sp = Class.forName("android.os.SystemProperties");
            return (String) sp.getMethod("get", String.class).invoke(null, name);
        } catch (Exception e) {
            return null;
        }
    }
}

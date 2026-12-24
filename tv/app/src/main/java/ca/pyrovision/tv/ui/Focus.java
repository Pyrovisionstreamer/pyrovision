package ca.pyrovision.tv.ui;

import android.content.Context;
import android.graphics.Outline;
import android.provider.Settings;
import android.view.View;
import android.view.ViewOutlineProvider;
import android.view.animation.OvershootInterpolator;

import ca.pyrovision.tv.R;

public final class Focus {
    private Focus() {}

    public static boolean reduceMotion(Context c) {
        try {
            return Settings.Global.getFloat(c.getContentResolver(),
                    Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f;
        } catch (Exception e) {
            return false;
        }
    }

    public static void lift(View v, float scale, View.OnFocusChangeListener extra) {
        final float density = v.getResources().getDisplayMetrics().density;
        final int glow = v.getContext().getColor(R.color.pyro_bubblegum);
        v.setOutlineSpotShadowColor(glow);
        v.setOutlineAmbientShadowColor(glow);
        v.setOnFocusChangeListener((view, hasFocus) -> {
            float s = hasFocus ? scale : 1f;
            float z = hasFocus ? 14 * density : 0;
            view.animate().cancel();
            if (reduceMotion(view.getContext())) {
                view.setScaleX(s);
                view.setScaleY(s);
                view.setTranslationZ(z);
            } else {
                view.animate().scaleX(s).scaleY(s).translationZ(z)
                        .setDuration(200).setInterpolator(new OvershootInterpolator(1.6f)).start();
            }
            if (extra != null) extra.onFocusChange(view, hasFocus);
        });
    }

    /** Lays a lifted view flat while a dialog lies over it; {@link #liftAgain} undoes it. */
    public static void settle(View v) {
        v.animate().cancel();
        v.setScaleX(1f);
        v.setScaleY(1f);
        v.setTranslationZ(0);
    }

    public static void liftAgain(View v) {
        View.OnFocusChangeListener l = v.getOnFocusChangeListener();
        if (l != null && v.isFocused()) l.onFocusChange(v, true);
    }

    public static void lift(View v) {
        lift(v, 1.06f, null);
    }

    public static void roundCorners(View v, float radiusDp) {
        final float r = radiusDp * v.getResources().getDisplayMetrics().density;
        v.setOutlineProvider(new ViewOutlineProvider() {
            @Override
            public void getOutline(View view, Outline outline) {
                outline.setRoundRect(0, 0, view.getWidth(), view.getHeight(), r);
            }
        });
        v.setClipToOutline(true);
    }
}

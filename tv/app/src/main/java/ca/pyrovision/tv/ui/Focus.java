package ca.pyrovision.tv.ui;

import android.content.Context;
import android.graphics.Outline;
import android.provider.Settings;
import android.view.View;
import android.view.ViewOutlineProvider;
import android.view.animation.OvershootInterpolator;

public final class Focus {
    public static final int BUBBLEGUM = 0xFFFF8FC7;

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
        v.setOutlineSpotShadowColor(BUBBLEGUM);
        v.setOutlineAmbientShadowColor(BUBBLEGUM);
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

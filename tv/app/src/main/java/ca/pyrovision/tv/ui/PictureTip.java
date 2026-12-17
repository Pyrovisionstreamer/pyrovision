package ca.pyrovision.tv.ui;

import android.content.Context;
import android.hardware.display.DisplayManager;
import android.media.tv.TvInputInfo;
import android.media.tv.TvInputManager;
import android.view.Display;

import ca.pyrovision.tv.R;

public final class PictureTip {
    public enum Kind {
        GAME_MODE,
        GAME_MODE_BY_HAND,
        PICTURE_SETTINGS,
        NONE
    }

    private PictureTip() {}

    public static Kind choose(boolean touchOnly, boolean minimalPostProcessing, boolean tvPanel) {
        if (touchOnly) return Kind.NONE;
        if (minimalPostProcessing) return Kind.GAME_MODE;
        return tvPanel ? Kind.PICTURE_SETTINGS : Kind.GAME_MODE_BY_HAND;
    }

    public static int title(Kind k) {
        switch (k) {
            case GAME_MODE:
            case GAME_MODE_BY_HAND: return R.string.pyro_game_mode_title;
            case PICTURE_SETTINGS: return R.string.pyro_picture_tip_title;
            default: return 0;
        }
    }

    public static int message(Kind k) {
        switch (k) {
            case GAME_MODE: return R.string.pyro_game_mode_msg;
            case GAME_MODE_BY_HAND: return R.string.pyro_game_mode_by_hand_msg;
            case PICTURE_SETTINGS: return R.string.pyro_picture_tip_msg;
            default: return 0;
        }
    }

    public static int helpSentence(Kind k) {
        switch (k) {
            case GAME_MODE:
            case GAME_MODE_BY_HAND: return R.string.pyro_help_delay_game_mode;
            case PICTURE_SETTINGS: return R.string.pyro_help_delay_picture;
            default: return 0;
        }
    }

    public static boolean minimalPostProcessing(Context context) {
        try {
            DisplayManager dm = (DisplayManager) context.getSystemService(Context.DISPLAY_SERVICE);
            Display d = dm != null ? dm.getDisplay(Display.DEFAULT_DISPLAY) : null;
            return d != null && d.isMinimalPostProcessingSupported();
        } catch (RuntimeException e) {
            return false;
        }
    }

    public static boolean hasHdmiInputs(Context context) {
        try {
            TvInputManager tim = (TvInputManager) context.getSystemService(Context.TV_INPUT_SERVICE);
            if (tim == null) return false;
            for (TvInputInfo info : tim.getTvInputList()) {
                if (info.getType() == TvInputInfo.TYPE_HDMI) return true;
            }
            return false;
        } catch (RuntimeException e) {
            return false;
        }
    }

    public static Kind forDevice(Context context) {
        return choose(TouchUi.touchOnly(context), minimalPostProcessing(context), hasHdmiInputs(context));
    }
}

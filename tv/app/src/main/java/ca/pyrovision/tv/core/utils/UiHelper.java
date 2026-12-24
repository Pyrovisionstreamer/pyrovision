package ca.pyrovision.tv.core.utils;

import android.app.Activity;
import android.app.GameManager;
import android.app.GameState;
import android.app.LocaleManager;
import android.app.UiModeManager;
import android.content.Context;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Insets;
import android.hardware.display.DisplayManager;
import android.os.Build;
import android.os.LocaleList;
import android.util.DisplayMetrics;
import android.view.Display;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowManager;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;
import ca.pyrovision.tv.ui.TvScale;

import java.util.Locale;

public class UiHelper {

    private static final int TV_VERTICAL_PADDING_DP = 15;
    private static final int TV_HORIZONTAL_PADDING_DP = 15;

    private static double tvInches;

    private static void setGameModeStatus(Context context, boolean streaming, boolean interruptible) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            try {
                GameManager gameManager = context.getSystemService(GameManager.class);
                if (gameManager == null) {
                    return;
                }

                if (streaming) {
                    gameManager.setGameState(new GameState(false, interruptible ? GameState.MODE_GAMEPLAY_INTERRUPTIBLE : GameState.MODE_GAMEPLAY_UNINTERRUPTIBLE));
                } else {
                    gameManager.setGameState(new GameState(false, GameState.MODE_NONE));
                }
            } catch (Throwable t) {
            }
        }
    }

    public static void notifyStreamConnecting(Context context) {
        setGameModeStatus(context, true, true);
    }

    public static void notifyStreamConnected(Context context) {
        setGameModeStatus(context, true, false);
    }

    public static void notifyStreamEnteringPiP(Context context) {
        setGameModeStatus(context, true, true);
    }

    public static void notifyStreamExitingPiP(Context context) {
        setGameModeStatus(context, true, false);
    }

    public static void notifyStreamEnded(Context context) {
        setGameModeStatus(context, false, false);
    }

    // Before super.attachBaseContext: Fire OS reads the activity's resources in there, and after
    // that an override throws
    public static void applyTvScale(Activity activity, Context base) {
        PackageManager pm = base.getPackageManager();
        if (!pm.hasSystemFeature(PackageManager.FEATURE_TELEVISION)
                && !pm.hasSystemFeature(PackageManager.FEATURE_LEANBACK)) {
            return;
        }
        Configuration system = base.getResources().getConfiguration();
        if (tvInches == 0) tvInches = readTvInches(base, system.densityDpi);
        float scale = TvScale.forSize(tvInches, system.fontScale);
        if (scale == 1f) return;
        Configuration scaled = new Configuration();
        scaled.densityDpi = Math.round(system.densityDpi * scale);
        try {
            activity.applyOverrideConfiguration(scaled);
        } catch (IllegalStateException e) {
            LimeLog.warning("Pyrovision: drawn at the normal size: " + e);
            return;
        }
        LimeLog.info("Pyrovision: " + activity.getClass().getSimpleName() + " drawn at " + scale
                + ", density " + system.densityDpi + " -> " + scaled.densityDpi);
    }

    private static double readTvInches(Context base, int densityDpi) {
        try {
            // Through base this would ask the activity, which has no context yet
            DisplayManager dm = base.getApplicationContext().getSystemService(DisplayManager.class);
            Display d = dm != null ? dm.getDisplay(Display.DEFAULT_DISPLAY) : null;
            if (d == null) return 0;
            DisplayMetrics m = new DisplayMetrics();
            d.getRealMetrics(m);
            Display.Mode mode = d.getMode();
            double inches = TvScale.inches(mode.getPhysicalWidth(), mode.getPhysicalHeight(), m.xdpi, m.ydpi, densityDpi);
            LimeLog.info("Pyrovision: TV " + mode.getPhysicalWidth() + "x" + mode.getPhysicalHeight()
                    + ", dpi " + m.xdpi + " x " + m.ydpi + ", density " + densityDpi
                    + (inches > 0 ? ": " + inches + " inches" : ": size unknown"));
            return inches;
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: no TV size: " + e);
            return 0;
        }
    }

    public static void setLocale(Activity activity)
    {
        String locale = PreferenceConfiguration.readPreferences(activity).language;
        String[] offered = activity.getResources().getStringArray(R.array.language_values);
        if (!PreferenceConfiguration.languageOffered(locale, offered)) {
            LimeLog.info("Pyrovision: the language " + locale + " is no longer offered; using the TV's");
            PreferenceConfiguration.completeLanguagePreferenceMigration(activity);
            locale = PreferenceConfiguration.DEFAULT_LANGUAGE;
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            LocaleManager localeManager = activity.getSystemService(LocaleManager.class);
            LocaleList app = localeManager != null ? localeManager.getApplicationLocales() : LocaleList.getEmptyLocaleList();
            for (int i = 0; i < app.size(); i++) {
                if (!PreferenceConfiguration.languageOffered(app.get(i).toLanguageTag(), offered)) {
                    LimeLog.info("Pyrovision: the per-app language " + app.toLanguageTags()
                            + " is no longer offered; using the TV's");
                    localeManager.setApplicationLocales(LocaleList.getEmptyLocaleList());
                    break;
                }
            }
        }
        if (!locale.equals(PreferenceConfiguration.DEFAULT_LANGUAGE)) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                LocaleManager localeManager = activity.getSystemService(LocaleManager.class);
                localeManager.setApplicationLocales(LocaleList.forLanguageTags(locale));
                PreferenceConfiguration.completeLanguagePreferenceMigration(activity);
            }
            else {
                Configuration config = new Configuration(activity.getResources().getConfiguration());

                if (locale.contains("-"))
                {
                    config.locale = new Locale(locale.substring(0, locale.indexOf('-')),
                            locale.substring(locale.indexOf('-') + 1));
                }
                else
                {
                    config.locale = new Locale(locale);
                }

                activity.getResources().updateConfiguration(config, activity.getResources().getDisplayMetrics());
            }
        }
    }

    public static void applyStatusBarPadding(View view) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            view.setOnApplyWindowInsetsListener(new View.OnApplyWindowInsetsListener() {
                @Override
                public WindowInsets onApplyWindowInsets(View view, WindowInsets windowInsets) {
                    view.setPadding(view.getPaddingLeft(),
                            view.getPaddingTop(),
                            view.getPaddingRight(),
                            windowInsets.getTappableElementInsets().bottom);
                    return windowInsets;
                }
            });
            view.requestApplyInsets();
        }
    }

    public static void notifyNewRootView(final Activity activity)
    {
        View rootView = activity.findViewById(android.R.id.content);
        UiModeManager modeMgr = (UiModeManager) activity.getSystemService(Context.UI_MODE_SERVICE);

        setGameModeStatus(activity, false, false);

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            activity.getWindow().getAttributes().layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        }

        if (modeMgr.getCurrentModeType() == Configuration.UI_MODE_TYPE_TELEVISION) {
            float scale = activity.getResources().getDisplayMetrics().density;
            int verticalPaddingPixels = (int) (TV_VERTICAL_PADDING_DP*scale + 0.5f);
            int horizontalPaddingPixels = (int) (TV_HORIZONTAL_PADDING_DP*scale + 0.5f);

            rootView.setPadding(horizontalPaddingPixels, verticalPaddingPixels,
                    horizontalPaddingPixels, verticalPaddingPixels);
        }
        else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            activity.findViewById(android.R.id.content).setOnApplyWindowInsetsListener(new View.OnApplyWindowInsetsListener() {
                @Override
                public WindowInsets onApplyWindowInsets(View view, WindowInsets windowInsets) {
                    Insets tappableInsets = windowInsets.getTappableElementInsets();
                    view.setPadding(tappableInsets.left,
                            tappableInsets.top,
                            tappableInsets.right,
                            0);

                    if (tappableInsets.bottom != 0) {
                        activity.getWindow().addFlags(WindowManager.LayoutParams.FLAG_TRANSLUCENT_NAVIGATION);
                    }
                    else {
                        activity.getWindow().clearFlags(WindowManager.LayoutParams.FLAG_TRANSLUCENT_NAVIGATION);
                    }

                    return windowInsets;
                }
            });

            activity.getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }

    public static final String DECODER_TOMBSTONE_PREFS = "DecoderTombstone";
}

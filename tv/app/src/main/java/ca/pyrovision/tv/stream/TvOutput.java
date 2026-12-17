package ca.pyrovision.tv.stream;

import android.app.Activity;
import android.app.Presentation;
import android.content.Context;
import android.content.pm.PackageManager;
import android.hardware.display.DisplayManager;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Display;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.FrameLayout;

import ca.pyrovision.tv.BuildConfig;
import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.ui.StreamView;

public final class TvOutput {
    private TvOutput() {}

    public static ExternalDisplay.Decision decide(Activity activity, boolean lostTvThisSession) {
        ExternalDisplay.Inputs in = new ExternalDisplay.Inputs();
        PackageManager pm = activity.getPackageManager();
        in.television = pm.hasSystemFeature(PackageManager.FEATURE_TELEVISION)
                || pm.hasSystemFeature(PackageManager.FEATURE_LEANBACK);
        in.lostTvThisSession = lostTvThisSession;
        in.allowOverlay = BuildConfig.DEBUG;
        in.settingOn = android.preference.PreferenceManager.getDefaultSharedPreferences(activity)
                .getBoolean(ExternalDisplay.PREF_KEY, ExternalDisplay.PREF_DEFAULT);
        if (!in.television) {
            try {
                DisplayManager dm = (DisplayManager) activity.getSystemService(Context.DISPLAY_SERVICE);
                for (Display d : dm.getDisplays()) {
                    ExternalDisplay.Info info = info(d);
                    in.displays.add(info);
                    LimeLog.info("Pyrovision: display " + info);
                }
            } catch (RuntimeException e) {
                LimeLog.warning("Pyrovision: could not list displays: " + e);
            }
        }
        ExternalDisplay.Decision decision = ExternalDisplay.decide(in);
        LimeLog.info("Pyrovision: " + decision);
        return decision;
    }

    static ExternalDisplay.Info info(Display d) {
        ExternalDisplay.Info i = new ExternalDisplay.Info();
        i.id = d.getDisplayId();
        i.name = d.getName();
        i.isDefault = i.id == Display.DEFAULT_DISPLAY;
        i.flags = d.getFlags();
        i.state = d.getState();
        i.type = ExternalDisplay.typeFromDescription(d.toString());
        Display.Mode cur = d.getMode();
        for (Display.Mode m : d.getSupportedModes()) {
            DisplayModes.Mode dm = mode(m);
            i.modes.add(dm);
            if (m.getModeId() == cur.getModeId()) i.current = dm;
        }
        return i;
    }

    public static DisplayModes.Mode mode(Display.Mode m) {
        return new DisplayModes.Mode(m.getModeId(), m.getPhysicalWidth(), m.getPhysicalHeight(), m.getRefreshRate());
    }

    public static Display display(Context context, ExternalDisplay.Decision decision) {
        if (decision == null || !decision.external) return null;
        DisplayManager dm = (DisplayManager) context.getSystemService(Context.DISPLAY_SERVICE);
        return dm.getDisplay(decision.display.id);
    }

    public interface LostListener {
        void onTvLost(String why);
    }

    public static final class Screen extends Presentation {
        private final LostListener lost;
        private final DisplayManager displayManager;
        private final int displayId;
        private final Handler main = new Handler(Looper.getMainLooper());
        private StreamView streamView;
        private boolean closing;
        private boolean reported;
        private boolean removed;

        private final DisplayManager.DisplayListener listener = new DisplayManager.DisplayListener() {
            @Override
            public void onDisplayAdded(int id) {
            }

            @Override
            public void onDisplayRemoved(int id) {
                if (id != displayId) return;
                removed = true;
                reportLost("display removed");
            }

            @Override
            public void onDisplayChanged(int id) {
                if (id != displayId) return;
                Display d = displayManager.getDisplay(id);
                if (d == null) return;
                LimeLog.info("Pyrovision: TV display " + id + " now " + mode(d.getMode())
                        + ", state " + d.getState());
                if (d.getState() == Display.STATE_OFF) reportLost("display off");
            }
        };

        public Screen(Activity outer, Display display, LostListener lost) {
            super(outer, display);
            this.lost = lost;
            this.displayId = display.getDisplayId();
            this.displayManager = (DisplayManager) outer.getSystemService(Context.DISPLAY_SERVICE);
        }

        @Override
        protected void onCreate(Bundle savedInstanceState) {
            super.onCreate(savedInstanceState);
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                    | WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                    | WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
                    | WindowManager.LayoutParams.FLAG_FULLSCREEN);
            FrameLayout root = new FrameLayout(getContext());
            root.setBackgroundColor(0xFF000000);
            streamView = new StreamView(getContext());
            FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT,
                    android.view.Gravity.CENTER);
            root.addView(streamView, lp);
            setContentView(root);
            displayManager.registerDisplayListener(listener, main);
        }

        public StreamView streamView() {
            if (streamView == null) create();
            return streamView;
        }

        @Override
        public void onDisplayRemoved() {
            removed = true;
            reportLost("presentation display removed");
            super.onDisplayRemoved();
        }

        @Override
        public void cancel() {
            if (!closing && !removed) {
                Display d = displayManager.getDisplay(displayId);
                if (d != null && d.getState() == Display.STATE_ON) {
                    LimeLog.info("Pyrovision: TV display " + displayId + " changed to " + mode(d.getMode())
                            + "; keeping the stream's window");
                    return;
                }
            }
            super.cancel();
        }

        @Override
        public void onStop() {
            displayManager.unregisterDisplayListener(listener);
            super.onStop();
            if (!closing) reportLost("presentation closed");
        }

        public void close() {
            closing = true;
            try {
                dismiss();
            } catch (RuntimeException e) {
                LimeLog.warning("Pyrovision: TV window close: " + e);
            }
        }

        private void reportLost(String why) {
            if (closing || reported) return;
            reported = true;
            main.post(() -> lost.onTvLost(why));
        }
    }
}

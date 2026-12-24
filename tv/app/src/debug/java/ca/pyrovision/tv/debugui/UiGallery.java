package ca.pyrovision.tv.debugui;

import android.app.Activity;
import android.graphics.drawable.GradientDrawable;
import android.os.Bundle;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.TextView;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.utils.Dialog;
import ca.pyrovision.tv.core.utils.SpinnerDialog;
import ca.pyrovision.tv.link.LinkManager;
import ca.pyrovision.tv.link.LinkModels;

public class UiGallery extends Activity {
    private ca.pyrovision.tv.stream.StreamOverlay overlay;

    @Override
    public boolean dispatchKeyEvent(android.view.KeyEvent event) {
        if (overlay != null && overlay.dispatchKey(event)) return true;
        return super.dispatchKeyEvent(event);
    }
    @Override
    protected void attachBaseContext(android.content.Context base) {
        ca.pyrovision.tv.core.utils.UiHelper.applyTvScale(this, base);
        super.attachBaseContext(base);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.activity_game);
        FrameLayout root = (FrameLayout) findViewById(android.R.id.content);
        GradientDrawable fakeGame = new GradientDrawable(GradientDrawable.Orientation.TL_BR,
                new int[]{0xFF1B3A6B, 0xFF0D1424});
        root.setBackground(fakeGame);
        findViewById(R.id.surfaceView).setVisibility(View.INVISIBLE);

        String screen = getIntent().getStringExtra("screen");
        if (screen == null) screen = "spinner";
        switch (screen) {
            case "spinner":
                SpinnerDialog.displayDialog(this, getString(R.string.conn_establishing_title),
                        getString(R.string.conn_starting, "video stream establishment"), true);
                break;
            case "error":
                Dialog.displayDialog(this, getString(R.string.conn_error_title),
                        getString(R.string.conn_error_msg_code, "video stream establishment", -1) + "\n\n"
                                + getString(R.string.check_ports_msg) + "\nUDP 47998", true);
                break;
            case "cant_open":
                ca.pyrovision.tv.ui.PyroDialogs.cantOpen(this, getString(R.string.pyro_status_failed, "Discord"),
                        getString(R.string.pyro_link_error_no_host), this::finish, this::finish);
                break;
            case "gpu_memory":
            case "gpu_memory_ended": {
                String detail = screen.equals("gpu_memory") ? ca.pyrovision.tv.stream.GpuMemory.hostDetail(
                        "Not enough graphics memory on the PC: about 412 MB free, a stream needs about 600 MB."
                                + " Lower the game's texture quality or close other programs, then try again.") : null;
                Dialog.displayDialog(this, getString(R.string.pyro_gpu_memory_title),
                        ca.pyrovision.tv.stream.GpuMemory.message(this, null, detail), false, this::finish);
                break;
            }
            case "menu":
            case "menu_other":
            case "menu_full":
            case "menu_sources":
            case "cards":
            case "quit": {
                if (screen.startsWith("menu_") && !"menu_other".equals(screen)) sampleSources();
                ca.pyrovision.tv.stream.StreamOverlay o = new ca.pyrovision.tv.stream.StreamOverlay(this,
                        new ca.pyrovision.tv.stream.StreamOverlay.Host() {
                            @Override
                            public boolean superDispatchKeyEvent(android.view.KeyEvent event) {
                                return UiGallery.super.dispatchKeyEvent(event);
                            }

                            @Override
                            public void restartStream(int bitrateKbps, int width, int height, boolean autoStepped,
                                                      boolean noLive) {

                            }

                            @Override
                            public void quitSession() {
                                finish();
                            }

                            @Override
                            public void focusStream() {
                            }
                        }, root, ca.pyrovision.tv.stream.SessionSettings.apply(this,
                                ca.pyrovision.tv.core.preferences.PreferenceConfiguration.readPreferences(this), getIntent()),
                        1920, 1080, 40000, true, null, null, !"menu_other".equals(screen));
                overlay = o;
                if ("cards".equals(screen)) {
                    ca.pyrovision.tv.stream.StreamCards cards = o.cards();
                    cards.setReady(true);
                    cards.notice("connection", getString(R.string.poor_connection_msg), R.color.pyro_amber, null, 0);
                    cards.notice(getString(R.string.stream_no_hdr_device));
                    cards.notice("mode", getString(R.string.pyro_mode_card_down_res, "1080p"), R.color.pyro_text,
                            getString(R.string.pyro_mode_card_remote_hint), 60_000);
                } else if ("quit".equals(screen)) {
                    root.postDelayed(() -> {
                        o.openMenu();
                        o.askQuit();
                    }, 1500);
                } else if ("menu_full".equals(screen)) {
                    root.postDelayed(() -> {
                        o.openMenu();
                        showEveryRow();
                    }, 1500);
                } else if ("menu_sources".equals(screen)) {
                    root.postDelayed(() -> {
                        o.openMenu();
                        getCurrentFocus().performClick();
                    }, 1500);
                } else {
                    root.postDelayed(o::openMenu, 1500);
                }
                break;
            }
            case "overlays":
            default: {
                TextView perf = findViewById(R.id.performanceOverlay);
                perf.setText("Video stream: 1920x1080 60.00 FPS\nDecoder: OMX.amlogic.hevc.decoder\n"
                        + "Incoming frame rate from network: 59.98 FPS\nRendering frame rate: 59.97 FPS\n"
                        + "Frames dropped by your network connection: 0.00%\n"
                        + "Average network latency: 1 ms (variance: 0 ms)\nAverage decoding time: 2.70 ms");
                perf.setVisibility(View.VISIBLE);
                ca.pyrovision.tv.stream.StreamCards cards = new ca.pyrovision.tv.stream.StreamCards(this, root, false);
                cards.setReady(true);
                cards.notice("connection", getString(R.string.poor_connection_msg), R.color.pyro_amber, null, 0);
                break;
            }
        }
    }

    private static Object field(Class<?> type, Object of, String name, Object value) {
        try {
            java.lang.reflect.Field f = type.getDeclaredField(name);
            f.setAccessible(true);
            if (value != null) f.set(of, value);
            return f.get(of);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    private void sampleSources() {
        java.util.List<LinkModels.App> apps = java.util.Arrays.asList(
                new LinkModels.App("a1", "Balatro", LinkModels.App.RUNNING, null, null),
                new LinkModels.App("a2", "Hades II", "stopped", null, null));
        java.util.List<LinkModels.Display> displays = java.util.Arrays.asList(
                new LinkModels.Display("d1", "Desk left", "", "DP-1", 3840, 2160, 60, false, null),
                new LinkModels.Display("d2", "Desk right", "", "DP-2", 2560, 1440, 144, false, null));
        java.util.List<LinkModels.Program> programs = new java.util.ArrayList<>();
        for (String name : new String[]{"Discord", "Firefox", "foot", "Files", "Text editor", "Music", "Calculator"}) {
            programs.add(new LinkModels.Program("p" + programs.size(), name, name + " - a window title that is long",
                    name, name.equals("Discord"), null));
        }
        field(LinkManager.class, LinkManager.get(this), "lastSources",
                new LinkModels.Sources(displays, programs, apps, null));
    }

    private void showEveryRow() {
        showEveryRow((android.view.ViewGroup) field(
                ca.pyrovision.tv.stream.StreamOverlay.class, overlay, "menu", null));
    }

    private void showEveryRow(android.view.ViewGroup rows) {
        for (int i = 0; i < rows.getChildCount(); i++) {
            View row = rows.getChildAt(i);
            // It takes the place of What to show, which has sample sources here
            if (row instanceof TextView && getString(R.string.pyro_menu_no_link).contentEquals(((TextView) row).getText())) {
                continue;
            }
            if (row instanceof android.view.ViewGroup) showEveryRow((android.view.ViewGroup) row);
            if (row.getVisibility() != View.GONE) continue;
            row.setVisibility(View.VISIBLE);
            if (row instanceof TextView && ((TextView) row).length() == 0) {
                ((TextView) row).setText(row.isFocusable() ? getString(R.string.pyro_mode_menu_reconnect, "1080p")
                        : getString(R.string.pyro_menu_focus_desk_monitor));
            }
        }
    }

    @Override
    protected void onDestroy() {
        if (overlay != null) overlay.onStop();
        SpinnerDialog.closeDialogs(this);
        Dialog.closeDialogs();
        super.onDestroy();
    }
}

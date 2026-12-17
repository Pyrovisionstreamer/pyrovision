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

public class UiGallery extends Activity {
    private ca.pyrovision.tv.stream.StreamOverlay overlay;

    @Override
    public boolean dispatchKeyEvent(android.view.KeyEvent event) {
        if (overlay != null && overlay.dispatchKey(event)) return true;
        return super.dispatchKeyEvent(event);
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
            case "gpu_memory":
            case "gpu_memory_ended": {
                String detail = screen.equals("gpu_memory") ? ca.pyrovision.tv.stream.GpuMemory.hostDetail(
                        "Not enough graphics memory on the PC: about 412 MB free, a stream needs about 600 MB."
                                + " Lower the game's texture quality or close other programs, then try again.") : null;
                Dialog.displayDialog(this, getString(R.string.pyro_gpu_memory_title),
                        ca.pyrovision.tv.stream.GpuMemory.message(this, detail), false, this::finish);
                break;
            }
            case "menu":
            case "menu_other":
            case "cards":
            case "quit": {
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

    @Override
    protected void onDestroy() {
        if (overlay != null) overlay.onStop();
        SpinnerDialog.closeDialogs(this);
        Dialog.closeDialogs();
        super.onDestroy();
    }
}

package ca.pyrovision.tv.update;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.net.Uri;
import android.os.Bundle;
import android.util.DisplayMetrics;
import android.view.View;
import android.widget.ImageView;
import android.widget.TextView;

import ca.pyrovision.tv.BuildConfig;
import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.utils.UiHelper;
import ca.pyrovision.tv.link.LinkModels.TvUpdate;
import ca.pyrovision.tv.settings.AndroidPrefs;
import ca.pyrovision.tv.ui.Focus;
import ca.pyrovision.tv.ui.TouchUi;

public class UpdateActivity extends Activity {

    private final ca.pyrovision.tv.ui.DpadEcho dpadEcho = new ca.pyrovision.tv.ui.DpadEcho();

    @Override
    public boolean dispatchKeyEvent(android.view.KeyEvent event) {
        if (dpadEcho.drop(event)) {
            return true;
        }
        return super.dispatchKeyEvent(event);
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (!hasFocus) {
            dpadEcho.reset();
        }
    }
    private static final String EXTRA_CODE = "ca.pyrovision.tv.update.Code";
    private static final String EXTRA_NAME = "ca.pyrovision.tv.update.Name";
    private static final String EXTRA_NOTES = "ca.pyrovision.tv.update.Notes";
    private static final String EXTRA_URL = "ca.pyrovision.tv.update.Url";
    private static final int QR_DP = 240;
    public static final float QR_MAX_SCREEN = 240 / 540f;

    public static Intent intent(Context c, TvUpdate u) {
        return new Intent(c, UpdateActivity.class)
                .putExtra(EXTRA_CODE, u.versionCode)
                .putExtra(EXTRA_NAME, u.versionName)
                .putExtra(EXTRA_NOTES, u.notes)
                .putExtra(EXTRA_URL, u.pageUrl);
    }

    public static TvUpdateNotice notice(Context c) {
        return new TvUpdateNotice(new AndroidPrefs(c.getApplicationContext()
                .getSharedPreferences(TvUpdateNotice.FILE, Context.MODE_PRIVATE)), BuildConfig.VERSION_CODE,
                BuildConfig.UPDATE_NOTICES);
    }

    static String shortUrl(String url) {
        return url.startsWith("https://") ? url.substring("https://".length()) : url;
    }

    @Override
    protected void attachBaseContext(Context base) {
        UiHelper.applyTvScale(this, base);
        super.attachBaseContext(base);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        UiHelper.setLocale(this);
        if (!BuildConfig.UPDATE_NOTICES) {
            finish();
            return;
        }
        Intent in = getIntent();
        String url = ca.pyrovision.tv.link.LinkJson.checkedPageUrl(in.getStringExtra(EXTRA_URL));
        String name = in.getStringExtra(EXTRA_NAME);
        if (url == null || !ca.pyrovision.tv.link.LinkJson.isOwnReleasePage(url) || name == null) {
            finish();
            return;
        }
        final TvUpdate update = new TvUpdate(in.getIntExtra(EXTRA_CODE, 0), name,
                in.getStringExtra(EXTRA_NOTES) != null ? in.getStringExtra(EXTRA_NOTES) : "", url);
        boolean touch = TouchUi.touchOnly(this);
        setContentView(R.layout.pyro_activity_update);
        TouchUi.backButton(this);

        ((TextView) findViewById(R.id.updateTitle)).setText(getString(R.string.pyro_update_title, update.versionName));
        ((TextView) findViewById(R.id.updateHave)).setText(getString(R.string.pyro_update_have, BuildConfig.VERSION_NAME));
        if (update.notes.isEmpty()) {
            findViewById(R.id.updateNotesTitle).setVisibility(View.GONE);
            findViewById(R.id.updateNotesScroll).setVisibility(View.INVISIBLE);
        } else {
            ((TextView) findViewById(R.id.updateNotes)).setText(update.notes);
        }

        TextView address = findViewById(R.id.updateUrl);
        address.setText(shortUrl(update.pageUrl));
        ImageView qr = findViewById(R.id.updateQr);
        TextView first = findViewById(R.id.updateFirst);
        if (touch) {
            qr.setVisibility(View.GONE);
            ((TextView) findViewById(R.id.updateScanHint)).setText(R.string.pyro_update_open_hint_touch);
            address.setTextIsSelectable(true);
            first.setText(R.string.pyro_update_open);
            first.setOnClickListener(v -> openPage(update.pageUrl));
        } else {
            try {
                DisplayMetrics m = getResources().getDisplayMetrics();
                int px = Math.round(Math.min(QR_DP * m.density, m.heightPixels * QR_MAX_SCREEN));
                Bitmap code = QrImage.bitmap(QrImage.encode(update.pageUrl), px);
                code.setDensity(m.densityDpi);
                qr.setImageBitmap(code);
            } catch (RuntimeException e) {
                LimeLog.warning("Pyrovision: no QR code for the release page: " + e);
                qr.setVisibility(View.GONE);
            }
            first.setOnClickListener(v -> finish());
        }
        TextView hide = findViewById(R.id.updateHide);
        TouchUi.fingerSize(first, touch);
        TouchUi.fingerSize(hide, touch);
        hide.setOnClickListener(v -> {
            notice(this).hide(update);
            finish();
        });
        for (View b : new View[]{first, hide}) Focus.lift(b, 1.05f, null);
        first.requestFocus();
    }

    private void openPage(String url) {
        try {
            startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
        } catch (ActivityNotFoundException e) {
            LimeLog.info("Pyrovision: no browser for the release page");
        }
    }
}

package ca.pyrovision.tv.licences;

import android.app.Activity;
import android.os.Bundle;
import android.text.TextUtils;
import android.view.KeyEvent;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

import ca.pyrovision.tv.BuildConfig;
import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.utils.UiHelper;
import ca.pyrovision.tv.ui.Focus;
import ca.pyrovision.tv.ui.PyroRows;
import ca.pyrovision.tv.ui.TouchUi;

public class LicencesActivity extends Activity {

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
    private final List<View> rows = new ArrayList<>();
    private final Map<String, String> texts = new HashMap<>();
    private List<LicenceIndex.Component> components = new ArrayList<>();
    private ScrollView textScroll;
    private TextView name;
    private TextView meta;
    private TextView about;
    private TextView pending;
    private TextView body;
    private int selected = -1;

    @Override
    protected void attachBaseContext(android.content.Context base) {
        UiHelper.applyTvScale(this, base);
        super.attachBaseContext(base);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        UiHelper.setLocale(this);
        setContentView(R.layout.pyro_activity_licences);
        TouchUi.backButton(this);
        ((TextView) findViewById(R.id.licencesHint)).setText(TouchUi.touchOnly(this)
                ? R.string.pyro_licences_hint_touch : R.string.pyro_licences_hint);
        textScroll = findViewById(R.id.licencesTextScroll);
        name = findViewById(R.id.licencesName);
        meta = findViewById(R.id.licencesMeta);
        about = findViewById(R.id.licencesAbout);
        pending = findViewById(R.id.licencesPending);
        body = findViewById(R.id.licencesText);
        textScroll.setOnKeyListener(this::onTextKey);

        try {
            components = LicenceIndex.parse(asset(LicenceIndex.FILE));
        } catch (Exception e) {
            LimeLog.warning("Licences: " + e);
            name.setText(R.string.pyro_licences_title);
            body.setText(R.string.pyro_licences_broken);
            return;
        }
        LinearLayout list = findViewById(R.id.licencesList);
        for (int i = 0; i < components.size(); i++) {
            final int index = i;
            LicenceIndex.Component c = components.get(i);
            View row = PyroRows.row(list, c.name, c.licence, 0, v -> {
                show(index);
                enterText();
            });
            Focus.lift(row, 1.012f, (v, hasFocus) -> {
                if (hasFocus) show(index);
            });
            row.setOnKeyListener((v, keyCode, event) -> {
                if (keyCode == KeyEvent.KEYCODE_DPAD_RIGHT && event.getAction() == KeyEvent.ACTION_DOWN) {
                    show(index);
                    enterText();
                    return true;
                }
                return false;
            });
            rows.add(row);
        }
        if (!rows.isEmpty()) {
            show(0);
            rows.get(0).requestFocus();
        }
    }

    @Override
    public void onBackPressed() {
        if (textScroll.hasFocus() && selected >= 0) {
            rows.get(selected).requestFocus();
            return;
        }
        super.onBackPressed();
    }

    private boolean onTextKey(View v, int keyCode, KeyEvent event) {
        if (event.getAction() != KeyEvent.ACTION_DOWN) return false;
        switch (keyCode) {
            case KeyEvent.KEYCODE_DPAD_LEFT:
                if (selected >= 0) rows.get(selected).requestFocus();
                return true;
            case KeyEvent.KEYCODE_PAGE_DOWN:
            case KeyEvent.KEYCODE_CHANNEL_DOWN:
            case KeyEvent.KEYCODE_MEDIA_FAST_FORWARD:
                textScroll.pageScroll(View.FOCUS_DOWN);
                return true;
            case KeyEvent.KEYCODE_PAGE_UP:
            case KeyEvent.KEYCODE_CHANNEL_UP:
            case KeyEvent.KEYCODE_MEDIA_REWIND:
                textScroll.pageScroll(View.FOCUS_UP);
                return true;
            case KeyEvent.KEYCODE_DPAD_UP:
                return !textScroll.canScrollVertically(-1);
            case KeyEvent.KEYCODE_DPAD_DOWN:
                return !textScroll.canScrollVertically(1);
            default:
                return false;
        }
    }

    private void enterText() {
        textScroll.requestFocus();
    }

    private void show(int index) {
        if (index == selected) return;
        if (selected >= 0) rows.get(selected).setSelected(false);
        selected = index;
        rows.get(index).setSelected(true);
        LicenceIndex.Component c = components.get(index);

        name.setText(c.name);
        List<String> parts = new ArrayList<>();
        String version = c.app ? BuildConfig.VERSION_NAME : c.version;
        if (!version.isEmpty()) parts.add(getString(R.string.pyro_licences_version, version));
        parts.add(getString(R.string.pyro_licences_licence, c.licence));
        if (!c.url.isEmpty()) parts.add(c.url);
        meta.setText(TextUtils.join(" · ", parts));
        about.setText(c.about);
        about.setVisibility(c.about.isEmpty() ? View.GONE : View.VISIBLE);
        pending.setText(c.isPending() ? getString(R.string.pyro_licences_pending, c.pending) : "");
        pending.setVisibility(c.isPending() ? View.VISIBLE : View.GONE);
        body.setText(text(c));
        textScroll.scrollTo(0, 0);
    }

    private String text(LicenceIndex.Component c) {
        StringBuilder sb = new StringBuilder();
        for (String file : c.files) {
            if (c.files.size() > 1) {
                if (sb.length() > 0) sb.append("\n\n");
                sb.append("──── ").append(file).append(" ────\n\n");
            }
            sb.append(fileText(file).trim()).append('\n');
        }
        return sb.toString();
    }

    private String fileText(String file) {
        String cached = texts.get(file);
        if (cached != null) return cached;
        String t;
        try {
            t = asset(LicenceIndex.DIR + "/" + file);
        } catch (IOException e) {
            LimeLog.warning("Licences: " + file + ": " + e);
            t = getString(R.string.pyro_licences_unreadable, file);
        }
        texts.put(file, t);
        return t;
    }

    private String asset(String path) throws IOException {
        try (InputStream in = getAssets().open(path)) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[16384];
            int n;
            while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
            return new String(out.toByteArray(), StandardCharsets.UTF_8);
        }
    }
}

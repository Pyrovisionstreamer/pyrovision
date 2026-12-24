package ca.pyrovision.tv.core.preferences;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.media.MediaCodecInfo;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Vibrator;
import android.preference.PreferenceManager;
import android.provider.Settings;
import android.util.DisplayMetrics;
import android.util.Range;
import android.view.Display;
import android.view.DisplayCutout;
import android.view.KeyEvent;
import android.view.LayoutInflater;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import ca.pyrovision.tv.BuildConfig;
import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.binding.input.virtual_controller.VirtualControllerConfigurationLoader;
import ca.pyrovision.tv.core.binding.video.MediaCodecHelper;
import ca.pyrovision.tv.core.utils.UiHelper;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

import ca.pyrovision.tv.HomeActivity;
import ca.pyrovision.tv.link.LinkStore;
import ca.pyrovision.tv.settings.AndroidPrefs;
import ca.pyrovision.tv.settings.Caps;
import ca.pyrovision.tv.settings.Section;
import ca.pyrovision.tv.settings.Setting;
import ca.pyrovision.tv.settings.SettingsCatalog;
import ca.pyrovision.tv.settings.SettingsLogic;
import ca.pyrovision.tv.ui.Focus;
import ca.pyrovision.tv.ui.PyroDialogs;
import ca.pyrovision.tv.ui.TouchUi;

public class StreamSettings extends Activity implements SettingsLogic.Text {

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
    private static final String STATE_SECTION = "section";
    public static final int RAIL_FULL_HEIGHT_DP = 516;
    public static final int RAIL_LOW_ITEM_DP = 36;
    public static final int RAIL_LOW_PAD_DP = 8;
    public static final int RAIL_LOW_GAP_DP = 2;
    public static final String EXTRA_SHOW_HELP = "ca.pyrovision.tv.ShowHelp";

    private PreferenceConfiguration previousPrefs;
    private SettingsLogic logic;
    private Caps caps;
    private AlertDialog reportDialog;
    private List<Section> sections;
    private int currentSection;

    private LinearLayout rail;
    private LinearLayout rows;
    private ScrollView rowsScroll;
    private TextView sectionTitle, sectionSub;
    private final List<View> railItems = new ArrayList<>();
    private final Map<String, RowHolder> holders = new LinkedHashMap<>();

    /** An unavailable setting's title and control. Its reason isn't dimmed. */
    static final float DIMMED_ALPHA = 0.5f;

    private static final class RowHolder {
        Setting setting;
        View root;
        TextView title, value, help, tag;
        View toggle, sliderBox;
        ImageView chevron;
        ProgressBar slider;
    }

    @Override
    protected void attachBaseContext(Context base) {
        UiHelper.applyTvScale(this, base);
        super.attachBaseContext(base);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        previousPrefs = PreferenceConfiguration.readPreferences(this);
        UiHelper.setLocale(this);
        setContentView(R.layout.pyro_activity_settings);
        TouchUi.backButton(this);
        UiHelper.notifyNewRootView(this);

        SharedPreferences main = PreferenceManager.getDefaultSharedPreferences(this);
        SharedPreferences link = getSharedPreferences("pyrovision_link", MODE_PRIVATE);
        logic = new SettingsLogic(new AndroidPrefs(main), new AndroidPrefs(link));

        rail = findViewById(R.id.rail);
        rows = findViewById(R.id.rows);
        rowsScroll = findViewById(R.id.rowsScroll);
        sectionTitle = findViewById(R.id.sectionTitle);
        sectionSub = findViewById(R.id.sectionSub);

        caps = readCaps();
        sections = SettingsCatalog.build(caps);
        if (!logic.applyFixups(sections).isEmpty()) {
            LimeLog.info("Settings: adjusted resolution/frame rate to what this device supports");
        }

        buildRail();
        ((TextView) findViewById(R.id.settingsHint)).setText(TouchUi.settingsHint(caps.touchOnly()));
        int start = savedInstanceState != null ? savedInstanceState.getInt(STATE_SECTION, 0) : 0;
        boolean showHelp = savedInstanceState == null && getIntent().getBooleanExtra(EXTRA_SHOW_HELP, false);
        if (showHelp) {
            for (int i = 0; i < sections.size(); i++) {
                if (SettingsCatalog.SEC_ABOUT.equals(sections.get(i).id)) start = i;
            }
        }
        showSection(Math.min(start, sections.size() - 1));
        if (showHelp) rail.post(() -> info(R.string.pyro_help_title, helpText()));
        rail.post(() -> railItems.get(currentSection).requestFocusFromTouch());
    }

    @Override
    protected void onDestroy() {
        AlertDialog d = reportDialog;
        reportDialog = null;
        if (d != null && d.isShowing()) d.dismiss();
        super.onDestroy();
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (readPyroWave(caps, ca.pyrovision.tv.pyrowave.PyroProbe.verdict(this))) rebuildVideo();
    }

    @Override
    protected void onPause() {
        super.onPause();
        ca.pyrovision.tv.pyrowave.PyroProbe.disturb();
    }

    private void rebuildVideo() {
        sections = SettingsCatalog.build(caps);
        if (!SettingsCatalog.SEC_VIDEO.equals(sections.get(currentSection).id)) {
            bindAll();
            return;
        }
        View focused = getCurrentFocus();
        Object key = focused != null && focused.getParent() == rows ? focused.getTag() : null;
        int scroll = rowsScroll.getScrollY();
        showSection(currentSection);
        rowsScroll.post(() -> rowsScroll.scrollTo(0, scroll));
        if (key == null) return;
        View again = rows.findViewWithTag(key);
        if (again != null) again.requestFocus();
        else focusFirstRow();
    }

    @Override
    protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        out.putInt(STATE_SECTION, currentSection);
    }

    @Override
    public String get(int id) {
        return getString(id);
    }

    @Override
    public String format(int id, Object... args) {
        return getString(id, args);
    }

    private void buildRail() {
        LayoutInflater inf = getLayoutInflater();
        rail.removeAllViews();
        railItems.clear();
        DisplayMetrics m = getResources().getDisplayMetrics();
        boolean low = !caps.touchOnly() && m.heightPixels / m.density < RAIL_FULL_HEIGHT_DP;
        for (int i = 0; i < sections.size(); i++) {
            Section s = sections.get(i);
            View item = inf.inflate(R.layout.pyro_settings_rail_item, rail, false);
            if (low) {
                item.setMinimumHeight(dp(RAIL_LOW_ITEM_DP));
                item.setPadding(item.getPaddingLeft(), dp(RAIL_LOW_PAD_DP), item.getPaddingRight(), dp(RAIL_LOW_PAD_DP));
                ((LinearLayout.LayoutParams) item.getLayoutParams()).bottomMargin = dp(RAIL_LOW_GAP_DP);
            }
            ((ImageView) item.findViewById(R.id.railIcon)).setImageResource(s.icon);
            TextView label = item.findViewById(R.id.railLabel);
            label.setText(s.title);
            final int index = i;
            Focus.lift(item, 1.03f, (v, has) -> {
                label.setTextColor(getColor(has || index == currentSection ? R.color.pyro_text : R.color.pyro_text_soft));
                if (has && index != currentSection) showSection(index);
            });
            item.setOnClickListener(v -> {
                if (index != currentSection) showSection(index);
                if (!v.isInTouchMode()) focusFirstRow();
            });
            item.setOnKeyListener((v, code, ev) -> {
                if (ev.getAction() != KeyEvent.ACTION_DOWN) return false;
                switch (code) {
                    case KeyEvent.KEYCODE_DPAD_RIGHT:
                        focusFirstRow();
                        return true;
                    case KeyEvent.KEYCODE_DPAD_LEFT:
                        return true;
                    case KeyEvent.KEYCODE_DPAD_UP:
                        return index == 0;
                    case KeyEvent.KEYCODE_DPAD_DOWN:
                        return index == sections.size() - 1;
                    default:
                        return false;
                }
            });
            rail.addView(item);
            railItems.add(item);
        }
    }

    private void showSection(int index) {
        currentSection = index;
        for (int i = 0; i < railItems.size(); i++) {
            View item = railItems.get(i);
            item.setActivated(i == index);
            ((TextView) item.findViewById(R.id.railLabel)).setTextColor(getColor(
                    i == index || item.hasFocus() ? R.color.pyro_text : R.color.pyro_text_soft));
        }
        Section s = sections.get(index);
        sectionTitle.setText(s.title);
        sectionSub.setText(s.subtitle);
        buildRows(s);
        rowsScroll.scrollTo(0, 0);
    }

    private void focusFirstRow() {
        if (rows.getChildCount() == 0) return;
        for (int i = 0; i < rows.getChildCount(); i++) {
            View v = rows.getChildAt(i);
            if (v.isFocusable()) {
                v.requestFocus();
                return;
            }
        }
    }

    private void focusRail() {
        railItems.get(currentSection).requestFocus();
    }

    private void buildRows(Section section) {
        rows.removeAllViews();
        holders.clear();
        LayoutInflater inf = getLayoutInflater();
        List<View> focusables = new ArrayList<>();
        for (Setting s : section.rows) {
            if (s.group != 0) {
                TextView g = new TextView(this, null, 0, R.style.PyroText_Overline);
                g.setText(s.group);
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.topMargin = rows.getChildCount() == 0 ? dp(2) : dp(14);
                lp.bottomMargin = dp(8);
                g.setPadding(dp(4), 0, 0, 0);
                rows.addView(g, lp);
            }
            View root = inf.inflate(R.layout.pyro_setting_row, rows, false);
            RowHolder h = new RowHolder();
            h.setting = s;
            h.root = root;
            h.title = root.findViewById(R.id.rowTitle);
            h.value = root.findViewById(R.id.rowValue);
            h.help = root.findViewById(R.id.rowHelp);
            h.tag = root.findViewById(R.id.rowTag);
            h.toggle = root.findViewById(R.id.rowSwitch);
            h.chevron = root.findViewById(R.id.rowChevron);
            h.sliderBox = root.findViewById(R.id.rowSliderBox);
            h.slider = root.findViewById(R.id.rowSlider);
            h.title.setText(s.title);
            h.help.setText(s.kind == Setting.Kind.SLIDER
                    ? getString(s.help) + "\n" + getString(TouchUi.sliderHint(caps.touchOnly()))
                    : getString(s.help));
            boolean alwaysHelp = TouchUi.alwaysShowHelp(caps.touchOnly());
            if (alwaysHelp) h.help.setVisibility(View.VISIBLE);
            Focus.lift(root, 1.012f, (v, has) -> {
                h.help.setVisibility(has || alwaysHelp ? View.VISIBLE : View.GONE);
                if (has) root.post(() -> root.requestRectangleOnScreen(
                        new android.graphics.Rect(0, 0, root.getWidth(), root.getHeight() + dp(8)), false));
            });
            root.setOnClickListener(v -> onRowClicked(h));
            root.setOnKeyListener((v, code, ev) -> onRowKey(h, code, ev));
            if (s.kind == Setting.Kind.SLIDER && caps.touchOnly()) wireSliderTouch(h);
            root.setTag(s.key);
            holders.put(s.key, h);
            rows.addView(root);
            focusables.add(root);
            bind(h);
        }
        if (!focusables.isEmpty()) {
            View first = focusables.get(0), last = focusables.get(focusables.size() - 1);
            first.setId(View.generateViewId());
            last.setId(first == last ? first.getId() : View.generateViewId());
            first.setNextFocusUpId(first.getId());
            last.setNextFocusDownId(last.getId());
        }
    }

    private void bind(RowHolder h) {
        Setting s = h.setting;
        boolean enabled = logic.enabled(s);
        String value = logic.valueLabel(s, this, caps);
        float dim = enabled ? 1f : DIMMED_ALPHA;
        // No press on a row that does nothing; it still takes focus
        h.root.setClickable(enabled);
        h.title.setAlpha(dim);
        h.toggle.setAlpha(dim);
        h.sliderBox.setAlpha(dim);
        // The layout already sets the chevron's view alpha
        h.chevron.setImageAlpha(Math.round(255 * dim));
        h.toggle.setVisibility(View.GONE);
        h.chevron.setVisibility(View.GONE);
        h.sliderBox.setVisibility(View.GONE);
        h.tag.setVisibility(View.GONE);
        h.value.setTextColor(getColor(R.color.pyro_peach));

        switch (s.kind) {
            case TOGGLE:
                h.toggle.setVisibility(View.VISIBLE);
                h.toggle.setActivated(logic.shownOn(s));
                value = null;
                h.root.setContentDescription(getString(s.title) + ", " + logic.valueLabel(s, this, caps));
                break;
            case CHOICE:
                h.chevron.setVisibility(View.VISIBLE);
                Setting.Choice c = s.choice(logic.choiceValue(s));
                String rec = logic.recommendedLabel(s, this);
                if (rec != null && (c == null || !logic.isRecommended(s, c))) {
                    h.tag.setText(rec);
                    h.tag.setVisibility(View.VISIBLE);
                }
                break;
            case SLIDER: {
                h.sliderBox.setVisibility(View.VISIBLE);
                h.slider.setMax(s.max - s.min);
                h.slider.setProgress(logic.sliderValue(s) - s.min);
                break;
            }
            case ACTION:
                h.chevron.setVisibility(View.VISIBLE);
                break;
            case INFO:
                h.value.setTextColor(getColor(R.color.pyro_text_soft));
                break;
        }
        if (!enabled) {
            value = s.disabledReason != 0 ? getString(s.disabledReason)
                    : getString(R.string.pyro_needs, getString(parentTitle(s)));
            h.value.setTextColor(getColor(R.color.pyro_text_muted));
        }
        h.value.setText(value);
        h.value.setVisibility(value == null ? View.GONE : View.VISIBLE);
    }

    private int parentTitle(Setting s) {
        Setting p = SettingsCatalog.find(sections, s.dependsOn);
        return p != null ? p.title : s.title;
    }

    private void bindAll() {
        for (RowHolder h : holders.values()) {
            Setting fresh = SettingsCatalog.find(sections, h.setting.key);
            if (fresh != null) h.setting = fresh;
            bind(h);
        }
    }

    private boolean onRowKey(RowHolder h, int code, KeyEvent ev) {
        if (ev.getAction() != KeyEvent.ACTION_DOWN) return false;
        Setting s = h.setting;
        boolean slider = s.kind == Setting.Kind.SLIDER && logic.enabled(s);
        switch (code) {
            case KeyEvent.KEYCODE_DPAD_LEFT:
                if (slider) {
                    logic.nudgeSlider(s, -1);
                    bind(h);
                } else {
                    focusRail();
                }
                return true;
            case KeyEvent.KEYCODE_DPAD_RIGHT:
                if (slider) {
                    logic.nudgeSlider(s, +1);
                    bind(h);
                }
                return true;
            default:
                return false;
        }
    }

    @android.annotation.SuppressLint("ClickableViewAccessibility")
    private void wireSliderTouch(RowHolder h) {
        TextView minus = h.root.findViewById(R.id.rowSliderMinus);
        TextView plus = h.root.findViewById(R.id.rowSliderPlus);
        int pad = dp(12);
        for (TextView t : new TextView[]{minus, plus}) {
            t.setPadding(pad, pad / 2, pad, pad / 2);
            t.setFocusable(false);
            t.setGravity(android.view.Gravity.CENTER);
        }
        TouchUi.fingerSize(minus, true);
        TouchUi.fingerSize(plus, true);
        minus.setOnClickListener(v -> nudgeByTouch(h, -1));
        plus.setOnClickListener(v -> nudgeByTouch(h, +1));
        int slop = android.view.ViewConfiguration.get(this).getScaledTouchSlop();
        float[] down = new float[2];
        boolean[] dragging = new boolean[1];
        h.sliderBox.setOnTouchListener((v, ev) -> {
            if (!logic.enabled(h.setting)) return false;
            switch (ev.getActionMasked()) {
                case android.view.MotionEvent.ACTION_DOWN:
                    down[0] = ev.getX();
                    down[1] = ev.getY();
                    dragging[0] = false;
                    return true;
                case android.view.MotionEvent.ACTION_MOVE: {
                    float dx = Math.abs(ev.getX() - down[0]), dy = Math.abs(ev.getY() - down[1]);
                    if (!dragging[0] && dx > slop && dx > dy) {
                        dragging[0] = true;
                        v.getParent().requestDisallowInterceptTouchEvent(true);
                    }
                    if (dragging[0]) setSliderAt(h, ev.getX());
                    return true;
                }
                case android.view.MotionEvent.ACTION_UP:
                    setSliderAt(h, ev.getX());
                    return true;
                default:
                    return true;
            }
        });
    }

    private void setSliderAt(RowHolder h, float x) {
        float fraction = (x - h.slider.getLeft()) / Math.max(1f, h.slider.getWidth());
        logic.setSlider(h.setting, SettingsLogic.sliderValueAt(h.setting, fraction));
        bind(h);
    }

    private void nudgeByTouch(RowHolder h, int direction) {
        if (!logic.enabled(h.setting)) return;
        logic.nudgeSlider(h.setting, direction);
        bind(h);
    }

    private void onRowClicked(RowHolder h) {
        Setting s = h.setting;
        if (!logic.enabled(s)) return;
        switch (s.kind) {
            case TOGGLE: {
                boolean on = !logic.shownOn(s);
                if (on && s.warnTitle != 0) {
                    confirm(s.warnTitle, s.warnText, () -> setToggle(h, true));
                } else {
                    setToggle(h, on);
                }
                break;
            }
            case CHOICE:
                if (PreferenceConfiguration.LANGUAGE_PREF_STRING.equals(s.key) && openSystemLanguage()) return;
                showPicker(h);
                break;
            case SLIDER:
                break;
            case ACTION:
                runAction(s);
                break;
            default:
                break;
        }
    }

    private void setToggle(RowHolder h, boolean on) {
        logic.setShownOn(h.setting, on);
        if (PreferenceConfiguration.UNLOCK_FPS_STRING.equals(h.setting.key)) {
            caps.unlockFps = on;
            sections = SettingsCatalog.build(caps);
            logic.applyFixups(sections);
            recommendMode(caps);
            sections = SettingsCatalog.build(caps);
        }
        bindAll();
    }

    private void showPicker(RowHolder h) {
        if (PreferenceConfiguration.VIDEO_FORMAT_PREF_STRING.equals(h.setting.key)
                && readPyroWave(caps, ca.pyrovision.tv.pyrowave.PyroProbe.verdict(this))) {
            rebuildVideo();
            RowHolder fresh = holders.get(h.setting.key);
            if (fresh != null) h = fresh;
        }
        final RowHolder row = h;
        Setting s = row.setting;
        Dialog d = new Dialog(this, R.style.PyroDialog);
        d.requestWindowFeature(Window.FEATURE_NO_TITLE);
        View content = getLayoutInflater().inflate(R.layout.pyro_picker, null);
        ((TextView) content.findViewById(R.id.pickerTitle)).setText(s.title);
        ((TextView) content.findViewById(R.id.pickerHelp)).setText(s.help);
        LinearLayout list = content.findViewById(R.id.pickerOptions);
        String current = logic.choiceValue(s);
        View focus = null;
        for (Setting.Choice c : s.choices) {
            View opt = getLayoutInflater().inflate(R.layout.pyro_picker_option, list, false);
            ((TextView) opt.findViewById(R.id.optLabel)).setText(logic.choiceLabel(s, c, this));
            TextView note = opt.findViewById(R.id.optNote);
            if (c.note != 0) {
                note.setText(c.note);
                note.setVisibility(View.VISIBLE);
            }
            boolean chosen = c.value.equalsIgnoreCase(current);
            opt.findViewById(R.id.optCheck).setVisibility(chosen ? View.VISIBLE : View.INVISIBLE);
            opt.findViewById(R.id.optTag).setVisibility(logic.isRecommended(s, c) ? View.VISIBLE : View.GONE);
            if (!c.selectable()) {
                note.setText(c.disabledReason);
                note.setVisibility(View.VISIBLE);
                if (chosen && c.disabledSummary != 0) {
                    ((TextView) opt.findViewById(R.id.optLabel)).setText(c.disabledSummary);
                }
                opt.setStateDescription(getString(R.string.pyro_choice_not_available));
                opt.setOnClickListener(v -> Toast.makeText(this, c.disabledReason, Toast.LENGTH_SHORT).show());
                opt.setFocusable(false);
                opt.setFocusableInTouchMode(false);
                opt.findViewById(R.id.optLabel).setAlpha(DIMMED_ALPHA);
                opt.findViewById(R.id.optCheck).setAlpha(DIMMED_ALPHA);
                list.addView(opt);
                continue;
            }
            opt.setOnClickListener(v -> {
                d.dismiss();
                if (c.value.equalsIgnoreCase(current)) return;
                if (c.warnTitle != 0) {
                    confirm(c.warnTitle, c.warnText, () -> applyChoice(row, c.value));
                } else {
                    applyChoice(row, c.value);
                }
            });
            list.addView(opt);
            if (chosen || focus == null) focus = chosen ? opt : (focus == null ? opt : focus);
        }
        d.setContentView(content);
        sizeDialog(d);
        View first = focus;
        d.setOnShowListener(x -> {
            if (first != null) first.requestFocus();
        });
        d.show();
    }

    private void applyChoice(RowHolder h, String value) {
        logic.setChoice(h.setting, value);
        if (PreferenceConfiguration.VIDEO_FORMAT_PREF_STRING.equals(h.setting.key)) {
            caps.storedVideoFormat = value;
            sections = SettingsCatalog.build(caps);
        }
        if (SettingsCatalog.BITRATE_MODE_KEY.equals(h.setting.key)) {
            caps.storedBitrateKbps = Integer.parseInt(value);
            sections = SettingsCatalog.build(caps);
        }
        if (PreferenceConfiguration.RESOLUTION_PREF_STRING.equals(h.setting.key)
                || PreferenceConfiguration.FPS_PREF_STRING.equals(h.setting.key)) {
            linkModes().clearAll();
            recommendMode(caps);
            sections = SettingsCatalog.build(caps);
        }
        bindAll();
    }

    private void sizeDialog(Dialog d) {
        Window w = d.getWindow();
        if (w == null) return;
        DisplayMetrics m = getResources().getDisplayMetrics();
        WindowManager.LayoutParams lp = new WindowManager.LayoutParams();
        lp.copyFrom(w.getAttributes());
        lp.width = Math.min(dp(600), (int) (m.widthPixels * 0.7f));
        lp.height = WindowManager.LayoutParams.WRAP_CONTENT;
        w.setAttributes(lp);
    }

    private void confirm(int title, int text, Runnable onYes) {
        confirm(title, text, R.string.pyro_change_anyway, false, onYes);
    }

    private void confirm(int title, int text, int yes, boolean destructive, Runnable onYes) {
        AlertDialog d = PyroDialogs.show(new AlertDialog.Builder(this, R.style.PyroDialog)
                .setTitle(title)
                .setMessage(text)
                .setPositiveButton(yes, (x, y) -> onYes.run())
                .setNegativeButton(R.string.pyro_cancel, null));
        if (destructive) d.getButton(AlertDialog.BUTTON_NEGATIVE).requestFocus();
    }

    private CharSequence helpText() {
        int tv = ca.pyrovision.tv.ui.PictureTip.helpSentence(ca.pyrovision.tv.ui.PictureTip.choose(
                caps.touchOnly(), ca.pyrovision.tv.ui.PictureTip.minimalPostProcessing(this),
                ca.pyrovision.tv.ui.PictureTip.hasHdmiInputs(this)));
        CharSequence delay = tv != 0
                ? android.text.TextUtils.concat(getText(tv), " ", getText(R.string.pyro_help_delay))
                : getText(R.string.pyro_help_delay);
        return android.text.TextUtils.concat(getText(R.string.pyro_help_text), "\n", delay, "\n\n",
                getText(R.string.pyro_help_text_more), "\n\n", getText(TouchUi.helpStreamMenu(caps.touchOnly())));
    }

    private void info(int title, CharSequence text) {
        AlertDialog d = new AlertDialog.Builder(this, R.style.PyroDialog)
                .setTitle(title)
                .setMessage(text)
                .setPositiveButton(R.string.pyro_close, null)
                .create();
        d.show();
        PyroDialogs.style(d);
        sizeDialog(d);
    }

    private void runAction(Setting s) {
        switch (s.key) {
            case SettingsCatalog.ACT_OSC_RESET:
                confirm(s.warnTitle, s.warnText, R.string.pyro_reset, true, () -> {
                    getSharedPreferences(VirtualControllerConfigurationLoader.OSC_PREFERENCE, MODE_PRIVATE)
                            .edit().clear().apply();
                    Toast.makeText(this, R.string.pyro_osc_reset_done, Toast.LENGTH_SHORT).show();
                });
                break;
            case SettingsCatalog.ACT_PAIR:
                toHome("pair");
                break;
            case SettingsCatalog.ACT_FORGET:
                toHome("forget");
                break;
            case SettingsCatalog.ACT_RESET_ALL:
                confirm(s.warnTitle, s.warnText, R.string.pyro_reset, true, () -> {
                    logic.resetToRecommended(sections);
                    linkModes().clearAll();
                    recommendMode(caps);
                    caps.unlockFps = false;
                    readPyroWave(caps, ca.pyrovision.tv.pyrowave.PyroProbe.verdict(this));
                    sections = SettingsCatalog.build(caps);
                    bindAll();
                    Toast.makeText(this, R.string.pyro_reset_done, Toast.LENGTH_SHORT).show();
                });
                break;
            case SettingsCatalog.ACT_HELP:
                info(R.string.pyro_help_title, helpText());
                break;
            case SettingsCatalog.ACT_CREDITS:
                startActivity(new Intent(this, ca.pyrovision.tv.licences.LicencesActivity.class));
                break;
            case SettingsCatalog.ACT_DIAGNOSTICS:
                info(R.string.pyro_diag_title, diagnostics());
                break;
            case SettingsCatalog.ACT_NET_TEST:
                ca.pyrovision.tv.netcheck.NetTestDialog.show(this, () -> {
                    caps.netTestSummary = netTestSummary();
                    bindAll();
                });
                break;
            case SettingsCatalog.ACT_LAST_REPORT: {
                ca.pyrovision.tv.report.StreamReport r = loadReport();
                if (r == null) {
                    caps.reportSummary = null;
                    sections = SettingsCatalog.build(caps);
                    bindAll();
                    break;
                }
                ca.pyrovision.tv.report.ReportDialogs.show(this, r, d -> reportDialog = d);
                break;
            }
            case SettingsCatalog.ACT_PYROWAVE_RECHECK:
                Toast.makeText(this, R.string.pyro_pyrowave_rechecking, Toast.LENGTH_SHORT).show();
                ca.pyrovision.tv.pyrowave.PyroProbe.recheck(this, v -> {
                    if (isFinishing() || isDestroyed()) return;
                    readPyroWave(caps, v);
                    rebuildVideo();
                    if (v.state == ca.pyrovision.tv.pyrowave.ProbeStore.State.UNKNOWN) return;
                    Toast.makeText(this, v.capable() ? R.string.pyro_pyrowave_recheck_pass
                            : R.string.pyro_pyrowave_recheck_fail, Toast.LENGTH_LONG).show();
                });
                break;
            default:
                break;
        }
    }

    private void toHome(String action) {
        Intent i = new Intent(this, HomeActivity.class);
        i.putExtra(HomeActivity.EXTRA_SETTINGS_ACTION, action);
        i.putExtra(HomeActivity.EXTRA_STAY, true);
        ca.pyrovision.tv.AppIntents.mark(i);
        i.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        startActivity(i);
        finish();
    }

    private boolean openSystemLanguage() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return false;
        try {
            Intent intent = new Intent(Settings.ACTION_APP_LOCALE_SETTINGS);
            intent.addCategory(Intent.CATEGORY_DEFAULT);
            intent.setData(Uri.parse("package:" + getPackageName()));
            startActivity(intent);
            return true;
        } catch (ActivityNotFoundException e) {
            return false;
        }
    }

    private String diag(int id, Object... args) {
        return String.format(java.util.Locale.ROOT, getString(id), args);
    }

    private String diagnostics() {
        StringBuilder b = new StringBuilder();
        b.append(diag(R.string.pyro_diag_version, BuildConfig.VERSION_NAME, BuildConfig.VERSION_CODE)).append('\n');
        b.append(diag(R.string.pyro_diag_device, Build.MANUFACTURER, Build.MODEL,
                Build.VERSION.RELEASE, Build.VERSION.SDK_INT)).append('\n');
        Display display = getWindowManager().getDefaultDisplay();
        Display.Mode mode = display.getMode();
        String hz = String.valueOf(Math.round(mode.getRefreshRate() * 100) / 100f);
        b.append(diag(caps.hdr10 ? R.string.pyro_diag_screen_hdr : R.string.pyro_diag_screen,
                mode.getPhysicalWidth(), mode.getPhysicalHeight(), hz)).append('\n');
        b.append(diag(R.string.pyro_diag_stream, previousPrefs.width, previousPrefs.height,
                previousPrefs.fps, codecName(previousPrefs.videoFormat))).append('\n');
        String[][] codecs = {{"HEVC", "video/hevc"}, {"H.264", "video/avc"}, {"AV1", "video/av01"}};
        for (String[] c : codecs) {
            MediaCodecInfo info = null;
            try {
                info = MediaCodecHelper.findProbableSafeDecoder(c[1], -1);
            } catch (Exception ignored) {
            }
            b.append(info != null ? diag(R.string.pyro_diag_decoder, c[0], info.getName())
                    : diag(R.string.pyro_diag_decoder_none, c[0])).append('\n');
        }
        LinkStore store = new LinkStore(this);
        b.append(store.isPaired()
                ? diag(R.string.pyro_diag_host, store.hostName(), store.hostAddress(), store.hostPort())
                : diag(R.string.pyro_diag_host_none));
        return b.toString();
    }

    private String netTestSummary() {
        ca.pyrovision.tv.stream.NetworkState net = ca.pyrovision.tv.stream.NetworkState.read(this);
        LinkStore link = new LinkStore(this);
        String key = ca.pyrovision.tv.stream.NetworkKey.forPc(this, net, link.moonlightUuid(), link.hostAddress());
        ca.pyrovision.tv.netcheck.NetTestStore.Entry e = ca.pyrovision.tv.netcheck.NetTestRunner.store(this).get(key);
        return ca.pyrovision.tv.netcheck.NetAdvice.summary(e != null ? e.result : null, System.currentTimeMillis(), this);
    }

    private ca.pyrovision.tv.report.StreamReport loadReport() {
        try {
            return new ca.pyrovision.tv.report.ReportStore(getNoBackupFilesDir()).load();
        } catch (RuntimeException e) {
            LimeLog.warning("Settings: stream report unreadable: " + e);
            return null;
        }
    }

    private String reportSummary(ca.pyrovision.tv.report.StreamReport r) {
        return ca.pyrovision.tv.report.ReportSummary.line(r, System.currentTimeMillis(),
                java.util.TimeZone.getDefault(), java.util.Locale.getDefault(),
                android.text.format.DateFormat.is24HourFormat(this), this);
    }

    private void recommendMode(Caps c) {
        try {
            ca.pyrovision.tv.stream.NetworkState net = ca.pyrovision.tv.stream.NetworkState.read(this);
            LinkStore link = new LinkStore(this);
            ca.pyrovision.tv.core.nvstream.http.ComputerDetails pc = ca.pyrovision.tv.netcheck.NetTestRunner.linkedPc(this, link);
            String key = pc != null ? ca.pyrovision.tv.netcheck.NetTestRunner.networkKey(this, net, pc, link.hostAddress())
                    : ca.pyrovision.tv.stream.NetworkKey.forPc(this, net, link.moonlightUuid(), link.hostAddress());
            ca.pyrovision.tv.stream.LinkModes.Store store = linkModes();
            ca.pyrovision.tv.stream.LinkModes.Inputs in = new ca.pyrovision.tv.stream.LinkModes.Inputs();
            in.deviceTop = ca.pyrovision.tv.stream.SessionSettings.decoderTop(
                    ca.pyrovision.tv.stream.LinkModes.deviceTop(c.displayLong, c.displayShort, c.maxFps), null, null);
            in.linkMbps = store.recommendationMbps(key);
            in.lowered = store.lowered(key);
            SharedPreferences saved = PreferenceManager.getDefaultSharedPreferences(this);
            String size = saved.getString(PreferenceConfiguration.RESOLUTION_PREF_STRING, ca.pyrovision.tv.stream.LinkModes.AUTO);
            String fps = saved.getString(PreferenceConfiguration.FPS_PREF_STRING, ca.pyrovision.tv.stream.LinkModes.AUTO);
            c.autoResolutionText = getString(R.string.pyro_mode_auto_for,
                    ca.pyrovision.tv.stream.LinkModes.automaticSize(in, fps).size());
            c.autoFpsText = getString(R.string.pyro_mode_auto_for, getString(R.string.pyro_menu_fps,
                    ca.pyrovision.tv.stream.LinkModes.automaticFps(in, size).fps));
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: no Automatic mode to show: " + e);
        }
    }

    private ca.pyrovision.tv.stream.LinkModes.Store linkModes() {
        return new ca.pyrovision.tv.stream.LinkModes.Store(new ca.pyrovision.tv.settings.AndroidPrefs(
                getSharedPreferences(ca.pyrovision.tv.stream.LinkModes.Store.FILE, MODE_PRIVATE)));
    }

    private String codecName(PreferenceConfiguration.FormatOption f) {
        switch (f) {
            case FORCE_HEVC: return getString(R.string.pyro_codec_hevc);
            case FORCE_H264: return getString(R.string.pyro_codec_h264);
            case FORCE_AV1: return getString(R.string.pyro_codec_av1);
            default: return getString(R.string.pyro_codec_auto);
        }
    }

    @Override
    public void onBackPressed() {
        View f = getCurrentFocus();
        if (f != null && f.getParent() == rows) {
            focusRail();
            return;
        }
        finish();
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            PreferenceConfiguration newPrefs = PreferenceConfiguration.readPreferences(this);
            if (!newPrefs.language.equals(previousPrefs.language)) {
                Intent intent = new Intent(this, HomeActivity.class);
                intent.setFlags(Intent.FLAG_ACTIVITY_CLEAR_TASK | Intent.FLAG_ACTIVITY_NEW_TASK);
                startActivity(intent, null);
            }
        }
    }

    private boolean readPyroWave(Caps c, ca.pyrovision.tv.pyrowave.ProbeStore.Verdict v) {
        boolean unchecked = v.state == ca.pyrovision.tv.pyrowave.ProbeStore.State.UNKNOWN;
        boolean checking = unchecked && ca.pyrovision.tv.pyrowave.PyroProbe.running();
        boolean recheck = v.recheck
                || ca.pyrovision.tv.pyrowave.PyroProbe.slowSizeClosed(this, Math.round(c.maxFps));
        boolean changed = c.pyrowave != v.capable() || c.pyrowaveRecheck != recheck || c.pyrowaveSlow != v.slow
                || c.pyrowaveUnchecked != unchecked || c.pyrowaveChecking != checking;
        c.pyrowave = v.capable();
        c.pyrowaveRecheck = recheck;
        c.pyrowaveSlow = v.slow;
        c.pyrowaveUnchecked = unchecked;
        c.pyrowaveChecking = checking;
        c.pyrowaveDecode = ca.pyrovision.tv.pyrowave.PyroProbe.decodeTimes(this);
        String stored = android.preference.PreferenceManager.getDefaultSharedPreferences(this)
                .getString(PreferenceConfiguration.VIDEO_FORMAT_PREF_STRING, null);
        changed |= !java.util.Objects.equals(c.storedVideoFormat, stored);
        c.storedVideoFormat = stored;
        int bitrate = new LinkStore(this).bitrateMode();
        changed |= c.storedBitrateKbps != bitrate;
        c.storedBitrateKbps = bitrate;
        return changed;
    }

    private Caps readCaps() {
        PackageManager pm = getPackageManager();
        Caps c = new Caps();
        c.sdk = Build.VERSION.SDK_INT;
        c.ac3Output = ca.pyrovision.tv.BuildConfig.AC3_OUTPUT;
        c.touchscreen = pm.hasSystemFeature(PackageManager.FEATURE_TOUCHSCREEN);
        c.television = pm.hasSystemFeature(PackageManager.FEATURE_TELEVISION)
                || pm.hasSystemFeature(PackageManager.FEATURE_LEANBACK);
        c.fireOs = pm.hasSystemFeature("com.amazon.software.fireos");
        c.shield = pm.hasSystemFeature("com.nvidia.feature.shield");
        c.pip = pm.hasSystemFeature("android.software.picture_in_picture");
        c.usbHost = pm.hasSystemFeature(PackageManager.FEATURE_USB_HOST);
        c.motionSensors = pm.hasSystemFeature(PackageManager.FEATURE_SENSOR_ACCELEROMETER)
                || pm.hasSystemFeature(PackageManager.FEATURE_SENSOR_GYROSCOPE);
        Vibrator vib = (Vibrator) getSystemService(Context.VIBRATOR_SERVICE);
        c.vibrator = vib != null && vib.hasVibrator();
        c.vibratorAmplitude = c.vibrator && vib.hasAmplitudeControl();
        c.shieldBrokenHdr = PreferenceConfiguration.isShieldAtvFirmwareWithBrokenHdr();
        try {
            android.media.MediaCodecInfo av1 = ca.pyrovision.tv.core.binding.video.MediaCodecHelper
                    .findProbableSafeDecoder("video/av01", -1);
            c.av1Decoder = av1 != null && !(Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && av1.isSoftwareOnly());
        } catch (RuntimeException e) {
            c.av1Decoder = false;
        }
        readPyroWave(c, ca.pyrovision.tv.pyrowave.PyroProbe.verdict(this));

        c.unlockFps = previousPrefs.unlockFps;
        c.versionName = BuildConfig.VERSION_NAME + " (" + BuildConfig.VERSION_CODE + ")";
        c.languageNames = getResources().getStringArray(R.array.language_names);
        c.languageValues = getResources().getStringArray(R.array.language_values);

        LinkStore store = new LinkStore(this);
        if (store.isPaired()) {
            c.pairedPcName = store.hostName();
            c.pairedPcAddress = store.hostAddress();
            c.netTestSummary = netTestSummary();
        }
        c.reportSummary = reportSummary(loadReport());

        if (TouchUi.debugTvStandIn()) {
            c.touchscreen = false;
            c.television = true;
            c.fireOs = true;
            c.vibrator = false;
            c.vibratorAmplitude = false;
            c.motionSensors = false;
            c.usbHost = false;
        }

        Display display = getWindowManager().getDefaultDisplay();
        float maxFps = display.getRefreshRate();
        int maxResW = 0;
        boolean hasInsets = false;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            DisplayCutout cutout = display.getCutout();
            if (cutout != null) {
                int wi = cutout.getSafeInsetLeft() + cutout.getSafeInsetRight();
                int hi = cutout.getSafeInsetBottom() + cutout.getSafeInsetTop();
                if (wi != 0 || hi != 0) {
                    DisplayMetrics metrics = new DisplayMetrics();
                    display.getRealMetrics(metrics);
                    int w = Math.max(metrics.widthPixels - wi, metrics.heightPixels - hi);
                    int h = Math.min(metrics.widthPixels - wi, metrics.heightPixels - hi);
                    c.nativeResolutions.add(w + "x" + h);
                    hasInsets = true;
                }
            }
        }
        for (Display.Mode m : display.getSupportedModes()) {
            int w = Math.max(m.getPhysicalWidth(), m.getPhysicalHeight());
            int h = Math.min(m.getPhysicalWidth(), m.getPhysicalHeight());
            if (!pm.hasSystemFeature(PackageManager.FEATURE_TELEVISION) || w > 3840 || h > 2160) {
                if (!hasInsets || !c.nativeResolutions.contains(w + "x" + h)) c.nativeResolutions.add(w + "x" + h);
            }
            if ((long) w * h > (long) c.displayLong * c.displayShort) {
                c.displayLong = w;
                c.displayShort = h;
            }
            if ((w >= 3840 || h >= 2160) && maxResW < 3840) maxResW = 3840;
            else if ((w >= 2560 || h >= 1440) && maxResW < 2560) maxResW = 2560;
            else if ((w >= 1920 || h >= 1080) && maxResW < 1920) maxResW = 1920;
            if (m.getRefreshRate() > maxFps) maxFps = m.getRefreshRate();
        }

        MediaCodecHelper.initialize(this, GlPreferences.readPreferences(this).glRenderer);
        for (String mime : new String[]{"video/avc", "video/hevc"}) {
            MediaCodecInfo dec = MediaCodecHelper.findProbableSafeDecoder(mime, -1);
            if (dec == null) continue;
            Range<Integer> widths = dec.getCapabilitiesForType(mime).getVideoCapabilities().getSupportedWidths();
            LimeLog.info(mime + " supported width range: " + widths.getLower() + " - " + widths.getUpper());
            if (!widths.contains(1280)) continue;
            if (widths.contains(3840) && maxResW < 3840) maxResW = 3840;
            else if (widths.contains(1920) && maxResW < 1920) maxResW = 1920;
            else if (maxResW < 1280) maxResW = 1280;
        }
        if (!c.television) {
            ca.pyrovision.tv.stream.ExternalDisplay.Decision tv = ca.pyrovision.tv.stream.TvOutput.decide(this, false);
            if (tv.external) {
                int[] size = ca.pyrovision.tv.stream.ExternalDisplay.planningSize(tv.display, 60);
                if (size[0] > 0) {
                    c.displayLong = size[0];
                    c.displayShort = size[1];
                    if (size[0] >= 3840 && maxResW < 3840) maxResW = 3840;
                }
            }
        }
        c.maxResolutionWidth = maxResW;
        c.maxFps = maxFps;
        recommendMode(c);

        Display.HdrCapabilities hdr = display.getHdrCapabilities();
        if (hdr != null) {
            for (int t : hdr.getSupportedHdrTypes()) {
                if (t == Display.HdrCapabilities.HDR_TYPE_HDR10) c.hdr10 = true;
            }
        }
        return c;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }
}

package ca.pyrovision.tv.stream;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.text.InputFilter;
import android.text.InputType;
import android.text.StaticLayout;
import android.text.TextPaint;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;
import ca.pyrovision.tv.ui.PyroDialogs;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.PyroStream;
import ca.pyrovision.tv.R;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.IntConsumer;

import ca.pyrovision.tv.link.LaunchTracker;
import ca.pyrovision.tv.link.LinkException;
import ca.pyrovision.tv.link.LinkManager;
import ca.pyrovision.tv.link.LinkModels.Display;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;
import ca.pyrovision.tv.link.LinkModels.Status;
import ca.pyrovision.tv.link.LinkStore;
import ca.pyrovision.tv.link.WindowFocus;
import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;
import ca.pyrovision.tv.pyrowave.CodecPlanner;
import ca.pyrovision.tv.settings.AndroidPrefs;
import ca.pyrovision.tv.settings.SettingsLogic;
import ca.pyrovision.tv.ui.Focus;
import ca.pyrovision.tv.ui.TouchUi;

public class StreamOverlay implements LinkManager.Listener {
    public interface Host {
        boolean superDispatchKeyEvent(KeyEvent event);
        void restartStream(int bitrateKbps, int width, int height, boolean autoStepped, boolean noLive);

        default LiveBitrate.Endpoint liveBitrateEndpoint() {
            return null;
        }

        default float displayHz() {
            return Float.NaN;
        }

        default float panelHz() {
            return Float.NaN;
        }
        default void restartWithCodec(String videoFormat) {
        }

        default void restartWithoutPyroWave(boolean keepSource) {
        }

        default void restartForSourceSwitch(boolean towardHevc, boolean noLive) {
            restartStream(0, 0, 0, false, noLive);
        }

        default boolean launchedOnMonitor() {
            return false;
        }

        default void restartOnto(SourceRef ref, String name) {
            restartStream(0, 0, 0, false, false);
        }

        default void restartWithSavedMode(boolean noLive) {
            restartStream(0, 0, 0, false, noLive);
        }

        default void restartWithMode(int width, int height, int fps, int hintKbps) {
            restartStream(0, width, height, false, false);
        }

        default void padKeys(PadKeys.Mode mode, String game) {
        }

        void quitSession();

        default void leaveSession() {
            quitSession();
        }
        void focusStream();

        default void inputCaptured(boolean captured) {
        }

        default void endingStream() {
        }

        default void toggleSoftKeyboard() {
        }

        default boolean softKeyboardShown() {
            return false;
        }

        default void pressGuide() {
        }
    }

    static final long BACK_LONG_PRESS_MS = 500;
    static final int[][] RESOLUTIONS = {{1280, 720}, {1920, 1080}, {2560, 1440}, {3840, 2160}};
    private static final String RESOLUTION = PreferenceConfiguration.RESOLUTION_PREF_STRING;
    private static final String FPS = PreferenceConfiguration.FPS_PREF_STRING;
    static final String[] RESOLUTION_NAMES = {"720p", "1080p", "1440p", "4K"};

    private final Activity activity;
    private final Host host;
    private final LinkManager link;
    private final LinkStore store;
    private final SessionSettings session;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final float density;
    private final boolean badgeAlways;
    private final boolean touch;
    private View menuButton;
    private boolean inPip;

    private final int streamWidth, streamHeight;
    private int streamBitrate;
    private final ExecutorService bg;
    private final LiveBitrate live;
    private BitrateUnits units;
    private boolean streamIsPyroWave;
    private NetworkState lastNet;
    private static final long NET_POLL_MS = 5000;
    private SourceRef pending;
    private String pendingName;
    private int pendingTries;
    private final Runnable retryPending = this::selectPending;
    private boolean stopped;

    private final FrameLayout layer;
    private final View scrim;
    private final LinearLayout badge;
    private final TextView badgeNumber, badgeLabel, badgeDetails, badgeMore;
    private final LinearLayout menu;
    private final ScrollView menuPane;
    private final TextView statusLine;
    private final LinearLayout sourcePickers;
    private final TextView sourceButton, noLinkNote;
    private final View[] menuRows;
    private Dialog picker, renaming;
    private LinearLayout pickerOptions;
    private boolean pickingSource;
    private SourcePick.Open sourceList;
    private final StreamCards cards;
    private TextView suggestButton;
    private static final String CARD_LAUNCH = "launch", CARD_MODE = "mode";
    static final long MODE_CARD_MS = 15_000;
    private static final int MENU_PAD_H_DP = 28, MENU_PAD_TOP_DP = 32, MENU_PAD_BOTTOM_DP = 28;
    private static final float UNAVAILABLE_ALPHA = 0.5f;
    private static final int MENU_COLUMN_GAP_DP = 9, MENU_STATUS_GAP_DP = 14;
    private static final int MENU_PICKER_INSET_DP = 12;
    private final int menuWidthDp;
    private final List<Band> bands = new ArrayList<>();
    private MenuFit fit;
    private final boolean linked;
    private final TextView resButton, fpsButton, rateButton, pacingButton, statsButton, padKeysButton, quitButton;
    private final TextView keyboardButton, windowButton, focusNote;
    /** On a TV: keyboardButton and windowButton, side by side. */
    private final LinearLayout focusRow;
    private static final int[] FOCUS_NOTES = {R.string.pyro_menu_one_window, R.string.pyro_menu_no_link,
            R.string.pyro_menu_focus_desk_monitor, R.string.pyro_menu_focus_failed};
    private final TextView softKeyboardButton;
    private boolean focusInFlight, noteAnswered;

    private boolean menuOpen;
    private long openedAt;
    private final java.util.Set<Integer> heldAtOpen = new java.util.HashSet<>();
    private static final int[] OPEN_KEYS = {KeyEvent.KEYCODE_BACK, KeyEvent.KEYCODE_MENU,
            KeyEvent.KEYCODE_BUTTON_START, KeyEvent.KEYCODE_BUTTON_SELECT};
    private boolean detailsOn;
    private boolean connected;
    private boolean leaving;

    private boolean backDown;
    private boolean backLongFired;
    private KeyEvent backDownEvent;
    private final Runnable backLongPress = () -> {
        backLongFired = true;
        openMenu();
    };

    private PerfStats lastStats;
    private final VideoSilence silence = new VideoSilence();
    private final Runnable silenceCheck = new Runnable() {
        @Override
        public void run() {
            if (stopped || leaving) return;
            long now = SystemClock.uptimeMillis();
            if (silence.check(now, true)) {
                LimeLog.warning("Pyrovision: no video for " + VideoSilence.SILENT_MS + " ms or more; waiting for it");
                cards.notice("silence", activity.getString(R.string.pyro_silence_card), R.color.pyro_amber, null, 0);
            }
            main.postDelayed(this, VideoSilence.CHECK_MS);
        }
    };
    private Status lastStatus;
    private SourceRef current;
    private SourceRef switching;
    private SourceRef asked;
    private final Runnable askExpired = () -> asked = null;
    private static final long ASK_GRACE_MS = 5000;
    private boolean switchFailed;
    private SourcePick.Miss miss = SourcePick.Miss.NONE;
    private final PadKeysGames padKeys;
    private PadKeys.Mode padKeysMode = PadKeys.Mode.OFF;
    private String padKeysGame;
    private boolean padKeysSaid;
    private boolean padKeysWereOn;
    private final Runnable padKeysExpired = this::padKeysExpired;
    private final SessionLatency sessionLatency = new SessionLatency();
    private ca.pyrovision.tv.report.ReportRecorder report;

    @android.annotation.SuppressLint("ClickableViewAccessibility")
    public StreamOverlay(Activity activity, Host host, FrameLayout root, SessionSettings session,
                         int width, int height, int bitrateKbps, boolean badgeAlways,
                         SourceRef pending, String pendingName, boolean linked) {
        this.activity = activity;
        this.linked = linked;
        this.host = host;
        this.link = LinkManager.get(activity);
        this.store = link.store();
        this.padKeys = new PadKeysGames(store.padKeysGames());
        this.padKeysWereOn = activity.getIntent().getBooleanExtra(PyroStream.EXTRA_PAD_KEYS_OFF, false);
        this.session = session;
        this.density = activity.getResources().getDisplayMetrics().density;
        this.badgeAlways = badgeAlways;
        this.touch = TouchUi.touchOnly(activity);
        this.menuWidthDp = CardPlacement.menuWidthDp(touch);
        this.streamWidth = width;
        this.streamHeight = height;
        this.streamBitrate = bitrateKbps;
        this.bg = Executors.newSingleThreadExecutor(r -> {
            Thread t = new Thread(r, "pyro-stream-bg");
            t.setDaemon(true);
            return t;
        });
        LiveBitrate.Endpoint ep = session.tuner != null && session.liveAllowed ? host.liveBitrateEndpoint() : null;
        this.live = ep != null ? new LiveBitrate(ep, bg) : null;
        if (session.tuner != null && live == null) session.tuner.disableProbing();
        this.pending = pending;
        this.pendingName = pendingName;

        Context c = activity;
        layer = new FrameLayout(c);
        layer.setClipChildren(false);

        scrim = new View(c);
        scrim.setBackgroundColor(c.getColor(R.color.pyro_scrim));
        scrim.setVisibility(View.GONE);
        if (touch) {
            scrim.setOnTouchListener((v, e) -> {
                if (e.getActionMasked() == android.view.MotionEvent.ACTION_UP) onScrimTap();
                return true;
            });
        }
        layer.addView(scrim, new FrameLayout.LayoutParams(-1, -1));

        badge = new LinearLayout(c);
        badge.setOrientation(LinearLayout.VERTICAL);
        badge.setPadding(dp(14), dp(7), dp(14), dp(7));
        LinearLayout badgeRow = new LinearLayout(c);
        badgeRow.setOrientation(LinearLayout.HORIZONTAL);
        badgeRow.setBaselineAligned(true);
        badgeNumber = text(c, 20, R.color.pyro_text, 600);
        badgeLabel = text(c, 12, R.color.pyro_text_soft, 400);
        badgeDetails = text(c, 12, R.color.pyro_text_soft, 400);
        badgeRow.addView(badgeNumber);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-2, -2);
        lp.leftMargin = dp(7);
        badgeRow.addView(badgeLabel, lp);
        LinearLayout.LayoutParams lp2 = new LinearLayout.LayoutParams(-2, -2);
        lp2.leftMargin = dp(10);
        badgeRow.addView(badgeDetails, lp2);
        badge.addView(badgeRow, new LinearLayout.LayoutParams(-2, -2));
        badgeMore = text(c, 12, R.color.pyro_text_soft, 400);
        badgeMore.setVisibility(View.GONE);
        badgeMore.setLineSpacing(0, 1.15f);
        LinearLayout.LayoutParams lp3 = new LinearLayout.LayoutParams(-2, -2);
        lp3.topMargin = dp(6);
        badge.addView(badgeMore, lp3);
        FrameLayout.LayoutParams blp = new FrameLayout.LayoutParams(-2, -2, Gravity.TOP | Gravity.START);
        blp.leftMargin = dp(32);
        blp.topMargin = dp(28);
        layer.addView(badge, blp);

        menu = new LinearLayout(c);
        menu.setOrientation(LinearLayout.VERTICAL);
        menu.setBackgroundColor(c.getColor(R.color.pyro_charcoal));
        menu.setPadding(dp(MENU_PAD_H_DP), dp(MENU_PAD_TOP_DP), dp(MENU_PAD_H_DP), dp(MENU_PAD_BOTTOM_DP));
        menu.setClipChildren(false);
        menu.setClipToPadding(false);
        if (touch) menu.setOnTouchListener((v, e) -> true);
        FrameLayout.LayoutParams mlp = new FrameLayout.LayoutParams(dp(menuWidthDp), -1, Gravity.END);
        menuPane = scrolling(menu);
        menuPane.setVisibility(View.GONE);
        menu.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or, ob) -> {
            if (menuOpen && noteAnswered) {
                menuPane.post(this::revealNote);
            } else if (menuOpen && b - t != ob - ot) {
                menuPane.post(this::revealFocus);
            }
            noteAnswered = false;
        });
        layer.addView(menuPane, mlp);
        View edge = new View(c);
        edge.setBackgroundColor(c.getColor(R.color.pyro_edge_soft));
        FrameLayout.LayoutParams elp = new FrameLayout.LayoutParams(dp(1), -1, Gravity.END);
        elp.rightMargin = dp(menuWidthDp);
        edge.setTag("edge");
        layer.addView(edge, elp);
        edge.setVisibility(View.GONE);

        // getDimension() would apply the font scale, and text() applies it again
        TypedValue titleSize = new TypedValue();
        c.getResources().getValue(R.dimen.pyro_text_menu_title, titleSize, true);
        TextView title = text(c, TypedValue.complexToFloat(titleSize.data), R.color.pyro_text, 600);
        title.setText(R.string.pyro_menu_title);
        statusLine = text(c, noteSp(), R.color.pyro_green, 400);
        if (touch) {
            menu.addView(title);
            LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(-1, -2);
            slp.topMargin = dp(3);
            slp.bottomMargin = dp(10);
            menu.addView(statusLine, slp);
        } else {
            LinearLayout header = new LinearLayout(c);
            header.setGravity(Gravity.CENTER_VERTICAL);
            header.setBaselineAligned(false);
            header.addView(title, new LinearLayout.LayoutParams(-2, -2));
            // Room for a second line, so a longer status doesn't move the rows
            statusLine.setMinLines(2);
            statusLine.setMaxLines(2);
            statusLine.setEllipsize(TextUtils.TruncateAt.END);
            statusLine.setGravity(Gravity.CENTER_VERTICAL);
            LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(0, -2, 1f);
            slp.leftMargin = dp(MENU_STATUS_GAP_DP);
            header.addView(statusLine, slp);
            menu.addView(header, new LinearLayout.LayoutParams(-1, -2));
            bands.add(new Band(header, new TextView[]{title}, new TextView[]{statusLine}));
        }

        sourcePickers = new LinearLayout(c);
        sourcePickers.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams splp = new LinearLayout.LayoutParams(-1, -2);
        splp.topMargin = dp(touch ? 0 : 10);
        menu.addView(sourcePickers, splp);
        sourceButton = picker(c, sourcePickers, R.string.pyro_menu_source, false);
        // setSingleLine would drop the 44dp minimum height
        sourceButton.setMaxLines(1);
        sourceButton.setEllipsize(TextUtils.TruncateAt.END);
        Focus.lift(sourceButton, 1.012f, null);
        sourceButton.setOnClickListener(v -> pickSource(null));
        noLinkNote = text(c, noteSp(), R.color.pyro_text_muted, 400);
        noLinkNote.setText(R.string.pyro_menu_no_link);
        noLinkNote.setVisibility(View.GONE);
        LinearLayout.LayoutParams nllp = new LinearLayout.LayoutParams(-1, -2);
        nllp.topMargin = dp(touch ? 0 : 10);
        menu.addView(noLinkNote, nllp);

        LinearLayout pickers = new LinearLayout(c);
        pickers.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams plp = new LinearLayout.LayoutParams(-1, -2);
        plp.topMargin = dp(12);
        menu.addView(pickers, plp);
        resButton = picker(c, pickers, R.string.pyro_menu_resolution, false);
        fpsButton = picker(c, pickers, R.string.pyro_menu_frame_rate, true);
        sourceButton.setNextFocusDownId(resButton.getId());
        LinearLayout pickers2 = new LinearLayout(c);
        pickers2.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams p2lp = new LinearLayout.LayoutParams(-1, -2);
        p2lp.topMargin = dp(10);
        menu.addView(pickers2, p2lp);
        rateButton = picker(c, pickers2, R.string.pyro_menu_bitrate, false);
        pacingButton = picker(c, pickers2, R.string.pyro_menu_pacing, true);
        resButton.setOnClickListener(v -> pickResolution());
        fpsButton.setOnClickListener(v -> pickFrameRate());
        rateButton.setOnClickListener(v -> pickBitrate());
        pacingButton.setOnClickListener(v -> pickPacing());

        statsButton = toggleRow(c);
        statsButton.setText(R.string.pyro_menu_stats);
        statsButton.setOnClickListener(v -> {
            detailsOn = !detailsOn;
            setOn(statsButton, detailsOn);
            renderBadge();
        });
        padKeysButton = toggleRow(c);
        padKeysButton.setText(R.string.pyro_menu_pad_keys);
        padKeysButton.setVisibility(View.GONE);
        padKeysButton.setOnClickListener(v -> {
            if (padKeys.toggle()) store.setPadKeysGames(padKeys.encode());
            renderPadKeys(false);
        });
        TextView guideButton = row(c);
        guideButton.setText(R.string.pyro_menu_guide);
        guideButton.setOnClickListener(v -> {
            closeMenu();
            host.pressGuide();
        });
        LinearLayout statsRow = null;
        if (!touch) {
            statsRow = new LinearLayout(c);
            statsRow.setClipChildren(false);
            statsRow.setBaselineAligned(false);
            statsRow.addView(statsButton, new LinearLayout.LayoutParams(0, -2, 1f));
            LinearLayout.LayoutParams gblp = new LinearLayout.LayoutParams(0, -2, 1f);
            gblp.leftMargin = dp(MENU_COLUMN_GAP_DP);
            statsRow.addView(guideButton, gblp);
        }
        for (View r : touch ? new View[]{statsButton, padKeysButton, guideButton} : new View[]{statsRow, padKeysButton}) {
            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(-1, -2);
            rlp.topMargin = dp(10);
            menu.addView(r, rlp);
        }

        if (TouchUi.onScreenKeyboardRow(touch)) {
            softKeyboardButton = row(c);
            softKeyboardButton.setText(R.string.pyro_menu_soft_keyboard);
            softKeyboardButton.setOnClickListener(v -> {
                closeMenu();
                host.toggleSoftKeyboard();
            });
            LinearLayout.LayoutParams sklp = new LinearLayout.LayoutParams(-1, -2);
            sklp.topMargin = dp(10);
            menu.addView(softKeyboardButton, sklp);
        } else {
            softKeyboardButton = null;
        }

        keyboardButton = row(c);
        keyboardButton.setText(R.string.pyro_menu_keyboard);
        keyboardButton.setOnClickListener(v -> focusWindow(false));
        windowButton = row(c);
        windowButton.setText(R.string.pyro_menu_next_window);
        windowButton.setOnClickListener(v -> focusWindow(true));
        if (touch) {
            focusRow = null;
            for (View r : new View[]{keyboardButton, windowButton}) {
                LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(-1, -2);
                flp.topMargin = dp(10);
                menu.addView(r, flp);
            }
        } else {
            focusRow = new LinearLayout(c);
            focusRow.setClipChildren(false);
            focusRow.setBaselineAligned(false);
            focusRow.addView(keyboardButton, new LinearLayout.LayoutParams(0, -2, 1f));
            LinearLayout.LayoutParams wblp = new LinearLayout.LayoutParams(0, -2, 1f);
            wblp.leftMargin = dp(MENU_COLUMN_GAP_DP);
            focusRow.addView(windowButton, wblp);
            LinearLayout.LayoutParams frlp = new LinearLayout.LayoutParams(-1, -2);
            frlp.topMargin = dp(10);
            menu.addView(focusRow, frlp);
        }
        focusNote = text(c, noteSp(), R.color.pyro_text_muted, 400);
        focusNote.setVisibility(View.GONE);
        LinearLayout.LayoutParams fnlp = new LinearLayout.LayoutParams(-1, -2);
        fnlp.topMargin = dp(6);
        menu.addView(focusNote, fnlp);
        renderFocusRows();

        suggestButton = text(c, 14, itemText(), 500);
        suggestButton.setGravity(Gravity.CENTER);
        suggestButton.setBackgroundResource(touch ? R.drawable.pyro_row_bg : R.drawable.pyro_menu_row_bg);
        suggestButton.setFocusable(true);
        suggestButton.setClickable(true);
        suggestButton.setPadding(0, dp(10), 0, dp(10));
        TouchUi.fingerSize(suggestButton, touch);
        suggestButton.setVisibility(View.GONE);
        suggestButton.setOnClickListener(v -> acceptModeSuggestion());
        LinearLayout.LayoutParams sglp = new LinearLayout.LayoutParams(-1, -2);
        sglp.topMargin = dp(12);
        menu.addView(suggestButton, sglp);

        menu.addView(new View(c), new LinearLayout.LayoutParams(-1, 0, 1f));

        quitButton = text(c, 15, R.color.pyro_charcoal, 600);
        quitButton.setText(R.string.pyro_menu_quit);
        quitButton.setGravity(Gravity.CENTER);
        quitButton.setBackgroundResource(touch ? R.drawable.pyro_quit_bg : R.drawable.pyro_menu_quit_bg);
        quitButton.setFocusable(true);
        quitButton.setClickable(true);
        quitButton.setPadding(0, dp(11), 0, dp(11));
        TouchUi.fingerSize(quitButton, touch);
        if (!touch) Focus.lift(quitButton, 1.012f, null);
        quitButton.setOnClickListener(v -> confirmQuit());
        LinearLayout.LayoutParams qlp = new LinearLayout.LayoutParams(-1, -2);
        qlp.topMargin = dp(14);
        menu.addView(quitButton, qlp);
        TextView quitHelp = text(c, noteSp(), R.color.pyro_text_muted, 400);
        quitHelp.setText(TouchUi.quitHelp(touch));
        quitHelp.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams qhlp = new LinearLayout.LayoutParams(-1, -2);
        qhlp.topMargin = dp(7);
        menu.addView(quitHelp, qhlp);
        if (!touch) {
            band(sourcePickers, sourceButton);
            band(noLinkNote, noLinkNote);
            band(pickers, resButton, fpsButton);
            band(pickers2, rateButton, pacingButton);
            band(statsRow, statsButton, guideButton);
            for (TextView r : new TextView[]{padKeysButton, focusNote, suggestButton, quitButton,
                    quitHelp}) {
                band(r, r);
            }
            band(focusRow, keyboardButton, windowButton);
        }
        menuRows = new View[]{sourceButton, resButton, fpsButton, rateButton, pacingButton, statsButton,
                touch ? padKeysButton : guideButton, touch ? guideButton : padKeysButton, softKeyboardButton, keyboardButton, windowButton, suggestButton, quitButton};

        root.addView(layer, new FrameLayout.LayoutParams(-1, -1));
        cards = new StreamCards(activity, root, touch);
        cards.avoid(badge);
        cards.setFocusReturn(() -> {
            if (menuOpen) {
                quitButton.requestFocus();
            } else {
                syncCapture();
                host.focusStream();
            }
        });
        updatePickers();
        renderBadge();
        if (linked) {
            link.addListener(this);
            renderLaunch(link.launches());
        } else {
            renderSources();
        }
    }

    private int dp(float v) {
        return Math.round(v * density);
    }

    private TextView text(Context c, float sp, int colorRes, int weight) {
        TextView t = new TextView(c);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        t.setTextColor(c.getColorStateList(colorRes));
        t.setIncludeFontPadding(false);
        Typeface base = c.getResources().getFont(R.font.outfit);
        t.setTypeface(Typeface.create(base, weight, false));
        return t;
    }

    // A phone's menu opens with the focus on a row, where a solid fill would look chosen
    private int itemText() {
        return touch ? R.color.pyro_text : R.color.pyro_menu_text;
    }

    private float noteSp() {
        return touch ? 12 : 13;
    }

    /** The menu can be taller than the screen; without this, End stream is off it. */
    private ScrollView scrolling(View menu) {
        ScrollView pane = new ScrollView(menu.getContext()) {
            @Override
            protected void onMeasure(int widthSpec, int heightSpec) {
                if (!touch) fitMenu(MeasureSpec.getSize(heightSpec));
                super.onMeasure(widthSpec, heightSpec);
            }
        };
        pane.setFillViewport(true);
        pane.setVerticalScrollBarEnabled(false);
        pane.addView(menu, new FrameLayout.LayoutParams(-1, -2));
        return pane;
    }

    /** One row of a TV's menu: columns of texts, each with its size and padding before the fit. */
    private final class Band {
        final View holder;
        final TextView[][] columns;
        final int gap;
        final float[][] sizes;
        final int[][] pads, margins;

        Band(View holder, TextView[]... columns) {
            this.holder = holder;
            this.columns = columns;
            this.gap = topMargin(holder);
            sizes = new float[columns.length][];
            pads = new int[columns.length][];
            margins = new int[columns.length][];
            for (int i = 0; i < columns.length; i++) {
                int n = columns[i].length;
                sizes[i] = new float[n];
                pads[i] = new int[n];
                margins[i] = new int[n];
                for (int j = 0; j < n; j++) {
                    TextView t = columns[i][j];
                    sizes[i][j] = t.getTextSize();
                    pads[i][j] = t.getPaddingTop();
                    margins[i][j] = t == holder ? 0 : topMargin(t);
                }
            }
        }

        boolean shown() {
            // The answer's room is kept, so it doesn't resize the menu
            return (holder == focusNote ? focusRow : holder).getVisibility() != View.GONE;
        }

        MenuFit.Row row() {
            int pad = 0;
            for (int i = 0; i < columns.length; i++) {
                int column = 0;
                for (int j = 0; j < columns[i].length; j++) column += 2 * pads[i][j] + margins[i][j];
                pad = Math.max(pad, column);
            }
            return new MenuFit.Row(gap, pad, this::textHeight);
        }

        private float textHeight(float scale) {
            int tallest = 0;
            for (int i = 0; i < columns.length; i++) {
                int column = 0;
                for (int j = 0; j < columns[i].length; j++) {
                    column += tallest(columns[i][j], sizes[i][j] * scale, width(i, scale));
                }
                tallest = Math.max(tallest, column);
            }
            return tallest;
        }

        private int width(int column, float scale) {
            int inside = dp(menuWidthDp) - 2 * dp(MENU_PAD_H_DP);
            if (columns[columns.length - 1][0] != statusLine) {
                return (inside - dp(MENU_COLUMN_GAP_DP) * (columns.length - 1)) / columns.length;
            }
            TextView title = columns[0][0];
            int taken = (int) Math.ceil(paint(title, sizes[0][0] * scale).measureText(title.getText().toString()));
            return column == 0 ? taken : inside - taken - dp(MENU_STATUS_GAP_DP);
        }

        void apply(MenuFit f) {
            setTopMargin(holder, (int) (gap * f.gaps));
            for (int i = 0; i < columns.length; i++) {
                for (int j = 0; j < columns[i].length; j++) {
                    TextView t = columns[i][j];
                    int pad = (int) (pads[i][j] * f.pads);
                    t.setTextSize(TypedValue.COMPLEX_UNIT_PX, sizes[i][j] * f.text);
                    t.setPadding(t.getPaddingLeft(), pad, t.getPaddingRight(), pad);
                    if (t != holder) setTopMargin(t, (int) (margins[i][j] * f.pads));
                }
            }
        }
    }

    private static int topMargin(View v) {
        return ((ViewGroup.MarginLayoutParams) v.getLayoutParams()).topMargin;
    }

    private static void setTopMargin(View v, int px) {
        ViewGroup.MarginLayoutParams lp = (ViewGroup.MarginLayoutParams) v.getLayoutParams();
        lp.topMargin = px;
        v.setLayoutParams(lp);
    }

    /** Adds a row to the fit. A picker's value brings the label above it. */
    private void band(View holder, TextView... rows) {
        TextView[][] columns = new TextView[rows.length][];
        for (int i = 0; i < rows.length; i++) {
            ViewGroup parent = (ViewGroup) rows[i].getParent();
            boolean picker = rows[i] != holder && parent != holder;
            columns[i] = picker ? new TextView[]{(TextView) parent.getChildAt(0), rows[i]} : new TextView[]{rows[i]};
        }
        bands.add(new Band(holder, columns));
    }

    private int tallest(TextView t, float px, int width) {
        if (t != focusNote) return textHeight(t, t.getText(), px, width);
        int h = 0;
        for (int note : FOCUS_NOTES) h = Math.max(h, textHeight(t, activity.getText(note), px, width));
        return h;
    }

    private static TextPaint paint(TextView t, float px) {
        TextPaint p = new TextPaint(t.getPaint());
        p.setTextSize(px);
        return p;
    }

    private static int textHeight(TextView t, CharSequence s, float px, int width) {
        int room = Math.max(1, width - t.getCompoundPaddingLeft() - t.getCompoundPaddingRight());
        StaticLayout l = StaticLayout.Builder.obtain(s, 0, s.length(), paint(t, px), room)
                .setIncludePad(false)
                .setUseLineSpacingFromFallbacks(true)
                .setBreakStrategy(t.getBreakStrategy())
                .setHyphenationFrequency(t.getHyphenationFrequency())
                .build();
        int count = Math.min(l.getLineCount(), t.getMaxLines());
        return l.getLineTop(count) + Math.max(0, t.getMinLines() - count) * l.getLineTop(1);
    }

    /**
     * Runs while the menu is measured, so a row that appears is drawn once, at its final size. It
     * works from the texts, not the views' heights, so the same rows always give the same fit.
     */
    private void fitMenu(int height) {
        List<MenuFit.Row> rows = new ArrayList<>();
        for (Band b : bands) {
            if (b.shown()) rows.add(b.row());
        }
        float smallest = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, noteSp(),
                activity.getResources().getDisplayMetrics());
        MenuFit f = MenuFit.of(height - dp(MENU_PAD_TOP_DP) - dp(MENU_PAD_BOTTOM_DP),
                Math.min(1, MenuFit.MIN_TEXT_DP * density / smallest), rows);
        if (f.same(fit)) return;
        fit = f;
        for (Band b : bands) b.apply(f);
    }

    private TextView header(Context c, int res) {
        TextView h = text(c, 12, R.color.pyro_text_muted, 500);
        h.setText(activity.getString(res).toUpperCase(Locale.getDefault()));
        h.setLetterSpacing(0.07f);
        h.setPadding(0, dp(4), 0, dp(4));
        return h;
    }

    private TextView row(Context c) {
        TextView r = text(c, 14, itemText(), 400);
        r.setBackgroundResource(touch ? R.drawable.pyro_row_bg : R.drawable.pyro_menu_row_bg);
        r.setFocusable(true);
        r.setClickable(true);
        r.setGravity(Gravity.CENTER_VERTICAL);
        r.setPadding(dp(11), dp(9), dp(11), dp(9));
        TouchUi.fingerSize(r, touch);
        r.setCompoundDrawablePadding(dp(9));
        Focus.lift(r, 1.012f, null);
        return r;
    }

    /** The dot shows the state. On a TV's focused fill it has a dark edge: green is too close to it. */
    private void mark(TextView r, boolean on) {
        r.setActivated(on);
        GradientDrawable dot = new GradientDrawable();
        dot.setShape(GradientDrawable.OVAL);
        dot.setColor(activity.getColor(on ? R.color.pyro_green : R.color.pyro_text_faint));
        dot.setSize(dp(7), dp(7));
        if (!touch) {
            dot.setStroke(dp(1.5f), new ColorStateList(new int[][]{{android.R.attr.state_focused}, {}},
                    new int[]{activity.getColor(R.color.pyro_on_accent), 0}));
            // The fill ends at the middle of the edge, which leaves 7dp of it
            dot.setSize(dp(8.5f), dp(8.5f));
        }
        r.setCompoundDrawablesRelativeWithIntrinsicBounds(dot, null, null, null);
    }

    private TextView toggleRow(Context c) {
        TextView r = row(c);
        r.setAccessibilityDelegate(new View.AccessibilityDelegate() {
            @Override
            public void onInitializeAccessibilityNodeInfo(View v, AccessibilityNodeInfo info) {
                super.onInitializeAccessibilityNodeInfo(v, info);
                info.setCheckable(true);
                info.setChecked(v.isActivated());
            }

            @Override
            public void onInitializeAccessibilityEvent(View v, AccessibilityEvent event) {
                super.onInitializeAccessibilityEvent(v, event);
                event.setChecked(v.isActivated());
            }
        });
        mark(r, false);
        return r;
    }

    private void setOn(TextView toggle, boolean on) {
        if (toggle.isActivated() == on) return;
        mark(toggle, on);
        // setActivated doesn't tell a screen reader
        toggle.sendAccessibilityEvent(AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED);
    }

    private TextView picker(Context c, LinearLayout parent, int labelRes, boolean second) {
        LinearLayout col = new LinearLayout(c);
        col.setOrientation(LinearLayout.VERTICAL);
        // Else a lifted value loses its sides and its glow
        col.setClipChildren(false);
        parent.setClipChildren(false);
        TextView label = text(c, noteSp(), R.color.pyro_text_muted, 400);
        label.setText(labelRes);
        col.addView(label);
        TextView value = text(c, 13, itemText(), 400);
        value.setBackgroundResource(touch ? R.drawable.pyro_chip_bg : R.drawable.pyro_menu_chip_bg);
        value.setFocusable(true);
        value.setClickable(true);
        value.setPadding(dp(9), dp(7), dp(9), dp(7));
        value.setGravity(Gravity.CENTER_VERTICAL);
        TouchUi.fingerSize(value, touch);
        Focus.lift(value, 1.03f, null);
        value.setId(View.generateViewId());
        label.setLabelFor(value.getId());
        LinearLayout.LayoutParams vlp = new LinearLayout.LayoutParams(-1, -2);
        vlp.topMargin = dp(5);
        col.addView(value, vlp);
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(0, -2, 1f);
        if (second) clp.leftMargin = dp(MENU_COLUMN_GAP_DP);
        parent.addView(col, clp);
        return value;
    }

    private void showRow(View row, View holder, boolean visible) {
        if (!visible && row.isFocused()) {
            boolean[] shown = new boolean[menuRows.length];
            int at = 0;
            for (int i = 0; i < menuRows.length; i++) {
                if (menuRows[i] == row) at = i;
                shown[i] = menuRows[i] != null && menuRows[i].isShown();
            }
            int next = SourcePick.neighbour(shown, at);
            if (next >= 0) moveFocus(menuRows[next]);
        }
        holder.setVisibility(visible ? View.VISIBLE : View.GONE);
    }

    private void moveFocus(View row) {
        row.requestFocusFromTouch();
        if (covered()) settleFocus();
    }

    private boolean covered() {
        return picker != null || renaming != null;
    }

    // A dialog in the menu is as wide as its rows: a lifted one would stick out at its sides
    private void settleFocus() {
        View focused = activity.getCurrentFocus();
        if (focused != null && isInMenu(focused)) Focus.settle(focused);
    }

    private void uncovered() {
        View focused = activity.getCurrentFocus();
        if (!covered() && focused != null && isInMenu(focused)) Focus.liftAgain(focused);
    }

    private void revealFocus() {
        View focused = activity.getCurrentFocus();
        if (!menuOpen || focused == null || !isInMenu(focused)) return;
        if (focused == quitButton) {
            menuPane.smoothScrollTo(0, menu.getHeight());
        } else if (focused == sourceButton) {
            menuPane.smoothScrollTo(0, 0);
        } else {
            focused.requestRectangleOnScreen(new Rect(0, 0, focused.getWidth(), focused.getHeight()));
        }
    }

    // Else OK on the row above it seems to do nothing
    private void revealNote() {
        if (!menuOpen || !focusNote.isShown()) return;
        focusNote.requestRectangleOnScreen(new Rect(0, 0, focusNote.getWidth(), focusNote.getHeight() + dp(16)));
    }

    private Sources sources() {
        return linked ? link.lastSources() : Sources.empty();
    }

    private void renderSources() {
        Sources s = sources();
        List<SourcePick.Row> rows = SourcePick.rows(s);
        int at = SourcePick.shown(rows, s, current);
        String name = at >= 0 ? rows.get(at).name : nameOf(s, current);
        sourceButton.setText(name != null ? name : activity.getString(R.string.pyro_menu_source_none));
        showRow(sourceButton, sourcePickers, !rows.isEmpty());
        noLinkNote.setVisibility(rows.isEmpty() && !online() ? View.VISIBLE : View.GONE);
        if (picker != null && pickingSource) updateSourceOptions(rows);
    }

    private boolean online() {
        return linked && link.isPaired() && link.state() == LinkManager.State.ONLINE;
    }

    private void pickSource(SourceRef focus) {
        Sources s = sources();
        List<SourcePick.Row> rows = SourcePick.rows(s);
        if (rows.isEmpty()) return;
        View content = newPicker(R.string.pyro_menu_source);
        pickingSource = true;
        sourceList = new SourcePick.Open(rows);
        if (!s.displays.isEmpty()) {
            TextView help = content.findViewById(R.id.pickerHelp);
            help.setText(TouchUi.renameHint(touch));
            help.setVisibility(View.VISIBLE);
        }
        fillSourceOptions(rows);
        int at = focus != null ? SourcePick.indexOf(rows, focus) : SourcePick.shown(rows, s, current);
        showPicker(pickerOptions.findViewWithTag(rows.get(Math.max(at, 0)).ref));
    }

    private void updateSourceOptions(List<SourcePick.Row> rows) {
        if (rows.isEmpty()) {
            closePicker();
            return;
        }
        View focused = pickerOptions.getFocusedChild();
        SourceRef on = focused != null ? (SourceRef) focused.getTag() : null;
        List<SourcePick.Row> before = sourceList.rows();
        sourceList.update(rows, on, SystemClock.uptimeMillis());
        if (SourcePick.sameOrder(before, rows)) {
            for (SourcePick.Row r : rows) bindSourceOption(pickerOptions.findViewWithTag(r.ref), r);
            return;
        }
        fillSourceOptions(rows);
        int at = SourcePick.focusAfter(before, on, rows);
        if (at >= 0) pickerOptions.findViewWithTag(rows.get(at).ref).requestFocus();
    }

    private void fillSourceOptions(List<SourcePick.Row> rows) {
        pickerOptions.removeAllViews();
        String kind = null;
        for (SourcePick.Row r : rows) {
            if (!r.ref.kind.equals(kind)) {
                kind = r.ref.kind;
                pickerOptions.addView(header(activity, r.ref.isApp() ? R.string.pyro_apps
                        : r.ref.isDisplay() ? R.string.pyro_displays : R.string.pyro_programs));
            }
            View opt = addOption();
            opt.setTag(r.ref);
            bindSourceOption(opt, r);
        }
    }

    private void bindSourceOption(View opt, SourcePick.Row r) {
        Sources s = sources();
        int at = SourcePick.shown(sourceList.rows(), s, current);
        bindOption(opt, r.name, r.state != 0 ? activity.getString(r.state) : r.detail,
                at >= 0 && sourceList.rows().get(at).ref.equals(r.ref));
        opt.setOnClickListener(v -> {
            SourcePick.Row picked = sourceList.pick(r.ref, SystemClock.uptimeMillis());
            if (picked == null) return;
            closePicker();
            select(picked.ref, picked.name);
        });
        if (r.ref.isDisplay()) {
            opt.setOnLongClickListener(v -> {
                closePicker();
                rename(r.ref, r.name);
                return true;
            });
        }
    }

    private View newPicker(int title) {
        closePicker();
        Dialog d = new Dialog(activity, R.style.PyroDialog);
        d.requestWindowFeature(Window.FEATURE_NO_TITLE);
        ViewGroup content = (ViewGroup) d.getLayoutInflater().inflate(R.layout.pyro_picker, null);
        content.setClipChildren(true);
        ((TextView) content.findViewById(R.id.pickerTitle)).setText(title);
        content.findViewById(R.id.pickerHelp).setVisibility(View.GONE);
        d.setContentView(content);
        d.setOnDismissListener(x -> {
            if (picker == d) picker = null;
            uncovered();
        });
        picker = d;
        pickingSource = false;
        pickerOptions = content.findViewById(R.id.pickerOptions);
        return content;
    }

    private View addOption() {
        View opt = picker.getLayoutInflater().inflate(R.layout.pyro_picker_option, pickerOptions, false);
        pickerOptions.addView(opt);
        if (touch) return opt;
        opt.setBackgroundResource(R.drawable.pyro_menu_option_bg);
        ((TextView) opt.findViewById(R.id.optLabel)).setTextColor(activity.getColorStateList(R.color.pyro_menu_text));
        ((TextView) opt.findViewById(R.id.optNote)).setTextColor(
                activity.getColorStateList(R.color.pyro_menu_text_muted));
        ((ImageView) opt.findViewById(R.id.optCheck)).setImageTintList(
                activity.getColorStateList(R.color.pyro_menu_check));
        return opt;
    }

    private static void bindOption(View opt, String label, String note, boolean chosen) {
        ((TextView) opt.findViewById(R.id.optLabel)).setText(label);
        TextView n = opt.findViewById(R.id.optNote);
        n.setText(note);
        n.setSingleLine(true);
        n.setEllipsize(TextUtils.TruncateAt.END);
        n.setVisibility(note != null && !note.isEmpty() ? View.VISIBLE : View.GONE);
        opt.findViewById(R.id.optCheck).setVisibility(chosen ? View.VISIBLE : View.INVISIBLE);
        opt.setSelected(chosen);
    }

    private void showPicker(View focus) {
        settleFocus();
        inMenu(picker).show();
        if (focus == null) return;
        focus.post(() -> {
            if (!focus.requestFocus()) {
                focus.requestRectangleOnScreen(new Rect(0, 0, focus.getWidth(), focus.getHeight()), true);
            }
        });
    }

    private void closePicker() {
        Dialog d = picker;
        picker = null;
        if (d != null) d.dismiss();
    }

    private void pickOne(int title, String[] names, int checked, IntConsumer onPick) {
        List<Option> options = new ArrayList<>();
        for (String name : names) options.add(new Option(null, name, null));
        pickOne(title, options, checked, onPick);
    }

    private void pickOne(int title, List<Option> options, int checked, IntConsumer onPick) {
        newPicker(title);
        boolean[] offered = new boolean[options.size()];
        for (int i = 0; i < offered.length; i++) {
            final int which = i;
            Option o = options.get(i);
            offered[i] = o.reason == null;
            View opt = addOption();
            bindOption(opt, o.label, o.reason, i == checked);
            if (offered[i]) {
                opt.setOnClickListener(v -> {
                    closePicker();
                    onPick.accept(which);
                });
                continue;
            }
            opt.setStateDescription(activity.getString(R.string.pyro_choice_not_available));
            opt.setOnClickListener(v -> endingLine(o.reason, false));
            opt.setFocusable(false);
            opt.setFocusableInTouchMode(false);
            opt.findViewById(R.id.optLabel).setAlpha(UNAVAILABLE_ALPHA);
            opt.findViewById(R.id.optCheck).setAlpha(UNAVAILABLE_ALPHA);
        }
        showPicker(pickerOptions.getChildAt(focusRow(offered, checked)));
    }

    static int focusRow(boolean[] offered, int checked) {
        if (checked >= 0 && offered[checked]) return checked;
        for (int i = 0; i < offered.length; i++) {
            if (offered[i]) return i;
        }
        return 0;
    }

    private String nameOf(Sources s, SourceRef ref) {
        return s.nameOf(ref);
    }

    private String streamSize() {
        return activity.getString(R.string.pyro_status_size, streamWidth, streamHeight, streamBitrate / 1000);
    }

    private void renderStatusLine() {
        Sources s = link.lastSources();
        int color;
        String text;
        LaunchTracker launch = link.launches();
        LaunchTracker.Phase phase = launch.phase();
        switch (SourcePick.line(miss, online(), asked != null, linked && launch.busy(),
                linked && phase == LaunchTracker.Phase.FAILED,
                switching != null, switchFailed)) {
            case MISSED:
                color = R.color.pyro_red;
                text = activity.getString(miss.text);
                break;
            case LAUNCH:
                color = phase == LaunchTracker.Phase.FAILED ? R.color.pyro_red : R.color.pyro_amber;
                text = launchText(launch);
                break;
            case FAILED:
                color = R.color.pyro_red;
                text = activity.getString(R.string.pyro_status_failed, orDots(nameOf(s, switching)));
                break;
            case SWITCHING:
                color = R.color.pyro_amber;
                text = activity.getString(R.string.pyro_status_switching, orDots(nameOf(s, switching)));
                break;
            case LIVE: {
                String n = nameOf(s, current);
                color = R.color.pyro_green;
                text = n != null ? activity.getString(R.string.pyro_status_live, session.format(), n)
                        : activity.getString(R.string.pyro_status_streaming, session.format(), streamSize());
                break;
            }
            default:
                color = R.color.pyro_text_muted;
                text = activity.getString(R.string.pyro_status_streaming, session.format(), streamSize());
        }
        statusLine.setTextColor(activity.getColor(color));
        statusLine.setText(text);
    }

    private static String orDots(String name) {
        return name != null ? name : "…";
    }

    private void missed(Exception e) {
        miss = SourcePick.miss(e, online());
        renderStatusLine();
    }

    private double hostMs() {
        return SharedStream.hostMs(lastStatus, link.state() == LinkManager.State.ONLINE,
                lastStats != null ? lastStats.hostFrameMs : Double.NaN);
    }

    private void renderBadge() {
        badge.setVisibility(badgeAlways || menuOpen ? View.VISIBLE : View.GONE);
        double host = hostMs();
        double net = lastStats != null ? lastStats.rttMs : Double.NaN;
        double dec = lastStats != null ? lastStats.decodeMs : Double.NaN;
        double total = PerfStats.total(host, net, dec);
        LatencyGrade g = LatencyGrade.of(total);

        GradientDrawable bg = new GradientDrawable();
        bg.setCornerRadius(dp(18));
        bg.setColor(g.fillColor);
        bg.setStroke(dp(1), g.borderColor);
        badge.setBackground(bg);
        badgeNumber.setTextColor(g.textColor);
        badgeNumber.setText(activity.getString(R.string.pyro_badge_ms,
                Double.isNaN(total) ? "–" : LatencyGrade.format(total)));
        badgeLabel.setText(g.label);
        badgeDetails.setText(activity.getString(R.string.pyro_details, LatencyGrade.format(host),
                activity.getString(NetworkKey.legName(transport())), LatencyGrade.format(net),
                LatencyGrade.format(dec)));
        badgeMore.setVisibility(detailsOn ? View.VISIBLE : View.GONE);
    }

    private void updatePickers() {
        String size = saved(RESOLUTION), fps = saved(FPS);
        resButton.setText(value(size, sizeName(size), sizeName(streamWidth + "x" + streamHeight)));
        fpsButton.setText(value(fps, LinkModes.AUTO.equals(fps) ? "" : fpsName(Integer.parseInt(fps)),
                fpsName(session.streamMode.fps)));
        rateButton.setText(bitrateName(usedBitrate()));
        pacingButton.setText(Pacing.labelRes(Pacing.current(activity)));
    }

    private boolean pyroWaveRuns() {
        return session.codecPlan.pyrowave() && session.streamCodec() == null;
    }

    private String value(String saved, String savedName, String runs) {
        int text = valueText(saved, savedName, runs);
        return text == R.string.pyro_mode_auto_for ? activity.getString(text, runs)
                : text != 0 ? activity.getString(text, savedName, runs) : runs;
    }

    /** What is saved with what runs; 0 when both are the same. */
    static int valueText(String saved, String savedName, String runs) {
        if (LinkModes.AUTO.equals(saved)) return R.string.pyro_mode_auto_for;
        return savedName.equals(runs) ? 0 : R.string.pyro_menu_now;
    }

    private int usedBitrate() {
        return usedBitrate(session.tuner != null, streamBitrate);
    }

    static int usedBitrate(boolean auto, int streamKbps) {
        return auto ? LinkStore.BITRATE_AUTO : streamKbps;
    }

    private String bitrateName(int mode) {
        if (mode == LinkStore.BITRATE_AUTO) {
            return activity.getString(R.string.pyro_menu_bitrate_auto, streamBitrate / 1000);
        }
        return activity.getString(R.string.pyro_menu_mbps, mode / 1000);
    }

    public void showMenuButton() {
        if (menuButton != null) return;
        TextView pill = text(activity, 13, R.color.pyro_text, 500);
        pill.setText(R.string.pyro_menu_button);
        pill.setBackgroundResource(R.drawable.pyro_pill_bg);
        pill.setPadding(dp(16), dp(7), dp(16), dp(7));
        FrameLayout target = new FrameLayout(activity);
        target.setPadding(dp(10), dp(8), dp(10), dp(8));
        target.addView(pill, new FrameLayout.LayoutParams(-2, -2));
        target.setAlpha(0.8f);
        target.setContentDescription(activity.getString(R.string.pyro_menu_button));
        target.setOnClickListener(v -> openMenu());
        target.setFocusable(false);
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(-2, -2, Gravity.TOP | Gravity.CENTER_HORIZONTAL);
        lp.topMargin = dp(4);
        layer.addView(target, lp);
        menuButton = target;
        renderMenuButton();
    }

    public void setPictureInPicture(boolean pip) {
        inPip = pip;
        cards.setPictureInPicture(pip);
        renderMenuButton();
    }

    private void renderMenuButton() {
        if (menuButton != null) menuButton.setVisibility(menuOpen || inPip ? View.GONE : View.VISIBLE);
    }

    public boolean isMenuOpen() {
        return menuOpen;
    }

    public boolean capturesInput() {
        return InputCapture.captures(menuOpen, cards.asking(), leaving, hostCaptured);
    }

    private void onScrimTap() {
        if (!cards.pickSafe()) closeMenu();
    }

    private final InputCapture.PointerTap pointerTap = new InputCapture.PointerTap();
    private boolean hostCaptured;

    private void beginCapture() {
        hostCaptured = true;
        pointerTap.reset();
        host.inputCaptured(true);
    }

    private void syncCapture() {
        if (hostCaptured && !capturesInput() && !leaving) {
            hostCaptured = false;
            host.inputCaptured(false);
        }
    }

    public boolean pointerWhileCaptured(android.view.MotionEvent e) {
        if (pointerTap.onEvent(e.getActionMasked())) cards.pickSafe();
        return true;
    }

    public StreamCards cards() {
        return cards;
    }

    public void openMenu() {
        if (menuOpen || leaving || cards.asking()) return;
        menuOpen = true;
        beginCapture();
        openedAt = SystemClock.uptimeMillis();
        heldAtOpen.clear();
        for (int k : OPEN_KEYS) heldAtOpen.add(k);
        backDown = false;
        main.removeCallbacks(backLongPress);
        scrim.setVisibility(View.VISIBLE);
        menuPane.setVisibility(View.VISIBLE);
        layer.findViewWithTag("edge").setVisibility(View.VISIBLE);
        if (touch) layer.bringToFront();
        cards.setMenuOpen(true);
        renderMenuButton();
        renderSources();
        renderStatusLine();
        renderBadge();
        updatePickers();
        focusNote.setVisibility(View.GONE);
        renderFocusRows();
        if (linked) link.refresh();
        menuPane.scrollTo(0, 0);
        View target = sourceButton.isShown() ? sourceButton : quitButton;
        target.requestFocusFromTouch();
        menuPane.post(this::revealFocus);
    }

    public void closeMenu() {
        if (!menuOpen) return;
        menuOpen = false;
        closePicker();
        scrim.setVisibility(View.GONE);
        menuPane.setVisibility(View.GONE);
        layer.findViewWithTag("edge").setVisibility(View.GONE);
        renderBadge();
        renderMenuButton();
        cards.setMenuOpen(false);
        syncCapture();
        host.focusStream();
    }

    private final KeyboardBack keyboardBack = new KeyboardBack();

    public boolean dispatchKey(KeyEvent e) {
        return dispatchKey(e, false);
    }

    public boolean dispatchKeyPreIme(KeyEvent e) {
        return dispatchKey(e, true);
    }

    private boolean dispatchKey(KeyEvent e, boolean preIme) {
        int code = e.getKeyCode();
        boolean down = e.getAction() == KeyEvent.ACTION_DOWN;
        boolean up = e.getAction() == KeyEvent.ACTION_UP;
        boolean remote = !isGamepad(e.getDevice());

        if (code == KeyEvent.KEYCODE_BACK && remote && (down || up) && !fromMouse(e)) {
            boolean known = keyboardBack.keyboardOwns(e.getDownTime());
            KeyboardBack.Route route = keyboardBack.route(down, e.getRepeatCount(), e.getDownTime(), preIme,
                    !known && down && e.getRepeatCount() == 0 && host.softKeyboardShown(), menuOpen, cards.asking());
            if (route != KeyboardBack.Route.OVERLAY) {
                if (!known) {
                    backDown = false;
                    backDownEvent = null;
                    main.removeCallbacks(backLongPress);
                    LimeLog.info("Pyrovision: Back with the on-screen keyboard up goes to the keyboard ("
                            + (preIme ? "pre-IME" : "after the keyboard") + ")");
                }
                return route == KeyboardBack.Route.SWALLOW;
            }
        }

        if (cards.asking()) return cards.dispatchKey(e);

        if (menuOpen) {
            if (heldAtOpen.contains(code)) {
                if (down && e.getRepeatCount() == 0 && e.getEventTime() > openedAt) {
                    heldAtOpen.remove(code);
                } else {
                    if (up) heldAtOpen.remove(code);
                    return true;
                }
            }
            switch (code) {
                case KeyEvent.KEYCODE_BACK:
                case KeyEvent.KEYCODE_BUTTON_B:
                case KeyEvent.KEYCODE_ESCAPE:
                case KeyEvent.KEYCODE_BUTTON_START:
                case KeyEvent.KEYCODE_MENU:
                    if (up) closeMenu();
                    return true;
                case KeyEvent.KEYCODE_BUTTON_A: {
                    KeyEvent ok = new KeyEvent(e.getDownTime(), e.getEventTime(), e.getAction(),
                            KeyEvent.KEYCODE_DPAD_CENTER, e.getRepeatCount(), e.getMetaState(),
                            e.getDeviceId(), e.getScanCode(), e.getFlags(), e.getSource());
                    host.superDispatchKeyEvent(ok);
                    return true;
                }
                case KeyEvent.KEYCODE_DPAD_UP:
                case KeyEvent.KEYCODE_DPAD_DOWN:
                case KeyEvent.KEYCODE_DPAD_LEFT:
                case KeyEvent.KEYCODE_DPAD_RIGHT: {
                    View before = activity.getCurrentFocus();
                    host.superDispatchKeyEvent(e);
                    if (down && before != null && activity.getCurrentFocus() == before) {
                        int dir = focusDirection(code);
                        View next = before.focusSearch(dir);
                        if (next != null && isInMenu(next)) next.requestFocus(dir);
                    }
                    if (down && activity.getCurrentFocus() != before) menuPane.post(this::revealFocus);
                    return true;
                }
                case KeyEvent.KEYCODE_DPAD_CENTER:
                case KeyEvent.KEYCODE_ENTER:
                case KeyEvent.KEYCODE_NUMPAD_ENTER:
                    host.superDispatchKeyEvent(e);
                    return true;
                default:
                    return true;
            }
        }

        if (!remote) {
            return false;
        }

        if (code == KeyEvent.KEYCODE_MENU) {
            if (up) openMenu();
            return true;
        }

        if (code == KeyEvent.KEYCODE_BACK && !fromMouse(e)) {
            if (down) {
                if (e.getRepeatCount() == 0) {
                    backDown = true;
                    backLongFired = false;
                    backDownEvent = new KeyEvent(e);
                    main.postDelayed(backLongPress, BACK_LONG_PRESS_MS);
                }
                return true;
            }
            if (up && backDown) {
                backDown = false;
                main.removeCallbacks(backLongPress);
                if (!backLongFired && backDownEvent != null) {
                    host.superDispatchKeyEvent(backDownEvent);
                    host.superDispatchKeyEvent(e);
                }
                backDownEvent = null;
                return true;
            }
        }
        return false;
    }

    private static boolean fromMouse(KeyEvent e) {
        return (e.getSource() & android.view.InputDevice.SOURCE_MOUSE) == android.view.InputDevice.SOURCE_MOUSE;
    }

    static int focusDirection(int keyCode) {
        switch (keyCode) {
            case KeyEvent.KEYCODE_DPAD_UP: return View.FOCUS_UP;
            case KeyEvent.KEYCODE_DPAD_DOWN: return View.FOCUS_DOWN;
            case KeyEvent.KEYCODE_DPAD_LEFT: return View.FOCUS_LEFT;
            default: return View.FOCUS_RIGHT;
        }
    }

    private boolean isInMenu(View v) {
        for (android.view.ViewParent p = v.getParent(); p != null; p = p.getParent()) {
            if (p == menu) return true;
        }
        return false;
    }

    static boolean isGamepad(android.view.InputDevice device) {
        return device != null && TvRemote.isGamepadSources(device.getSources());
    }

    private void select(SourceRef ref, String name) {
        if (!linked || !link.isPaired()) return;
        switching = PcScreen.switchingAfterPick(switching, pending, ref.isApp());
        if (switching == null) switchFailed = false;
        miss = SourcePick.Miss.NONE;
        pending = null;
        main.removeCallbacks(retryPending);
        asked = ref.equals(current) ? null : ref;
        main.removeCallbacks(askExpired);
        ca.pyrovision.tv.link.LinkModels.Status st = link.lastStatus();
        if (!ref.equals(current) && connected && !leaving && online()
                && PcScreen.pickReconnects(st != null && st.engineMakesScreen, host.launchedOnMonitor(), ref)) {
            leaving = true;
            asked = null;
            LimeLog.info("Pyrovision: " + ref + " picked on a monitor stream; reconnecting for it"
                    + " (the engine makes the device's display)");
            if (PcScreen.remembered(ref) && name != null) store.setLastSource(ref, name);
            session.save();
            host.restartOnto(ref, name);
            return;
        }
        if (ref.isApp()) {
            renderStatusLine();
            store.setLastSource(ref, name);
            reportQuiet(SystemClock.uptimeMillis(), false, true);
            link.selectApp(ref.id, name, new LinkManager.Callback<ca.pyrovision.tv.link.LinkModels.SelectResult>() {
                @Override
                public void onResult(ca.pyrovision.tv.link.LinkModels.SelectResult result) {
                    if (ref.equals(asked) && result.source != null && !result.source.isApp()) {
                        asked = result.source.equals(current) ? null : result.source;
                    }
                }

                @Override
                public void onError(Exception e) {
                    if (ref.equals(asked)) asked = null;
                    missed(e);
                }
            });
            return;
        }
        switching = ref;
        switchFailed = false;
        renderStatusLine();
        remember(ref, name);
        reportQuiet(SystemClock.uptimeMillis(), false, true);
        link.select(ref, new LinkManager.Callback<ca.pyrovision.tv.link.LinkModels.SelectResult>() {
            @Override
            public void onResult(ca.pyrovision.tv.link.LinkModels.SelectResult result) {
            }

            @Override
            public void onError(Exception e) {
                if (ref.equals(asked)) asked = null;
                if (ref.equals(switching)) {
                    switchFailed = true;
                    missed(e);
                }
            }
        });
    }

    private void renderFocusRows() {
        boolean show = linked && link.isPaired() && link.windowFocusSupported();
        showRow(keyboardButton, keyboardButton, show);
        showRow(windowButton, windowButton, show);
        if (focusRow != null) focusRow.setVisibility(show ? View.VISIBLE : View.GONE);
        if (!show) focusNote.setVisibility(View.GONE);
    }

    private void focusWindow(boolean next) {
        if (focusInFlight || leaving || !linked || !link.isPaired()) return;
        focusInFlight = true;
        focusNote.setVisibility(View.GONE);
        link.focusWindow(next, new LinkManager.Callback<ca.pyrovision.tv.link.LinkModels.FocusResult>() {
            @Override
            public void onResult(ca.pyrovision.tv.link.LinkModels.FocusResult result) {
                focusInFlight = false;
                focusAnswered(WindowFocus.after(next, result));
            }

            @Override
            public void onError(Exception e) {
                focusInFlight = false;
                LimeLog.info("Pyrovision: /v1/session/focus: " + e);
                focusAnswered(WindowFocus.afterError(e));
            }
        });
    }

    private void focusAnswered(WindowFocus.Outcome o) {
        if (stopped || leaving) return;
        switch (o) {
            case CLOSE:
                closeMenu();
                return;
            case HIDE: {
                boolean had = keyboardButton.hasFocus() || windowButton.hasFocus();
                renderFocusRows();
                if (menuOpen && had) moveFocus(statsButton);
                return;
            }
            default:
                if (!menuOpen) return;
                focusNote.setText(o == WindowFocus.Outcome.ONE_WINDOW ? R.string.pyro_menu_one_window
                        : o == WindowFocus.Outcome.NO_LINK ? R.string.pyro_menu_no_link
                        : o == WindowFocus.Outcome.DESK_MONITOR ? R.string.pyro_menu_focus_desk_monitor
                        : R.string.pyro_menu_focus_failed);
                noteAnswered = true;
                focusNote.setVisibility(View.VISIBLE);
        }
    }

    private void remember(SourceRef ref, String name) {
        if (PcScreen.remembered(ref) && name != null) store.setLastSource(ref, name);
    }

    private void followSwitch(SourceRef before, SourceRef source) {
        if (!connected || leaving || !source.equals(shownSource())) return;
        CodecSwitch.Switch s = CodecSwitch.afterSwitch(session.codecInputs, session.codecPlan, streamIsPyroWave,
                before != null ? before.kind : null, source.kind);
        if (s == null) return;
        leaving = true;
        LimeLog.info("Pyrovision: switched to " + source + " in the stream menu; reconnecting with "
                + s.plan.codec + " instead of " + session.codecPlan.codec + " (" + s.plan.reason + ")");
        session.save();
        String named = ca.pyrovision.tv.pyrowave.CodecPlanner.announced(s.plan.codec);
        if (!s.towardHevc()) {
            endingLine(R.string.pyro_switch_pyrowave, true);
        } else if (named != null) {
            endingLine(activity.getString(R.string.pyro_switch_sharper, named), true);
        }
        host.restartForSourceSwitch(s.towardHevc(),
                live != null && live.support() == LiveBitrate.Support.YES && !live.usable());
    }

    private void rename(SourceRef display, String currentName) {
        final EditText input = new EditText(activity);
        input.setText(currentName);
        input.setSelectAllOnFocus(true);
        input.setSingleLine(true);
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_WORDS);
        input.setFilters(new InputFilter[]{new InputFilter.LengthFilter(40)});
        input.setHint(R.string.pyro_rename_hint);
        FrameLayout field = new FrameLayout(activity);
        field.setPadding(dp(20), dp(4), dp(20), 0);
        field.addView(input);
        AlertDialog d = inMenu(PyroDialogs.show(new AlertDialog.Builder(activity,
                touch ? R.style.PyroDialog : R.style.PyroDialog_Stream)
                .setTitle(R.string.pyro_rename_title)
                .setView(field)
                .setPositiveButton(R.string.pyro_rename_save, (x, w) ->
                        link.rename(display.id, input.getText().toString().trim(), new LinkManager.Callback<Display>() {
                            @Override
                            public void onResult(Display result) {
                                renderSources();
                                renderStatusLine();
                            }

                            @Override
                            public void onError(Exception e) {
                                if (e.getMessage() != null) cards.notice(e.getMessage());
                            }
                        }))
                .setNegativeButton(R.string.pyro_pair_cancel, null)));
        renaming = d;
        settleFocus();
        d.setOnDismissListener(x -> {
            renaming = null;
            if (menuOpen && !leaving && !stopped) pickSource(display);
            uncovered();
        });
    }

    private <D extends Dialog> D inMenu(D d) {
        return PyroDialogs.inStreamMenu(d, menuWidthDp, MENU_PICKER_INSET_DP);
    }

    private static final class Option {
        final String value, label, reason;

        Option(String value, String label, String reason) {
            this.value = value;
            this.label = label;
            this.reason = reason;
        }
    }

    private void pickResolution() {
        CodecPlanner.Ask now = session.codecInputs.fresh();
        String saved = saved(RESOLUTION), runs = streamWidth + "x" + streamHeight;
        List<Option> options = new ArrayList<>();
        options.add(automatic(saved, sizeName(runs)));
        java.util.Set<String> sizes = new java.util.LinkedHashSet<>();
        for (int[] r : RESOLUTIONS) sizes.add(r[0] + "x" + r[1]);
        sizes.add(runs);
        if (!LinkModes.AUTO.equals(saved)) sizes.add(saved);
        for (String size : sizes) {
            SessionSettings.Offer o = session.offer(SessionSettings.sizeAsk(session.codecInputs,
                    PreferenceConfiguration.getWidthFromResolutionString(size),
                    PreferenceConfiguration.getHeightFromResolutionString(size)));
            if (o == null && !size.equals(runs)) continue;
            boolean slower = o != null && o.runs != null && o.runs.fps < now.fps;
            options.add(new Option(size, slower ? o.runs.label() : sizeName(size),
                    o == null || o.runs != null ? null : o.limitFps > 0
                            ? activity.getString(R.string.pyro_menu_not_at, o.format, fpsName(o.limitFps))
                            : activity.getString(R.string.pyro_menu_not_here, o.format)));
        }
        pickMode(R.string.pyro_menu_resolution, RESOLUTION, options, runs, PyroStream.EXTRA_WIDTH);
    }

    private void pickFrameRate() {
        CodecPlanner.Ask now = session.codecInputs.fresh();
        String runs = String.valueOf(session.streamMode.fps);
        List<Option> options = new ArrayList<>();
        options.add(automatic(saved(FPS), fpsName(session.streamMode.fps)));
        for (int fps : session.frameRates()) {
            SessionSettings.Offer o = session.offer(SessionSettings.fpsAsk(session.codecInputs, fps));
            boolean running = fps == session.streamMode.fps;
            if (o == null && !running) continue;
            boolean smaller = !running && o.runs != null && o.runs.height < streamHeight;
            options.add(new Option(String.valueOf(fps), smaller ? fpsName(fps) + " · " + o.runs.size() : fpsName(fps),
                    o == null || o.runs != null ? null : activity.getString(R.string.pyro_menu_not_at, o.format,
                            sizeName(now.width + "x" + now.height))));
        }
        pickMode(R.string.pyro_menu_frame_rate, FPS, options, runs, PyroStream.EXTRA_FPS);
    }

    private Option automatic(String saved, String runs) {
        return new Option(LinkModes.AUTO, LinkModes.AUTO.equals(saved)
                ? activity.getString(R.string.pyro_mode_auto_for, runs) : activity.getString(R.string.pyro_mode_auto), null);
    }

    private void pickMode(int title, String key, List<Option> options, String runs, String loweredExtra) {
        String saved = saved(key);
        int checked = -1;
        for (int i = 0; i < options.size(); i++) {
            if (options.get(i).value.equals(saved)) checked = i;
        }
        pickOne(title, options, checked, which -> {
            Option o = options.get(which);
            if (leaving) return;
            AndroidPrefs main = new AndroidPrefs(prefs());
            keepPickedRate(main, key, o.value);
            if (!changes(o.value, saved, runs, activity.getIntent().hasExtra(loweredExtra))) return;
            new SettingsLogic(main, null).setMode(key, o.value);
            if (session.linkModes != null) session.linkModes.clearAll();
            reconnect(o.label, host::restartWithSavedMode);
        });
    }

    /** "120 fps when possible" raises a saved 60, so a 60 picked here turns it off. */
    static void keepPickedRate(ca.pyrovision.tv.settings.Prefs main, String key, String value) {
        if (FPS.equals(key) && "60".equals(value)) main.putBoolean(HighFrameRate.PREF_KEY, false);
    }

    /** Whether a pick needs a reconnect: a new choice, or the saved one while another runs. */
    static boolean changes(String picked, String saved, String runs, boolean lowered) {
        return !picked.equals(saved) || (LinkModes.AUTO.equals(saved) ? lowered : !saved.equals(runs));
    }

    private android.content.SharedPreferences prefs() {
        return android.preference.PreferenceManager.getDefaultSharedPreferences(activity);
    }

    private String saved(String key) {
        return prefs().getString(key, LinkModes.AUTO);
    }

    private static String sizeName(String size) {
        for (int i = 0; i < RESOLUTIONS.length; i++) {
            if (size.equals(RESOLUTIONS[i][0] + "x" + RESOLUTIONS[i][1])) return RESOLUTION_NAMES[i];
        }
        return size;
    }

    private String fpsName(int fps) {
        return activity.getString(R.string.pyro_menu_fps, fps);
    }

    private void pickBitrate() {
        int used = usedBitrate();
        CodecPlanner.Plan plan = session.codecPlan;
        int max = session.maxFixedKbps(pyroWaveRuns());
        int[] rates = pyroWaveRuns()
                ? Bitrates.pyroWave(plan.floorKbps, max, used)
                : Bitrates.normal(max, used);
        String[] names = new String[rates.length];
        int checked = 0;
        for (int i = 0; i < rates.length; i++) {
            names[i] = rates[i] == LinkStore.BITRATE_AUTO
                    ? activity.getString(R.string.pyro_menu_bitrate_auto,
                    (pyroWaveRuns() ? plan.startKbps : AutoBitrate.WIFI_START_KBPS) / 1000)
                    : bitrateName(rates[i]);
            if (rates[i] == used) checked = i;
        }
        pickOne(R.string.pyro_menu_bitrate, names, checked, which -> {
            int mode = rates[which];
            if (leaving) return;
            if (store.pickBitrate(mode, used)) reconnect(mode == LinkStore.BITRATE_AUTO ? 0 : mode, names[which]);
        });
    }

    private void pickPacing() {
        String[] values = {Pacing.LATENCY, Pacing.SMOOTH};
        String[] names = {activity.getString(Pacing.labelRes(values[0])),
                activity.getString(Pacing.labelRes(values[1]))};
        String current = Pacing.current(activity);
        int checked = values[0].equals(current) ? 0 : values[1].equals(current) ? 1 : -1;
        pickOne(R.string.pyro_menu_pacing, names, checked, which -> {
            if (which == checked) return;
            Pacing.set(activity, values[which]);
            reconnect(session.tuner != null ? streamBitrate : 0, names[which]);
        });
    }

    private void endingLine(CharSequence text, boolean longer) {
        Toast.makeText(activity, text, longer ? Toast.LENGTH_LONG : Toast.LENGTH_SHORT).show();
    }

    private void endingLine(int res, boolean longer) {
        endingLine(activity.getString(res), longer);
    }

    private void reconnect(int kbps, String what) {
        reconnect(what, noLive -> host.restartStream(kbps, 0, 0, false, noLive));
    }

    private void reconnect(String what, java.util.function.Consumer<Boolean> restart) {
        if (leaving) return;
        leaving = true;
        session.save();
        endingLine(activity.getString(R.string.pyro_reconnecting, what), false);
        restart.accept(live != null && live.support() == LiveBitrate.Support.YES && !live.usable());
    }

    public void askQuit() {
        confirmQuit();
    }

    private void confirmQuit() {
        if (leaving) return;
        if (SharedStream.quitChoice(lastStatus, linked && link.isPaired())
                == SharedStream.QuitChoice.LEAVE_OR_END_ALL) {
            confirmSharedQuit();
            return;
        }
        cards.ask("quit", activity.getString(R.string.pyro_quit_title),
                activity.getString(R.string.pyro_quit_msg,
                        linked && link.isPaired() ? store.hostName() : activity.getString(R.string.pyro_this_pc)),
                0,
                new StreamCards.Choice(activity.getString(R.string.pyro_keep_streaming), null),
                new StreamCards.Choice(activity.getString(R.string.pyro_menu_quit), this::quit));
        beginCapture();
    }

    private void confirmSharedQuit() {
        String pc = store.hostName();
        String others = SharedStream.othersText(lastStatus);
        String msg = others != null
                ? activity.getString(TouchUi.quitSharedMsg(touch), others, pc)
                : activity.getString(TouchUi.quitSharedMsgUnnamed(touch), pc);
        cards.ask("quit", activity.getString(R.string.pyro_quit_shared_title), msg, 0,
                new StreamCards.Choice(activity.getString(R.string.pyro_keep_streaming), null),
                new StreamCards.Choice(activity.getString(R.string.pyro_quit_leave), this::leave),
                new StreamCards.Choice(activity.getString(R.string.pyro_quit_end_all), () -> quit(true)));
        beginCapture();
    }

    private void leave() {
        if (leaving) return;
        leaving = true;
        endingLine(R.string.pyro_leaving, false);
        host.leaveSession();
    }

    private void quit() {
        quit(false);
    }

    private void quit(boolean all) {
        if (leaving) return;
        leaving = true;
        host.endingStream();
        endingLine(R.string.pyro_quitting, false);
        if (all && linked && link.isPaired()) {
            endForEveryone();
            return;
        }
        if (linked && link.isPaired()) {
            link.quit(all, new LinkManager.Callback<Void>() {
                @Override
                public void onResult(Void result) {
                }

                @Override
                public void onError(Exception e) {
                    LimeLog.info("Pyrovision: link quit: " + e.getMessage());
                }
            });
        }
        host.quitSession();
    }

    private static final long END_ALL_WAIT_MS = 4000;

    private void endForEveryone() {
        final boolean[] answered = {false};
        final Runnable noAnswer = () -> {
            if (answered[0]) return;
            answered[0] = true;
            endForEveryoneFailed("no answer", true);
        };
        if (link.state() != LinkManager.State.ONLINE) {
            noAnswer.run();
            return;
        }
        main.postDelayed(noAnswer, END_ALL_WAIT_MS);
        link.quit(true, new LinkManager.Callback<Void>() {
            @Override
            public void onResult(Void result) {
                if (answered[0]) return;
                answered[0] = true;
                main.removeCallbacks(noAnswer);
                host.quitSession();
            }

            @Override
            public void onError(Exception e) {
                if (answered[0]) return;
                answered[0] = true;
                main.removeCallbacks(noAnswer);
                if (e instanceof LinkException && ((LinkException) e).isNoSession()) {
                    host.quitSession();
                } else {
                    endForEveryoneFailed(String.valueOf(e.getMessage()), !(e instanceof LinkException));
                }
            }
        });
    }

    private void endForEveryoneFailed(String why, boolean noAnswer) {
        LimeLog.info("Pyrovision: end for everyone: " + why);
        endingLine(noAnswer
                ? activity.getString(R.string.pyro_quit_end_all_no_answer, store.hostName())
                : activity.getString(R.string.pyro_quit_end_all_failed), true);
        host.quitSession();
    }

    public void onConnected(boolean pyroWave) {
        connected = true;
        cards.setReady(true);
        main.removeCallbacks(silenceCheck);
        main.postDelayed(silenceCheck, VideoSilence.CHECK_MS);
        streamIsPyroWave = pyroWave;
        if (report != null) {
            try {
                report.connected(SystemClock.uptimeMillis(), streamHeight,
                        session.streamMode != null ? session.streamMode.fps : 0,
                        reportFormat(pyroWave, session.streamCodec()), transport(), reportRecovery);
                if (session.tuner != null) report.autoBitrate();
            } catch (Throwable e) {
                reportFailed(e);
            }
        }
        if (session.codecPlan.pyrowave() && !pyroWave) {
            if (session.tuner != null && !leaving) {
                LimeLog.warning("Pyrovision: PyroWave was planned but not negotiated; reconnecting with "
                        + session.codecPlan.fallback);
                leaving = true;
                session.discard();
                endingLine(codecLine(R.string.pyro_pyrowave_not_offered,
                        R.string.pyro_pyrowave_not_offered_generic, session.codecPlan.fallback), true);
                host.restartWithoutPyroWave(pending != null);
                return;
            }
            LimeLog.warning("Pyrovision: PyroWave was planned but not negotiated (fixed bitrate)");
            cards.notice(activity.getString(R.string.pyro_format_missing, session.streamMode.size(), session.streamMode.fps,
                    session.format()));
        }
        if (padKeysWereOn && padKeysMode == PadKeys.Mode.OFF) {
            cards.notice(activity.getText(R.string.pyro_status_pad_keys_off));
        }
        padKeysWereOn = false;
        if (session.tuner != null) {
            session.tuner.streamStarted(SystemClock.uptimeMillis());
            units = BitrateUnits.forSession(pyroWave, session.startKbps, session.audioChannels);
            if (live != null) {
                final String codec = pyroWave ? "pyrowave" : session.streamCodec();
                live.checkCapabilities(() -> main.post(() -> {
                    boolean seamless = live.seamless(codec);
                    LimeLog.info("Pyrovision: live bitrate " + live.support() + " (" + codec
                            + (seamless ? ", seamless)" : ", not seamless: no raises mid-game)"));
                    if (session.tuner != null && (!live.usable() || !seamless)) session.tuner.disableProbing();
                }));
            }
        }
        pollNetwork();
        if (pending != null) {
            selectPending();
        }
    }

    public SourceRef shownSource() {
        if (switching != null) return switching;
        return current != null ? current : pending;
    }

    private void selectPending() {
        final SourceRef ref = pending;
        if (ref == null || !linked || !link.isPaired() || stopped || leaving) return;
        if (ref.isApp()) {
            pending = null;
            silence.quiet(SystemClock.uptimeMillis());
            link.selectApp(ref.id, pendingName, new LinkManager.Callback<ca.pyrovision.tv.link.LinkModels.SelectResult>() {
                @Override
                public void onResult(ca.pyrovision.tv.link.LinkModels.SelectResult result) {
                }

                @Override
                public void onError(Exception e) {
                    if (!stopped) missed(e);
                }
            });
            return;
        }
        switching = ref;
        silence.quiet(SystemClock.uptimeMillis());
        link.select(ref, new LinkManager.Callback<ca.pyrovision.tv.link.LinkModels.SelectResult>() {
            @Override
            public void onResult(ca.pyrovision.tv.link.LinkModels.SelectResult result) {
                if (pending == ref) pending = null;
            }

            @Override
            public void onError(Exception e) {
                if (pending != ref) return;
                boolean retry = e instanceof LinkException && ((LinkException) e).isNoSession()
                        || !(e instanceof LinkException);
                if (retry && ++pendingTries < 6 && !leaving && !stopped) {
                    main.postDelayed(retryPending, 1000);
                } else {
                    if (stopped) return;
                    switchFailed = true;
                    pending = null;
                    missed(e);
                    String why = miss != SourcePick.Miss.NONE ? activity.getString(miss.text)
                            : activity.getString(R.string.pyro_status_failed,
                            pendingName != null ? pendingName : ref.id);
                    cards.notice(why);
                }
            }
        });
    }

    public void onPerfText(String text) {
        badgeMore.setText(text);
    }

    public void onPerfStats(PerfStats stats) {
        main.post(() -> {
            lastStats = stats;
            if (silence.onVideo(SystemClock.uptimeMillis())) {
                LimeLog.info("Pyrovision: video is back");
                cards.close("silence");
            }
            double total = PerfStats.total(hostMs(), stats.rttMs, stats.decodeMs);
            if (!Double.isNaN(total) && connected) {
                sessionLatency.add(total, hostMs(), stats.rttMs, stats.decodeMs);
            }
            if (report != null && connected && !leaving) {
                try {
                    report.add(reportSample(stats));
                } catch (Throwable e) {
                    reportFailed(e);
                }
            }
            if (badge.getVisibility() == View.VISIBLE || badgeAlways || menuOpen) renderBadge();
            if (connected && linked && link.isPaired()) {
                link.sendClientStats(stats.toClientStats(streamBitrate,
                        lastNet != null && lastNet.wifi ? lastNet.rssiDbm : Integer.MIN_VALUE,
                        Pacing.current(activity), host.displayHz(), actuatorName()));
            }

            if (session.decodeWatch != null && connected && !leaving
                    && session.decodeWatch.onSample(SystemClock.uptimeMillis(), stats.gpuDecodeMs)) {
                pyroWaveStepDown("GPU decode " + stats.gpuDecodeMs + " ms is over "
                        + Math.round(session.decodeWatch.limitMs() * 10) / 10.0 + " ms", true);
                return;
            }
            if (connected && session.codecPlan != null && session.codecPlan.pyrowave()) {
                session.burst.add(stats.receivedFps, stats.damagedPercent);
            }
            if (session.tuner != null && connected && !leaving) {
                maybeClimbMode(SystemClock.uptimeMillis());
                BitrateTuner.Decision d = session.tuner.onSample(SystemClock.uptimeMillis(),
                        new BitrateTuner.Sample(stats.rttMs, stats.rttVarianceMs, stats.tunerLossPercent(),
                                stats.receivedFps, stats.renderedFps, stats.damagedPercent,
                                PerfStats.tunerTotal(hostMs(), stats.rttMs, stats.decodeMs)));
                if (d.action == BitrateTuner.Action.FALLBACK) {
                    pyroWaveStepDown(d.reason, false);
                } else if (d.action == BitrateTuner.Action.MODE_DOWN) {
                    suggestModeDown(d.reason);
                } else if (d.action != BitrateTuner.Action.NONE) {
                    LimeLog.warning("Pyrovision: auto bitrate " + d + " from " + streamBitrate + " (rtt "
                            + stats.rttMs + ", var " + stats.rttVarianceMs + ", packet loss " + stats.packetLossPercent
                            + " (FEC rebuilt " + stats.fecRecoveredPercent + "), frame loss " + stats.lossPercent
                            + ", total " + PerfStats.tunerTotal(hostMs(), stats.rttMs, stats.decodeMs)
                            + ", headroom " + session.tuner.headroomMs()
                            + ", target " + session.tuner.latencyTargetMs()
                            + ", base " + session.tuner.baselineMs() + ", ceiling " + session.tuner.ceilingKbps() + ")");
                    applyDecision(d);
                }
            }
        });
    }

    private Runnable suggested;
    private boolean modeClimbed;
    private boolean troubleCounted;

    private void suggestModeDown(String why) {
        if (leaving || session.streamMode == null || session.linkModes == null) return;
        LinkModes.Mode next = LinkModes.stepDown(session.streamMode);
        if (next == null) {
            LimeLog.info("Pyrovision: " + why + "; at 1080p60 already, only the bitrate is left");
            return;
        }
        int hint = LinkModes.hintKbps(streamBitrate, session.streamMode, next, SessionSettings.MAX_ASK_KBPS);
        LinkModes.Mode remembered = LinkModes.stepDown(session.streamMode, session.autoFps, session.autoSize);
        if (remembered != null) {
            session.linkModes.lower(session.networkKey, remembered,
                    LinkModes.hintKbps(streamBitrate, session.streamMode, remembered, SessionSettings.MAX_ASK_KBPS),
                    System.currentTimeMillis());
        }
        LimeLog.warning("Pyrovision: " + why + "; " + next + " remembered for " + session.networkKey + " and offered");
        if (!troubleCounted) {
            troubleCounted = true;
            session.linkModes.troubled(session.networkKey);
        }
        String text = next.fps < session.streamMode.fps
                ? activity.getString(R.string.pyro_mode_card_down_fps, next.fps)
                : activity.getString(R.string.pyro_mode_card_down_res, next.height + "p");
        showModeCard("down", text, reconnectAt(next.label()), () -> host.restartWithMode(next.width, next.height, next.fps, hint));
    }

    private void maybeClimbMode(long nowMs) {
        if (modeClimbed || !session.modeLowered || session.linkModes == null || session.modeCeiling == null
                || session.tuner == null || session.streamMode == null) {
            return;
        }
        long wait = LinkModes.climbWaitMs(session.linkModes.failedClimbs(session.networkKey));
        if (session.tuner.troubleFreeForMs(nowMs) < wait) return;
        modeClimbed = true;
        LinkModes.Mode up = session.linkModes.lowered(session.networkKey) != null
                ? null : LinkModes.stepUp(session.streamMode, session.modeCeiling);
        int hint = 0;
        if (up == null) {
            up = session.linkModes.climb(session.networkKey, session.modeCeiling, 0, System.currentTimeMillis());
        }
        if (up == null) return;
        hint = LinkModes.hintKbps(streamBitrate, session.streamMode, up, SessionSettings.MAX_ASK_KBPS);
        LimeLog.info("Pyrovision: " + wait / 60000 + " minutes without trouble at " + session.streamMode
                + "; the next stream on this link uses " + up);
        final LinkModes.Mode target = up;
        final int upHint = hint;
        showModeCard("up", activity.getString(R.string.pyro_mode_card_up, up.shortLabel()), reconnectAt(up.label()),
                () -> host.restartWithMode(target.width, target.height, target.fps, upHint));
    }

    private String reconnectAt(String mode) {
        return activity.getString(R.string.pyro_mode_menu_reconnect, mode);
    }

    private boolean showModeCard(String kind, String text, String menuText, Runnable reconnect) {
        long now = System.currentTimeMillis();
        if (session.linkModes == null || !LinkModes.popupAllowed(session.linkModes.popupShownMs(kind), now)) return false;
        session.linkModes.popupShown(kind, now);
        suggested = reconnect;
        suggestButton.setText(menuText);
        suggestButton.setVisibility(View.VISIBLE);
        cards.notice(CARD_MODE, text, R.color.pyro_text,
                touch ? null : activity.getString(R.string.pyro_mode_card_remote_hint), MODE_CARD_MS,
                new StreamCards.Choice(activity.getString(R.string.pyro_mode_reconnect), this::acceptModeSuggestion),
                new StreamCards.Choice(activity.getString(R.string.pyro_mode_not_now), this::dismissModeSuggestion));
        return true;
    }

    private void acceptModeSuggestion() {
        Runnable r = suggested;
        if (r == null || leaving) return;
        leaving = true;
        cards.close(CARD_MODE);
        session.save();
        r.run();
    }

    private void dismissModeSuggestion() {
        suggested = null;
        cards.close(CARD_MODE);
        showRow(suggestButton, suggestButton, false);
    }

    private String actuatorName() {
        if (session.tuner == null) return "fixed";
        return live != null && live.usable() ? "live" : "reconnect";
    }

    public void pyroWaveStepDown(String why, boolean decodeBound) {
        if (leaving) return;
        ca.pyrovision.tv.pyrowave.CodecPlanner.Plan plan = session.codecPlan;
        ca.pyrovision.tv.pyrowave.PyroModes.Tier next = plan != null && plan.pyrowave()
                ? ca.pyrovision.tv.pyrowave.PyroModes.fallbackStep(plan.tier, decodeBound) : null;
        if (next == null) {
            pyroWaveTooSlow(why);
            return;
        }
        if (pyroSizeOffered) return;
        if (!pyroSizeRemembered) {
            pyroSizeRemembered = true;
            LimeLog.warning("Pyrovision: PyroWave " + plan.tier.label + " not sustainable on " + session.networkKey
                    + ": " + why + "; " + next.label + " remembered for the next stream and offered");
            if (session.blocks != null) {
                long now = System.currentTimeMillis();
                for (ca.pyrovision.tv.pyrowave.PyroModes.Tier t : ca.pyrovision.tv.pyrowave.PyroModes.blockAfterFailure(plan.tier, decodeBound)) {
                    session.blocks.block(session.linkKey, t, now);
                }
            }
            session.save();
        }
        pyroSizeOffered = showModeCard("pyrowave", activity.getString(R.string.pyro_pyrowave_card, next.label), reconnectAt(next.label),
                () -> host.restartStream(0, next.width, next.height, false, false));
    }

    private boolean pyroSizeOffered;
    private boolean pyroSizeRemembered;

    private void pyroWaveTooSlow(String why) {
        if (session.namedFormat() == null) {
            pyroWaveFallback(why);
            return;
        }
        if (fallbackOffered) return;
        if (!fallbackRemembered) {
            fallbackRemembered = true;
            if (session.blocks != null) session.blocks.block(session.linkKey, System.currentTimeMillis());
            session.save();
        }
        String next = CodecPlanner.label(session.codecPlan.fallback);
        LimeLog.warning("Pyrovision: PyroWave is chosen in Settings; " + next + " offered: " + why);
        fallbackOffered = showModeCard("format", activity.getString(R.string.pyro_pyrowave_card_format, next),
                activity.getString(R.string.pyro_mode_menu_reconnect_in, next),
                () -> host.restartWithCodec(session.codecPlan.fallbackPreference()));
    }

    private boolean fallbackOffered;
    private boolean fallbackRemembered;

    public void pyroWaveFallback(String why) {
        leavePyroWave(why, session.linkKey, R.string.pyro_pyrowave_fallback, R.string.pyro_pyrowave_fallback_generic);
    }

    public void pyroWaveMismatch(String why) {
        leavePyroWave(why, ca.pyrovision.tv.pyrowave.CodecBlocks.pc(session.pcUuid),
                R.string.pyro_pyrowave_not_offered, R.string.pyro_pyrowave_not_offered_generic);
    }

    private void leavePyroWave(String why, String blockScope, int named, int generic) {
        if (leaving) return;
        leaving = true;
        ca.pyrovision.tv.pyrowave.CodecPlanner.Codec next = session.codecPlan.fallback;
        LimeLog.warning("Pyrovision: PyroWave fallback to " + next + " on " + blockScope + ": " + why);
        if (session.blocks != null) session.blocks.block(blockScope, System.currentTimeMillis());
        session.save();
        endingLine(codecLine(named, generic, next), true);
        host.restartWithCodec(session.codecPlan.fallbackPreference());
    }

    private String codecLine(int named, int generic, ca.pyrovision.tv.pyrowave.CodecPlanner.Codec codec) {
        String name = ca.pyrovision.tv.pyrowave.CodecPlanner.announced(codec);
        return name != null ? activity.getString(named, name) : activity.getString(generic);
    }

    public void onGpuMemoryFailure() {
        if (!leaving) LimeLog.warning("Pyrovision: the PC is out of graphics memory; nothing kept for " + session.networkKey);
        onStreamFailure();
    }

    public void onStreamFailure() {
        leaving = true;
        session.discard();
        cards.clear();
        closeMenu();
        syncCapture();
    }

    public void onRecovering() {
        cards.clear();
        closeMenu();
        syncCapture();
        leaving = true;
        cards.notice("recovery", activity.getString(R.string.pyro_recovery_card), R.color.pyro_amber, null, 0);
    }

    public int resumeKbps() {
        return StreamRecovery.resumeKbps(session.tuner != null, streamBitrate);
    }

    private void applyDecision(BitrateTuner.Decision d) {
        final int from = streamBitrate;
        if (report != null) {
            try {
                report.bitrateChanged(SystemClock.uptimeMillis(), upward(d));
                if (isCut(d, from)) report.bitrateCut(d.askKbps);
            } catch (Throwable e) {
                reportFailed(e);
            }
        }
        if (live != null && live.usable() && units != null) {
            live.apply(d.askKbps, units, (ask, enc, r) -> main.post(() -> onLiveResult(d, from, enc, r)));
            return;
        }
        if (d.action == BitrateTuner.Action.PROBE) {
            session.tuner.changeFailed(from, SystemClock.uptimeMillis());
            session.tuner.disableProbing();
            return;
        }
        reconnectForAuto(d.askKbps);
    }

    private void onLiveResult(BitrateTuner.Decision d, int from, int enc, LiveBitrate.Result r) {
        if (leaving || session.tuner == null) return;
        long now = SystemClock.uptimeMillis();
        LimeLog.info("Pyrovision: live bitrate " + from + " -> " + d.askKbps + " kbps wire (encoder "
                + units.liveKbps(from) + " -> " + enc + "): " + r);
        switch (r.outcome) {
            case APPLIED:
                session.tuner.changeApplied(now);
                streamBitrate = d.askKbps;
                reportQuiet(now, upward(d), false);
                break;
            case LIMITED: {
                int appliedAsk = r.appliedEncKbps > 0 ? units.askForLive(r.appliedEncKbps) : 0;
                if (appliedAsk == 0 && d.action != BitrateTuner.Action.PROBE) {
                    reconnectForAuto(d.askKbps);
                    return;
                }
                session.tuner.engineLimit(d.askKbps, appliedAsk, now);
                if (appliedAsk > 0) {
                    session.tuner.changeApplied(now);
                    streamBitrate = appliedAsk;
                }
                break;
            }
            default:
                if (d.action == BitrateTuner.Action.PROBE) {
                    session.tuner.changeFailed(from, now);
                } else {
                    reconnectForAuto(d.askKbps);
                    return;
                }
                if (!live.usable()) {
                    LimeLog.warning("Pyrovision: live bitrate gave up after " + live.failures() + " failures");
                    session.tuner.disableProbing();
                }
        }
        if (menuOpen) updatePickers();
    }

    private void reconnectForAuto(int kbps) {
        if (leaving) return;
        leaving = true;
        session.save();
        endingLine(activity.getString(R.string.pyro_auto_step, kbps / 1000), true);
        host.restartStream(kbps, 0, 0, true, live != null && live.support() == LiveBitrate.Support.YES && !live.usable());
    }

    private void pollNetwork() {
        if (bg.isShutdown()) return;
        final android.content.Context app = activity.getApplicationContext();
        try {
            bg.execute(() -> {
                NetworkState n = NetworkState.read(app, session.pcAddress);
                main.post(() -> {
                    NetworkState old = lastNet;
                    lastNet = n;
                    if (old != null && session.tuner != null && !n.localName.equals(session.localName)
                            && (n.wifi || n.ethernet)) {
                        String key = n.key(session.pcUuid, session.pcAddress);
                        LimeLog.info("Pyrovision: network changed " + session.localName + " -> " + n.localName
                                + (key.equals(session.networkKey) ? "" : ", " + session.networkKey + " -> " + key));
                        session.save();
                        session.networkKey = key;
                        session.linkKey = n.linkKey(session.pcUuid, session.pcAddress);
                        session.localName = n.localName;
                        session.tuner.resetBaseline(SystemClock.uptimeMillis());
                    }
                    if (!leaving) main.postDelayed(this::pollNetwork, NET_POLL_MS);
                });
            });
        } catch (java.util.concurrent.RejectedExecutionException ignored) {
        }
    }

    public void setReportRecorder(ca.pyrovision.tv.report.ReportRecorder recorder, boolean recovery) {
        this.report = recorder;
        this.reportRecovery = recovery;
    }

    private boolean reportRecovery;

    private void reportFailed(Throwable e) {
        if (e instanceof VirtualMachineError) throw (VirtualMachineError) e;
        LimeLog.warning("Pyrovision: stream report off for this stream: " + e);
        ca.pyrovision.tv.report.ReportRecorder r = report;
        report = null;
        if (r != null) r.fail();
    }

    static boolean upward(BitrateTuner.Decision d) {
        return d.action == BitrateTuner.Action.PROBE || d.action == BitrateTuner.Action.REVERT;
    }

    private void reportQuiet(long nowMs, boolean up, boolean switched) {
        if (switched) silence.quiet(nowMs);
        if (report == null) return;
        try {
            if (switched) report.quiet(nowMs);
            else report.bitrateChanged(nowMs, up);
        } catch (Throwable e) {
            reportFailed(e);
        }
    }

    static boolean isCut(BitrateTuner.Decision d, int fromKbps) {
        return d.action == BitrateTuner.Action.DOWN && d.askKbps > 0 && d.askKbps < fromKbps;
    }

    static String reportFormat(boolean pyroWave, String codecKey) {
        if (pyroWave) return "PyroWave";
        if ("hevc".equals(codecKey)) return "HEVC";
        if ("h264".equals(codecKey)) return "H.264";
        if ("av1".equals(codecKey)) return "AV1";
        return null;
    }

    private int lastIdrCount = -1;

    private ca.pyrovision.tv.report.StutterAnalysis.Sample reportSample(PerfStats stats) {
        ca.pyrovision.tv.report.StutterAnalysis.Sample s = new ca.pyrovision.tv.report.StutterAnalysis.Sample(
                SystemClock.uptimeMillis(), session.streamMode != null ? session.streamMode.fps : 0);
        PerfStats.Second one = stats.second;
        s.pcMs = one != null && !Float.isNaN(one.hostMs) ? one.hostMs : (float) hostMs();
        s.frameLossPct = one != null ? one.lossPercent : stats.lossPercent;
        s.packetLossPct = stats.packetLossPercent;
        s.repairedPct = stats.fecRecoveredPercent;
        s.damagedPct = stats.damagedPercent;
        s.jitterMs = stats.rttVarianceMs;
        s.rttMs = stats.rttMs;
        s.frameSendMs = one != null ? one.frameSendMs : stats.frameSendMs;
        s.gpuDecode = streamIsPyroWave;
        s.decodeMs = streamIsPyroWave ? stats.gpuDecodeMs : one != null ? one.decodeMs : stats.decodeMs;
        s.receivedFps = one != null ? one.receivedFps : stats.receivedFps;
        s.renderedFps = one != null ? one.renderedFps : stats.renderedFps;
        s.displayHz = host.panelHz();
        if (lastNet != null && lastNet.wifi) {
            s.wifiMbps = lastNet.rxLinkSpeedMbps;
            s.rssiDbm = ca.pyrovision.tv.report.StutterAnalysis.knownRssi(lastNet.rssiDbm)
                    ? lastNet.rssiDbm : Integer.MIN_VALUE;
        }
        if (stats.idrCount >= 0) {
            s.refreshes = lastIdrCount >= 0 ? Math.max(0, stats.idrCount - lastIdrCount) : 0;
            lastIdrCount = stats.idrCount;
        }
        return s;
    }

    public void saveLastSession() {
        sessionLatency.saveOnce(streamHeight + "p", transport(), store::setLastLatency);
    }

    private String transport() {
        return lastNet != null ? lastNet.transport : NetworkKey.transportOf(session.networkKey);
    }

    public void onStop() {
        stopped = true;
        closePicker();
        main.removeCallbacksAndMessages(null);
        cards.end();
        bg.shutdownNow();
        session.save();
        if (linked) link.removeListener(this);

        saveLastSession();
    }

    private void renderPadKeys(boolean automatic) {
        main.removeCallbacks(padKeysExpired);
        if (padKeys.pending()) main.postAtTime(padKeysExpired, padKeys.deadline());
        PadKeys.Mode mode = padKeys.mode();
        String game = padKeys.game();
        if (mode != padKeysMode || !java.util.Objects.equals(game, padKeysGame)) {
            boolean on = mode == PadKeys.Mode.ON && padKeysMode == PadKeys.Mode.OFF;
            padKeysMode = mode;
            padKeysGame = game;
            host.padKeys(mode, game);
            if (on && automatic && !padKeysSaid) {
                cards.notice(activity.getText(R.string.pyro_status_pad_keys_on));
            }
            padKeysSaid |= padKeys.gameKnown();
        }
        setOn(padKeysButton, mode == PadKeys.Mode.ON);
        boolean show = linked && game != null;
        showRow(padKeysButton, padKeysButton, show);
    }

    public boolean padKeysEndHere() {
        return padKeysWereOn || padKeys.onScreen();
    }

    private void padKeysExpired() {
        if (padKeys.expire(SystemClock.uptimeMillis())) link.refreshSources();
        renderPadKeys(true);
    }

    private void padKeysLive(boolean refresh) {
        if (!linked) return;
        if (padKeys.onLive(current, SystemClock.uptimeMillis()) && refresh) link.refreshSources();
        renderPadKeys(true);
    }

    @Override
    public void onLinkState(LinkManager.State state) {
        if (state != LinkManager.State.ONLINE) asked = null;
        else miss = SourcePick.Miss.NONE;
        renderSources();
        renderStatusLine();
    }

    @Override
    public void onStatus(Status status) {
        lastStatus = status;
        miss = SourcePick.Miss.NONE;
        if (status.source != null && current != null && !status.source.equals(current)) {
            reportQuiet(SystemClock.uptimeMillis(), false, true);
        }
        if (status.source != null && switching == null) {
            current = status.source;
            padKeysLive(true);
        }
        if (CodecSwitch.askSettled(asked, current)) asked = null;
        renderStatusLine();
    }

    @Override
    public void onSources(Sources sources) {
        SourceRef active = PcScreen.activeIn(sources, current);
        if (linked) {
            padKeys.onList(sources, active, switching == null, SystemClock.uptimeMillis());
            renderPadKeys(true);
        }
        if (switching == null) current = active;
        if (CodecSwitch.askSettled(asked, current)) asked = null;
        renderSources();
        renderStatusLine();
    }

    @Override
    public void onLaunchChanged(LaunchTracker launch) {
        if (asked != null && asked.isApp() && asked.id.equals(launch.appId())) {
            if (launch.phase() == LaunchTracker.Phase.FAILED) {
                asked = null;
            } else if (launch.phase() == LaunchTracker.Phase.READY) {
                main.removeCallbacks(askExpired);
                main.postDelayed(askExpired, ASK_GRACE_MS);
            }
        }
        renderLaunch(launch);
        renderSources();
        renderStatusLine();
    }

    private String launchText(LaunchTracker t) {
        String name = t.name() != null ? t.name() : "…";
        if (t.phase() == LaunchTracker.Phase.FAILED) {
            if (t.miss() != SourcePick.Miss.NONE) return activity.getString(t.miss().text);
            if (t.message() != null && !t.message().isEmpty()) return t.message();
            return activity.getString(R.string.pyro_launch_failed_short, name);
        }
        return t.elapsedS() > 0 ? activity.getString(R.string.pyro_launch_starting_s, name, (int) t.elapsedS())
                : activity.getString(R.string.pyro_launch_starting, name);
    }

    private final Runnable hideBanner = this::hideBannerNow;

    private void hideBannerNow() {
        cards.close(CARD_LAUNCH);
        if (link.launches().phase() == LaunchTracker.Phase.FAILED) {
            link.clearLaunch();
        }
    }

    private void renderLaunch(LaunchTracker t) {
        main.removeCallbacks(hideBanner);
        switch (t.phase()) {
            case SELECTING:
            case STARTING:
                cards.notice(CARD_LAUNCH, launchText(t), R.color.pyro_amber, null, 0);
                break;
            case FAILED:
                String text = launchText(t);
                if (!text.endsWith(".") && !text.endsWith("!")) text += ".";
                cards.notice(CARD_LAUNCH, text, R.color.pyro_red,
                        activity.getString(R.string.pyro_launch_retry_hint), 0);
                main.postDelayed(hideBanner, 10_000);
                break;
            case READY:
                cards.close(CARD_LAUNCH);
                link.clearLaunch();
                break;
            default:
                cards.close(CARD_LAUNCH);
                break;
        }
    }

    @Override
    public void onSourceChanged(SourceRef source, boolean live) {
        silence.quiet(SystemClock.uptimeMillis());
        LaunchTracker launch = link.launches();
        boolean own = live && CodecSwitch.ownSwitch(asked, source, link.lastSources().rememberable(source),
                asked != null && asked.isApp() && asked.id.equals(launch.appId()) && launch.busy());
        if (live) {
            asked = CodecSwitch.askAfterLive(asked, own);
            if (asked == null) main.removeCallbacks(askExpired);
        } else if (source != null && source.equals(asked)) {
            asked = null;
        }
        SourceRef before = current;
        if (live) {
            current = source;
            padKeysLive(false);
            if (source.equals(switching)) switching = null;
            switchFailed = false;
            SourceRef remember = link.lastSources().rememberable(source);
            remember(remember, link.lastSources().nameOf(remember));
        } else if (source != null && source.equals(switching)) {
            switchFailed = true;
        }
        renderSources();
        renderStatusLine();
        if (own) followSwitch(before, source);
    }
}

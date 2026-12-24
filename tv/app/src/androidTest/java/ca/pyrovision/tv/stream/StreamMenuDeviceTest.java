package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNotSame;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Instrumentation;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.Rect;
import android.os.ParcelFileDescriptor;
import android.os.SystemClock;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.inspector.WindowInspector;
import android.widget.Button;
import android.widget.ScrollView;
import android.widget.TextView;

import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.atomic.AtomicReference;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.preferences.StreamSettings;
import ca.pyrovision.tv.debugui.UiGallery;
import ca.pyrovision.tv.link.WindowFocus;
import ca.pyrovision.tv.ui.PyroDialogs;
import ca.pyrovision.tv.ui.TouchUi;

@RunWith(AndroidJUnit4.class)
public class StreamMenuDeviceTest {
    private final Instrumentation ins = InstrumentationRegistry.getInstrumentation();
    private Activity activity;
    private AlertDialog dialog;

    @Before
    public void tvScreen() throws Exception {
        shell("wm size 1920x1080");
        shell("wm density 320");
    }

    @After
    public void restore() throws Exception {
        if (dialog != null) ins.runOnMainSync(dialog::dismiss);
        if (activity != null) ins.runOnMainSync(activity::finish);
        shell("settings put system font_scale 1.0");
        shell("wm size reset");
        shell("wm density reset");
    }

    @Test
    public void everyRowIsReachableAndWhole() throws Exception {
        walk("1.0");
    }

    @Test
    public void everyRowIsReachableAndWholeAtLargeText() throws Exception {
        walk("1.3");
    }

    @Test
    public void theSourceListOpensOnTheShownProgram() throws Exception {
        open("menu_sources", "1.0");
        screenshot("menu_sources");
        assertFlat(focused());
        ins.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);
        SystemClock.sleep(800);
        assertLifted(focused());
        View focused = focused();
        assertNotNull(focused);
        assertEquals("Discord", label(focused));
        assertTrue(focused.hasWindowFocus());
        ins.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_DOWN);
        SystemClock.sleep(400);
        assertEquals("1080p", label(focused()));
    }

    @Test
    public void theRowUnderTheRenameDialogIsFlat() throws Exception {
        rename("1.0");
    }

    @Test
    public void theRowUnderTheRenameDialogIsFlatAtLargeText() throws Exception {
        rename("1.3");
    }

    private void rename(String scale) throws Exception {
        open("menu_sources", scale);
        AccessibilityNodeInfo option = focusedNode();
        for (int i = 0; !option.isLongClickable(); i++) {
            assertTrue("no monitor in the list", i < 15);
            ins.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_UP);
            SystemClock.sleep(400);
            option = focusedNode();
        }
        assertTrue(option.performAction(AccessibilityNodeInfo.ACTION_LONG_CLICK));
        SystemClock.sleep(1500);
        AccessibilityNodeInfo root = ins.getUiAutomation().getRootInActiveWindow();
        assertEquals(1, root.findAccessibilityNodeInfosByText(activity.getString(R.string.pyro_rename_title)).size());
        screenshot("rename_" + scale);
        onMain(() -> {
            View window = dialogWindow();
            TextView field = (TextView) window.findFocus();
            Rect text = shown(field);
            text.left += field.getPaddingLeft();
            text.right -= field.getPaddingRight();
            Rect card = card(window);
            assertEquals(card + " " + text, 24 * density(), text.left - card.left, density());
            assertEquals(card + " " + text, 24 * density(), card.right - text.right, density());
        });
        assertFlat(focused());
        AccessibilityNodeInfo cancel = root.findAccessibilityNodeInfosByText(
                activity.getString(R.string.pyro_pair_cancel)).get(0);
        assertTrue(cancel.performAction(AccessibilityNodeInfo.ACTION_CLICK));
        SystemClock.sleep(1500);
        assertFlat("the list is open again", focused());
        ins.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);
        SystemClock.sleep(800);
        assertTrue(focused().hasWindowFocus());
        assertLifted(focused());
    }

    @Test
    public void aRowFocusedUnderTheListIsFlat() throws Exception {
        open("menu_sources", "1.0");
        View source = focused();
        Method showRow = StreamOverlay.class.getDeclaredMethod("showRow", View.class, View.class, boolean.class);
        showRow.setAccessible(true);
        ins.runOnMainSync(() -> call(showRow, source, source, false));
        SystemClock.sleep(500);
        assertNotSame(source, focused());
        assertFlat(focused());
        ins.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);
        SystemClock.sleep(800);
        assertLifted(focused());
    }

    @Test
    public void theAnswerUnderSwitchWindowIsWhole() throws Exception {
        keyboardAnswer("1.0");
    }

    @Test
    public void theAnswerUnderSwitchWindowIsWholeAtLargeText() throws Exception {
        keyboardAnswer("1.3");
    }

    private void keyboardAnswer(String scale) throws Exception {
        open("menu_full", scale);
        View row = textView(R.string.pyro_menu_keyboard);
        View note = textView(R.string.pyro_menu_focus_desk_monitor);
        float textSize = ((TextView) row).getTextSize();
        ins.runOnMainSync(() -> {
            note.setVisibility(View.GONE);
            row.requestFocusFromTouch();
        });
        SystemClock.sleep(1000);
        assertSame(row, focused());
        Method answered = StreamOverlay.class.getDeclaredMethod("focusAnswered", WindowFocus.Outcome.class);
        answered.setAccessible(true);
        ins.runOnMainSync(() -> call(answered, WindowFocus.Outcome.DESK_MONITOR));
        SystemClock.sleep(1000);
        screenshot("keyboard_answer_" + scale);
        Rect r = new Rect();
        assertTrue(note.getGlobalVisibleRect(r));
        assertEquals(note.getHeight(), r.height());
        Rect pane = new Rect();
        assertTrue(((View) menu().getParent()).getGlobalVisibleRect(pane));
        assertTrue(pane + " " + r, pane.bottom - r.bottom >= Math.round(16 * density()));
        assertSame(row, focused());
        assertEquals("the answer resizes the menu", textSize, ((TextView) row).getTextSize(), 0f);
        assertFits();
    }

    @Test
    public void aScreenReaderHearsWhatAValueIsFor() throws Exception {
        open("menu_full", "1.0");
        for (int name : new int[]{R.string.pyro_menu_source, R.string.pyro_menu_resolution}) {
            AccessibilityNodeInfo label = focusedNode().getLabeledBy();
            assertNotNull(activity.getString(name), label);
            assertEquals(activity.getString(name), String.valueOf(label.getText()));
            ins.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_DOWN);
            SystemClock.sleep(600);
        }
    }

    @Test
    public void aProgramThatCantOpenOffersTheMonitorButStartsOnRetry() throws Exception {
        shell("settings put system font_scale 1.0");
        SystemClock.sleep(1500);
        activity = ins.startActivitySync(new Intent(ins.getTargetContext(), UiGallery.class)
                .putExtra("screen", "cant_open").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        SystemClock.sleep(2500);
        AccessibilityNodeInfo root = ins.getUiAutomation().getRootInActiveWindow();
        assertNotNull(root);
        AccessibilityNodeInfo focus = root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
        assertNotNull(focus);
        assertTrue(activity.getString(R.string.pyro_retry).equalsIgnoreCase(String.valueOf(focus.getText())));
        assertEquals(1, root.findAccessibilityNodeInfosByText(activity.getString(R.string.pyro_show_monitor)).size());
        screenshot("cant_open");
        float density = activity.getResources().getDisplayMetrics().density;
        Rect card = new Rect();
        root.getBoundsInScreen(card);
        // pyro_dialog_bg's inset
        card.inset(Math.round(16 * density), Math.round(16 * density));
        for (int name : new int[]{R.string.pyro_retry, R.string.pyro_close, R.string.pyro_show_monitor}) {
            Rect button = new Rect();
            root.findAccessibilityNodeInfosByText(activity.getString(name)).get(0).getBoundsInScreen(button);
            assertTrue(card + " " + button, card.bottom - button.bottom >= Math.round(23 * density));
        }
    }

    @Test
    public void helpTallerThanTheScreenShowsItsButtonWhole() throws Exception {
        help("1.0");
        wholeButtons("help_tv", 1);
    }

    @Test
    public void helpTallerThanAPhoneShowsItsButtonWholeAtLargeText() throws Exception {
        shell("wm size 1280x720");
        help("1.3");
        wholeButtons("help_phone", 1);
    }

    @Test
    public void aRowOfButtonsStaysWholeUnderALongMessage() throws Exception {
        tallCantOpen("1.0", 24);
        assertEquals(1, wholeButtons("cant_open_long", 3));
    }

    @Test
    public void stackedButtonsStayWholeUnderALongMessage() throws Exception {
        shell("wm size 1280x720");
        tallCantOpen("1.3", 8);
        assertEquals(3, wholeButtons("cant_open_stacked", 3));
    }

    private void help(String scale) throws Exception {
        shell("settings put system font_scale " + scale);
        SystemClock.sleep(1500);
        // As after a boot: the dialog then looks for its focus again, and the bar could get it
        ins.setInTouchMode(true);
        // Not startActivitySync: it waits for an idle main thread, and Settings' never is
        Instrumentation.ActivityMonitor settings = ins.addMonitor(StreamSettings.class.getName(), null, false);
        ins.getTargetContext().startActivity(new Intent(ins.getTargetContext(), StreamSettings.class)
                .putExtra(StreamSettings.EXTRA_SHOW_HELP, true).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        activity = settings.waitForActivityWithTimeout(15_000);
        ins.removeMonitor(settings);
        assertNotNull("Settings doesn't open", activity);
        SystemClock.sleep(2500);
    }

    private void tallCantOpen(String scale, int sentences) throws Exception {
        shell("settings put system font_scale " + scale);
        SystemClock.sleep(1500);
        activity = ins.startActivitySync(new Intent(ins.getTargetContext(), UiGallery.class)
                .putExtra("screen", "none").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        AtomicReference<AlertDialog> d = new AtomicReference<>();
        StringBuilder why = new StringBuilder();
        for (int i = 0; i < sentences; i++) why.append(activity.getString(R.string.pyro_link_error_no_host)).append(' ');
        ins.runOnMainSync(() -> d.set(PyroDialogs.cantOpen(activity,
                activity.getString(R.string.pyro_status_failed, "Discord - general, voice and stage channels"),
                why.toString(), () -> { }, () -> { })));
        dialog = d.get();
        SystemClock.sleep(2500);
    }

    // How many rows the buttons take
    private int wholeButtons(String name, int count) throws Exception {
        screenshot(name);
        Set<Integer> tops = new LinkedHashSet<>();
        onMain(() -> {
            View window = dialogWindow();
            Rect card = card(window);
            View message = window.findViewById(android.R.id.message);
            assertTrue("the dialog fits", shown(message).height() < message.getHeight());
            assertTrue("no line of the message shows", shown(message).height() >= 20 * density());
            int seen = 0;
            for (int id : new int[]{android.R.id.button1, android.R.id.button2, android.R.id.button3}) {
                View b = window.findViewById(id);
                if (b == null || b.getVisibility() != View.VISIBLE) continue;
                seen++;
                Rect r = shown(b);
                tops.add(r.top);
                assertEquals(label(b) + " " + r, b.getHeight(), r.height());
                assertEquals(label(b) + " " + r, b.getWidth(), r.width());
                assertTrue(card + " " + r, card.bottom - r.bottom >= Math.round(23 * density()));
            }
            assertEquals(count, seen);
            assertTrue("the focus is on " + window.findFocus(), window.findFocus() instanceof Button);
        });
        return tops.size();
    }

    // A failure thrown on the main thread would end the test run
    private void onMain(Runnable checks) {
        AtomicReference<AssertionError> wrong = new AtomicReference<>();
        ins.runOnMainSync(() -> {
            try {
                checks.run();
            } catch (AssertionError e) {
                wrong.set(e);
            }
        });
        if (wrong.get() != null) throw wrong.get();
    }

    private View dialogWindow() {
        for (View v : WindowInspector.getGlobalWindowViews()) {
            if (v != activity.getWindow().getDecorView() && v.findViewById(android.R.id.button1) != null) return v;
        }
        throw new AssertionError("no dialog");
    }

    private static Rect shown(View v) {
        Rect r = new Rect();
        return v.getGlobalVisibleRect(r) ? r : new Rect();
    }

    // pyro_dialog_bg's inset
    private Rect card(View window) {
        Rect r = shown(window);
        r.inset(Math.round(16 * density()), Math.round(16 * density()));
        return r;
    }

    private float density() {
        return activity.getResources().getDisplayMetrics().density;
    }

    @Test
    public void everyRowIsReachableAndWholeOnAnUprightPhone() throws Exception {
        shell("wm size 1080x2160");
        shell("wm density 420");
        open("menu_full", "1.0");
        activity.setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_PORTRAIT);
        SystemClock.sleep(2500);
        assertEquals(Configuration.ORIENTATION_PORTRAIT, activity.getResources().getConfiguration().orientation);
        walkRows("phone");
    }

    private void walk(String scale) throws Exception {
        open("menu_full", scale);
        assertEquals(540, activity.getResources().getConfiguration().screenHeightDp, 30);
        assertFits();
        walkRows(scale);
    }

    // A phone's menu scrolls: setprop debug.pyro.tv 1 makes an emulator a TV
    private void assertFits() {
        if (TouchUi.touchOnly(activity)) return;
        onMain(() -> {
            ViewGroup menu = menu();
            View pane = (View) menu.getParent();
            assertTrue("the menu is " + menu.getHeight() + " px high on " + pane.getHeight(),
                    menu.getHeight() <= pane.getHeight());
        });
    }

    private void walkRows(String name) throws Exception {
        List<View> rows = new ArrayList<>();
        ins.runOnMainSync(() -> rows(menu(), rows));
        screenshot("menu_full_" + name + "_top");
        String end = activity.getString(R.string.pyro_menu_quit);

        Set<View> seen = new LinkedHashSet<>();
        View start = focused();
        visit(seen, "at the start");
        for (int i = 0; !end.contentEquals(label(focused())); i++) {
            assertTrue("Down doesn't reach End stream: " + names(seen), i < 40);
            sideways(seen);
            press(KeyEvent.KEYCODE_DPAD_DOWN, seen);
        }
        screenshot("menu_full_" + name + "_end");
        for (int i = 0; focused() != start; i++) {
            assertTrue("Up doesn't come back: " + names(seen), i < 40);
            press(KeyEvent.KEYCODE_DPAD_UP, seen);
        }
        assertEquals(names(new LinkedHashSet<>(rows)), names(seen, rows));
    }

    private void sideways(Set<View> seen) {
        View row = focused();
        press(KeyEvent.KEYCODE_DPAD_RIGHT, seen);
        if (focused() != row) press(KeyEvent.KEYCODE_DPAD_LEFT, seen);
        assertEquals("Left doesn't come back", row, focused());
        press(KeyEvent.KEYCODE_DPAD_LEFT, seen);
        assertEquals("Left leaves the first column", row, focused());
    }

    private void press(int key, Set<View> seen) {
        ins.sendKeyDownUpSync(key);
        SystemClock.sleep(400);
        visit(seen, "after " + KeyEvent.keyCodeToString(key));
    }

    private void visit(Set<View> seen, String when) {
        AtomicReference<String> wrong = new AtomicReference<>();
        ins.runOnMainSync(() -> {
            View v = activity.getCurrentFocus();
            if (v == null || !inside(menu(), v)) {
                wrong.set("the focus left the menu");
                return;
            }
            Rect r = new Rect();
            boolean visible = v.getGlobalVisibleRect(r);
            v.measure(View.MeasureSpec.makeMeasureSpec(v.getWidth(), View.MeasureSpec.EXACTLY),
                    View.MeasureSpec.UNSPECIFIED);
            if (!visible || r.height() < v.getHeight() || v.getHeight() < v.getMeasuredHeight()) {
                wrong.set("\"" + label(v) + "\" shows " + (visible ? r.height() : 0) + " of "
                        + v.getMeasuredHeight() + " px");
            }
            int finger = v.getResources().getDimensionPixelSize(R.dimen.pyro_touch_target);
            if (TouchUi.touchOnly(activity) && v.getHeight() < finger) {
                wrong.set("\"" + label(v) + "\" is " + v.getHeight() + " px high, a finger needs " + finger);
            }
            seen.add(v);
        });
        assertEquals(when, null, wrong.get());
    }

    private void open(String screen, String scale) throws Exception {
        shell("settings put system font_scale " + scale);
        SystemClock.sleep(1500);
        activity = ins.startActivitySync(new Intent(ins.getTargetContext(), UiGallery.class)
                .putExtra("screen", screen).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        long deadline = SystemClock.uptimeMillis() + 15_000;
        while (focused() == null || !inside(menu(), focused())) {
            assertTrue("the menu doesn't open", SystemClock.uptimeMillis() < deadline);
            SystemClock.sleep(200);
        }
        SystemClock.sleep(1000);
    }

    private View focused() {
        AtomicReference<View> v = new AtomicReference<>();
        ins.runOnMainSync(() -> v.set(activity.getCurrentFocus()));
        return v.get();
    }

    private AccessibilityNodeInfo focusedNode() {
        AccessibilityNodeInfo root = ins.getUiAutomation().getRootInActiveWindow();
        assertNotNull(root);
        AccessibilityNodeInfo node = root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
        assertNotNull(node);
        return node;
    }

    private void call(Method m, Object... args) {
        try {
            Field overlay = UiGallery.class.getDeclaredField("overlay");
            overlay.setAccessible(true);
            m.invoke(overlay.get(activity), args);
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    private void assertFlat(View v) {
        assertFlat(null, v);
    }

    private void assertFlat(String when, View v) {
        assertTrue(when, inside(menu(), v));
        assertEquals(when, 1f, v.getScaleX(), 0f);
        assertEquals(when, 1f, v.getScaleY(), 0f);
        assertEquals(when, 0f, v.getTranslationZ(), 0f);
    }

    private static void assertLifted(View v) {
        assertTrue(v.getScaleX() > 1f);
        assertTrue(v.getTranslationZ() > 0f);
    }

    private View textView(int text) {
        ArrayList<View> found = new ArrayList<>();
        menu().findViewsWithText(found, activity.getString(text), View.FIND_VIEWS_WITH_TEXT);
        for (View v : found) {
            if (activity.getString(text).contentEquals(label(v))) return v;
        }
        throw new AssertionError("no " + activity.getString(text));
    }

    // The menu has no ids: its title finds it.
    private ViewGroup menu() {
        ArrayList<View> found = new ArrayList<>();
        activity.getWindow().getDecorView().findViewsWithText(found, activity.getString(R.string.pyro_menu_title),
                View.FIND_VIEWS_WITH_TEXT);
        for (View v : found) {
            if (activity.getString(R.string.pyro_menu_title).contentEquals(((TextView) v).getText())) {
                View menu = (View) v.getParent();
                while (!(menu.getParent() instanceof ScrollView)) menu = (View) menu.getParent();
                return (ViewGroup) menu;
            }
        }
        return null;
    }

    private static boolean inside(ViewGroup menu, View v) {
        for (android.view.ViewParent p = v.getParent(); p != null; p = p.getParent()) if (p == menu) return true;
        return false;
    }

    private static void rows(View v, List<View> out) {
        if (v.getVisibility() != View.VISIBLE) return;
        if (v.isFocusable() && v instanceof TextView) out.add(v);
        if (v instanceof ViewGroup) {
            for (int i = 0; i < ((ViewGroup) v).getChildCount(); i++) rows(((ViewGroup) v).getChildAt(i), out);
        }
    }

    private static CharSequence label(View v) {
        return v instanceof TextView ? ((TextView) v).getText().toString() : String.valueOf(v);
    }

    private static String names(Set<View> views) {
        List<CharSequence> names = new ArrayList<>();
        for (View v : views) names.add(label(v));
        return names.toString();
    }

    private static String names(Set<View> views, List<View> order) {
        Set<View> sorted = new LinkedHashSet<>(order);
        sorted.retainAll(views);
        return names(sorted);
    }

    private void screenshot(String name) throws Exception {
        Bitmap shot = ins.getUiAutomation().takeScreenshot();
        File to = new File(ins.getTargetContext().getExternalFilesDir("screens"), name + ".png");
        try (FileOutputStream out = new FileOutputStream(to)) {
            shot.compress(Bitmap.CompressFormat.PNG, 100, out);
        }
    }

    private void shell(String command) throws Exception {
        try (ParcelFileDescriptor out = ins.getUiAutomation().executeShellCommand(command);
             InputStream in = new ParcelFileDescriptor.AutoCloseInputStream(out)) {
            while (in.read() >= 0) { }
        }
    }
}

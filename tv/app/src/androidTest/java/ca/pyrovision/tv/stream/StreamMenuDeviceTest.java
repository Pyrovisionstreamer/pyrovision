package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertTrue;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Rect;
import android.os.ParcelFileDescriptor;
import android.os.SystemClock;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.accessibility.AccessibilityNodeInfo;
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
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.atomic.AtomicReference;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.debugui.UiGallery;

@RunWith(AndroidJUnit4.class)
public class StreamMenuDeviceTest {
    private final Instrumentation ins = InstrumentationRegistry.getInstrumentation();
    private Activity activity;

    @Before
    public void tvScreen() throws Exception {
        shell("wm size 1920x1080");
        shell("wm density 320");
    }

    @After
    public void restore() throws Exception {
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
        ins.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);
        SystemClock.sleep(500);
        View focused = focused();
        assertNotNull(focused);
        assertEquals("Discord", label(focused));
        assertTrue(focused.hasWindowFocus());
        ins.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_DOWN);
        SystemClock.sleep(400);
        assertEquals("1080p", label(focused()));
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
    }

    private void walk(String scale) throws Exception {
        open("menu_full", scale);
        assertEquals(540, activity.getResources().getConfiguration().screenHeightDp, 30);
        List<View> rows = new ArrayList<>();
        ins.runOnMainSync(() -> rows(menu(), rows));
        screenshot("menu_full_" + scale + "_top");
        String end = activity.getString(R.string.pyro_menu_quit);

        Set<View> seen = new LinkedHashSet<>();
        View start = focused();
        visit(seen, "at the start");
        for (int i = 0; !end.contentEquals(label(focused())); i++) {
            assertTrue("Down doesn't reach End stream: " + names(seen), i < 40);
            sideways(seen);
            press(KeyEvent.KEYCODE_DPAD_DOWN, seen);
        }
        screenshot("menu_full_" + scale + "_end");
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
        // Frame pacing has nothing beside it: Right goes up to Bitrate, so Left lands on Resolution
        if (focused() != row) press(KeyEvent.KEYCODE_DPAD_DOWN, seen);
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

    // The menu has no ids: its title finds it.
    private ViewGroup menu() {
        ArrayList<View> found = new ArrayList<>();
        activity.getWindow().getDecorView().findViewsWithText(found, activity.getString(R.string.pyro_menu_title),
                View.FIND_VIEWS_WITH_TEXT);
        for (View v : found) {
            if (activity.getString(R.string.pyro_menu_title).contentEquals(((TextView) v).getText())) {
                return (ViewGroup) v.getParent();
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

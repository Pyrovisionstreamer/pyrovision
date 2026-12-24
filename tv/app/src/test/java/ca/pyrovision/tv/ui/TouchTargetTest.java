package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public class TouchTargetTest {
    private static final String SRC = "java/ca/pyrovision/tv/";

    private static void assertCalls(String path, String... calls) {
        List<String> found = new ArrayList<>();
        Matcher m = Pattern.compile("TouchUi\\.fingerSize\\((.*?)\\);").matcher(Res.text(SRC + path));
        while (m.find()) found.add(m.group(1));
        assertEquals(path, Arrays.asList(calls), found);
    }

    private static void assertContains(String path, String code) {
        assertTrue(path + ": " + code, Res.text(SRC + path).contains(code));
    }

    @Test
    public void theTargetIsAtLeast44dp() {
        assertTrue(Res.dp("@dimen/pyro_touch_target") >= 44f);
    }

    @Test
    public void theCastingBarsChipsHaveIt() {
        for (String id : new String[] {"pyroTvMenu", "pyroTvQuit"}) {
            assertEquals(id, "@dimen/pyro_touch_target", Res.attr("layout/pyro_tv_controls.xml", id, "minHeight"));
        }
    }

    // source-text: the targets are set on Views inside Activities
    @Test
    public void onlyPhoneTapsAskForIt() {
        assertCalls("HomeActivity.java", "updatePill, touch", "chipQuit, touch", "settings, touch");
        assertCalls("PairActivity.java", "retryChip, touch", "manual, touch", "codeButton, touch");
        assertCalls("update/UpdateActivity.java", "first, touch", "hide, touch");
        assertCalls("stream/StreamOverlay.java", "suggestButton, touch", "quitButton, touch", "r, touch",
                "value, touch");
        assertCalls("stream/StreamCards.java", "b, touch");
        assertCalls("core/preferences/StreamSettings.java", "minus, true", "plus, true");
    }

    // source-text: the flag comes from an Activity
    @Test
    public void theFlagIsFalseOnATv() {
        for (String path : new String[] {"HomeActivity.java", "PairActivity.java", "update/UpdateActivity.java"}) {
            assertContains(path, "boolean touch = TouchUi.touchOnly(this);");
        }
        assertContains("stream/StreamOverlay.java", "this.touch = TouchUi.touchOnly(activity);");
        assertContains("stream/StreamOverlay.java", "new StreamCards(activity, root, touch)");
        assertContains("stream/StreamCards.java", "this.touch = touch;");
        assertContains("core/preferences/StreamSettings.java",
                "if (s.kind == Setting.Kind.SLIDER && caps.touchOnly()) wireSliderTouch(h);");
        assertEquals("callers of wireSliderTouch", 2,
                Res.text(SRC + "core/preferences/StreamSettings.java").split("wireSliderTouch\\(", -1).length - 1);
    }

    // source-text: a phone may have no Back key on screen, and a TV's focus order must not change
    @Test
    public void everyPageHasABackButtonForFingersOnly() {
        String back = "layout/pyro_back.xml";
        for (String size : new String[] {"layout_width", "layout_height"}) {
            assertTrue(size, Res.dp(Res.attr(back, null, size)) >= 48f);
        }
        assertEquals("gone", Res.attr(back, null, "visibility"));
        assertEquals("false", Res.attr(back, null, "focusable"));
        String[][] pages = {{"core/preferences/StreamSettings.java", "settings"}, {"PairActivity.java", "pair"},
                {"licences/LicencesActivity.java", "licences"}, {"update/UpdateActivity.java", "update"}};
        for (String[] page : pages) {
            assertContains(page[0], "TouchUi.backButton(this);");
            assertTrue(page[1], Res.text("res/layout/pyro_activity_" + page[1] + ".xml")
                    .contains("<include layout=\"@layout/pyro_back\" />"));
        }
        String wire = Res.body(SRC + "ui/TouchUi.java", "public static void backButton(");
        assertTrue(wire, wire.contains("if (!touchOnly(a)) return;"));
        assertTrue(wire, wire.contains("setContentDescription(a.getString(R.string.pyro_back))"));
        assertTrue(wire, wire.contains("a.onBackPressed()"));
    }

    // source-text: the menu is built in code. With 44dp rows it is taller than a phone in landscape,
    // and End stream is at the bottom
    @Test
    public void theMenuScrolls() {
        String overlay = Res.text(SRC + "stream/StreamOverlay.java");
        assertTrue(overlay.contains("menuPane = scrolling(menu);"));
        assertTrue(Res.body(SRC + "stream/StreamOverlay.java", "private ScrollView scrolling(")
                .contains("pane.setFillViewport(true);"));
    }

    // MenuFit makes it fit a TV; a phone's rows keep their height
    @Test
    public void onlyATvsMenuShrinks() {
        assertTrue(Res.body(SRC + "stream/StreamOverlay.java", "private ScrollView scrolling(")
                .contains("if (!touch) fitMenu("));
    }

    @Test
    public void theMenuOpensAtItsTopAndCloses() {
        String overlay = SRC + "stream/StreamOverlay.java";
        String open = Res.body(overlay, "public void openMenu()");
        assertTrue(open, open.contains("menuPane.setVisibility(View.VISIBLE);"));
        int top = open.indexOf("menuPane.scrollTo(0, 0);");
        assertTrue(open, top >= 0 && top < open.indexOf("target.requestFocusFromTouch()"));
        String close = Res.body(overlay, "public void closeMenu()");
        assertTrue(close, close.contains("menuPane.setVisibility(View.GONE);"));
    }
}

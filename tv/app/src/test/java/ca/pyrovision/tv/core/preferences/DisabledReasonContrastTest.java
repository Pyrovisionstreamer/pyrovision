package ca.pyrovision.tv.core.preferences;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.regex.Matcher;
import java.util.regex.Pattern;

import ca.pyrovision.tv.ui.Res;
import ca.pyrovision.tv.ui.Wcag;

public class DisabledReasonContrastTest {
    private static final String[] GROUNDS = {"pyro_panel", "pyro_panel_dim", "pyro_panel_raised"};

    private static int textColour(String layout, String id) {
        String colour = Res.attr(layout, id, "textColor");
        if (colour == null) {
            // style= has no android: prefix, so Res.attr doesn't see it; both views use PyroText
            colour = Res.style("PyroText").get("android:textColor");
        }
        return Res.argb(colour);
    }

    private static void assertReadable(String what, int fg, float alpha) {
        for (String ground : GROUNDS) {
            int bg = Res.argb("@color/" + ground);
            double ratio = Wcag.contrast(Wcag.over(fg, bg, alpha), bg);
            assertTrue(what + " on " + ground + ": " + ratio, ratio >= 4.5);
        }
    }

    @Test
    public void aDimmedTitleStaysReadable() {
        assertReadable("rowTitle", textColour("layout/pyro_setting_row.xml", "rowTitle"), StreamSettings.DIMMED_ALPHA);
        assertReadable("optLabel", textColour("layout/pyro_picker_option.xml", "optLabel"), StreamSettings.DIMMED_ALPHA);
    }

    @Test
    public void theReasonIsReadable() {
        assertReadable("reason", Res.argb("@color/pyro_text_muted"), 1f);
        assertEquals("@color/pyro_text_muted", Res.attr("layout/pyro_picker_option.xml", "optNote", "textColor"));
    }

    // source-text: the alpha is set on inflated Views in an Activity
    @Test
    public void onlyTheTitleAndControlsAreDimmed() {
        String src = Res.text("java/ca/pyrovision/tv/core/preferences/StreamSettings.java");
        assertFalse("the whole row is dimmed", src.contains("h.root.setAlpha("));
        assertFalse("the whole option is dimmed", src.contains("opt.setAlpha("));
        Matcher m = Pattern.compile("(?:h\\.help|h\\.tag|h\\.value|optTag\\)?|optNote\\)?|note)\\.setAlpha\\((?!1f\\))").matcher(src);
        assertFalse("a reason, help or tag is dimmed", m.find());
        assertTrue(src.contains("float dim = enabled ? 1f : DIMMED_ALPHA;"));
        assertTrue(src.contains("h.title.setAlpha(dim);"));
        assertTrue(src.contains("opt.findViewById(R.id.optLabel).setAlpha(DIMMED_ALPHA);"));
    }
}

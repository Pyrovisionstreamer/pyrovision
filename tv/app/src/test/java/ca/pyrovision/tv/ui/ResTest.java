package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

// source-text: resources and layouts are files; the android.jar stubs can't inflate them
public class ResTest {
    private static float sizeAt(String where) {
        for (Res.Site s : Res.textSizes()) if (s.where.equals(where)) return s.sp;
        throw new AssertionError("no text size at " + where);
    }

    @Test
    public void valuesFollowReferences() {
        assertEquals(12f, Res.sp("@dimen/pyro_text_hint"), 0f);
        assertEquals(14f, Res.dp("@dimen/pyro_radius_tile"), 0f);
        assertEquals(0xFFFF8FC7, Res.argb("@color/pyro_bubblegum"));
        assertEquals(0x59FF8FC7, Res.argb("@color/pyro_glow"));
        assertEquals(0xFFAABBCC, Res.argb("#ABC"));
    }

    @Test
    public void stylesInheritFromTheDottedParent() {
        assertEquals("@font/outfit", Res.style("PyroText.Body").get("android:fontFamily"));
        assertEquals("@dimen/pyro_text_body", Res.style("PyroText.Body").get("android:textSize"));
    }

    @Test
    public void contrastMatchesTheChecker() {
        assertEquals(8.79, Wcag.contrast(Res.argb("@color/pyro_bubblegum"), Res.argb("@color/pyro_charcoal")), 0.01);
        int panel = Res.argb("@color/pyro_panel");
        assertEquals(2.66, Wcag.contrast(Wcag.over(Res.argb("@color/pyro_text_muted"), panel, 0.45f), panel), 0.01);
    }

    @Test
    public void textSizesNameTheirLine() {
        assertEquals(13f, sizeAt("layout/pyro_activity_licences.xml:139"), 0f);
        assertEquals(16f, sizeAt("layout/pyro_settings_rail_item.xml:32"), 0f);
    }

    @Test
    public void attributesOfAView() {
        assertEquals("40dp", Res.attr("layout/pyro_app_tile.xml", "appIcon", "layout_height"));
        assertNull(Res.attr("layout/pyro_app_tile.xml", "appIcon", "textSize"));
    }

    @Test
    public void aMethodBodyEndsAtItsOwnBrace() {
        String body = Res.body("java/ca/pyrovision/tv/HomeActivity.java", "private void confirmForget()");
        assertTrue(body, body.contains("R.string.pyro_forget"));
        assertTrue(body, body.endsWith("}"));
        assertTrue(body, body.indexOf("private ", 1) < 0);
    }
}

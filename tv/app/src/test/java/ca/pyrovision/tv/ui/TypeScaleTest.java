package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

// source-text: resources are files; the android.jar stubs can't resolve them
public class TypeScaleTest {
    private static final String HOME = "layout/pyro_activity_home.xml";

    @Test
    public void theContinueTitleIsDisplaySize() {
        assertEquals("@dimen/pyro_text_display", Res.attr(HOME, "continueTitle", "textSize"));
        assertEquals(32f, Res.sp("@dimen/pyro_text_display"), 0f);
    }

    @Test
    public void bodyTextIsBodySize() {
        assertEquals("@dimen/pyro_text_body", Res.style("PyroText.Body").get("android:textSize"));
        assertEquals(14f, Res.sp("@dimen/pyro_text_body"), 0f);
    }

    @Test
    public void thePcsNameKeepsItsDrawnSize() {
        assertEquals("@dimen/pyro_text_meta", Res.attr(HOME, "hostName", "textSize"));
        assertEquals(13f, Res.sp("@dimen/pyro_text_meta"), 0f);
    }

    @Test
    public void shippedSizesAreNamed() {
        assertEquals("15sp", Res.value("dimen", "pyro_text_tile"));
        assertEquals("40sp", Res.value("dimen", "pyro_text_stat"));
        assertEquals("17sp", Res.value("dimen", "pyro_text_stat_unit"));
        assertEquals("23sp", Res.value("dimen", "pyro_text_menu_title"));
        assertEquals("@dimen/pyro_text_tile", Res.style("PyroText.TileTitle").get("android:textSize"));
        assertEquals("@dimen/pyro_text_stat", Res.attr(HOME, "lastLatency", "textSize"));
        assertEquals("@dimen/pyro_text_stat_unit", Res.attr(HOME, "lastLatencyUnit", "textSize"));
    }

    // source-text: the menu title is built in code
    @Test
    public void theMenuTitleScalesWithTheFontOnce() {
        String overlay = Res.text("java/ca/pyrovision/tv/stream/StreamOverlay.java");
        assertTrue(overlay.contains("getValue(R.dimen.pyro_text_menu_title, titleSize, true);"));
        assertTrue(overlay.contains("TextView title = text(c, TypedValue.complexToFloat(titleSize.data), "));
        assertFalse(overlay.contains("text(c, 23"));
        assertFalse(overlay.contains("title.setTextSize("));
    }

    // source-text: the menu is built in code
    @Test
    public void aTvsMenuHasNoTextUnder13sp() {
        String path = "java/ca/pyrovision/tv/stream/StreamOverlay.java";
        assertTrue(Res.body(path, "private float noteSp()").contains("return touch ? 12 : 13;"));
        String overlay = Res.text(path);
        String menu = overlay.substring(overlay.indexOf("menu = new LinearLayout(c);"),
                overlay.indexOf("menuRows = new View[]"));
        assertFalse(menu.contains("text(c, 12"));
        assertFalse(Res.body(path, "private TextView picker(").contains("text(c, 12"));
    }
}

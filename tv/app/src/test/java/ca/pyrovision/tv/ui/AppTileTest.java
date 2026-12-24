package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

// source-text: the layout is a file; the android.jar stubs can't inflate it
public class AppTileTest {
    private static final String TILE = "layout/pyro_app_tile.xml";

    @Test
    public void twoLinesFitUnderTheIcon() {
        // An Outfit line is 1.26 em; 1.3 is the guide's largest font scale
        float line = Res.sp(Res.attr(TILE, "appName", "textSize")) * 1.3f * 1.26f;
        float need = Res.dp(Res.attr(TILE, "appIcon", "layout_marginTop"))
                + Res.dp(Res.attr(TILE, "appIcon", "layout_height"))
                + Res.dp(Res.attr(TILE, "appName", "paddingBottom")) + 2 * line;
        float has = Res.dp(Res.attr(TILE, null, "minHeight"));
        assertTrue(has + "dp, needs " + need, has >= need);
    }

    @Test
    public void aLargerFontMakesTheTileTaller() {
        assertEquals("match_parent", Res.attr(TILE, null, "layout_height"));
        assertEquals(Res.dp(Res.attr(TILE, "appIcon", "layout_marginTop"))
                + Res.dp(Res.attr(TILE, "appIcon", "layout_height")),
                Res.dp(Res.attr(TILE, "appName", "layout_marginTop")), 0f);
    }

    @Test
    public void theNameMayTakeTwoLines() {
        assertNull(Res.attr(TILE, "appName", "maxLines"));
        assertEquals("2", Res.style("PyroText.TileTitle").get("android:maxLines"));
    }
}

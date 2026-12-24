package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;
import org.w3c.dom.Element;
import org.w3c.dom.Node;

import java.util.HashMap;
import java.util.Map;

import ca.pyrovision.tv.core.preferences.StreamSettings;
import ca.pyrovision.tv.update.UpdateActivity;

// source-text: the layouts are files; the android.jar stubs can't measure them
public class TvScaleFitTest {
    private static final String ANDROID = "http://schemas.android.com/apk/res/android";
    private static final double SMALL_TV = 40;
    private static final double MEDIUM_TV = 45;
    private static final double LARGE_TV = 55;
    // Outfit's ascent and descent
    private static final float LINE = 1.26f;
    // each text line is rounded up to a whole pixel
    private static final float ROUNDING = 4;
    private static final float SECTIONS = 7;
    private static final float WINDOW_PADDING = 15;

    private final Map<String, Float> filled = new HashMap<>();
    private final Map<String, Integer> lines = new HashMap<>();

    private static float screen(double inches, float font) {
        return 1080 * 160f / Math.round(320 * TvScale.forSize(inches, font));
    }

    private static String attr(Element e, String name) {
        if (e.hasAttributeNS(ANDROID, name)) return e.getAttributeNS(ANDROID, name);
        String style = e.getAttribute("style");
        if (!style.startsWith("@style/")) return "";
        return Res.style(style.substring("@style/".length())).getOrDefault("android:" + name, "");
    }

    private static float dp(Element e, String name) {
        String v = attr(e, name);
        return v.isEmpty() ? 0 : Res.dp(v);
    }

    private static float vertical(Element e, String kind) {
        String all = attr(e, kind);
        return all.isEmpty() ? dp(e, kind + "Top") + dp(e, kind + "Bottom") : 2 * Res.dp(all);
    }

    private float height(Element e, float font) {
        String id = attr(e, "id").replace("@+id/", "");
        if (filled.containsKey(id)) return filled.get(id);
        String own = attr(e, "layout_height");
        if (own.endsWith("dp") || own.startsWith("@dimen/")) return Res.dp(own);
        float inside = 0;
        if (e.getTagName().equals("TextView")) {
            inside = lines.getOrDefault(id, 1) * LINE * Res.sp(attr(e, "textSize")) * font
                    * (attr(e, "lineSpacingMultiplier").isEmpty() ? 1 : Float.parseFloat(attr(e, "lineSpacingMultiplier")));
        }
        boolean stacked = attr(e, "orientation").equals("vertical");
        for (Node n = e.getFirstChild(); n != null; n = n.getNextSibling()) {
            if (!(n instanceof Element) || attr((Element) n, "visibility").equals("gone")) continue;
            float child = height((Element) n, font) + vertical((Element) n, "layout_margin");
            inside = stacked ? inside + child : Math.max(inside, child);
        }
        return inside + vertical(e, "padding");
    }

    private float home(float font) {
        filled.put("displaysTiles", Res.dp(Res.attr("layout/pyro_source_tile.xml", null, "layout_height")));
        return height(Res.xml("res/layout/pyro_activity_home.xml").getDocumentElement(), font);
    }

    @Test
    public void homeWithoutAppsNeedsNoScrolling() {
        assertEquals(455.3f, home(1f), 0.1f);
        for (double tv : new double[]{SMALL_TV, MEDIUM_TV, LARGE_TV}) {
            for (float font : new float[]{1f, 1.15f, 1.3f}) {
                assertTrue(tv + " in, font " + font + ": " + home(font) + " of " + screen(tv, font),
                        home(font) + ROUNDING <= screen(tv, font));
            }
        }
    }

    private static float railRoom(float screen, float font) {
        float hint = 2 * LINE * Res.sp("@dimen/pyro_text_hint") * font + Res.dp("@dimen/pyro_space_2");
        float title = Math.max(28, LINE * Res.sp("@dimen/pyro_text_brand") * font);
        return screen - 2 * WINDOW_PADDING - 2 * Res.dp("@dimen/pyro_safe_v") - title
                - Res.dp("@dimen/pyro_space_5") - hint;
    }

    private static float rail(float item, float pad, float gap, float font) {
        float text = LINE * Res.sp("@dimen/pyro_text_row") * font + 2 * pad;
        return SECTIONS * (Math.max(item, text) + gap) + 8;
    }

    @Test
    public void everySettingsSectionIsInViewAtOnce() {
        assertTrue(rail(44, 10, 4, 1f) <= railRoom(StreamSettings.RAIL_FULL_HEIGHT_DP, 1f) + 1);
        for (double tv : new double[]{SMALL_TV, MEDIUM_TV}) {
            for (float font : new float[]{1f, 1.15f}) {
                float need = rail(StreamSettings.RAIL_LOW_ITEM_DP, StreamSettings.RAIL_LOW_PAD_DP,
                        StreamSettings.RAIL_LOW_GAP_DP, font);
                assertTrue(screen(tv, font) < StreamSettings.RAIL_FULL_HEIGHT_DP);
                float room = railRoom(screen(tv, font), font);
                assertTrue(tv + " in, font " + font + ": " + need + " of " + room, need <= room);
            }
        }
    }

    @Test
    public void theReleaseAddressStaysUnderItsCode() {
        lines.put("updateScanHint", 2);
        lines.put("updateUrl", 2);
        Element root = Res.xml("res/layout/pyro_activity_update.xml").getDocumentElement();
        for (double tv : new double[]{SMALL_TV, MEDIUM_TV, LARGE_TV}) {
            for (float font : new float[]{1f, 1.15f, 1.3f}) {
                filled.put("updateQr", Math.min(240, screen(tv, font) * UpdateActivity.QR_MAX_SCREEN));
                float page = height(find(root, "updatePage"), font);
                assertTrue(tv + " in, font " + font + ": " + page + " of " + roomForPage(root, tv, font),
                        page <= roomForPage(root, tv, font));
            }
        }
    }

    private float roomForPage(Element root, double tv, float font) {
        float header = Math.max(32, LINE * Res.sp("@dimen/pyro_text_brand") * font);
        float have = LINE * 14 * font + 8;
        return screen(tv, font) - vertical(root, "padding") - header - have - 18;
    }

    private static Element find(Element in, String id) {
        if (attr(in, "id").equals("@+id/" + id)) return in;
        for (Node n = in.getFirstChild(); n != null; n = n.getNextSibling()) {
            Element found = n instanceof Element ? find((Element) n, id) : null;
            if (found != null) return found;
        }
        return null;
    }
}

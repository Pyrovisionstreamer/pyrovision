package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;
import org.w3c.dom.Element;
import org.w3c.dom.NodeList;

import java.util.ArrayList;
import java.util.List;

// source-text: drawables are files; the android.jar stubs can't inflate them
public class PressedStateTest {
    private static final String ANDROID = "http://schemas.android.com/apk/res/android";

    private static List<Element> items(String drawable) {
        Element root = Res.xml("res/drawable/" + drawable + ".xml").getDocumentElement();
        assertEquals(drawable, "selector", root.getTagName());
        List<Element> items = new ArrayList<>();
        NodeList all = root.getElementsByTagName("item");
        for (int i = 0; i < all.getLength(); i++) items.add((Element) all.item(i));
        return items;
    }

    private static boolean has(Element item, String state) {
        return "true".equals(item.getAttributeNS(ANDROID, state));
    }

    private static int pressed(String drawable, List<Element> items) {
        int at = -1;
        for (int i = 0; i < items.size(); i++) {
            if (!has(items.get(i), "state_pressed")) continue;
            assertEquals(drawable + ": one pressed item", -1, at);
            at = i;
        }
        assertTrue(drawable + ": no pressed item", at >= 0);
        return at;
    }

    private static String part(Element item, String tag, String name) {
        return ((Element) item.getElementsByTagName(tag).item(0)).getAttributeNS(ANDROID, name);
    }

    // source-text: StreamSettings is an Activity
    @Test
    public void anUnavailableRowShowsNoPress() {
        String settings = "java/ca/pyrovision/tv/core/preferences/StreamSettings.java";
        assertTrue(Res.body(settings, "private void bind(RowHolder h)").contains("h.root.setClickable(enabled);"));
        String build = Res.body(settings, "private void buildRows(");
        // setOnClickListener makes a view clickable
        assertTrue(build.lastIndexOf("bind(h);") > build.indexOf("root.setOnClickListener("));
    }

    @Test
    public void aPressShowsUnlessFocusDoes() {
        for (String d : new String[] {"pyro_chip_bg", "pyro_tile_bg", "pyro_setting_row_bg", "pyro_rail_item_bg"}) {
            List<Element> items = items(d);
            int at = pressed(d, items), last = items.size() - 1;
            for (int i = 0; i <= last; i++) {
                Element item = items.get(i);
                if (has(item, "state_focused")) assertTrue(d + ": focus wins on a TV", i < at);
                if (has(item, "state_activated") || has(item, "state_selected") || i == last) {
                    assertTrue(d + ": the pressed item is reached", at < i);
                }
            }
            Element press = items.get(at), rest = items.get(last);
            assertEquals(d, "@color/pyro_panel_raised", part(press, "solid", "color"));
            assertEquals(d, "@color/pyro_edge_hover", part(press, "stroke", "color"));
            assertEquals(d, Res.dp(part(rest, "stroke", "width")), Res.dp(part(press, "stroke", "width")), 0f);
            assertEquals(d, Res.dp(part(rest, "corners", "radius")), Res.dp(part(press, "corners", "radius")), 0f);
        }
    }

    // The thumbnail covers the tile's background, so the press is drawn over it
    @Test
    public void aSourceTileShowsThePressOverItsThumbnail() {
        assertEquals("@drawable/pyro_tile_press", Res.attr("layout/pyro_source_tile.xml", null, "foreground"));
        List<Element> items = items("pyro_tile_press");
        int at = pressed("pyro_tile_press", items);
        assertEquals("?android:attr/colorControlHighlight", part(items.get(at), "solid", "color"));
        assertEquals("@dimen/pyro_radius_tile", part(items.get(at), "corners", "radius"));
    }

    @Test
    public void aFocusedSourceTileStaysClear() {
        List<Element> items = items("pyro_tile_press");
        assertEquals(2, items.size());
        assertTrue(has(items.get(0), "state_focused"));
        assertEquals("@android:color/transparent", items.get(0).getAttributeNS(ANDROID, "drawable"));
    }
}

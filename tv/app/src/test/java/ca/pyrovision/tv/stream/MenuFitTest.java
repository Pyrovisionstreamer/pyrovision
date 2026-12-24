package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.io.File;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

import ca.pyrovision.tv.ui.Res;
import ca.pyrovision.tv.ui.TvScale;

/**
 * The menu's rows on a 960x540 dp TV, in dp, with the app's font and strings. The sizes repeat
 * StreamOverlay's; StreamMenuDeviceTest measures the real views.
 */
public class MenuFitTest {
    private static final float ROOM = 540 - 32 - 28;
    private static final float INSIDE = CardPlacement.MENU_WIDTH_DP - 2 * 28, HALF = (INSIDE - 9) / 2;
    private static final float DOT = 8.5f + 9;
    private static final Font REGULAR = new Font("outfit_regular"), SEMIBOLD = new Font("outfit_semibold");
    // The app is in English only; translations of short labels are often a third longer
    private static final float LONGER = 0.35f;

    @Test
    public void everyMenuFitsATv() {
        for (float font : new float[]{0.85f, 1, 1.15f, 1.3f}) {
            for (boolean full : new boolean[]{false, true}) {
                List<MenuFit.Row> rows = rows(font, full, 0);
                MenuFit fit = fit(font, rows);
                assertTrue(font + " " + full, fit.height(rows) <= ROOM + 0.01f);
            }
        }
    }

    // source-text: the bitrate list can be taller than a TV, so the picker has to scroll to its row
    @Test
    public void aLongPickerScrollsToThePickedRow() {
        String layout = Res.text("res/layout/pyro_picker.xml");
        int scroll = layout.indexOf("<ScrollView"), options = layout.indexOf("@+id/pickerOptions");
        assertTrue(scroll >= 0 && scroll < options && options < layout.indexOf("</ScrollView>"));
        String overlay = "java/ca/pyrovision/tv/stream/StreamOverlay.java";
        assertTrue(Res.body(overlay, "private void pickOne(int title, List<Option> options,").contains("showPicker(pickerOptions.getChildAt(focusRow(offered, checked)))"));
        String show = Res.body(overlay, "private void showPicker(");
        assertTrue(show, show.contains("focus.requestFocus()") && show.contains("focus.requestRectangleOnScreen("));
    }

    @Test
    public void everyMenuFitsASmallTvDrawnLarger() {
        for (double inches : new double[]{32, 40, 43}) {
            for (float font : new float[]{0.85f, 1, 1.15f, 1.3f}) {
                float room = 540 / TvScale.forSize(inches, font) - 32 - 28;
                for (boolean full : new boolean[]{false, true}) {
                    List<MenuFit.Row> rows = rows(font, full, 0);
                    float height = MenuFit.of(room, Math.min(1, 1 / font), rows).height(rows);
                    assertTrue(inches + " " + font + " " + full + ": " + height, height <= room + 0.01f);
                }
            }
        }
    }

    @Test
    public void theLongestValuesFitTheirLine() {
        for (double inches : new double[]{40, 55}) {
            for (float font : new float[]{1, 1.3f}) {
                float room = 540 / TvScale.forSize(inches, font) - 32 - 28;
                float px = 13 * font * MenuFit.of(room, Math.min(1, 1 / font), rows(font, true, 0)).text;
                for (String value : new String[]{"Automatic · 1440p", "1440p · now 1080p", "Automatic · 120 fps",
                        "120 fps · now 60 fps"}) {
                    assertTrue(inches + " " + font + " " + value, REGULAR.width(value, px) <= HALF - 18);
                }
                float title = SEMIBOLD.width("Stream", 23 * px / 13);
                for (String status : new String[]{
                        string("pyro_status_live").replace("%1$s", "PyroWave").replace("%2$s", "Monitor 1"),
                        string("pyro_status_streaming").replace("%1$s", "PyroWave").replace("%2$s", "2560 × 1440 · 40 Mbps")}) {
                    assertTrue(status, REGULAR.height(status, px, INSIDE - title - 14) <= 2.01f * px * Font.LINE);
                }
                assertTrue(REGULAR.width("Not with PyroWave at 120 fps", 13 * font) <= INSIDE - 2 * 12 - 90);
            }
        }
    }

    @Test
    public void longTranslationsFit() {
        for (float font : new float[]{1, 1.3f}) {
            List<MenuFit.Row> rows = rows(font, true, LONGER);
            assertTrue(font + ": " + fit(font, rows).height(rows), fit(font, rows).height(rows) <= ROOM + 0.01f);
        }
    }

    @Test
    public void textKeepsItsSizeAtTheNormalFontSize() {
        assertEquals(1f, fit(1, rows(1, true, 0)).text, 0f);
    }

    @Test
    public void aSmallMenuKeepsItsSpacing() {
        MenuFit fit = fit(1, rows(1, false, 0));
        assertEquals(1f, fit.gaps, 0f);
        assertEquals(1f, fit.pads, 0f);
    }

    @Test
    public void gapsShrinkFirstThenPaddingThenText() {
        List<MenuFit.Row> rows = new ArrayList<>();
        rows.add(new MenuFit.Row(100, 100, s -> 100 * s));
        assertFit(1, 1, 1, MenuFit.of(300, 0.7f, rows));
        assertFit(0.5f, 1, 1, MenuFit.of(250, 0.7f, rows));
        assertFit(0.4f, 0.6f, 1, MenuFit.of(200, 0.7f, rows));
        MenuFit small = MenuFit.of(180, 0.7f, rows);
        assertEquals(0.4f, small.gaps, 0f);
        assertTrue(small.text < 1 && small.text > 0.7f);
        assertTrue(small.height(rows) <= 180);
    }

    @Test
    public void aMenuTallerThanTheFloorsScrolls() {
        List<MenuFit.Row> rows = new ArrayList<>();
        rows.add(new MenuFit.Row(100, 100, s -> 100 * s));
        assertFit(0.4f, 0.5f, 0.7f, MenuFit.of(50, 0.7f, rows));
        assertTrue(MenuFit.of(50, 0.7f, rows).height(rows) > 50);
    }

    @Test
    public void theSameRowsGiveTheSameFit() {
        assertTrue(fit(1.3f, rows(1.3f, true, 0)).same(fit(1.3f, rows(1.3f, true, 0))));
    }

    private static void assertFit(float gaps, float pads, float text, MenuFit fit) {
        assertEquals(gaps, fit.gaps, 0.001f);
        assertEquals(pads, fit.pads, 0.001f);
        assertEquals(text, fit.text, 0.001f);
    }

    private static MenuFit fit(float font, List<MenuFit.Row> rows) {
        return MenuFit.of(ROOM, Math.min(1, 1 / font), rows);
    }

    private static List<MenuFit.Row> rows(float font, boolean full, float more) {
        String status = string("pyro_status_live").replace("%1$s", "PyroWave").replace("%2$s", full ? "Desk monitor on the left" : "Monitor 1");
        List<MenuFit.Row> rows = new ArrayList<>();
        rows.add(new MenuFit.Row(0, 0, s -> {
            float title = SEMIBOLD.width(longer("Stream", more), 23 * font * s);
            return Math.max(23 * font * s * Font.LINE,
                    Math.max(2 * 13 * font * s * Font.LINE, REGULAR.height(status, 13 * font * s, INSIDE - title - 14)));
        }));
        for (float gap : new float[]{10, 12, 10}) {
            rows.add(new MenuFit.Row(gap, 5 + 14, s ->
                    REGULAR.height(longer(string("pyro_menu_resolution"), more), 13 * font * s, HALF)
                            + REGULAR.height(gap == 12 ? "Automatic · 120 fps" : "Auto (40 Mbps)", 13 * font * s, HALF - 18)));
        }
        rows.add(row(10, 18, "pyro_menu_stats", more, 14 * font, HALF - 22 - DOT));
        if (full) rows.add(row(10, 18, "pyro_menu_pad_keys", more, 14 * font, INSIDE - 22 - DOT));
        if (full) {
            rows.add(row(10, 18, "pyro_menu_keyboard", more, 14 * font, HALF - 22));
            rows.add(row(6, 0, "pyro_menu_focus_desk_monitor", more, 13 * font, INSIDE));
            rows.add(row(12, 20, "pyro_mode_menu_reconnect", more, 14 * font, INSIDE));
        }
        rows.add(row(14, 22, "pyro_menu_quit", more, 15 * font, INSIDE));
        rows.add(row(7, 0, "pyro_menu_quit_help", more, 13 * font, INSIDE));
        return rows;
    }

    private static MenuFit.Row row(float gap, float pad, String name, float more, float dp, float width) {
        String text = longer(string(name), more);
        return new MenuFit.Row(gap, pad, s -> REGULAR.height(text, dp * s, width));
    }

    private static String longer(String s, float more) {
        return more > 0 ? s + " " + s.substring(0, (int) Math.ceil(more * s.length()) - 1).trim() : s;
    }

    private static String string(String name) {
        return Res.value("string", name).replace("\\'", "'");
    }

    /** The advance widths of one of the app's fonts. */
    private static final class Font {
        static final float LINE = 1.26f;
        private final ByteBuffer data;
        private final Map<String, Integer> tables = new HashMap<>();

        Font(String name) {
            try {
                data = ByteBuffer.wrap(Files.readAllBytes(new File(Res.main(), "res/font/" + name + ".ttf").toPath()));
            } catch (java.io.IOException e) {
                throw new java.io.UncheckedIOException(e);
            }
            for (int i = 0; i < data.getShort(4); i++) {
                byte[] tag = new byte[4];
                for (int j = 0; j < 4; j++) tag[j] = data.get(12 + 16 * i + j);
                tables.put(new String(tag, java.nio.charset.StandardCharsets.US_ASCII), data.getInt(12 + 16 * i + 8));
            }
        }

        private int u16(int at) {
            return data.getShort(at) & 0xFFFF;
        }

        private int glyph(char c) {
            int cmap = tables.get("cmap");
            for (int i = 0; i < u16(cmap + 2); i++) {
                int t = cmap + data.getInt(cmap + 4 + 8 * i + 4);
                if (u16(t) != 4) continue;
                int segs = u16(t + 6) / 2;
                for (int s = 0; s < segs; s++) {
                    int start = t + 16 + 2 * segs + 2 * s, delta = start + 2 * segs, offset = delta + 2 * segs;
                    if (c > u16(t + 14 + 2 * s)) continue;
                    if (c < u16(start)) return 0;
                    if (u16(offset) == 0) return (c + u16(delta)) & 0xFFFF;
                    return (u16(offset + u16(offset) + 2 * (c - u16(start))) + u16(delta)) & 0xFFFF;
                }
            }
            throw new AssertionError("no format 4 cmap");
        }

        float width(String s, float size) {
            int last = u16(tables.get("hhea") + 34) - 1, units = 0;
            for (char c : s.toCharArray()) units += u16(tables.get("hmtx") + 4 * Math.min(glyph(c), last));
            return units * size / u16(tables.get("head") + 18);
        }

        float height(String s, float size, float width) {
            int lines = 1;
            String line = "";
            for (String word : s.split(" ")) {
                String next = line.isEmpty() ? word : line + " " + word;
                if (!line.isEmpty() && width(next, size) > width) {
                    lines++;
                    next = word;
                }
                line = next;
            }
            return lines * size * LINE;
        }
    }
}

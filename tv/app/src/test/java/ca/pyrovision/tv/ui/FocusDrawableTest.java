package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;
import org.w3c.dom.Element;

// source-text: resources are files; the android.jar stubs can't draw them
public class FocusDrawableTest {
    private static final String RAISED = "@color/pyro_panel_raised";
    private static final String CLEAR = "#00000000";
    private static final String OVERLAY = "java/ca/pyrovision/tv/stream/StreamOverlay.java";

    private static void assertLook(Element item, String fill, String edge, String width) {
        assertEquals(fill, Res.part(item, "solid", "color"));
        assertEquals(edge, Res.part(item, "stroke", "color"));
        assertEquals(width, Res.part(item, "stroke", "width"));
    }

    @Test
    public void focusedRowsAndChipsHaveARaisedFillAndTheGuidesEdge() {
        String[][] focused = {{"focused"}, {"focused", "activated"}, {"focused", "pressed"}};
        for (String d : new String[] {"pyro_row_bg", "pyro_chip_bg"}) {
            for (String[] states : focused) {
                assertLook(Res.stateItem(d, states), RAISED, "@color/pyro_bubblegum", "@dimen/pyro_focus_stroke");
            }
        }
        assertEquals(1.5f, Res.dp("@dimen/pyro_focus_stroke"), 0f);
    }

    @Test
    public void rowsWithoutFocusLookAsBefore() {
        assertLook(Res.stateItem("pyro_row_bg"), CLEAR, CLEAR, "1dp");
        assertLook(Res.stateItem("pyro_row_bg", "activated"), RAISED, CLEAR, "1dp");
        assertLook(Res.stateItem("pyro_chip_bg"), "@color/pyro_panel_dim", "@color/pyro_edge", "1dp");
    }

    @Test
    public void cardAndDialogButtonsKeepTheirWiderEdge() {
        assertLook(Res.stateItem("pyro_button_bg", "enabled", "focused"), RAISED, "@color/pyro_bubblegum", "2dp");
    }

    @Test
    public void theEdgeAndTheTextReadOnTheRaisedFill() {
        int raised = Res.argb(RAISED);
        assertTrue(Wcag.contrast(Res.argb("@color/pyro_bubblegum"), raised) >= 3.0);
        for (String text : new String[] {"pyro_text", "pyro_text_muted"}) {
            assertTrue(text, Wcag.contrast(Res.argb("@color/" + text), raised) >= 4.5);
        }
    }

    @Test
    public void focusKeepsARowsCorners() {
        String resting = Res.part(Res.stateItem("pyro_row_bg"), "corners", "radius");
        for (String[] states : new String[][] {{"focused"}, {"activated"}, {"focused", "activated"}}) {
            assertEquals(resting, Res.part(Res.stateItem("pyro_row_bg", states), "corners", "radius"));
        }
    }

    // Android gives a shape a shadow only when its fill and its edge are opaque
    @Test
    public void theFocusedFillAndEdgeAreOpaque() {
        for (String colour : new String[] {RAISED, "@color/pyro_bubblegum"}) {
            assertEquals(colour, 0xFF, Res.argb(colour) >>> 24);
        }
    }

    @Test
    public void theFocusedMenuItemIsASolidFill() {
        int fill = Res.argb("@color/pyro_bubblegum");
        String[][] focused = {{"focused"}, {"focused", "activated"}, {"focused", "pressed"}, {"focused", "selected"}};
        for (String d : new String[] {"pyro_menu_row_bg", "pyro_menu_chip_bg", "pyro_menu_option_bg", "pyro_menu_quit_bg"}) {
            for (String[] states : focused) {
                assertEquals(d, "@color/pyro_bubblegum", Res.part(Res.stateItem(d, states), "solid", "color"));
            }
        }
        assertTrue(Wcag.contrast(Res.argb("@color/pyro_on_accent"), fill) >= 7);
        // Nothing else in the lists comes near its brightness
        for (String rest : new String[] {"pyro_charcoal", "pyro_panel", "pyro_panel_dim", "pyro_panel_raised"}) {
            assertTrue(rest, Wcag.contrast(fill, Res.argb("@color/" + rest)) >= 7);
        }
    }

    @Test
    public void menuItemsWithoutFocusLookAsBefore() {
        for (String[] pair : new String[][] {{"pyro_menu_row_bg", "pyro_row_bg"}, {"pyro_menu_chip_bg", "pyro_chip_bg"}}) {
            for (String[] states : new String[][] {{}, {"activated"}, {"pressed"}}) {
                Element was = Res.stateItem(pair[1], states);
                assertLook(Res.stateItem(pair[0], states), Res.part(was, "solid", "color"),
                        Res.part(was, "stroke", "color"), Res.part(was, "stroke", "width"));
            }
        }
    }

    // Peach and bubblegum are about as bright, so the fill alone would not do
    @Test
    public void endStreamWithFocusHasALightEdge() {
        assertEquals("@color/pyro_peach", Res.part(Res.stateItem("pyro_menu_quit_bg"), "solid", "color"));
        assertLook(Res.stateItem("pyro_menu_quit_bg", "focused"), "@color/pyro_bubblegum", "@color/pyro_text", "3dp");
    }

    // source-text: the colours are set on Views
    @Test
    public void textAndCheckTurnDarkOnTheFill() {
        for (String c : new String[] {"pyro_menu_text", "pyro_menu_text_muted", "pyro_menu_check"}) {
            String list = Res.text("res/color/" + c + ".xml");
            assertTrue(c, list.contains("android:state_focused=\"true\" android:color=\"@color/pyro_on_accent\""));
        }
        String option = Res.body(OVERLAY, "private View addOption()");
        for (String used : new String[] {"pyro_menu_option_bg", "pyro_menu_text)", "pyro_menu_text_muted", "pyro_menu_check"}) {
            assertTrue(used, option.contains(used));
        }
        // The texts take the option's focus: three of them and the column around two
        assertEquals(4, Res.text("res/layout/pyro_picker_option.xml").split("duplicateParentState=\"true\"", -1).length - 1);
        String ask = Res.body("java/ca/pyrovision/tv/stream/StreamCards.java", "public void ask(");
        assertTrue(ask.contains("text(14, touch ? R.color.pyro_text : R.color.pyro_menu_text, 500)"));
        assertTrue(ask.contains("touch ? R.drawable.pyro_button_bg : R.drawable.pyro_menu_chip_bg"));
        assertEquals("@drawable/pyro_menu_chip_bg", Res.style("PyroDialog.Button.Stream").get("android:background"));
        assertEquals("@color/pyro_menu_text", Res.style("PyroDialog.Button.Stream").get("android:textColor"));
    }

    @Test
    public void menuAndPairRowsUseTheRowLookAndLift() {
        String menu = Res.body(OVERLAY, "private TextView row(Context c)");
        assertTrue(menu.contains("touch ? R.drawable.pyro_row_bg : R.drawable.pyro_menu_row_bg"));
        assertTrue(menu.contains("Focus.lift(r, "));
        String picker = Res.body(OVERLAY, "private TextView picker(");
        assertTrue(picker.contains("touch ? R.drawable.pyro_chip_bg : R.drawable.pyro_menu_chip_bg"));
        assertTrue(picker.contains("Focus.lift(value, "));
        String pair = Res.body("java/ca/pyrovision/tv/PairActivity.java", "private TextView row(");
        assertTrue(pair.contains("row.setBackgroundResource(R.drawable.pyro_row_bg);"));
        assertTrue(pair.contains("Focus.lift(row, "));
    }

    @Test
    public void everyMenuRowWithAStateShowsItWithADot() {
        String overlay = Res.text(OVERLAY);
        String mark = Res.body(OVERLAY, "private void mark(");
        assertTrue(mark.contains("r.setActivated(on);"));
        assertTrue(mark.contains("on ? R.color.pyro_green : R.color.pyro_text_faint"));
        assertTrue(mark.contains("r.setCompoundDrawablesRelativeWithIntrinsicBounds(dot, null, null, null);"));
        assertEquals("only mark() sets the fill", 2, overlay.split("\\.setActivated\\(", -1).length);
        assertTrue(Res.body(OVERLAY, "private TextView toggleRow(").contains("mark(r, false);"));
        assertTrue(Res.body(OVERLAY, "private void setOn(").contains("mark(toggle, on);"));
        assertTrue(overlay.contains("statsButton = toggleRow(c);"));
        assertTrue(overlay.contains("padKeysButton = toggleRow(c);"));
        assertTrue(Res.body(OVERLAY, "statsButton.setOnClickListener(").contains("setOn(statsButton, detailsOn);"));
        assertTrue(Res.body(OVERLAY, "private void renderPadKeys(")
                .contains("setOn(padKeysButton, mode == PadKeys.Mode.ON);"));
    }

    @Test
    public void bothDotsReadOnARowWithAndWithoutFocus() {
        // On the focused fill, the dot's dark edge sets it off
        assertTrue(Res.body(OVERLAY, "private void mark(").contains("getColor(R.color.pyro_on_accent), 0}"));
        for (String dot : new String[] {"@color/pyro_green", "@color/pyro_text_faint"}) {
            for (String ground : new String[] {RAISED, "@color/pyro_charcoal", "@color/pyro_on_accent"}) {
                assertTrue(dot + " on " + ground, Wcag.contrast(Res.argb(dot), Res.argb(ground)) >= 3.0);
            }
        }
    }

    @Test
    public void aScreenReaderHearsARowsState() {
        assertTrue(Res.body(OVERLAY, "private static void bindOption(").contains("opt.setSelected(chosen);"));
        String toggle = Res.body(OVERLAY, "private TextView toggleRow(");
        assertTrue(toggle.contains("info.setCheckable(true);"));
        assertTrue(toggle.contains("info.setChecked(v.isActivated());"));
        assertTrue(toggle.contains("event.setChecked(v.isActivated());"));
        assertTrue(Res.body(OVERLAY, "private void setOn(")
                .contains("sendAccessibilityEvent(AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED)"));
    }

    @Test
    public void theMenusClipLeavesRoomForTheGlow() {
        String overlay = Res.text(OVERLAY);
        assertTrue(overlay.contains("menu.setPadding(dp(MENU_PAD_H_DP), dp(MENU_PAD_TOP_DP), dp(MENU_PAD_H_DP), dp(MENU_PAD_BOTTOM_DP));"));
        assertTrue(overlay.contains("menu.setClipChildren(false);"));
        assertTrue(overlay.contains("menu.setClipToPadding(false);"));
    }
}

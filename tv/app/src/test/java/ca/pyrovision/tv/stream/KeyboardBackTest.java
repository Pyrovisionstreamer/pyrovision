package ca.pyrovision.tv.stream;

import org.junit.Test;

import ca.pyrovision.tv.stream.KeyboardBack.Route;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class KeyboardBackTest {
    private static final boolean DOWN = true, UP = false;
    private static final boolean PRE_IME = true, DISPATCH = false;
    private static final boolean SHOWN = true, HIDDEN = false;

    private final KeyboardBack kb = new KeyboardBack();

    private Route at(boolean down, int repeat, long downTime, boolean preIme, boolean shown) {
        return kb.route(down, repeat, downTime, preIme, shown, false, false);
    }

    @Test
    public void withoutTheKeyboardBackStaysTheOverlays() {
        assertEquals(Route.OVERLAY, at(DOWN, 0, 100, PRE_IME, HIDDEN));
        assertEquals(Route.OVERLAY, at(UP, 0, 100, PRE_IME, HIDDEN));
        assertEquals(Route.OVERLAY, at(DOWN, 0, 200, PRE_IME, HIDDEN));
        assertEquals(Route.OVERLAY, at(DOWN, 1, 200, PRE_IME, HIDDEN));
        assertEquals(Route.OVERLAY, at(UP, 0, 200, PRE_IME, HIDDEN));
        assertFalse(kb.keyboardOwns(200));
    }

    @Test
    public void withTheKeyboardUpTheWholePressGoesToIt() {
        assertEquals(Route.KEYBOARD, at(DOWN, 0, 100, PRE_IME, SHOWN));
        assertTrue(kb.keyboardOwns(100));
        assertEquals(Route.KEYBOARD, at(DOWN, 1, 100, PRE_IME, SHOWN));
        assertEquals(Route.KEYBOARD, at(UP, 0, 100, PRE_IME, SHOWN));
    }

    @Test
    public void whatTheKeyboardLeftIsSwallowedNotReplayed() {
        assertEquals(Route.KEYBOARD, at(DOWN, 0, 100, PRE_IME, SHOWN));
        assertEquals(Route.SWALLOW, at(DOWN, 0, 100, DISPATCH, SHOWN));
        assertEquals(Route.SWALLOW, at(DOWN, 3, 100, DISPATCH, SHOWN));
        assertEquals(Route.SWALLOW, at(UP, 0, 100, DISPATCH, SHOWN));
    }

    @Test
    public void theKeyboardGoingAwayMidPressNeverEndsTheStream() {
        assertEquals(Route.KEYBOARD, at(DOWN, 0, 100, PRE_IME, SHOWN));
        assertEquals(Route.KEYBOARD, at(UP, 0, 100, PRE_IME, HIDDEN));
        assertEquals(Route.SWALLOW, at(UP, 0, 100, DISPATCH, HIDDEN));
        assertEquals(Route.KEYBOARD, at(DOWN, 0, 300, PRE_IME, SHOWN));
        assertEquals(Route.KEYBOARD, at(DOWN, 5, 300, PRE_IME, HIDDEN));
        assertEquals(Route.SWALLOW, at(DOWN, 6, 300, DISPATCH, HIDDEN));
    }

    @Test
    public void theNextPressWithTheKeyboardGoneLeavesAsBefore() {
        assertEquals(Route.KEYBOARD, at(DOWN, 0, 100, PRE_IME, SHOWN));
        assertEquals(Route.KEYBOARD, at(UP, 0, 100, PRE_IME, SHOWN));
        assertEquals(Route.OVERLAY, at(DOWN, 0, 400, PRE_IME, HIDDEN));
        assertFalse(kb.keyboardOwns(100));
        assertEquals(Route.OVERLAY, at(UP, 0, 400, PRE_IME, HIDDEN));
    }

    @Test
    public void aKeyboardAppearingMidPressDoesNotTakeIt() {
        assertEquals(Route.OVERLAY, at(DOWN, 0, 100, PRE_IME, HIDDEN));
        assertEquals(Route.OVERLAY, at(DOWN, 1, 100, PRE_IME, SHOWN));
        assertEquals(Route.OVERLAY, at(UP, 0, 100, PRE_IME, SHOWN));
    }

    @Test
    public void firstSeenAfterTheKeyboardStageIsSwallowed() {
        assertEquals(Route.SWALLOW, at(DOWN, 0, 100, DISPATCH, SHOWN));
        assertEquals(Route.SWALLOW, at(UP, 0, 100, DISPATCH, HIDDEN));
    }

    @Test
    public void theMenuAndQuestionsKeepBack() {
        assertEquals(Route.OVERLAY, kb.route(DOWN, 0, 100, PRE_IME, SHOWN, true, false));
        assertEquals(Route.OVERLAY, kb.route(UP, 0, 100, PRE_IME, SHOWN, true, false));
        assertEquals(Route.OVERLAY, kb.route(DOWN, 0, 200, PRE_IME, SHOWN, false, true));
        assertEquals(Route.OVERLAY, kb.route(UP, 0, 200, PRE_IME, SHOWN, false, true));
        assertFalse(kb.keyboardOwns(200));
    }

    @Test
    public void aPressThatWentToTheKeyboardStaysThereIfTheMenuOpensMidPress() {
        assertEquals(Route.KEYBOARD, at(DOWN, 0, 100, PRE_IME, SHOWN));
        assertEquals(Route.KEYBOARD, kb.route(UP, 0, 100, PRE_IME, SHOWN, true, false));
        assertEquals(Route.SWALLOW, kb.route(UP, 0, 100, DISPATCH, SHOWN, true, false));
    }

    @Test
    public void anUpWithoutItsDownIsTheOverlays() {
        assertEquals(Route.OVERLAY, at(UP, 0, 50, PRE_IME, SHOWN));
        assertFalse(kb.keyboardOwns(50));
    }
}

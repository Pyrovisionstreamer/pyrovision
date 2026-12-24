package ca.pyrovision.tv.stream;

import org.junit.Test;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

public class CardPlacementTest {
    private static final float TV_W = 960, TV_H = 540;
    private static final float BADGE_RIGHT = 292;

    @Test
    public void tvCardSitsTopRightInsideTheSafeMargin() {
        CardPlacement p = CardPlacement.place(TV_W, TV_H, 0, BADGE_RIGHT);
        assertEquals(48, p.rightDp);
        assertEquals(28, p.topDp);
        assertEquals(CardPlacement.MAX_WIDTH_DP, p.maxWidthDp);
        assertEquals(3, p.maxCards);
    }

    @Test
    public void neverReachesTheCentreOrTheBadge() {
        float[][] screens = {{960, 540}, {640, 360}, {854, 480}, {1280, 720}, {731, 411}, {480, 270}};
        for (float[] s : screens) {
            for (float badge : new float[]{0, 150, BADGE_RIGHT}) {
                CardPlacement p = CardPlacement.place(s[0], s[1], 0, badge);
                float left = p.leftEdgeDp(s[0], p.maxWidthDp);
                if (p.maxWidthDp > CardPlacement.MIN_WIDTH_DP) {
                    assertTrue("left of centre on " + s[0], left >= s[0] / 2f);
                    assertTrue("over the badge on " + s[0], badge == 0 || left >= badge + CardPlacement.BADGE_GAP_DP);
                }
                assertTrue(p.maxWidthDp >= CardPlacement.MIN_WIDTH_DP);
                assertTrue(p.maxWidthDp <= CardPlacement.MAX_WIDTH_DP);
            }
        }
    }

    @Test
    public void aWideBadgePushesTheCardNarrower() {
        CardPlacement p = CardPlacement.place(TV_W, TV_H, 0, 600);
        assertEquals(960 - 48 - (600 + CardPlacement.BADGE_GAP_DP), p.maxWidthDp);
    }

    @Test
    public void withTheMenuOpenTheCardFitsInItsColumn() {
        for (boolean touch : new boolean[]{false, true}) {
            int menu = CardPlacement.menuWidthDp(touch);
            CardPlacement p = CardPlacement.place(TV_W, TV_H, menu, BADGE_RIGHT);
            float left = p.leftEdgeDp(TV_W, p.maxWidthDp);
            assertTrue("outside the menu", left >= TV_W - menu);
            assertEquals(48, p.rightDp);
            assertEquals(28, p.topDp);
        }
    }

    @Test
    public void aPhonesMenuKeepsItsWidth() {
        assertEquals(360, CardPlacement.menuWidthDp(true));
    }

    @Test
    public void cardsStayInTheTopHalf() {
        assertEquals(3, CardPlacement.place(TV_W, TV_H, 0, 0).maxCards);
        assertEquals(2, CardPlacement.place(640, 360, 0, 0).maxCards);
        assertEquals(1, CardPlacement.place(320, 180, 0, 0).maxCards);
        for (float h : new float[]{180, 270, 360, 411, 540, 720}) {
            CardPlacement p = CardPlacement.place(h * 16 / 9, h, 0, 0);
            assertTrue(p.topDp + p.maxCards * CardPlacement.CARD_STEP_DP <= h / 2f || p.maxCards == 1);
        }
    }

    @Test
    public void askPutsTheSafeChoiceFirst() {
        assertArrayEquals(new int[]{0, 1}, StreamCards.askOrder(2, 0));
        assertArrayEquals(new int[]{2, 0, 1}, StreamCards.askOrder(3, 2));
        assertArrayEquals(new int[]{1, 0, 2}, StreamCards.askOrder(3, 1));
        assertArrayEquals(new int[]{0, 1}, StreamCards.askOrder(2, -1));
    }

    @Test
    public void aHeldStickCantWalkTheFocus() {
        assertEquals(1, StreamCards.focusStep(android.view.KeyEvent.KEYCODE_DPAD_DOWN, 0));
        assertEquals(-1, StreamCards.focusStep(android.view.KeyEvent.KEYCODE_DPAD_UP, 0));
        assertEquals(0, StreamCards.focusStep(android.view.KeyEvent.KEYCODE_DPAD_DOWN, 1));
        assertEquals(0, StreamCards.focusStep(android.view.KeyEvent.KEYCODE_DPAD_DOWN, 7));
        assertEquals(0, StreamCards.focusStep(android.view.KeyEvent.KEYCODE_BUTTON_A, 0));
    }

    @Test
    public void askClosesOnItsOwnAfterTenSeconds() {
        assertEquals(10_000, StreamCards.ASK_MS);
    }
}

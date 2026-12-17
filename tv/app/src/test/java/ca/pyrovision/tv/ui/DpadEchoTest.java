package ca.pyrovision.tv.ui;

import android.view.KeyEvent;

import org.junit.Test;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class DpadEchoTest {
    private static final int PAD = 7, OTHER_PAD = 8;
    private static final int DOWN = KeyEvent.ACTION_DOWN, UP = KeyEvent.ACTION_UP;
    private static final int LEFT = KeyEvent.KEYCODE_DPAD_LEFT;

    @Test
    public void aPadSendingBothKindsMovesOnce() {
        DpadEcho f = new DpadEcho();
        assertFalse(f.drop(PAD, LEFT, DOWN, false));
        assertTrue(f.drop(PAD, LEFT, DOWN, true));
        assertTrue(f.drop(PAD, LEFT, DOWN, true));
        assertTrue(f.drop(PAD, LEFT, UP, true));
        assertFalse(f.drop(PAD, LEFT, UP, false));
        assertFalse(f.drop(PAD, LEFT, DOWN, true));
        assertTrue(f.drop(PAD, LEFT, DOWN, false));
        assertFalse(f.drop(PAD, LEFT, UP, true));
        assertTrue(f.drop(PAD, LEFT, UP, false));
    }

    @Test
    public void oneKindOnlyIsUntouched() {
        DpadEcho f = new DpadEcho();
        for (int i = 0; i < 3; i++) {
            assertFalse(f.drop(PAD, LEFT, DOWN, false));
            assertFalse(f.drop(PAD, LEFT, DOWN, false));
            assertFalse(f.drop(PAD, LEFT, UP, false));
            assertFalse(f.drop(PAD, LEFT, DOWN, true));
            assertFalse(f.drop(PAD, LEFT, UP, true));
        }
    }

    @Test
    public void devicesAndKeysAreApart() {
        DpadEcho f = new DpadEcho();
        assertFalse(f.drop(PAD, LEFT, DOWN, false));
        assertFalse(f.drop(OTHER_PAD, LEFT, DOWN, true));
        assertFalse(f.drop(PAD, KeyEvent.KEYCODE_DPAD_RIGHT, DOWN, true));
        assertFalse(f.drop(-1, LEFT, DOWN, true));
    }

    @Test
    public void otherKeysAreNeverDropped() {
        DpadEcho f = new DpadEcho();
        assertFalse(f.drop(PAD, KeyEvent.KEYCODE_DPAD_CENTER, DOWN, false));
        assertFalse(f.drop(PAD, KeyEvent.KEYCODE_DPAD_CENTER, DOWN, true));
        assertFalse(f.drop(PAD, KeyEvent.KEYCODE_BUTTON_A, DOWN, true));
    }

    @Test
    public void resetForgetsPressesWhoseReleaseNeverCame() {
        DpadEcho f = new DpadEcho();
        assertFalse(f.drop(PAD, LEFT, DOWN, false));
        f.reset();
        assertFalse(f.drop(PAD, LEFT, DOWN, true));
    }
}

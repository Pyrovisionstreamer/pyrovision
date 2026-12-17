package ca.pyrovision.tv.stream;

import android.view.KeyEvent;

import org.junit.Test;

import ca.pyrovision.tv.core.nvstream.input.KeyboardPacket;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class KeyComboTest {
    private static final int CTRL = KeyEvent.KEYCODE_CTRL_LEFT, ALT = KeyEvent.KEYCODE_ALT_LEFT,
            SHIFT = KeyEvent.KEYCODE_SHIFT_LEFT, Q = KeyEvent.KEYCODE_Q, A = KeyEvent.KEYCODE_A;
    private static final int NONE = KeyEvent.KEYCODE_UNKNOWN;

    private static void pressCombo(KeyCombo k, int key) {
        assertFalse(k.onKey(CTRL, true));
        assertFalse(k.onKey(ALT, true));
        assertFalse(k.onKey(SHIFT, true));
        assertTrue(k.onKey(key, true));
        assertEquals(NONE, k.takeFired());
    }

    @Test
    public void comboFiresWhenTheModifiersComeUp() {
        KeyCombo k = new KeyCombo();
        pressCombo(k, Q);
        assertTrue(k.onKey(Q, false));
        assertTrue(k.onKey(A, true));
        assertFalse(k.onKey(A, false));
        assertFalse(k.onKey(CTRL, false));
        assertFalse(k.onKey(ALT, false));
        assertEquals(NONE, k.takeFired());
        assertFalse(k.onKey(SHIFT, false));
        assertEquals(Q, k.takeFired());
        assertEquals(NONE, k.takeFired());
        assertEquals(0, k.modifiers());
        assertFalse(k.onKey(A, true));
        assertEquals(NONE, k.takeFired());
    }

    @Test
    public void clearDropsAPendingCombo() {
        KeyCombo k = new KeyCombo();
        pressCombo(k, Q);
        k.clear();
        assertEquals(0, k.modifiers());
        assertFalse(k.onKey(A, true));
        assertEquals(NONE, k.takeFired());
        assertFalse(k.onKey(A, false));
        assertEquals(NONE, k.takeFired());
        assertFalse(k.onKey(Q, true));
        assertEquals(NONE, k.takeFired());
    }

    @Test
    public void clearThenANewComboStillWorks() {
        KeyCombo k = new KeyCombo();
        pressCombo(k, KeyEvent.KEYCODE_Z);
        k.clear();
        pressCombo(k, KeyEvent.KEYCODE_C);
        k.onKey(KeyEvent.KEYCODE_C, false);
        k.onKey(CTRL, false);
        k.onKey(ALT, false);
        k.onKey(SHIFT, false);
        assertEquals(KeyEvent.KEYCODE_C, k.takeFired());
    }

    @Test
    public void otherKeysAndModifierBits() {
        KeyCombo k = new KeyCombo();
        k.onKey(CTRL, true);
        k.onKey(KeyEvent.KEYCODE_SHIFT_RIGHT, true);
        assertEquals(KeyboardPacket.MODIFIER_CTRL | KeyboardPacket.MODIFIER_SHIFT, k.modifiers());
        k.onKey(ALT, true);
        assertFalse(k.onKey(A, true));
        assertEquals(NONE, k.takeFired());
        k.onKey(KeyEvent.KEYCODE_META_LEFT, true);
        assertEquals(KeyboardPacket.MODIFIER_CTRL | KeyboardPacket.MODIFIER_SHIFT
                | KeyboardPacket.MODIFIER_ALT | KeyboardPacket.MODIFIER_META, k.modifiers());
    }
}

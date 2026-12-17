package ca.pyrovision.tv.stream;

import android.view.InputDevice;
import android.view.KeyEvent;

import org.junit.Test;

import ca.pyrovision.tv.core.binding.input.KeyboardTranslator;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertTrue;

public class TvRemoteTest {
    private static final int NON_ALPHA = InputDevice.KEYBOARD_TYPE_NON_ALPHABETIC;
    private static final int ALPHA = InputDevice.KEYBOARD_TYPE_ALPHABETIC;
    private static final int NONE = InputDevice.KEYBOARD_TYPE_NONE;

    private static final int REMOTE = InputDevice.SOURCE_KEYBOARD | InputDevice.SOURCE_DPAD;
    private static final int PAD = InputDevice.SOURCE_GAMEPAD | InputDevice.SOURCE_JOYSTICK
            | InputDevice.SOURCE_DPAD | InputDevice.SOURCE_KEYBOARD;
    private static final int PAD_NO_STICKS = InputDevice.SOURCE_GAMEPAD | InputDevice.SOURCE_DPAD
            | InputDevice.SOURCE_KEYBOARD;
    private static final int JOYSTICK_HAT = InputDevice.SOURCE_JOYSTICK | InputDevice.SOURCE_DPAD;
    private static final int KEYBOARD = InputDevice.SOURCE_KEYBOARD | InputDevice.SOURCE_DPAD;
    private static final int CONSUMER_KEYS = InputDevice.SOURCE_KEYBOARD;

    @Test
    public void fireTvRemoteAndTvIrRemoteAreRemotes() {
        assertTrue(TvRemote.isRemoteDevice(REMOTE, NON_ALPHA));
        for (int key : new int[]{KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_DPAD_LEFT,
                KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_BACK, KeyEvent.KEYCODE_MENU}) {
            assertTrue(TvRemote.isRemote(true, REMOTE, NON_ALPHA, REMOTE, key));
        }
    }

    @Test
    public void gamepadsAreNeverRemotes() {
        assertFalse(TvRemote.isRemoteDevice(PAD, NON_ALPHA));
        assertFalse(TvRemote.isRemoteDevice(PAD_NO_STICKS, NON_ALPHA));
        assertFalse(TvRemote.isRemoteDevice(JOYSTICK_HAT, NONE));
        assertFalse(TvRemote.isRemote(true, PAD, NON_ALPHA, PAD, KeyEvent.KEYCODE_DPAD_CENTER));
        assertFalse(TvRemote.isRemote(true, PAD, NON_ALPHA, PAD, KeyEvent.KEYCODE_BUTTON_A));
        assertFalse(TvRemote.isRemote(true, JOYSTICK_HAT, NONE, JOYSTICK_HAT, KeyEvent.KEYCODE_DPAD_LEFT));
        assertTrue(TvRemote.isGamepadSources(PAD));
        assertTrue(TvRemote.isGamepadSources(PAD_NO_STICKS));
        assertTrue(TvRemote.isGamepadSources(JOYSTICK_HAT));
        assertFalse(TvRemote.isGamepadSources(REMOTE));
    }

    @Test
    public void keyboardsAndKeyOnlyDevicesAreNotRemotes() {
        assertFalse(TvRemote.isRemoteDevice(KEYBOARD, ALPHA));
        assertFalse(TvRemote.isRemoteDevice(CONSUMER_KEYS, NON_ALPHA));
    }

    @Test
    public void hdmiCecKeysAreRemoteKeys() {
        assertEquals(0x02000001, InputDevice.SOURCE_HDMI);
        assertTrue(TvRemote.isRemote(true, InputDevice.SOURCE_KEYBOARD, ALPHA, InputDevice.SOURCE_HDMI,
                KeyEvent.KEYCODE_DPAD_CENTER));
        assertTrue(TvRemote.isRemote(false, 0, NONE, InputDevice.SOURCE_HDMI, KeyEvent.KEYCODE_DPAD_UP));
        assertFalse(TvRemote.isRemote(true, InputDevice.SOURCE_KEYBOARD, ALPHA, InputDevice.SOURCE_KEYBOARD,
                KeyEvent.KEYCODE_DPAD_CENTER));
    }

    @Test
    public void aRemoteThatWentAwayKeepsItsReleaseOnTheKeyboard() {
        assertTrue(TvRemote.isRemote(false, 0, NONE, REMOTE, KeyEvent.KEYCODE_DPAD_CENTER));
        assertTrue(TvRemote.isRemote(false, 0, NONE, REMOTE, KeyEvent.KEYCODE_DPAD_RIGHT));
        assertFalse(TvRemote.isRemote(false, 0, NONE, PAD, KeyEvent.KEYCODE_DPAD_CENTER));
        assertFalse(TvRemote.isRemote(false, 0, NONE, REMOTE, KeyEvent.KEYCODE_A));
    }

    @Test
    public void routing() {
        assertFalse(TvRemote.toGamepad(true, true));
        assertTrue(TvRemote.toGamepad(false, true));
        assertFalse(TvRemote.toGamepad(false, false));
    }

    @Test
    public void okIsEnterAndArrowsAreArrowKeysOnTheKeyboardPath() {
        KeyboardTranslator t = new KeyboardTranslator();
        short enter = t.translate(KeyEvent.KEYCODE_ENTER, -1);
        assertNotEquals(0, enter);
        assertEquals(enter, t.translate(KeyEvent.KEYCODE_DPAD_CENTER, -1));
        assertEquals((short) 0x800D, enter);
        assertEquals((short) (0x8000 | KeyboardTranslator.VK_LEFT), t.translate(KeyEvent.KEYCODE_DPAD_LEFT, -1));
        assertEquals((short) (0x8000 | KeyboardTranslator.VK_RIGHT), t.translate(KeyEvent.KEYCODE_DPAD_RIGHT, -1));
        assertEquals((short) (0x8000 | KeyboardTranslator.VK_UP), t.translate(KeyEvent.KEYCODE_DPAD_UP, -1));
        assertEquals((short) (0x8000 | KeyboardTranslator.VK_DOWN), t.translate(KeyEvent.KEYCODE_DPAD_DOWN, -1));
        assertEquals(0, t.translate(KeyEvent.KEYCODE_BACK, -1));
    }
}

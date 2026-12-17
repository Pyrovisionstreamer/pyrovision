package ca.pyrovision.tv.stream;

import android.view.InputDevice;
import android.view.KeyEvent;

public final class TvRemote {
    private TvRemote() {}

    public static boolean isGamepadSources(int sources) {
        return (sources & InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD
                || (sources & InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK;
    }

    public static boolean isRemoteDevice(int sources, int keyboardType) {
        return (sources & InputDevice.SOURCE_DPAD) == InputDevice.SOURCE_DPAD
                && keyboardType != InputDevice.KEYBOARD_TYPE_ALPHABETIC
                && !isGamepadSources(sources);
    }

    public static boolean isRemote(boolean hasDevice, int deviceSources, int keyboardType,
                                   int eventSource, int keyCode) {
        if ((eventSource & InputDevice.SOURCE_HDMI) == InputDevice.SOURCE_HDMI) return true;
        if (hasDevice) return isRemoteDevice(deviceSources, keyboardType);
        return isDpadKey(keyCode)
                && (eventSource & InputDevice.SOURCE_DPAD) == InputDevice.SOURCE_DPAD
                && !isGamepadSources(eventSource);
    }

    public static boolean isRemote(KeyEvent e) {
        InputDevice d = e.getDevice();
        return isRemote(d != null, d != null ? d.getSources() : 0,
                d != null ? d.getKeyboardType() : InputDevice.KEYBOARD_TYPE_NONE,
                e.getSource(), e.getKeyCode());
    }

    public static boolean toGamepad(boolean remote, boolean gameControllerDevice) {
        return !remote && gameControllerDevice;
    }

    static boolean isDpadKey(int keyCode) {
        switch (keyCode) {
            case KeyEvent.KEYCODE_DPAD_UP:
            case KeyEvent.KEYCODE_DPAD_DOWN:
            case KeyEvent.KEYCODE_DPAD_LEFT:
            case KeyEvent.KEYCODE_DPAD_RIGHT:
            case KeyEvent.KEYCODE_DPAD_CENTER:
                return true;
            default:
                return false;
        }
    }
}

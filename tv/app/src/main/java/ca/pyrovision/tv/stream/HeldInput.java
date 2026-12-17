package ca.pyrovision.tv.stream;

import java.util.LinkedHashMap;
import java.util.Map;

import ca.pyrovision.tv.core.nvstream.input.MouseButtonPacket;

public final class HeldInput {
    private final Map<Short, Byte> keys = new LinkedHashMap<>();
    private final java.util.Set<Byte> mouse = new java.util.LinkedHashSet<>();

    public synchronized void keyDown(short keyCode, byte flags) {
        keys.put(keyCode, flags);
    }

    public synchronized void keyUp(short keyCode) {
        keys.remove(keyCode);
    }

    public synchronized void mouseDown(byte button) {
        mouse.add(button);
    }

    public synchronized void mouseUp(byte button) {
        mouse.remove(button);
    }

    public synchronized byte[] takeMouse(int buttonState) {
        java.util.Set<Byte> all = new java.util.LinkedHashSet<>();
        for (byte b : mouseButtons(buttonState)) all.add(b);
        all.addAll(mouse);
        mouse.clear();
        byte[] out = new byte[all.size()];
        int i = 0;
        for (byte b : all) out[i++] = b;
        return out;
    }

    private boolean captured;

    public synchronized boolean ifFree(Runnable send) {
        if (captured) return false;
        send.run();
        return true;
    }

    public synchronized boolean keyIfFree(short keyCode, boolean down, Runnable send) {
        if (captured) return false;
        send.run();
        if (down) keyDown(keyCode, (byte) 0); else keyUp(keyCode);
        return true;
    }

    public synchronized boolean mouseIfFree(byte button, boolean down, Runnable send) {
        if (captured) return false;
        send.run();
        if (down) mouseDown(button); else mouseUp(button);
        return true;
    }

    public synchronized void capture(java.util.function.BiConsumer<Map<Short, Byte>, byte[]> release, int buttonState) {
        captured = true;
        release.accept(takeKeys(), takeMouse(buttonState));
    }

    public synchronized void free() {
        captured = false;
    }

    public synchronized boolean captured() {
        return captured;
    }

    public synchronized Map<Short, Byte> takeKeys() {
        Map<Short, Byte> held = new LinkedHashMap<>(keys);
        keys.clear();
        return held;
    }

    static final int PRIMARY = 1, SECONDARY = 2, TERTIARY = 4, BACK = 8, FORWARD = 16;

    public static byte[] mouseButtons(int buttonState) {
        int[] bits = {PRIMARY, SECONDARY, TERTIARY, BACK, FORWARD};
        byte[] buttons = {MouseButtonPacket.BUTTON_LEFT, MouseButtonPacket.BUTTON_RIGHT,
                MouseButtonPacket.BUTTON_MIDDLE, MouseButtonPacket.BUTTON_X1, MouseButtonPacket.BUTTON_X2};
        int n = 0;
        for (int bit : bits) {
            if ((buttonState & bit) != 0) n++;
        }
        byte[] out = new byte[n];
        int j = 0;
        for (int i = 0; i < bits.length; i++) {
            if ((buttonState & bits[i]) != 0) out[j++] = buttons[i];
        }
        return out;
    }
}

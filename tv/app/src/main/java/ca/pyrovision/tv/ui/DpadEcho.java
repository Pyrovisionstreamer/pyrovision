package ca.pyrovision.tv.ui;

import android.view.KeyEvent;

import java.util.HashMap;
import java.util.Map;

public final class DpadEcho {
    private static final int REAL = 1, FALLBACK = 2;

    private final Map<Long, Integer> held = new HashMap<>();
    private final Map<Long, Integer> dropped = new HashMap<>();

    public static boolean isDpadKey(int keyCode) {
        return keyCode == KeyEvent.KEYCODE_DPAD_UP || keyCode == KeyEvent.KEYCODE_DPAD_DOWN
                || keyCode == KeyEvent.KEYCODE_DPAD_LEFT || keyCode == KeyEvent.KEYCODE_DPAD_RIGHT;
    }

    public boolean drop(KeyEvent e) {
        return drop(e.getDeviceId(), e.getKeyCode(), e.getAction(),
                (e.getFlags() & KeyEvent.FLAG_FALLBACK) != 0);
    }

    public boolean drop(int deviceId, int keyCode, int action, boolean fallback) {
        if (!isDpadKey(keyCode)) return false;
        int kind = fallback ? FALLBACK : REAL;
        int other = fallback ? REAL : FALLBACK;
        long slot = ((long) deviceId << 16) | (keyCode & 0xFFFF);
        if (action == KeyEvent.ACTION_DOWN) {
            if ((get(dropped, slot) & kind) != 0) return true;
            if ((get(held, slot) & other) != 0) {
                dropped.put(slot, get(dropped, slot) | kind);
                return true;
            }
            held.put(slot, get(held, slot) | kind);
            return false;
        }
        if (action == KeyEvent.ACTION_UP) {
            if ((get(dropped, slot) & kind) != 0) {
                clear(dropped, slot, kind);
                return true;
            }
            clear(held, slot, kind);
        }
        return false;
    }

    public void reset() {
        held.clear();
        dropped.clear();
    }

    private static int get(Map<Long, Integer> m, long slot) {
        Integer v = m.get(slot);
        return v != null ? v : 0;
    }

    private static void clear(Map<Long, Integer> m, long slot, int kind) {
        int v = get(m, slot) & ~kind;
        if (v == 0) m.remove(slot);
        else m.put(slot, v);
    }
}

package ca.pyrovision.tv.stream;

import android.view.KeyEvent;
import android.view.MotionEvent;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

import ca.pyrovision.tv.core.nvstream.input.ControllerPacket;

public final class InputCapture {
    private InputCapture() {}

    public static boolean captures(boolean menuOpen, boolean asking, boolean leaving, boolean hostCaptured) {
        return menuOpen || asking || leaving && hostCaptured;
    }

    public static boolean withFocus(boolean overlayCaptured, boolean windowFocused) {
        return overlayCaptured || !windowFocused;
    }

    public enum Motion {
        GAME,
        TO_DPAD,
        SWALLOW,
        POINTER
    }

    public static Motion motion(boolean captured, boolean joystick, boolean stickHeldFromBefore) {
        if (!captured) return Motion.GAME;
        if (!joystick) return Motion.POINTER;
        return stickHeldFromBefore ? Motion.SWALLOW : Motion.TO_DPAD;
    }

    public static boolean holdsAnything(int buttons, int leftTrigger, int rightTrigger,
                                        int leftX, int leftY, int rightX, int rightY) {
        return buttons != 0 || leftTrigger != 0 || rightTrigger != 0
                || leftX != 0 || leftY != 0 || rightX != 0 || rightY != 0;
    }

    private static final int[][] PAD_KEYS = {
            {ControllerPacket.UP_FLAG, KeyEvent.KEYCODE_DPAD_UP},
            {ControllerPacket.DOWN_FLAG, KeyEvent.KEYCODE_DPAD_DOWN},
            {ControllerPacket.LEFT_FLAG, KeyEvent.KEYCODE_DPAD_LEFT},
            {ControllerPacket.RIGHT_FLAG, KeyEvent.KEYCODE_DPAD_RIGHT},
            {ControllerPacket.A_FLAG, KeyEvent.KEYCODE_BUTTON_A},
            {ControllerPacket.B_FLAG, KeyEvent.KEYCODE_BUTTON_B},
    };

    public static List<int[]> keyEdges(int before, int after) {
        List<int[]> ups = new ArrayList<>(), downs = new ArrayList<>();
        for (int[] k : PAD_KEYS) {
            boolean was = (before & k[0]) != 0, is = (after & k[0]) != 0;
            if (was && !is) ups.add(new int[]{k[1], 0});
            if (!was && is) downs.add(new int[]{k[1], 1});
        }
        ups.addAll(downs);
        return ups;
    }

    public static final class StickGate {
        static final float CENTRED = 0.5f;
        private final java.util.Map<Integer, Boolean> offCentre = new java.util.HashMap<>();
        private final Set<Integer> gated = new HashSet<>();

        static boolean centred(float x, float y, float hatX, float hatY) {
            return Math.abs(x) < CENTRED && Math.abs(y) < CENTRED && Math.abs(hatX) < CENTRED && Math.abs(hatY) < CENTRED;
        }

        public synchronized void observe(int deviceId, float x, float y, float hatX, float hatY) {
            offCentre.put(deviceId, !centred(x, y, hatX, hatY));
        }

        public synchronized void begin() {
            gated.clear();
            for (java.util.Map.Entry<Integer, Boolean> e : offCentre.entrySet()) {
                if (e.getValue()) gated.add(e.getKey());
            }
        }

        public synchronized boolean swallow(int deviceId, float x, float y, float hatX, float hatY) {
            boolean c = centred(x, y, hatX, hatY);
            offCentre.put(deviceId, !c);
            if (!gated.contains(deviceId)) return false;
            if (c) gated.remove(deviceId);
            return true;
        }
    }

    public static final class Gate {
        private boolean captured;

        public synchronized boolean captured() {
            return captured;
        }

        public synchronized void capture(Runnable neutral) {
            captured = true;
            neutral.run();
        }

        public synchronized void release(Runnable resend) {
            captured = false;
            resend.run();
        }

        public synchronized void report(Runnable send, Runnable whileCaptured) {
            if (captured) {
                whileCaptured.run();
            } else {
                send.run();
            }
        }
    }

    public static final class PointerTap {
        private boolean down;

        public void reset() {
            down = false;
        }

        public boolean onEvent(int actionMasked) {
            switch (actionMasked) {
                case MotionEvent.ACTION_DOWN:
                case MotionEvent.ACTION_BUTTON_PRESS:
                    down = true;
                    return false;
                case MotionEvent.ACTION_UP:
                case MotionEvent.ACTION_BUTTON_RELEASE:
                    boolean tap = down;
                    down = false;
                    return tap;
                case MotionEvent.ACTION_CANCEL:
                    down = false;
                    return false;
                default:
                    return false;
            }
        }
    }

    public static List<Integer> endToasts(boolean[] waitedForPictureUnseen, int max) {
        List<Integer> out = new ArrayList<>();
        for (int i = waitedForPictureUnseen.length - 1; i >= 0 && out.size() < max; i--) {
            if (waitedForPictureUnseen[i]) out.add(0, i);
        }
        return out;
    }
}

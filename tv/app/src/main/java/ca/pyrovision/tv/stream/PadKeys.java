package ca.pyrovision.tv.stream;

import android.view.KeyEvent;

import java.util.LinkedHashSet;
import java.util.Set;

import ca.pyrovision.tv.core.nvstream.input.ControllerPacket;
import ca.pyrovision.tv.core.nvstream.input.MouseButtonPacket;

public final class PadKeys {
    public enum Mode {
        OFF,
        HOLD,
        ON
    }

    public enum Pause {
        CAPTURED,
        BACKGROUND,
        SOURCE
    }

    public interface Sink {
        void key(int keyCode, boolean down);

        void mouseButton(byte button, boolean down);

        void mouseMove(short dx, short dy);

        void startTick();
    }

    public interface Source {
        boolean read(State s);
    }

    public static final class State {
        int buttons, leftTrigger, rightTrigger, leftX, leftY, rightX, rightY;

        public void add(int buttons, byte leftTrigger, byte rightTrigger, short leftX, short leftY,
                        short rightX, short rightY) {
            this.buttons |= buttons;
            this.leftTrigger = Math.max(this.leftTrigger, leftTrigger & 0xFF);
            this.rightTrigger = Math.max(this.rightTrigger, rightTrigger & 0xFF);
            if (length2(leftX, leftY) > length2(this.leftX, this.leftY)) {
                this.leftX = leftX;
                this.leftY = leftY;
            }
            if (length2(rightX, rightY) > length2(this.rightX, this.rightY)) {
                this.rightX = rightX;
                this.rightY = rightY;
            }
        }

        private static long length2(long x, long y) {
            return x * x + y * y;
        }
    }

    public static final int TICK_MS = 8;
    static final int MAX_STEP_MS = 50;
    static final int TAP_MS = 50;
    public static final int TAP_LIMIT_MS = 750;

    static final double STICK_PRESS = 0.50, STICK_RELEASE = 0.40, SECTOR_MARGIN_DEG = 6;
    static final int TRIGGER_PRESS = 90, TRIGGER_RELEASE = 64;
    static final double LOOK_DEADZONE = 0.10;
    static final double LOOK_PX_PER_S = 1400;
    static final double FULL = 32766;

    static final int LEFT_TRIGGER = 0x01000000, RIGHT_TRIGGER = 0x02000000;
    private static final int TAPS = ControllerPacket.PLAY_FLAG | ControllerPacket.BACK_FLAG;

    static final int MOUSE_LEFT = -MouseButtonPacket.BUTTON_LEFT, MOUSE_RIGHT = -MouseButtonPacket.BUTTON_RIGHT;

    static final int[][] PROFILE = {
            {RIGHT_TRIGGER, MOUSE_LEFT},
            {LEFT_TRIGGER, MOUSE_RIGHT},
            {ControllerPacket.A_FLAG, KeyEvent.KEYCODE_SPACE},
            {ControllerPacket.B_FLAG, KeyEvent.KEYCODE_C},
            {ControllerPacket.X_FLAG, KeyEvent.KEYCODE_R},
            {ControllerPacket.Y_FLAG, KeyEvent.KEYCODE_E},
            {ControllerPacket.LB_FLAG, KeyEvent.KEYCODE_Q},
            {ControllerPacket.RB_FLAG, KeyEvent.KEYCODE_F},
            {ControllerPacket.LS_CLK_FLAG, KeyEvent.KEYCODE_SHIFT_LEFT},
            {ControllerPacket.RS_CLK_FLAG, KeyEvent.KEYCODE_V},
            {ControllerPacket.UP_FLAG, KeyEvent.KEYCODE_1},
            {ControllerPacket.RIGHT_FLAG, KeyEvent.KEYCODE_2},
            {ControllerPacket.DOWN_FLAG, KeyEvent.KEYCODE_3},
            {ControllerPacket.LEFT_FLAG, KeyEvent.KEYCODE_4},
    };
    static final int START_KEY = KeyEvent.KEYCODE_ESCAPE, SELECT_KEY = KeyEvent.KEYCODE_TAB;
    static final int UP_KEY = KeyEvent.KEYCODE_W, LEFT_KEY = KeyEvent.KEYCODE_A,
            DOWN_KEY = KeyEvent.KEYCODE_S, RIGHT_KEY = KeyEvent.KEYCODE_D;

    private final Sink sink;
    private final java.util.EnumSet<Pause> pauses = java.util.EnumSet.noneOf(Pause.class);
    private boolean closed;
    private boolean changed;

    private final Set<Integer> held = new LinkedHashSet<>();
    private int tapKey;
    private long tapUpAt;

    private int last;
    private int blocked;
    private int tapFlag;
    private long tapDownAt;
    private boolean leftTriggerDown, rightTriggerDown;
    private int direction = -1;
    private int lookX, lookY;
    private double restX, restY;
    private long lastTick;
    private boolean ticking;

    public PadKeys(Sink sink) {
        this.sink = sink;
    }

    public synchronized void update(Source source, int released, long now) {
        State s = new State();
        boolean change = source.read(s) | changed;
        if (closed || !pauses.isEmpty()) {
            return;
        }
        changed = false;
        apply(s, change, released, now);
    }

    public synchronized void padsChanged(Source source, long now) {
        changed = true;
        update(source, 0, now);
    }

    public synchronized void pause(Pause why) {
        pauses.add(why);
        releaseAll();
    }

    public synchronized void resume(Pause why, Source source, long now) {
        if (pauses.remove(why) && pauses.isEmpty()) {
            padsChanged(source, now);
        }
    }

    public synchronized void close() {
        closed = true;
        releaseAll();
    }

    public synchronized void releaseAll() {
        endTap();
        for (int target : new java.util.ArrayList<>(held)) {
            send(target, false);
        }
        last = blocked = tapFlag = 0;
        leftTriggerDown = rightTriggerDown = false;
        direction = -1;
        lookX = lookY = 0;
        restX = restY = 0;
        changed = true;
    }

    private void apply(State s, boolean change, int released, long now) {
        leftTriggerDown = s.leftTrigger >= (leftTriggerDown ? TRIGGER_RELEASE : TRIGGER_PRESS);
        rightTriggerDown = s.rightTrigger >= (rightTriggerDown ? TRIGGER_RELEASE : TRIGGER_PRESS);
        int bits = s.buttons | (leftTriggerDown ? LEFT_TRIGGER : 0) | (rightTriggerDown ? RIGHT_TRIGGER : 0);
        int added = bits & ~last, gone = last & ~bits, before = last;
        last = bits;
        blocked &= bits;

        if (change) {
            endTap();
            tapFlag = 0;
            blocked |= added;
        } else {
            if (added != 0) tapFlag = 0;
            if (((before | bits) & TAPS) != 0) blocked |= added & ~TAPS;
            if ((added == ControllerPacket.PLAY_FLAG || added == ControllerPacket.BACK_FLAG)
                    && ((before | bits) & TAPS) == added) {
                tapFlag = added;
                tapDownAt = now;
            }
            if (tapFlag != 0 && gone == tapFlag && (released & tapFlag) != 0 && now - tapDownAt <= TAP_LIMIT_MS) {
                tap(tapFlag == ControllerPacket.PLAY_FLAG ? START_KEY : SELECT_KEY);
            }
        }
        tapFlag &= bits;

        direction = direction(direction, s.leftX / FULL, s.leftY / FULL);
        Set<Integer> want = new LinkedHashSet<>();
        if (direction >= 0) {
            if (direction <= 1 || direction == 7) want.add(RIGHT_KEY);
            if (direction >= 1 && direction <= 3) want.add(UP_KEY);
            if (direction >= 3 && direction <= 5) want.add(LEFT_KEY);
            if (direction >= 5) want.add(DOWN_KEY);
        }
        for (int[] m : PROFILE) {
            if ((bits & ~blocked & m[0]) != 0) want.add(m[1]);
        }
        for (int target : new java.util.ArrayList<>(held)) {
            if (!want.contains(target)) send(target, false);
        }
        for (int target : want) {
            if (!held.contains(target)) {
                if (target == KeyEvent.KEYCODE_SHIFT_LEFT && tapKey == SELECT_KEY) endTap();
                send(target, true);
            }
        }
        lookX = s.rightX;
        lookY = s.rightY;
        startTick();
    }

    static int direction(int before, double x, double y) {
        double r = Math.hypot(x, y);
        if (r < (before < 0 ? STICK_PRESS : STICK_RELEASE)) return -1;
        double deg = Math.toDegrees(Math.atan2(y, x));
        if (before >= 0) {
            double off = Math.abs(Math.IEEEremainder(deg - before * 45, 360));
            if (off <= 22.5 + SECTOR_MARGIN_DEG) return before;
        }
        return ((int) Math.round(deg / 45) + 8) % 8;
    }

    private void tap(int key) {
        if (key == SELECT_KEY && held.contains(KeyEvent.KEYCODE_SHIFT_LEFT)) return;
        endTap();
        tapKey = key;
        tapUpAt = 0;
        sink.key(key, true);
    }

    private void endTap() {
        if (tapKey != 0) {
            sink.key(tapKey, false);
            tapKey = 0;
        }
    }

    private void send(int target, boolean down) {
        if (down) held.add(target); else held.remove(target);
        if (target < 0) {
            sink.mouseButton((byte) -target, down);
        } else {
            sink.key(target, down);
        }
    }

    static double[] look(int x, int y) {
        double r = Math.min(1, Math.hypot(x, y) / FULL);
        if (r <= LOOK_DEADZONE) return new double[]{0, 0};
        double t = (r - LOOK_DEADZONE) / (1 - LOOK_DEADZONE);
        double speed = t * t * LOOK_PX_PER_S, length = Math.hypot(x, y);
        return new double[]{speed * x / length, -speed * y / length};
    }

    private boolean tickNeeded() {
        double[] v = look(lookX, lookY);
        return tapKey != 0 || v[0] != 0 || v[1] != 0;
    }

    private void startTick() {
        if (!ticking && tickNeeded()) {
            ticking = true;
            lastTick = -1;
            sink.startTick();
        }
    }

    public synchronized boolean tick(long now) {
        long dt = lastTick < 0 ? TICK_MS : Math.max(0, Math.min(MAX_STEP_MS, now - lastTick));
        lastTick = now;
        if (tapKey != 0) {
            if (tapUpAt == 0) {
                tapUpAt = now + TAP_MS;
            } else if (now >= tapUpAt) {
                endTap();
            }
        }
        double[] v = look(lookX, lookY);
        if (v[0] == 0 && v[1] == 0) {
            restX = restY = 0;
        } else {
            restX += v[0] * dt / 1000;
            restY += v[1] * dt / 1000;
            int dx = (int) restX, dy = (int) restY;
            restX -= dx;
            restY -= dy;
            if (dx != 0 || dy != 0) sink.mouseMove((short) dx, (short) dy);
        }
        ticking = tickNeeded();
        return ticking;
    }

    synchronized boolean holdsAnything() {
        return !held.isEmpty() || tapKey != 0;
    }
}

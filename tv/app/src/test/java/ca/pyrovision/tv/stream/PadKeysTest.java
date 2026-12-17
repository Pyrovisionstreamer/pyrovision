package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import android.view.KeyEvent;

import org.junit.Test;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Random;
import java.util.Set;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

import ca.pyrovision.tv.core.nvstream.input.ControllerPacket;

public class PadKeysTest {
    private static final int A = ControllerPacket.A_FLAG, B = ControllerPacket.B_FLAG, LB = ControllerPacket.LB_FLAG,
            RB = ControllerPacket.RB_FLAG, START = ControllerPacket.PLAY_FLAG, SELECT = ControllerPacket.BACK_FLAG,
            GUIDE = ControllerPacket.SPECIAL_BUTTON_FLAG, L3 = ControllerPacket.LS_CLK_FLAG,
            TOUCHPAD = ControllerPacket.TOUCHPAD_FLAG, TAPS = START | SELECT;

    private static final class Pad {
        int buttons, lt, rt, lx, ly, rx, ry;

        Pad with(int buttons) {
            this.buttons = buttons;
            return this;
        }
    }

    private final List<String> log = new ArrayList<>();
    private final Set<String> down = new HashSet<>();
    private final Set<Integer> everDown = new HashSet<>();
    private int ticksStarted;
    private long movedX, movedY;
    private final List<Pad> pads = new ArrayList<>(Arrays.asList(new Pad()));
    private final Pad pad = pads.get(0);
    private boolean joined;
    private long now = 100_000;

    private final PadKeys keys = new PadKeys(new PadKeys.Sink() {
        @Override
        public void key(int keyCode, boolean isDown) {
            edge("k" + keyCode, isDown);
            if (isDown) {
                everDown.add(keyCode);
                assertFalse("Shift+Tab", keyCode == KeyEvent.KEYCODE_TAB && down.contains("k" + KeyEvent.KEYCODE_SHIFT_LEFT));
                assertFalse("Shift+Tab", keyCode == KeyEvent.KEYCODE_SHIFT_LEFT && down.contains("k" + KeyEvent.KEYCODE_TAB));
            }
        }

        @Override
        public void mouseButton(byte button, boolean isDown) {
            edge("m" + button, isDown);
        }

        private void edge(String what, boolean isDown) {
            if (isDown) {
                assertTrue("down twice: " + what, down.add(what));
            } else {
                assertTrue("up but not down: " + what, down.remove(what));
            }
            log.add((isDown ? "+" : "-") + what);
        }

        @Override
        public void mouseMove(short dx, short dy) {
            movedX += dx;
            movedY += dy;
        }

        @Override
        public void startTick() {
            ticksStarted++;
        }
    });

    private final PadKeys.Source source = s -> {
        assertTrue("read inside the lock", Thread.holdsLock(keys()));
        for (Pad p : pads) {
            s.add(p.buttons, (byte) p.lt, (byte) p.rt, (short) p.lx, (short) p.ly, (short) p.rx, (short) p.ry);
        }
        boolean j = joined;
        joined = false;
        return j;
    };

    private PadKeys keys() {
        return keys;
    }

    private void update() {
        update(0);
    }

    private void update(int released) {
        now += 10;
        keys.update(source, released, now);
    }

    private void buttons(int b) {
        pad.buttons = b;
        update();
    }

    private void up(int flag) {
        pad.buttons &= ~flag;
        update(flag & TAPS);
    }

    private void stick(double x, double y) {
        pad.lx = (int) (x * 32766);
        pad.ly = (int) (y * 32766);
        update();
    }

    private void ticks(int ms, int step) {
        for (int t = 0; t < ms; t += step) {
            now += step;
            keys.tick(now);
        }
    }

    private String take() {
        String s = String.join(" ", log);
        log.clear();
        return s;
    }

    private static String k(int code) {
        return "k" + code;
    }

    private static final String W = k(KeyEvent.KEYCODE_W), AK = k(KeyEvent.KEYCODE_A), S = k(KeyEvent.KEYCODE_S),
            D = k(KeyEvent.KEYCODE_D), ESC = k(KeyEvent.KEYCODE_ESCAPE), TAB = k(KeyEvent.KEYCODE_TAB),
            SPACE = k(KeyEvent.KEYCODE_SPACE), SHIFT = k(KeyEvent.KEYCODE_SHIFT_LEFT);

    private void assertDown(String... want) {
        assertEquals(new HashSet<>(Arrays.asList(want)), down);
    }

    @Test
    public void everyTargetOnceAndNoSystemModifiers() {
        Set<Integer> targets = new HashSet<>(Arrays.asList(PadKeys.START_KEY, PadKeys.SELECT_KEY, PadKeys.UP_KEY,
                PadKeys.LEFT_KEY, PadKeys.DOWN_KEY, PadKeys.RIGHT_KEY));
        assertEquals(6, targets.size());
        int bits = 0;
        for (int[] m : PadKeys.PROFILE) {
            assertTrue("twice: " + m[1], targets.add(m[1]));
            assertEquals("button twice", 0, bits & m[0]);
            bits |= m[0];
        }
        for (int code : new int[]{KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_CTRL_RIGHT, KeyEvent.KEYCODE_ALT_LEFT,
                KeyEvent.KEYCODE_ALT_RIGHT, KeyEvent.KEYCODE_META_LEFT, KeyEvent.KEYCODE_META_RIGHT,
                KeyEvent.KEYCODE_SHIFT_RIGHT}) {
            assertFalse(targets.contains(code));
        }
        assertEquals("Start and Select only tap", 0, bits & TAPS);
    }

    @Test
    public void buttonsAndTriggersPressAndReleaseOnce() {
        buttons(A);
        buttons(A);
        assertEquals("+" + SPACE, take());
        buttons(0);
        assertEquals("-" + SPACE, take());
        pad.rt = 89;
        update();
        assertEquals("", take());
        pad.rt = 90;
        update();
        pad.rt = 64;
        update();
        assertEquals("no chatter between the thresholds", "+m1", take());
        pad.rt = 63;
        update();
        assertEquals("-m1", take());
        pad.lt = 0xFF;
        update();
        assertDown("m3");
    }

    @Test
    public void unmappedButtonsSendNothing() {
        buttons(GUIDE);
        buttons(TOUCHPAD | ControllerPacket.MISC_FLAG | ControllerPacket.PADDLE1_FLAG);
        buttons(0);
        assertEquals("", take());
    }

    @Test
    public void eightDirectionsAndCentre() {
        Object[][] want = {{1, 0, D}, {1, 1, D, W}, {0, 1, W}, {-1, 1, W, AK}, {-1, 0, AK}, {-1, -1, AK, S}, {0, -1, S},
                {1, -1, S, D}};
        for (Object[] w : want) {
            stick(0, 0);
            assertDown();
            double x = (Integer) w[0], y = (Integer) w[1], r = Math.hypot(x, y);
            stick(x / r, y / r);
            assertDown(Arrays.copyOfRange(w, 2, w.length, String[].class));
        }
    }

    @Test
    public void stickHysteresisInDistanceAndAngle() {
        stick(0.49, 0);
        assertDown();
        stick(0.51, 0);
        assertDown(D);
        stick(0.41, 0);
        assertDown(D);
        stick(0.39, 0);
        assertDown();
        take();
        stick(1, 0);
        for (double deg : new double[]{20, 25, 28, 22, 28}) {
            stick(Math.cos(Math.toRadians(deg)), Math.sin(Math.toRadians(deg)));
        }
        assertEquals("+" + D, take());
        stick(Math.cos(Math.toRadians(29)), Math.sin(Math.toRadians(29)));
        assertEquals("+" + W, take());
        stick(Math.cos(Math.toRadians(18)), Math.sin(Math.toRadians(18)));
        assertEquals("", take());
        stick(Math.cos(Math.toRadians(16)), Math.sin(Math.toRadians(16)));
        assertEquals("-" + W, take());
    }

    @Test
    public void oppositeKeysAreNeverHeldTogether() {
        stick(0, 1);
        take();
        stick(0, -1);
        assertEquals("the old one comes up first", "-" + W + " +" + S, take());
        Random r = new Random(1);
        for (int i = 0; i < 5000; i++) {
            stick(r.nextDouble() * 2 - 1, r.nextDouble() * 2 - 1);
            assertFalse(down.contains(W) && down.contains(S));
            assertFalse(down.contains(AK) && down.contains(D));
        }
    }

    @Test
    public void twoPadsHoldingOneKeyDontReleaseEachOthers() {
        Pad second = new Pad();
        pads.add(second);
        buttons(A);
        second.buttons = A;
        update();
        pad.buttons = 0;
        update();
        assertEquals("+" + SPACE, take());
        second.buttons = 0;
        update();
        assertEquals("-" + SPACE, take());
    }

    @Test
    public void unionOfTriggersIsUnsignedAndOfSticksIsTheLargerVector() {
        Pad second = new Pad();
        pads.add(second);
        pad.lt = 0xFF;
        second.lt = 0x19;
        pad.rt = 0x80;
        update();
        assertDown("m3", "m1");
        pad.lt = pad.rt = second.lt = 0;
        pad.ly = 32766;
        second.lx = 25000;
        update();
        assertDown(W);
        PadKeys.State s = new PadKeys.State();
        s.add(1, (byte) 0x7F, (byte) 0x80, (short) -32768, (short) 0, (short) 100, (short) 100);
        s.add(2, (byte) 0x80, (byte) 0x7F, (short) 100, (short) 32766, (short) 0, (short) 120);
        assertEquals(3, s.buttons);
        assertEquals(0x80, s.leftTrigger);
        assertEquals(0x80, s.rightTrigger);
        assertEquals(-32768, s.leftX);
        assertEquals(0, s.leftY);
        assertEquals(100, s.rightX);
        assertEquals(100, s.rightY);
    }

    @Test
    public void startAndSelectTapWhenReleased() {
        buttons(START);
        assertEquals("", take());
        up(START);
        assertEquals("+" + ESC, take());
        ticks(40, 8);
        assertDown(ESC);
        ticks(40, 8);
        assertDown();
        take();
        buttons(SELECT);
        up(SELECT);
        ticks(100, 8);
        assertEquals("+" + TAB + " -" + TAB, take());
    }

    @Test
    public void aLongHoldIsNoTap() {
        buttons(START);
        now += 741;
        up(START);
        assertEquals("", take());
        buttons(START);
        now += 740;
        up(START);
        assertEquals("+" + ESC, take());
    }

    @Test
    public void aButtonHeldBeforeStartDoesntSuppressItsTap() {
        pad.lt = 255;
        buttons(B);
        buttons(B | START);
        up(START);
        assertTrue(down.contains(ESC));
    }

    @Test
    public void aPressWhileStartIsDownIsNoTapAndStaysUnsent() {
        buttons(START);
        buttons(START | A);
        up(START);
        assertEquals("", take());
        buttons(A);
        assertEquals("", take());
        buttons(0);
        buttons(A);
        assertEquals("+" + SPACE, take());
        buttons(0);
        take();
        buttons(START);
        pad.rt = 255;
        update();
        assertEquals("", take());
        pad.rt = 0;
        up(START);
        assertEquals("", take());
        buttons(START);
        stick(0, 1);
        up(START);
        assertEquals("+" + W + " +" + ESC, take());
    }

    @Test
    public void startGoneWithoutARealReleaseIsNoTap() {
        buttons(START);
        buttons(0);
        buttons(SELECT);
        buttons(0);
        buttons(SELECT);
        update(0);
        buttons(0);
        assertEquals("", take());
    }

    @Test
    public void combosRewrittenInOneUpdateAreNoTaps() {
        for (int[] c : new int[][]{{START, GUIDE}, {START, SELECT}, {SELECT, TOUCHPAD}}) {
            buttons(c[0]);
            buttons(c[1]);
            pad.buttons = 0;
            update(START);
            assertEquals("", take());
        }
        buttons(SELECT);
        pad.buttons = 0;
        update(START);
        assertEquals("", take());
        buttons(START | SELECT);
        pad.buttons = 0;
        update(TAPS);
        buttons(START);
        buttons(START | SELECT);
        pad.buttons = START;
        update(SELECT);
        pad.buttons = 0;
        update(START);
        assertEquals("", take());
        buttons(START);
        pad.buttons = A;
        update(TAPS);
        assertEquals("", take());
    }

    @Test
    public void everyChangeOfThePadsCancelsATap() {
        buttons(START);
        pads.clear();
        keys.padsChanged(source, now);
        pads.add(pad.with(0));
        update(START);
        assertEquals("", take());
        buttons(START);
        keys.padsChanged(source, now);
        up(START);
        assertEquals("", take());
        buttons(START);
        joined = true;
        update();
        up(START);
        assertEquals("", take());
        buttons(START);
        keys.pause(PadKeys.Pause.CAPTURED);
        keys.resume(PadKeys.Pause.CAPTURED, source, now);
        up(START);
        buttons(START);
        keys.releaseAll();
        keys.padsChanged(source, now);
        up(START);
        assertEquals("", take());
        buttons(START);
        up(START);
        assertDown(ESC);
        keys.padsChanged(source, now);
        assertDown();
    }

    @Test
    public void neverShiftWithTab() {
        buttons(L3);
        buttons(L3 | SELECT);
        up(SELECT);
        assertEquals("+" + SHIFT, take());
        buttons(0);
        buttons(SELECT);
        up(SELECT);
        buttons(L3);
        assertEquals("-" + SHIFT + " +" + TAB + " -" + TAB + " +" + SHIFT, take());
    }

    private void holdEverything() {
        pad.buttons = A | B | LB | RB | L3 | ControllerPacket.UP_FLAG;
        pad.lt = pad.rt = 255;
        pad.lx = pad.ly = 32766;
        pad.rx = 32766;
        update();
        assertTrue(down.size() > 8);
    }

    @Test
    public void everyPauseReleasesEverythingAndPressesNothing() {
        for (PadKeys.Pause why : PadKeys.Pause.values()) {
            holdEverything();
            keys.pause(why);
            assertDown();
            take();
            keys.pause(why);
            update();
            buttons(0);
            holdMore();
            movedX = 0;
            ticks(100, 8);
            assertEquals(0, movedX);
            assertEquals("nothing while paused", "", take());
            keys.resume(why, source, now);
            assertDown(W, D);
            buttons(0);
            buttons(A);
            assertTrue(down.contains(SPACE));
            keys.releaseAll();
            assertDown();
            assertFalse(keys.holdsAnything());
            take();
            keys.releaseAll();
            assertEquals("twice sends nothing", "", take());
            pad.lt = pad.rt = pad.rx = 0;
            buttons(0);
            stick(0, 0);
        }
    }

    @Test
    public void aReleaseForgetsTheSticksDirection() {
        stick(0, 1);
        stick(0, 0.45);
        assertDown(W);
        keys.pause(PadKeys.Pause.CAPTURED);
        keys.resume(PadKeys.Pause.CAPTURED, source, now);
        assertDown();
        stick(0, 0.55);
        assertDown(W);
    }

    private void holdMore() {
        pad.buttons = A | B;
        pad.lx = pad.ly = 32766;
        pad.rx = 32766;
        update();
    }

    @Test
    public void pausesAreIndependent() {
        stick(0, 1);
        keys.pause(PadKeys.Pause.CAPTURED);
        keys.pause(PadKeys.Pause.BACKGROUND);
        keys.resume(PadKeys.Pause.BACKGROUND, source, now);
        update();
        assertDown();
        keys.resume(PadKeys.Pause.SOURCE, source, now);
        assertDown();
        keys.resume(PadKeys.Pause.CAPTURED, source, now);
        assertDown(W);
    }

    @Test
    public void closedForGood() {
        holdEverything();
        keys.close();
        assertDown();
        take();
        update();
        keys.padsChanged(source, now);
        keys.pause(PadKeys.Pause.CAPTURED);
        keys.resume(PadKeys.Pause.CAPTURED, source, now);
        ticks(100, 8);
        assertEquals("", take());
    }

    @Test
    public void aPadThatGoesReleasesOnlyWhatItHeld() {
        Pad second = new Pad().with(B);
        pads.add(second);
        buttons(A);
        pads.remove(pad);
        take();
        keys.padsChanged(source, now);
        assertEquals("-" + SPACE, take());
        assertDown(k(KeyEvent.KEYCODE_C));
    }

    @Test
    public void buttonsHeldIntoTheModeWaitForTheirNextPress() {
        pad.buttons = A;
        pad.rt = 255;
        pad.lx = 32766;
        joined = true;
        update();
        assertDown(D);
        pad.rt = 0;
        buttons(0);
        pad.rt = 255;
        buttons(A);
        assertDown(D, SPACE, "m1");
    }

    @Test
    public void randomInputEndsReleased() {
        Random r = new Random(42);
        for (int run = 0; run < 300; run++) {
            for (int i = 0; i < 200; i++) {
                switch (r.nextInt(12)) {
                    case 0:
                        keys.pause(PadKeys.Pause.values()[r.nextInt(3)]);
                        assertDown();
                        break;
                    case 1:
                    case 2:
                        keys.resume(PadKeys.Pause.values()[r.nextInt(3)], source, now);
                        break;
                    case 3:
                        keys.padsChanged(source, now);
                        break;
                    case 4:
                        ticks(16, 8);
                        break;
                    case 5:
                        pad.lx = r.nextInt(65536) - 32768;
                        pad.ly = r.nextInt(65536) - 32768;
                        update();
                        break;
                    case 6:
                        pad.lt = r.nextInt(256);
                        pad.rt = r.nextInt(256);
                        update();
                        break;
                    case 7:
                        pad.buttons &= ~TAPS;
                        update();
                        int tap = r.nextBoolean() ? START : SELECT;
                        pad.buttons |= tap;
                        update();
                        up(tap);
                        break;
                    default:
                        pad.buttons ^= 1 << r.nextInt(22);
                        update(r.nextInt(2) == 0 ? TAPS : 0);
                }
            }
            keys.releaseAll();
            assertDown();
            for (PadKeys.Pause p : PadKeys.Pause.values()) keys.resume(p, source, now);
        }
        for (int code : new int[]{KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_ALT_LEFT, KeyEvent.KEYCODE_META_LEFT}) {
            assertFalse(everDown.contains(code));
        }
        assertTrue(everDown.contains(KeyEvent.KEYCODE_ESCAPE) && everDown.contains(KeyEvent.KEYCODE_TAB));
    }

    @Test
    public void noThreadPressesAfterTheRelease() throws Exception {
        for (boolean close : new boolean[]{false, true}) {
            CountDownLatch reading = new CountDownLatch(1), go = new CountDownLatch(1);
            Thread usb = new Thread(() -> keys.update(s -> {
                reading.countDown();
                try {
                    go.await(5, TimeUnit.SECONDS);
                } catch (InterruptedException e) {
                    throw new IllegalStateException(e);
                }
                s.add(A, (byte) 0, (byte) 0, (short) 0, (short) 32766, (short) 0, (short) 0);
                return false;
            }, 0, 1));
            Thread ui = new Thread(() -> {
                if (close) keys.close(); else keys.pause(PadKeys.Pause.SOURCE);
            });
            usb.start();
            assertTrue(reading.await(5, TimeUnit.SECONDS));
            ui.start();
            long end = System.nanoTime() + 5_000_000_000L;
            while (ui.getState() != Thread.State.BLOCKED && System.nanoTime() < end) Thread.yield();
            assertEquals("the change waits for the report", Thread.State.BLOCKED, ui.getState());
            go.countDown();
            usb.join(5000);
            ui.join(5000);
            assertTrue(everDown.contains(KeyEvent.KEYCODE_W));
            assertDown();
            keys.resume(PadKeys.Pause.SOURCE, source, now);
        }
    }

    @Test
    public void lookDeadzoneCurveAndDirections() {
        assertEquals(0, PadKeys.look(3276, 0)[0], 0);
        assertTrue(PadKeys.look(3400, 0)[0] > 0);
        assertTrue(PadKeys.look(3400, 0)[0] < 1);
        assertEquals(PadKeys.LOOK_PX_PER_S, PadKeys.look(32766, 0)[0], 0.01);
        assertEquals("up on the stick is up on the screen", -PadKeys.LOOK_PX_PER_S, PadKeys.look(0, 32766)[1], 0.01);
        assertEquals(PadKeys.LOOK_PX_PER_S, PadKeys.look(0, -32768)[1], 0.01);
        double half = PadKeys.look((int) (0.55 * 32766), 0)[0];
        assertEquals(PadKeys.LOOK_PX_PER_S / 4, half, 1);
        double[] corner = PadKeys.look(32766, 32766);
        assertEquals("a square stick's corner isn't faster", PadKeys.LOOK_PX_PER_S, Math.hypot(corner[0], corner[1]), 0.01);
    }

    @Test
    public void mouseSpeedDoesntDependOnTheTicks() {
        for (int step : new int[]{4, 8, 10, 40}) {
            movedX = movedY = 0;
            pad.rx = 32766;
            pad.ry = 0;
            update();
            now += 8;
            keys.tick(now);
            movedX = 0;
            ticks(1000, step);
            assertEquals("step " + step, PadKeys.LOOK_PX_PER_S, movedX, 1.5);
            assertEquals(0, movedY);
            pad.rx = 0;
            update();
            ticks(8, 8);
        }
    }

    @Test
    public void slowMovementKeepsItsFractionsAndLateTicksAreCapped() {
        pad.rx = (int) (0.2 * 32766);
        update();
        ticks(1000, 8);
        double want = PadKeys.look(pad.rx, 0)[0];
        assertTrue(want > 10 && want < 25);
        assertEquals(want, movedX, 1.5);
        pad.rx = 32766;
        update();
        movedX = 0;
        now += 5000;
        keys.tick(now);
        assertTrue("" + movedX, movedX <= PadKeys.LOOK_PX_PER_S * PadKeys.MAX_STEP_MS / 1000 + 1);
    }

    @Test
    public void ticksOnlyWhileNeeded() {
        buttons(A);
        stick(0, 1);
        assertEquals(0, ticksStarted);
        pad.rx = 20000;
        update();
        update();
        assertEquals(1, ticksStarted);
        now += 8;
        assertTrue(keys.tick(now));
        pad.rx = 0;
        update();
        now += 8;
        assertFalse(keys.tick(now));
        pad.rx = 20000;
        update();
        assertEquals(2, ticksStarted);
        keys.pause(PadKeys.Pause.CAPTURED);
        now += 8;
        assertFalse(keys.tick(now));
    }
}

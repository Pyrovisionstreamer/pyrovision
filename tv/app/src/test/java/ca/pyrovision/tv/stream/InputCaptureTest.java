package ca.pyrovision.tv.stream;

import android.view.KeyEvent;
import android.view.MotionEvent;

import org.junit.Test;

import java.util.Arrays;
import java.util.List;

import ca.pyrovision.tv.core.nvstream.input.ControllerPacket;
import ca.pyrovision.tv.core.nvstream.input.MouseButtonPacket;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class InputCaptureTest {

    @Test
    public void captureLastsWhileTheStreamEndsAfterIt() {
        assertTrue(InputCapture.captures(true, false, false, true));
        assertTrue(InputCapture.captures(false, true, false, true));
        assertTrue(InputCapture.captures(false, false, true, true));
        assertFalse(InputCapture.captures(false, false, true, false));
        assertFalse(InputCapture.captures(false, false, false, false));
    }

    @Test
    public void lostFocusCapturesLikeTheMenu() {
        assertTrue(InputCapture.withFocus(false, false));
        assertTrue(InputCapture.withFocus(true, false));
        assertTrue(InputCapture.withFocus(true, true));
        assertFalse(InputCapture.withFocus(false, true));
    }

    @Test
    public void notCapturedEverythingGoesToTheGame() {
        assertEquals(InputCapture.Motion.GAME, InputCapture.motion(false, true, false));
        assertEquals(InputCapture.Motion.GAME, InputCapture.motion(false, false, false));
    }

    @Test
    public void capturedTouchAndMouseNeverReachThePc() {
        assertEquals(InputCapture.Motion.POINTER, InputCapture.motion(true, false, false));
    }

    @Test
    public void capturedSticksMoveFocusOnlyOnceCentred() {
        assertEquals(InputCapture.Motion.SWALLOW, InputCapture.motion(true, true, true));
        assertEquals(InputCapture.Motion.TO_DPAD, InputCapture.motion(true, true, false));
    }

    @Test
    public void aStickHeldIntoTheCaptureIsSwallowedUntilCentred() {
        InputCapture.StickGate gate = new InputCapture.StickGate();
        gate.observe(7, 0f, 1f, 0f, 0f);
        gate.begin();
        assertTrue("held down", gate.swallow(7, 0f, 1f, 0f, 0f));
        assertTrue("still held", gate.swallow(7, 0f, 0.9f, 0f, 0f));
        assertTrue("the centring event itself", gate.swallow(7, 0f, 0.1f, 0f, 0f));
        assertFalse("a fresh push moves the focus", gate.swallow(7, 0f, 1f, 0f, 0f));
        gate.begin();
        assertTrue(gate.swallow(7, 0f, 1f, 0f, 0f));
    }

    @Test
    public void anIdleHatDpadMovesTheFocusOnItsFirstPress() {
        InputCapture.StickGate gate = new InputCapture.StickGate();
        gate.begin();
        assertFalse(gate.swallow(8, 0f, 0f, 0f, 1f));
        gate.observe(9, 0f, 0f, 1f, 0f);
        gate.observe(9, 0f, 0f, 0f, 0f);
        gate.begin();
        assertFalse(gate.swallow(9, 0f, 0f, 1f, 0f));
    }

    @Test
    public void noPadReportSlipsInAfterTheNeutralPackets() throws Exception {
        InputCapture.Gate gate = new InputCapture.Gate();
        java.util.concurrent.atomic.AtomicInteger sentAfter = new java.util.concurrent.atomic.AtomicInteger();
        java.util.concurrent.atomic.AtomicBoolean neutralSent = new java.util.concurrent.atomic.AtomicBoolean();
        java.util.concurrent.atomic.AtomicBoolean stop = new java.util.concurrent.atomic.AtomicBoolean();
        Thread usb = new Thread(() -> {
            while (!stop.get()) {
                gate.report(() -> {
                    if (neutralSent.get()) sentAfter.incrementAndGet();
                }, () -> { });
            }
        });
        usb.start();
        Thread.sleep(5);
        gate.capture(() -> neutralSent.set(true));
        Thread.sleep(20);
        stop.set(true);
        usb.join();
        assertEquals(0, sentAfter.get());
        assertTrue(gate.captured());
        java.util.concurrent.atomic.AtomicBoolean resent = new java.util.concurrent.atomic.AtomicBoolean();
        gate.release(() -> resent.set(true));
        assertTrue(resent.get());
        assertFalse(gate.captured());
    }

    @Test
    public void aTapOutsideTheQuestionPicksTheSafeChoice() {
        InputCapture.PointerTap tap = new InputCapture.PointerTap();
        assertFalse(tap.onEvent(MotionEvent.ACTION_DOWN));
        assertFalse(tap.onEvent(MotionEvent.ACTION_MOVE));
        assertTrue(tap.onEvent(MotionEvent.ACTION_UP));
        assertFalse(tap.onEvent(MotionEvent.ACTION_BUTTON_PRESS));
        assertTrue("a mouse click", tap.onEvent(MotionEvent.ACTION_BUTTON_RELEASE));
    }

    @Test
    public void aPressFromBeforeTheQuestionOrACancelledOneDoesNothing() {
        InputCapture.PointerTap tap = new InputCapture.PointerTap();
        tap.onEvent(MotionEvent.ACTION_DOWN);
        tap.reset();
        assertFalse(tap.onEvent(MotionEvent.ACTION_UP));
        tap.onEvent(MotionEvent.ACTION_DOWN);
        tap.onEvent(MotionEvent.ACTION_CANCEL);
        assertFalse(tap.onEvent(MotionEvent.ACTION_UP));
    }

    @Test
    public void onlyPadsHoldingSomethingGetANeutralPacket() {
        assertFalse("idle pad: no packet, no new pad on the PC", InputCapture.holdsAnything(0, 0, 0, 0, 0, 0, 0));
        assertTrue(InputCapture.holdsAnything(ControllerPacket.A_FLAG, 0, 0, 0, 0, 0, 0));
        assertTrue(InputCapture.holdsAnything(0, 0, 255, 0, 0, 0, 0));
        assertTrue(InputCapture.holdsAnything(0, 0, 0, 0, -32766, 0, 0));
    }

    @Test
    public void aUsbPadAnswersWithItsDpadAndAAndB() {
        List<int[]> e = InputCapture.keyEdges(0, ControllerPacket.DOWN_FLAG);
        assertEquals(1, e.size());
        assertArrayEquals(new int[]{KeyEvent.KEYCODE_DPAD_DOWN, 1}, e.get(0));
        e = InputCapture.keyEdges(ControllerPacket.DOWN_FLAG, ControllerPacket.A_FLAG);
        assertArrayEquals(new int[]{KeyEvent.KEYCODE_DPAD_DOWN, 0}, e.get(0));
        assertArrayEquals(new int[]{KeyEvent.KEYCODE_BUTTON_A, 1}, e.get(1));
        e = InputCapture.keyEdges(ControllerPacket.A_FLAG, 0);
        assertArrayEquals(new int[]{KeyEvent.KEYCODE_BUTTON_A, 0}, e.get(0));
        assertArrayEquals(new int[]{KeyEvent.KEYCODE_BUTTON_B, 1},
                InputCapture.keyEdges(0, ControllerPacket.B_FLAG).get(0));
    }

    @Test
    public void heldButtonsAndOtherButtonsMakeNoKeys() {
        assertTrue(InputCapture.keyEdges(ControllerPacket.A_FLAG, ControllerPacket.A_FLAG).isEmpty());
        assertTrue(InputCapture.keyEdges(0, ControllerPacket.X_FLAG | ControllerPacket.PLAY_FLAG).isEmpty());
    }

    @Test
    public void atStopOnlyTheNewestUnseenStartNoticesBecomeToasts() {
        assertEquals(Arrays.asList(), InputCapture.endToasts(new boolean[]{false, false}, 2));
        assertEquals(Arrays.asList(1), InputCapture.endToasts(new boolean[]{false, true, false}, 2));
        assertEquals(Arrays.asList(2, 4), InputCapture.endToasts(new boolean[]{true, false, true, false, true}, 2));
        assertEquals(StreamCards.END_TOASTS, 2);
    }

    @Test
    public void evdevInputIsDroppedOnceCapturedAndWhatWasHeldIsReleased() {
        HeldInput h = new HeldInput();
        int[] sent = {0};
        assertTrue(h.keyIfFree((short) 0x57, true, () -> sent[0]++));
        assertTrue(h.mouseIfFree(MouseButtonPacket.BUTTON_LEFT, true, () -> sent[0]++));
        java.util.Map<Short, Byte>[] keys = new java.util.Map[1];
        byte[][] mouse = new byte[1][];
        h.capture((k, m) -> {
            keys[0] = k;
            mouse[0] = m;
        }, 0);
        assertTrue(keys[0].containsKey((short) 0x57));
        assertArrayEquals(new byte[]{MouseButtonPacket.BUTTON_LEFT}, mouse[0]);
        assertFalse(h.keyIfFree((short) 0x41, true, () -> sent[0]++));
        assertFalse(h.ifFree(() -> sent[0]++));
        assertEquals(2, sent[0]);
        h.free();
        assertTrue(h.ifFree(() -> sent[0]++));
        assertEquals(3, sent[0]);
    }

    @Test
    public void mouseButtonsHeldOutsideMotionEventsAreReleasedOnce() {
        HeldInput h = new HeldInput();
        h.mouseDown(MouseButtonPacket.BUTTON_RIGHT);
        assertArrayEquals(new byte[]{MouseButtonPacket.BUTTON_LEFT, MouseButtonPacket.BUTTON_RIGHT},
                h.takeMouse(HeldInput.PRIMARY | HeldInput.SECONDARY));
        assertArrayEquals(new byte[0], h.takeMouse(0));
        h.mouseDown(MouseButtonPacket.BUTTON_X1);
        h.mouseUp(MouseButtonPacket.BUTTON_X1);
        assertArrayEquals(new byte[0], h.takeMouse(0));
    }
}

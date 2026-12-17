package ca.pyrovision.tv.core.binding.input;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import java.util.ArrayList;
import java.util.List;

import org.junit.Test;

import ca.pyrovision.tv.core.nvstream.NvConnection;
import ca.pyrovision.tv.core.nvstream.input.ControllerPacket;
import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;
import ca.pyrovision.tv.stream.PadCombos;
import ca.pyrovision.tv.stream.PadFuse;

public class ControllerHandlerGuideTest {
    static final class Packet {
        final short number, mask;
        final int buttons;

        Packet(short number, short mask, int buttons) {
            this.number = number;
            this.mask = mask;
            this.buttons = buttons;
        }
    }

    static final class Recorder extends NvConnection {
        final List<Packet> pads = new ArrayList<>();
        final List<String> mouse = new ArrayList<>();

        Recorder() {
            super(null, null, 0, null, null, null, null);
        }

        @Override
        public void sendControllerInput(short controllerNumber, short activeGamepadMask, int buttonFlags,
                                        byte leftTrigger, byte rightTrigger, short leftStickX, short leftStickY,
                                        short rightStickX, short rightStickY) {
            pads.add(new Packet(controllerNumber, activeGamepadMask, buttonFlags));
        }

        @Override
        public void sendMouseButtonDown(byte mouseButton) {
            mouse.add("down " + mouseButton);
        }

        @Override
        public void sendMouseButtonUp(byte mouseButton) {
            mouse.add("up " + mouseButton);
        }

        @Override
        public void sendMouseScroll(byte scrollClicks) {
        }

        @Override
        public void sendMouseHScroll(byte scrollClicks) {
        }

        Packet last() {
            return pads.get(pads.size() - 1);
        }
    }

    static final class Handler extends ControllerHandler {
        final List<Runnable> steps = new ArrayList<>();
        final List<Long> delays = new ArrayList<>();

        Handler(NvConnection conn, PreferenceConfiguration prefConfig) {
            super(conn, prefConfig);
        }

        @Override
        void later(Runnable step, long ms) {
            steps.add(step);
            delays.add(ms);
        }

        void runNext(long ms) {
            assertEquals("delay of the next step", ms, (long) delays.remove(0));
            steps.remove(0).run();
        }
    }

    private static PreferenceConfiguration prefs(boolean multiController, boolean onscreen) {
        PreferenceConfiguration p = new PreferenceConfiguration();
        p.multiController = multiController;
        p.onscreenController = onscreen;
        return p;
    }

    private static void mouseMode(ControllerHandler h) throws Exception {
        java.lang.reflect.Field f = ControllerHandler.class.getDeclaredField("defaultContext");
        f.setAccessible(true);
        ((PadFuse.Pad) f.get(h)).mouseEmulationActive = true;
    }

    private static void press(ControllerHandler h, int buttons) {
        h.reportOscState(buttons, (short) 0, (short) 0, (short) 0, (short) 0, (byte) 0, (byte) 0);
    }

    @Test
    public void guideReachesThePcInMouseModeAndTheMouseButtonsDoNot() throws Exception {
        Recorder conn = new Recorder();
        ControllerHandler h = new ControllerHandler(conn, prefs(false, true));
        mouseMode(h);

        press(h, ControllerPacket.SPECIAL_BUTTON_FLAG | ControllerPacket.A_FLAG);
        assertEquals(1, conn.pads.size());
        assertEquals(ControllerPacket.SPECIAL_BUTTON_FLAG, conn.last().buttons);
        assertEquals(List.of("down 1"), conn.mouse);

        press(h, ControllerPacket.A_FLAG);
        assertEquals("Guide comes up", 0, conn.last().buttons);

        press(h, 0);
        assertEquals(0, conn.last().buttons);
        assertEquals(List.of("down 1", "up 1"), conn.mouse);
    }

    @Test
    public void outsideMouseModeEveryButtonGoesOut() {
        Recorder conn = new Recorder();
        ControllerHandler h = new ControllerHandler(conn, prefs(false, true));
        press(h, ControllerPacket.SPECIAL_BUTTON_FLAG | ControllerPacket.A_FLAG);
        assertEquals(ControllerPacket.SPECIAL_BUTTON_FLAG | ControllerPacket.A_FLAG, conn.last().buttons);
        assertTrue(conn.mouse.isEmpty());
    }

    @Test
    public void theMenuRowPressesGuideAtOnceWhenThePadHasSent() throws Exception {
        Recorder conn = new Recorder();
        Handler h = new Handler(conn, prefs(false, true));
        mouseMode(h);
        press(h, 0);
        h.pressGuide();
        assertEquals(2, conn.pads.size());
        assertEquals(0, conn.last().number);
        assertEquals(1, conn.last().mask);
        assertEquals(ControllerPacket.SPECIAL_BUTTON_FLAG, conn.last().buttons);

        h.runNext(PadCombos.GUIDE_PRESS_MS);
        assertEquals("released", 0, conn.last().buttons);
        assertEquals(1, conn.last().mask);
        assertTrue(h.steps.isEmpty());
    }

    @Test
    public void aCaptureDuringThePressStillLetsGoOfGuide() {
        Recorder conn = new Recorder();
        Handler h = new Handler(conn, prefs(false, true));
        press(h, 0);
        h.pressGuide();
        assertEquals(ControllerPacket.SPECIAL_BUTTON_FLAG, conn.last().buttons);

        h.setCaptured(true);
        h.runNext(PadCombos.GUIDE_PRESS_MS);
        assertEquals("released while captured: nothing else would let go of it", 0, conn.last().buttons);
        assertTrue(h.steps.isEmpty());
    }

    @Test
    public void whileCapturedTheMenuRowSendsNothing() {
        Recorder conn = new Recorder();
        Handler h = new Handler(conn, prefs(false, true));
        press(h, 0);
        h.setCaptured(true);
        int sent = conn.pads.size();
        h.pressGuide();
        assertEquals(sent, conn.pads.size());
        assertTrue(h.steps.isEmpty());
    }

    @Test
    public void aCaptureDuringTheWaitDropsThePress() {
        Recorder conn = new Recorder();
        Handler h = new Handler(conn, prefs(true, false));
        h.pressGuide();
        assertEquals(1, conn.pads.size());
        h.setCaptured(true);
        h.runNext(PadCombos.PAD_READY_MS);
        assertEquals("no Guide goes out while captured", 1, conn.pads.size());
        assertTrue("and no release is waiting", h.steps.isEmpty());
    }

    private static void makesThePadFirst(PreferenceConfiguration prefs) {
        Recorder conn = new Recorder();
        Handler h = new Handler(conn, prefs);
        h.pressGuide();
        assertEquals("only the packet that makes the pad", 1, conn.pads.size());
        assertEquals(0, conn.last().number);
        assertEquals(1, conn.last().mask);
        assertEquals("no Guide in the packet that makes the pad", 0, conn.last().buttons);

        h.runNext(PadCombos.PAD_READY_MS);
        assertEquals(2, conn.pads.size());
        assertEquals(ControllerPacket.SPECIAL_BUTTON_FLAG, conn.last().buttons);
        h.runNext(PadCombos.GUIDE_PRESS_MS);
        assertEquals("released", 0, conn.last().buttons);
        assertTrue(h.steps.isEmpty());
    }

    @Test
    public void withMultiControllerOffAndNoPadTheMenuRowMakesThePadFirst() {
        makesThePadFirst(prefs(false, false));
    }

    @Test
    public void withAnUnusedOnScreenPadTheMenuRowMakesThePadFirst() {
        makesThePadFirst(prefs(true, true));
    }

    @Test
    public void withNoPadTheMenuRowMakesThePadBeforeItPresses() {
        Recorder conn = new Recorder();
        Handler h = new Handler(conn, prefs(true, false));
        h.pressGuide();
        assertEquals("only the packet that makes the pad", 1, conn.pads.size());
        assertEquals(0, conn.last().number);
        assertEquals("pad 0 in the mask, or the PC drops it", 1, conn.last().mask);
        assertEquals("no Guide in the packet that makes the pad", 0, conn.last().buttons);

        h.runNext(PadCombos.PAD_READY_MS);
        assertEquals(2, conn.pads.size());
        assertEquals(1, conn.last().mask);
        assertEquals(ControllerPacket.SPECIAL_BUTTON_FLAG, conn.last().buttons);
        h.runNext(PadCombos.GUIDE_PRESS_MS);
        assertEquals("released", 0, conn.last().buttons);
        assertEquals(1, conn.last().mask);

        h.pressGuide();
        assertEquals(4, conn.pads.size());
        assertEquals(ControllerPacket.SPECIAL_BUTTON_FLAG, conn.last().buttons);
    }
}

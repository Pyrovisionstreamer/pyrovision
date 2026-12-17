package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.Random;

public class PadFuseTest {
    static PadFuse.Pad pad(int number, int buttons, int lt, int rt, int lx, int ly, int rx, int ry) {
        PadFuse.Pad p = new PadFuse.Pad();
        p.assignedControllerNumber = true;
        p.controllerNumber = (short) number;
        p.inputMap = buttons;
        p.leftTrigger = (byte) lt;
        p.rightTrigger = (byte) rt;
        p.leftStickX = (short) lx;
        p.leftStickY = (short) ly;
        p.rightStickX = (short) rx;
        p.rightStickY = (short) ry;
        return p;
    }

    private static void check(PadFuse f, int buttons, int lt, int rt, int lx, int ly, int rx, int ry) {
        assertEquals("buttons", buttons, f.inputMap);
        assertEquals("lt", (byte) lt, f.leftTrigger);
        assertEquals("rt", (byte) rt, f.rightTrigger);
        assertEquals("lx", (short) lx, f.leftStickX);
        assertEquals("ly", (short) ly, f.leftStickY);
        assertEquals("rx", (short) rx, f.rightStickX);
        assertEquals("ry", (short) ry, f.rightStickY);
    }

    @Test
    public void onePadGoesOutAsItIs() {
        PadFuse f = new PadFuse((short) 1, false);
        f.add(pad(1, 0x221000, 0xFF, 0x80, 32766, -32766, -32768, 1));
        f.addDefault(pad(0, 0x2000, 9, 9, 9, 9, 9, 9));
        check(f, 0x221000, 0xFF, 0x80, 32766, -32766, -32768, 1);
    }

    @Test
    public void onlyThisNumberOnceAssignedAndInTheSameMouseMode() {
        PadFuse f = new PadFuse((short) 0, false);
        f.add(pad(1, 0x1000, 1, 1, 1, 1, 1, 1));
        PadFuse.Pad unassigned = pad(0, 0x2000, 2, 2, 2, 2, 2, 2);
        unassigned.assignedControllerNumber = false;
        f.add(unassigned);
        PadFuse.Pad mouse = pad(0, 0x4000, 4, 4, 4, 4, 4, 4);
        mouse.mouseEmulationActive = true;
        f.add(mouse);
        check(f, 0, 0, 0, 0, 0, 0, 0);

        f = new PadFuse((short) 0, true);
        f.add(mouse);
        check(f, 0x4000, 4, 4, 4, 4, 4, 4);

        PadFuse.Pad osc = pad(0, 0x8000, 8, 8, 8, 8, 8, 8);
        osc.assignedControllerNumber = false;
        f = new PadFuse((short) 0, true);
        f.addDefault(osc);
        check(f, 0x8000, 8, 8, 8, 8, 8, 8);
    }

    @Test
    public void aPadThatIsKeyboardAndMouseIsInNoPacket() {
        PadFuse f = new PadFuse((short) 0, false);
        PadFuse.Pad keys = pad(0, 0x1000, 9, 9, 9, 9, 9, 9);
        keys.keysIn = true;
        f.add(keys);
        f.addDefault(keys);
        f.add(pad(0, 0x2000, 1, 2, 3, 4, 5, 6));
        check(f, 0x2000, 1, 2, 3, 4, 5, 6);
    }

    @Test
    public void twoDevicesOfOnePadMakeOnePacket() {
        PadFuse f = new PadFuse((short) 0, false);
        f.add(pad(0, 0x1010, 0x40, 0, 0, 0x7FFE, 0, 0));
        f.add(pad(0, 0x100000, 0, 0, 0, 0, 0, 0));
        check(f, 0x101010, 0x40, 0, 0, 0x7FFE, 0, 0);
    }

    @Test
    public void twoPadsOnOneNumberKeepUpstreamsArithmetic() {
        PadFuse f = new PadFuse((short) 0, false);
        f.add(pad(0, 1, 0xFF, 0x10, 0x1000, -2, 0x00F0, 0));
        f.add(pad(0, 2, 0x19, 0x21, 0x2001, 0x4000, 0x0F0F, 5));
        check(f, 3, 0xFF | 0x19, 0x31, 0x3001, 0xFFFE | 0x4000, 0x0FFF, 5);
    }

    private static Object[] old(short controllerNumber, boolean mouseEmulationActive, List<PadFuse.Pad> devices,
                                PadFuse.Pad defaultContext) {
        int inputMap = 0;
        byte leftTrigger = 0;
        byte rightTrigger = 0;
        short leftStickX = 0;
        short leftStickY = 0;
        short rightStickX = 0;
        short rightStickY = 0;
        for (PadFuse.Pad context : devices) {
            if (context.assignedControllerNumber &&
                    context.controllerNumber == controllerNumber &&
                    context.mouseEmulationActive == mouseEmulationActive) {
                inputMap |= context.inputMap;
                leftTrigger |= max(leftTrigger, context.leftTrigger);
                rightTrigger |= max(rightTrigger, context.rightTrigger);
                leftStickX |= max(leftStickX, context.leftStickX);
                leftStickY |= max(leftStickY, context.leftStickY);
                rightStickX |= max(rightStickX, context.rightStickX);
                rightStickY |= max(rightStickY, context.rightStickY);
            }
        }
        if (defaultContext.controllerNumber == controllerNumber) {
            inputMap |= defaultContext.inputMap;
            leftTrigger |= max(leftTrigger, defaultContext.leftTrigger);
            rightTrigger |= max(rightTrigger, defaultContext.rightTrigger);
            leftStickX |= max(leftStickX, defaultContext.leftStickX);
            leftStickY |= max(leftStickY, defaultContext.leftStickY);
            rightStickX |= max(rightStickX, defaultContext.rightStickX);
            rightStickY |= max(rightStickY, defaultContext.rightStickY);
        }
        return new Object[]{inputMap, leftTrigger, rightTrigger, leftStickX, leftStickY, rightStickX, rightStickY};
    }

    private static byte max(byte a, byte b) {
        int absA = Math.abs(a);
        int absB = Math.abs(b);
        if (absA > absB) {
            return a;
        }
        else {
            return b;
        }
    }

    private static short max(short a, short b) {
        int absA = Math.abs(a);
        int absB = Math.abs(b);
        if (absA > absB) {
            return a;
        }
        else {
            return b;
        }
    }

    @Test
    public void sameAsTheOldLoopForRandomPads() {
        Random r = new Random(20261124);
        for (int n = 0; n < 5000; n++) {
            List<PadFuse.Pad> devices = new ArrayList<>();
            for (int i = r.nextInt(4); i > 0; i--) devices.add(random(r));
            PadFuse.Pad def = random(r);
            def.controllerNumber = 0;
            short number = (short) r.nextInt(2);
            boolean mouse = r.nextBoolean();
            PadFuse f = new PadFuse(number, mouse);
            for (PadFuse.Pad p : devices) f.add(p);
            f.addDefault(def);
            Object[] o = old(number, mouse, devices, def);
            check(f, (Integer) o[0], (Byte) o[1], (Byte) o[2], (Short) o[3], (Short) o[4], (Short) o[5], (Short) o[6]);
        }
    }

    @Test
    public void aPauseIsForOnePad() {
        PadFuse.Pad a = pad(0, 0, 0, 0, 0, 0, 0, 0), b = pad(0, 0, 0, 0, 0, 0, 0, 0),
                second = pad(1, 0, 0, 0, 0, 0, 0, 0), fresh = pad(0, 0, 0, 0, 0, 0, 0, 0),
                def = pad(0, 0, 0, 0, 0, 0, 0, 0);
        fresh.assignedControllerNumber = false;
        assertTrue(PadFuse.samePad(a, a, false, def));
        assertTrue("itself, before it has a number", PadFuse.samePad(fresh, fresh, false, null));
        assertFalse("two pads, one number", PadFuse.samePad(a, b, false, def));
        assertTrue("its touchpad", PadFuse.samePad(a, b, true, def));
        assertFalse("another's touchpad", PadFuse.samePad(a, second, true, def));
        assertTrue(PadFuse.samePad(def, a, false, def));
        assertTrue(PadFuse.samePad(a, def, false, def));
        assertFalse("another player's", PadFuse.samePad(def, second, false, def));
        assertFalse("another player's", PadFuse.samePad(second, def, false, def));
        assertFalse("no number yet", PadFuse.samePad(def, fresh, false, def));
        assertFalse(PadFuse.samePad(a, def, false, null));
        assertFalse(PadFuse.samePad(def, a, false, null));
    }

    private static PadFuse.Pad random(Random r) {
        PadFuse.Pad p = pad(r.nextInt(2), r.nextInt(0x400000), r.nextInt(256), r.nextInt(256),
                r.nextInt(65536), r.nextInt(65536), r.nextInt(65536), r.nextInt(65536));
        p.assignedControllerNumber = r.nextInt(4) != 0;
        p.mouseEmulationActive = r.nextBoolean();
        return p;
    }

    @Test
    public void mouseModeSendsOnlyGuide() {
        assertEquals(0x0400, PadFuse.mouseModeButtons(0x0400));
        assertEquals(0x0400, PadFuse.mouseModeButtons(0xFFFFFF));
        assertEquals(0, PadFuse.mouseModeButtons(0x1000 | 0x2000 | 0x0001 | 0x0010 | 0x0020));
        assertEquals(0, PadFuse.mouseModeButtons(0));
    }
}

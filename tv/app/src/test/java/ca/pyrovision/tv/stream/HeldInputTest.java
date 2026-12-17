package ca.pyrovision.tv.stream;

import org.junit.Test;

import java.util.Map;

import ca.pyrovision.tv.core.nvstream.input.MouseButtonPacket;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

public class HeldInputTest {
    @Test
    public void releasesOnlyTheKeysStillDown() {
        HeldInput h = new HeldInput();
        h.keyDown((short) 0x57, (byte) 0);
        h.keyDown((short) 0xA0, (byte) 0);
        h.keyDown((short) 0x41, (byte) 0x01);
        h.keyUp((short) 0xA0);
        Map<Short, Byte> held = h.takeKeys();
        assertEquals(2, held.size());
        assertEquals(Byte.valueOf((byte) 0), held.get((short) 0x57));
        assertEquals(Byte.valueOf((byte) 0x01), held.get((short) 0x41));
        assertTrue("taken once", h.takeKeys().isEmpty());
    }

    @Test
    public void mouseButtonsFromTheAndroidState() {
        assertArrayEquals(new byte[0], HeldInput.mouseButtons(0));
        assertArrayEquals(new byte[]{MouseButtonPacket.BUTTON_LEFT}, HeldInput.mouseButtons(HeldInput.PRIMARY));
        assertArrayEquals(new byte[]{MouseButtonPacket.BUTTON_LEFT, MouseButtonPacket.BUTTON_RIGHT,
                        MouseButtonPacket.BUTTON_MIDDLE, MouseButtonPacket.BUTTON_X1, MouseButtonPacket.BUTTON_X2},
                HeldInput.mouseButtons(31));
    }
}

package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class RumbleDropTest {
    @Test
    public void oncePerPad() {
        RumbleDrop d = new RumbleDrop();
        assertTrue(d.firstForPad(7));
        assertFalse(d.firstForPad(7));
        assertFalse(d.firstForPad(7));
        assertTrue(d.firstForPad(8));
        assertFalse(d.firstForPad(8));
    }

    @Test
    public void aNewStreamStartsAfresh() {
        assertTrue(new RumbleDrop().firstForPad(7));
    }

    @Test
    public void droppedOnlyWhenNothingPlayed() {
        assertTrue(RumbleDrop.dropped(true, false, false));
        assertFalse(RumbleDrop.dropped(true, true, false));
        assertFalse(RumbleDrop.dropped(true, false, true));
        assertFalse(RumbleDrop.dropped(false, false, false));
        assertFalse(RumbleDrop.dropped(false, true, false));
    }

    @Test
    public void logLineNamesThePadInHex() {
        assertEquals("Pyrovision: gamepad 0 \"Xbox Wireless Controller\" (045e:02e0): Android reports no "
                        + "vibration motor for this controller; rumble from the PC is dropped",
                RumbleDrop.logLine(0, "Xbox Wireless Controller", 0x045e, 0x02e0));
        assertTrue(RumbleDrop.logLine(1, "x", -1, 0x10000 + 5).contains("(ffff:0005)"));
    }

    @Test
    public void oneNotePerStream() {
        RumbleDrop d = new RumbleDrop();
        assertTrue(d.firstForStream());
        assertFalse(d.firstForStream());
        assertTrue(d.firstForPad(3));
    }
}

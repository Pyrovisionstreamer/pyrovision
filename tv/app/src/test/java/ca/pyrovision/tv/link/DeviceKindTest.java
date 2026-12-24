package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;

import org.junit.Test;

public class DeviceKindTest {
    @Test
    public void aTabletHas600DpOnItsShortSide() {
        assertEquals("phone", DeviceKind.handheld(1440, 3168, 3.5f));
        assertEquals("phone", DeviceKind.handheld(3168, 1440, 3.5f));
        assertEquals("tablet", DeviceKind.handheld(1600, 2560, 2f));
        assertEquals("tablet", DeviceKind.handheld(1920, 1200, 2f));
        assertEquals("phone", DeviceKind.handheld(1199, 1920, 2f));
    }

    @Test
    public void unfoldingChangesIt() {
        assertEquals("phone", DeviceKind.handheld(1080, 2424, 2.625f));
        assertEquals("tablet", DeviceKind.handheld(2076, 2152, 2.4375f));
    }

    @Test
    public void noSizeNoKind() {
        assertNull(DeviceKind.handheld(0, 0, 2f));
        assertNull(DeviceKind.handheld(1080, 2400, 0f));
        assertNull(DeviceKind.handheld(1080, 2400, Float.NaN));
    }
}

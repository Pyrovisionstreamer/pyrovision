package ca.pyrovision.tv.stream;

import org.junit.Test;

public class PadCombosTest {
    @Test
    public void theMenuGuideGoesOutWithItsPadInTheMask() {
        org.junit.Assert.assertEquals(1, PadCombos.withPad(0, PadCombos.firstPad(0)));
        org.junit.Assert.assertEquals(0b0110, PadCombos.withPad(0b0110, PadCombos.firstPad(0b0110)));
        org.junit.Assert.assertEquals(0b1001, PadCombos.withPad(0b1000, (short) 0));
        org.junit.Assert.assertEquals((short) 0x8001, PadCombos.withPad(1, (short) 15));
    }

    @Test
    public void hasPadReadsThePadsBit() {
        org.junit.Assert.assertFalse(PadCombos.hasPad(0, (short) 0));
        org.junit.Assert.assertTrue(PadCombos.hasPad(1, (short) 0));
        org.junit.Assert.assertFalse(PadCombos.hasPad(0b0110, (short) 0));
        org.junit.Assert.assertTrue(PadCombos.hasPad((short) 0x8000, (short) 15));
    }

    @Test
    public void firstPadIsTheLowestSlot() {
        org.junit.Assert.assertEquals(0, PadCombos.firstPad(0));
        org.junit.Assert.assertEquals(0, PadCombos.firstPad(1));
        org.junit.Assert.assertEquals(1, PadCombos.firstPad(0b0110));
        org.junit.Assert.assertEquals(3, PadCombos.firstPad(0b1000));
        org.junit.Assert.assertEquals(15, PadCombos.firstPad((short) 0x8000));
    }
}

package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class PadDriverNoticeTest {
    @Test
    public void onlyAZeroSaysThePcHasNoPadDriver() {
        assertTrue(PadDriverNotice.pcHasNone("0"));
        assertTrue(PadDriverNotice.pcHasNone(" 0\n"));
        assertFalse(PadDriverNotice.pcHasNone("1"));
        assertFalse(PadDriverNotice.pcHasNone(null));
        assertFalse(PadDriverNotice.pcHasNone(""));
        assertFalse(PadDriverNotice.pcHasNone("false"));
    }

    @Test
    public void thePersonIsToldOncePerStream() {
        PadDriverNotice notice = new PadDriverNotice();
        assertTrue(notice.padUsed(true));
        assertFalse(notice.padUsed(true));
        assertFalse(notice.pcKnown(true));
    }

    @Test
    public void aPadUsedBeforeTheServerinfoWasReadIsToldWhenTheStreamStarts() {
        PadDriverNotice notice = new PadDriverNotice();
        assertFalse(notice.padUsed(false));
        assertTrue(notice.pcKnown(true));
        assertFalse(notice.padUsed(true));
    }

    @Test
    public void noPadUsedNoNote() {
        PadDriverNotice notice = new PadDriverNotice();
        assertFalse(notice.pcKnown(true));
        assertTrue(notice.padUsed(true));
    }

    @Test
    public void aPcWithAPadDriverIsNeverNoted() {
        PadDriverNotice notice = new PadDriverNotice();
        assertFalse(notice.padUsed(false));
        assertFalse(notice.pcKnown(false));
        assertFalse(notice.padUsed(false));
    }
}

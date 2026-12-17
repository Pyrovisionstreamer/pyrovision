package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

import org.junit.Test;

public class DecoderNudgeTest {
    @Test
    public void mstarDecodersHoldAFrame() {
        assertTrue(DecoderNudge.holdsFrame("OMX.MS.HEVC.Decoder"));
        assertTrue(DecoderNudge.holdsFrame("OMX.MS.AVC.Decoder"));
        assertFalse(DecoderNudge.holdsFrame("OMX.MTK.VIDEO.DECODER.HEVC"));
        assertFalse(DecoderNudge.holdsFrame("c2.amlogic.hevc.decoder"));
        assertFalse(DecoderNudge.holdsFrame("omx.ms.hevc.decoder"));
        assertFalse(DecoderNudge.holdsFrame(null));
    }

    @Test
    public void askedAutomaticallyForHoldingDecoders() {
        assertEquals(DecoderNudge.AUTO_HOLDING_DECODERS, DecoderNudge.wanted(null, "OMX.MS.HEVC.Decoder"));
        assertFalse(DecoderNudge.wanted(null, "OMX.amlogic.hevc.decoder.awesome2"));
        assertFalse(DecoderNudge.wanted(null, null));
        assertEquals(DecoderNudge.AUTO_HOLDING_DECODERS, DecoderNudge.wanted("  \n", "OMX.MS.HEVC.Decoder"));
    }

    @Test
    public void theFileDecides() {
        assertTrue(DecoderNudge.wanted("nudge", "c2.amlogic.hevc.decoder"));
        assertTrue(DecoderNudge.wanted(" NUDGE\n", null));
        assertFalse(DecoderNudge.wanted("no-nudge", "OMX.MS.HEVC.Decoder"));
        assertFalse(DecoderNudge.wanted("push-dup", "OMX.MS.HEVC.Decoder"));
        assertFalse(DecoderNudge.wanted("push-dup-fr120", "OMX.MS.HEVC.Decoder"));
        assertFalse(DecoderNudge.wanted("push-empty", "OMX.MS.HEVC.Decoder"));
        assertFalse(DecoderNudge.wanted("aud", "OMX.MS.HEVC.Decoder"));
        assertEquals(DecoderNudge.AUTO_HOLDING_DECODERS, DecoderNudge.wanted("none", "OMX.MS.HEVC.Decoder"));
        assertEquals(DecoderNudge.AUTO_HOLDING_DECODERS, DecoderNudge.wanted("whatever", "OMX.MS.HEVC.Decoder"));
        assertFalse(DecoderNudge.wanted("none", "c2.android.hevc.decoder"));
    }

    @Test
    public void readFromTheDecoderTailFile() throws Exception {
        File dir = Files.createTempDirectory("nudge").toFile();
        try {
            assertEquals(DecoderNudge.AUTO_HOLDING_DECODERS,
                    DecoderNudge.wanted(DecoderTail.readMode(dir), "OMX.MS.HEVC.Decoder"));
            Files.write(new File(dir, DecoderTail.FILE).toPath(), "nudge\n".getBytes(StandardCharsets.US_ASCII));
            assertTrue(DecoderNudge.wanted(DecoderTail.readMode(dir), "c2.android.hevc.decoder"));
            assertEquals(null, DecoderTail.forMode("nudge", true));
            assertEquals(null, DecoderTail.pushFor("nudge", true));
            assertFalse(DecoderTail.pushesDuplicate("nudge"));
        } finally {
            new File(dir, DecoderTail.FILE).delete();
            dir.delete();
        }
    }

    @Test
    public void lossCountsEveryPicture() {
        assertEquals(100f * 10 / 120, DecoderNudge.lossPercent(10, 55 + 10, 55), 1e-4);
        assertEquals(10f, DecoderNudge.lossPercent(6, 60, 0), 1e-4);
        assertEquals(0f, DecoderNudge.lossPercent(0, 0, 0), 0);
    }

    @Test
    public void ptsRingRemembersTheLastNudges() {
        DecoderNudge.PtsRing ring = new DecoderNudge.PtsRing(4);
        assertFalse(ring.contains(0));
        for (long pts = 1000; pts < 1006; pts++) ring.add(pts);
        assertFalse(ring.contains(1000));
        assertFalse(ring.contains(1001));
        assertTrue(ring.contains(1002));
        assertTrue(ring.contains(1005));
        assertFalse(ring.contains(1006));
    }
}

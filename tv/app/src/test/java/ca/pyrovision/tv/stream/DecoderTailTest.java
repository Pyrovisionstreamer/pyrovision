package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

import org.junit.Test;

public class DecoderTailTest {
    @Test
    public void modesPickTheNal() {
        assertArrayEquals(DecoderTail.HEVC_AUD, DecoderTail.forMode("aud", true));
        assertArrayEquals(DecoderTail.H264_AUD, DecoderTail.forMode(" AUD\n", false));
        assertArrayEquals(DecoderTail.HEVC_U48, DecoderTail.forMode("u48", true));
        assertArrayEquals(DecoderTail.H264_U24, DecoderTail.forMode("u48", false));
        assertNull(DecoderTail.forMode("none", true));
        assertNull(DecoderTail.forMode(null, true));
    }

    @Test
    public void pushModesPickASecondBuffer() {
        assertArrayEquals(DecoderTail.HEVC_AUD, DecoderTail.pushFor("push-aud", true));
        assertArrayEquals(DecoderTail.H264_AUD, DecoderTail.pushFor("push-aud", false));
        assertEquals(0, DecoderTail.pushFor("push-empty", true).length);
        assertNull(DecoderTail.pushFor("aud", true));
        assertNull(DecoderTail.forMode("push-aud", true));
        assertNull(DecoderTail.pushFor(null, true));
        assertArrayEquals(DecoderTail.HEVC_RSV10, DecoderTail.pushFor("push-rsv", true));
        assertNull(DecoderTail.pushFor("push-rsv", false));
        assertNull(DecoderTail.pushFor("push-dup", true));
        assertEquals(true, DecoderTail.pushesDuplicate(" push-dup\n"));
        assertEquals(false, DecoderTail.pushesDuplicate("push-aud"));
        assertEquals(true, DecoderTail.pushesDuplicate("push-dup-mid"));
        assertEquals(1, DecoderTail.dupOffsetUs("push-dup", 60));
        assertEquals(8333, DecoderTail.dupOffsetUs("push-dup-mid", 60));
        assertEquals(8333, DecoderTail.dupOffsetUs("push-dup-fr120", 60));
        assertEquals(60, DecoderTail.decoderFrameRate("push-dup-mid", 60));
        assertEquals(120, DecoderTail.decoderFrameRate("push-dup-fr120", 60));
        assertEquals("10", DecoderTail.nalTypes(DecoderTail.HEVC_RSV10, DecoderTail.HEVC_RSV10.length, true));
    }

    @Test
    public void tailsParseAsTheirOwnNalTypes() {
        assertEquals("35", DecoderTail.nalTypes(DecoderTail.HEVC_AUD, DecoderTail.HEVC_AUD.length, true));
        assertEquals("48", DecoderTail.nalTypes(DecoderTail.HEVC_U48, DecoderTail.HEVC_U48.length, true));
        assertEquals("9", DecoderTail.nalTypes(DecoderTail.H264_AUD, DecoderTail.H264_AUD.length, false));
        assertEquals("24", DecoderTail.nalTypes(DecoderTail.H264_U24, DecoderTail.H264_U24.length, false));
    }

    @Test
    public void nalTypesListsEveryStartCode() {
        byte[] au = {0, 0, 0, 1, 0x46, 0x01, 0x50, 0, 0, 1, 0x02, 0x01, 0x11, 0x22};
        assertEquals("35,1", DecoderTail.nalTypes(au, au.length, true));
    }

    @Test
    public void readModeFromTheFile() throws Exception {
        File dir = Files.createTempDirectory("tail").toFile();
        assertNull(DecoderTail.readMode(dir));
        Files.write(new File(dir, DecoderTail.FILE).toPath(), "u48\n".getBytes(StandardCharsets.US_ASCII));
        assertEquals("u48", DecoderTail.readMode(dir));
        assertNull(DecoderTail.readMode(null));
    }
}

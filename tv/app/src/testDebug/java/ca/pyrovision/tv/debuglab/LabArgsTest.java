package ca.pyrovision.tv.debuglab;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class LabArgsTest {
    @Test
    public void aHostStreams() {
        for (String source : new String[] {"Desktop", null}) {
            LabArgs a = LabArgs.parse("pc", source, null);
            assertNull(a.error);
            assertEquals(LabArgs.Mode.STREAM, a.mode);
        }
    }

    @Test
    public void aClipPlays() {
        LabArgs a = LabArgs.parse(null, null, "/sdcard/Download/a.mp4");
        assertNull(a.error);
        assertEquals(LabArgs.Mode.CLIP, a.mode);
    }

    @Test
    public void theErrorNamesTheExtra() {
        refused("clip", null, null, "/data/x");
        refused("clip", null, null, "/sdcard/Download/");
        refused("clip", null, null, "/sdcard/Download/../../data/x");
        refused("clip", "pc", null, "/sdcard/Download/a.mp4");
        refused("source", "pc", "Steam", null);
        refused("host", null, "Desktop", null);
        refused("host", "", null, null);
    }

    private static void refused(String extra, String host, String source, String clip) {
        LabArgs a = LabArgs.parse(host, source, clip);
        assertNull(a.mode);
        assertTrue(a.error, a.error.startsWith(extra + ": "));
    }
}

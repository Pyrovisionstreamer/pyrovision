package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.Arrays;
import java.util.Collections;

import ca.pyrovision.tv.link.LinkModels;

public class StreamModeTest {
    private static final StreamMode SETTINGS = new StreamMode(1920, 1080, 60, 40000);

    private static String label(StreamMode m) {
        return m.resolutionLabel() + " · " + m.bitrateLabel();
    }

    @Test
    public void theLastStreamsModeWinsOverSettings() {
        StreamMode last = new StreamMode(3840, 2160, 60, 40000);
        assertEquals("2160p · 60 fps · 40 Mbps", label(StreamMode.forContinue(null, last, SETTINGS, 0)));
        assertEquals("1080p · 60 fps · 40 Mbps", label(StreamMode.forContinue(null, null, SETTINGS, 0)));
    }

    @Test
    public void aRunningStreamIsNamedAsTheHostReportsIt() {
        LinkModels.StreamSession other = new LinkModels.StreamSession("Phone", "hevc", 2400, 1080, 20000, Double.NaN, false);
        LinkModels.StreamSession mine = new LinkModels.StreamSession("Fire TV", "pyrowave", 3840, 2160, 63500, Double.NaN, true);
        StreamMode live = StreamMode.ofSessions(Arrays.asList(other, mine));
        assertEquals(3840, live.width);
        StreamMode last = new StreamMode(3840, 2160, 120, 40000);
        assertEquals("2160p · 120 fps · 64 Mbps", label(StreamMode.forContinue(live, last, SETTINGS, 0)));
        assertEquals("2160p · 60 fps · 64 Mbps", label(StreamMode.forContinue(live, null, SETTINGS, 0)));
        assertEquals("2160p · 60 fps · 64 Mbps", label(StreamMode.forContinue(live, null, SETTINGS, 20000)));
        assertNull(StreamMode.ofSessions(Collections.singletonList(other)));
        assertNull(StreamMode.ofSessions(null));
    }

    @Test
    public void aFixedBitrateIsWhatTheNextStreamUses() {
        StreamMode last = new StreamMode(3840, 2160, 60, 40000);
        assertEquals("2160p · 60 fps · 25 Mbps", label(StreamMode.forContinue(null, last, SETTINGS, 25000)));
        assertEquals("1080p · 60 fps · 7.5 Mbps", label(StreamMode.forContinue(null, null, SETTINGS, 7500)));
    }

    @Test
    public void keptFormRoundTrips() {
        StreamMode m = new StreamMode(3840, 2160, 60, 40000);
        assertEquals("3840x2160@60/40000", m.encode());
        StreamMode back = StreamMode.parse(m.encode());
        assertEquals(m.encode(), back.encode());
        for (String bad : new String[] {null, "", "1080p60", "x@/", "3840x2160@60", "0x0@60/1", "ax2160@60/1",
                "3840x-2@60/1"}) {
            assertNull(bad, StreamMode.parse(bad));
        }
    }

    @Test
    public void labelsFollowTheVoice() {
        assertEquals("720p · 30 fps", new StreamMode(1280, 720, 30, 0).resolutionLabel());
        assertEquals("1440p", new StreamMode(2560, 1440, 0, 0).resolutionLabel());
        assertEquals("40 Mbps", StreamMode.mbps(40000));
        assertEquals("150 Mbps", StreamMode.mbps(150000));
        assertEquals("12 Mbps", StreamMode.mbps(12345));
        assertEquals("2.5 Mbps", StreamMode.mbps(2500));
        assertEquals("1 Mbps", StreamMode.mbps(1000));
    }

    @Test
    public void endAppLetsGoOfContinue() {
        assertTrue(StreamLeft.QuitResult.ENDED.clearsContinue());
        assertTrue(StreamLeft.QuitResult.GONE.clearsContinue());
        assertFalse(StreamLeft.QuitResult.NOT_OURS.clearsContinue());
        assertFalse(StreamLeft.QuitResult.FAILED.clearsContinue());
    }
}

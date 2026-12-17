package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Locale;

public class FrameSendTest {

    @Test
    public void oneFrameIsItsLastPacketMinusItsFirst() {
        assertEquals(2400, FrameSend.frameUs(1_000_000, 1_002_400));
        assertEquals(0, FrameSend.frameUs(1_000_000, 1_000_000));
        assertEquals(0, FrameSend.frameUs(1_000_500, 1_000_000));
        assertEquals(-1, FrameSend.frameUs(0, 1_000_000));
        assertEquals(-1, FrameSend.frameUs(1_000_000, 0));
    }

    @Test
    public void aWindowAveragesItsFramesZerosIncluded() {
        assertEquals(Float.NaN, FrameSend.averageMs(0, 0), 0);
        assertEquals(3f, FrameSend.averageMs(9000, 3), 1e-6);
        assertEquals(0f, FrameSend.averageMs(0, 60), 0);
    }

    @Test
    public void theNumberIsTheBadgesStyleWithADashUntilKnown() {
        assertEquals("–", FrameSend.number(Float.NaN));
        assertEquals("0.0", FrameSend.number(0f));
        assertEquals("2.4", FrameSend.number(2.43f));
        assertEquals("14", FrameSend.number(14.2f));
    }

    @Test
    public void theStatsDetailsRowReadsFrameSendWithItsUnit() throws Exception {
        String xml = read("res/values/pyro_strings.xml");
        String tag = "<string name=\"pyro_badge_frame_send\">";
        int at = xml.indexOf(tag);
        assertTrue("pyro_badge_frame_send missing", at >= 0);
        String template = xml.substring(at + tag.length(), xml.indexOf("</string>", at));
        assertEquals("Frame send %1$s ms", template);
        assertEquals("Frame send 2.4 ms", String.format(Locale.ROOT, template, FrameSend.number(2.43f)));
        assertEquals("Frame send – ms", String.format(Locale.ROOT, template, FrameSend.number(Float.NaN)));
    }

    @Test
    public void theBadgeAndTheTunerTotalIgnoreFrameSend() {
        PerfStats without = new PerfStats(3, 1, 4.5f, 5f, 0f, 60f, 60f, 1920, 1080, "d", 2,
                Float.NaN, 0f, 0f, Float.NaN);
        PerfStats with = new PerfStats(3, 1, 4.5f, 5f, 0f, 60f, 60f, 1920, 1080, "d", 2,
                Float.NaN, 0f, 0f, Float.NaN, 7.5f);
        assertEquals(Float.NaN, without.frameSendMs, 0);
        assertEquals(7.5f, with.frameSendMs, 0);
        assertEquals(without.rttMs, with.rttMs);
        assertEquals(without.decodeMs, with.decodeMs, 0);
        assertEquals(without.hostFrameMs, with.hostFrameMs, 0);
        assertEquals(PerfStats.total(5, without.rttMs, without.decodeMs),
                PerfStats.total(5, with.rttMs, with.decodeMs), 0);
        assertEquals(12.5, PerfStats.total(5, with.rttMs, with.decodeMs), 1e-6);
        assertEquals(PerfStats.tunerTotal(5, without.rttMs, without.decodeMs),
                PerfStats.tunerTotal(5, with.rttMs, with.decodeMs), 0);
        assertEquals(12.5, PerfStats.tunerTotal(5, with.rttMs, with.decodeMs), 1e-6);
        assertTrue(Double.isNaN(PerfStats.tunerTotal(Double.NaN, with.rttMs, with.decodeMs)));
    }

    @Test
    public void aSecondCarriesItsOwnFrameSendAndNothingElseChanges() {
        PerfStats.Second plain = PerfStats.Second.of(260, 10, 120, 10, 0, 10, 0, 10, 1f);
        PerfStats.Second send = PerfStats.Second.of(260, 10, 120, 10, 0, 10, 0, 10, 1f, 25_000, 10);
        assertEquals(Float.NaN, plain.frameSendMs, 0);
        assertEquals(2.5f, send.frameSendMs, 1e-6);
        assertEquals(plain.hostMs, send.hostMs, 0);
        assertEquals(plain.decodeMs, send.decodeMs, 0);
        assertEquals(plain.lossPercent, send.lossPercent, 0);
        assertEquals(plain.receivedFps, send.receivedFps, 0);
        assertEquals(Float.NaN, PerfStats.Second.of(0, 0, 0, 0, 0, 0, 0, 0, 1f, 0, 0).frameSendMs, 0);
    }

    private static String read(String path) throws Exception {
        for (String p : new String[]{"src/main", "app/src/main", "tv/app/src/main"}) {
            File f = new File(p, path);
            if (f.isFile()) return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
        }
        throw new AssertionError("not found: " + path);
    }
}

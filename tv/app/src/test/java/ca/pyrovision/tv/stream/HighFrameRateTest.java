package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.Arrays;
import java.util.Collections;

import ca.pyrovision.tv.link.LinkModels;

public class HighFrameRateTest {
    static final DisplayModes.Mode UHD60 = new DisplayModes.Mode(1, 3840, 2160, 60f);
    static final DisplayModes.Mode UHD5994 = new DisplayModes.Mode(2, 3840, 2160, 59.94f);
    static final DisplayModes.Mode FHD60 = new DisplayModes.Mode(3, 1920, 1080, 60f);
    static final DisplayModes.Mode FHD120 = new DisplayModes.Mode(4, 1920, 1080, 120f);
    static final DisplayModes.Mode FHD11988 = new DisplayModes.Mode(5, 1920, 1080, 119.88f);
    static final DisplayModes.Mode UHD120 = new DisplayModes.Mode(6, 3840, 2160, 120f);
    static final DisplayModes.Mode QHD100 = new DisplayModes.Mode(7, 2560, 1440, 100f);

    static HighFrameRate.Inputs ok() {
        HighFrameRate.Inputs in = new HighFrameRate.Inputs();
        in.enabled = true;
        in.requestedFps = 60;
        in.latencyPacing = true;
        in.streamWidth = 1920;
        in.streamHeight = 1080;
        in.currentWidth = 1920;
        in.currentHeight = 1080;
        in.modes = Arrays.asList(FHD60, FHD120);
        in.decoderCan120 = true;
        in.sourceRefreshHz = 164.96;
        return in;
    }

    @Test
    public void everythingCapableGives120() {
        HighFrameRate.Decision d = HighFrameRate.decide(ok());
        assertEquals(120, d.fps);
        assertTrue(d.reason, d.reason.contains("1920x1080@120.00"));
    }

    @Test
    public void offByDefaultAndExplicitRatesStay() {
        HighFrameRate.Inputs in = ok();
        in.enabled = false;
        assertEquals(60, HighFrameRate.decide(in).fps);
        in = ok();
        in.requestedFps = 30;
        assertEquals(30, HighFrameRate.decide(in).fps);
        in.requestedFps = 90;
        assertEquals(90, HighFrameRate.decide(in).fps);
    }

    @Test
    public void eachMissingLinkKeeps60() {
        HighFrameRate.Inputs in = ok();
        in.latencyPacing = false;
        assertEquals(60, HighFrameRate.decide(in).fps);
        in = ok();
        in.decoderCan120 = false;
        assertEquals(60, HighFrameRate.decide(in).fps);
        in = ok();
        in.sourceRefreshHz = 59.94;
        assertEquals(60, HighFrameRate.decide(in).fps);
        in = ok();
        in.sourceRefreshHz = Double.NaN;
        assertEquals(60, HighFrameRate.decide(in).fps);
        in = ok();
        in.pyrowave = true;
        assertEquals(60, HighFrameRate.decide(in).fps);
        in = ok();
        in.modes = Arrays.asList(FHD60, QHD100);
        assertEquals(60, HighFrameRate.decide(in).fps);
        in.modes = Collections.emptyList();
        assertEquals(60, HighFrameRate.decide(in).fps);
    }

    @Test
    public void ntscRateCountsAndSourceAtTheThreshold() {
        HighFrameRate.Inputs in = ok();
        in.modes = Arrays.asList(FHD60, FHD11988);
        in.sourceRefreshHz = 119.88;
        assertEquals(120, HighFrameRate.decide(in).fps);
        in.sourceRefreshHz = 119.0;
        assertEquals(60, HighFrameRate.decide(in).fps);
    }

    @Test
    public void fireTvOn4kPrefersTheCurrentResolutionElseTheStreams() {
        HighFrameRate.Inputs in = ok();
        in.currentWidth = 3840;
        in.currentHeight = 2160;
        in.modes = Arrays.asList(UHD60, UHD5994, FHD60, FHD120, UHD120);
        assertEquals(UHD120, HighFrameRate.mode120(in));
        in.modes = Arrays.asList(UHD60, UHD5994, FHD60, FHD120);
        assertEquals(FHD120, HighFrameRate.mode120(in));
        assertEquals(120, HighFrameRate.decide(in).fps);
        in.modes = Arrays.asList(UHD60, UHD5994, FHD60);
        assertEquals(60, HighFrameRate.decide(in).fps);
    }

    @Test
    public void sourceRefreshFromTheLink() {
        LinkModels.Display lg = new LinkModels.Display("edid:lg", "Monitor 2", "LG", "DP-2", 2560, 1440, 164.96, true, null);
        LinkModels.Display giga = new LinkModels.Display("edid:giga", "Monitor 1", "G32QC", "DP-1", 2560, 1440, 59.94, false, null);
        LinkModels.Screen screen = new LinkModels.Screen(1920, 1080, 120, Collections.emptyList());
        LinkModels.Sources src = new LinkModels.Sources(Arrays.asList(giga, lg), Collections.emptyList(), screen);
        assertEquals(164.96, HighFrameRate.sourceRefreshHz(src, null), 1e-9);
        assertEquals(59.94, HighFrameRate.sourceRefreshHz(src, giga.ref()), 1e-9);
        assertEquals(120, HighFrameRate.sourceRefreshHz(src, new LinkModels.SourceRef("program", "win:1")), 1e-9);
        assertTrue(Double.isNaN(HighFrameRate.sourceRefreshHz(null, null)));
        assertTrue(Double.isNaN(HighFrameRate.sourceRefreshHz(src, new LinkModels.SourceRef("display", "gone"))));
    }

    static final LinkModels.Display DP1 = new LinkModels.Display("edid:giga", "Monitor 1", "G32QC", "DP-1",
            2560, 1440, 59.94, false, null);
    static final LinkModels.Display DP2 = new LinkModels.Display("edid:lg", "Monitor 2", "LG", "DP-2",
            2560, 1440, 59.94, false, null);

    static LinkModels.Sources v110(boolean active, LinkModels.Screen.Mode mode, String policy,
                                   LinkModels.Display... displays) {
        LinkModels.Screen screen = new LinkModels.Screen(1920, 1080, 120, Collections.emptyList(),
                true, active, mode, policy);
        return new LinkModels.Sources(Arrays.asList(displays), Collections.emptyList(), screen);
    }

    @Test
    public void aStreamOnTheScreenAt240HzGets120() {
        LinkModels.Sources src = v110(true, new LinkModels.Screen.Mode(1920, 1080, 240), "match", DP1, DP2);
        double hz = HighFrameRate.sourceRefreshHz(src, LinkModels.SourceRef.screen(), true, false);
        assertEquals(240, hz, 1e-9);
        assertEquals(240, HighFrameRate.sourceRefreshHz(src, null, true, false), 1e-9);
        HighFrameRate.Inputs in = ok();
        in.sourceRefreshHz = hz;
        HighFrameRate.Decision d = HighFrameRate.decide(in);
        assertEquals(120, d.fps);
        assertTrue(d.reason, d.reason.contains("240.00 Hz"));
        src = v110(true, new LinkModels.Screen.Mode(1920, 1080, 120), "match", DP1);
        assertEquals(120, HighFrameRate.sourceRefreshHz(src, LinkModels.SourceRef.screen(), true, false), 1e-9);
    }

    @Test
    public void beforeAStreamTheScreenFollowsTheAsk() {
        LinkModels.Sources src = v110(false, null, "match", DP1);
        assertEquals(HighFrameRate.SCREEN_FOLLOWS_STREAM_HZ, HighFrameRate.sourceRefreshHz(src, null, false, false), 1e-9);
        HighFrameRate.Inputs in = ok();
        in.sourceRefreshHz = HighFrameRate.sourceRefreshHz(src, null, false, false);
        assertEquals(120, HighFrameRate.decide(in).fps);
        assertEquals(HighFrameRate.SCREEN_FOLLOWS_STREAM_HZ,
                HighFrameRate.sourceRefreshHz(src, new LinkModels.SourceRef("program", "win:1"), true, false), 1e-9);
    }

    @Test
    public void aRealMonitorStillHolds120Back() {
        LinkModels.Display on = new LinkModels.Display("edid:giga", "Monitor 1", "G32QC", "DP-1",
                2560, 1440, 59.94, true, null);
        LinkModels.Sources src = v110(false, null, "match", on);
        assertEquals(59.94, HighFrameRate.sourceRefreshHz(src, null, false, true), 1e-9);
        assertEquals(59.94, HighFrameRate.sourceRefreshHz(v110(false, null, "monitor", on), null, false, false), 1e-9);
        src = v110(false, null, "match", DP1, DP2);
        assertEquals(59.94, HighFrameRate.sourceRefreshHz(src, DP2.ref(), true, false), 1e-9);
        assertEquals(59.94, HighFrameRate.sourceRefreshHz(v110(false, null, "match", on), null, true, false), 1e-9);
        assertEquals(120, HighFrameRate.sourceRefreshHz(v110(false, null, "fixed", DP1),
                new LinkModels.SourceRef("program", "win:1"), true, false), 1e-9);
    }

    @Test
    public void aMonitorTheLaunchSelectsHolds120Back() {
        LinkModels.Sources src = v110(false, null, "match", DP1, DP2);
        LinkModels.SourceRef pending = DP1.ref();
        LinkModels.SourceRef source = HighFrameRate.launchSource(pending, null);
        assertEquals(DP1.ref(), source);
        double hz = HighFrameRate.sourceRefreshHz(src, source, false, true);
        assertEquals(59.94, hz, 1e-9);
        HighFrameRate.Inputs in = ok();
        in.sourceRefreshHz = hz;
        assertEquals(60, HighFrameRate.decide(in).fps);
        assertEquals(DP1.ref(), HighFrameRate.launchSource(pending, LinkModels.SourceRef.screen()));
        assertEquals(LinkModels.SourceRef.screen(), HighFrameRate.launchSource(null, LinkModels.SourceRef.screen()));
        assertNull(HighFrameRate.launchSource(null, null));
        assertEquals(HighFrameRate.SCREEN_FOLLOWS_STREAM_HZ, HighFrameRate.sourceRefreshHz(src,
                HighFrameRate.launchSource(null, null), false, false), 1e-9);
    }

    @Test
    public void aFixedScreenRunsAtItsFixedMode() {
        LinkModels.Sources src = v110(false, new LinkModels.Screen.Mode(1920, 1080, 60), "fixed", DP1);
        assertEquals(60, HighFrameRate.sourceRefreshHz(src, null, false, false), 1e-9);
        assertEquals(60, HighFrameRate.sourceRefreshHz(src, LinkModels.SourceRef.screen(), false, false), 1e-9);
        HighFrameRate.Inputs in = ok();
        in.sourceRefreshHz = HighFrameRate.sourceRefreshHz(src, null, false, false);
        assertEquals(60, HighFrameRate.decide(in).fps);
        src = v110(false, new LinkModels.Screen.Mode(2560, 1440, 120), "fixed", DP1);
        assertEquals(120, HighFrameRate.sourceRefreshHz(src, null, false, false), 1e-9);
        assertEquals(120, HighFrameRate.sourceRefreshHz(v110(false, null, "fixed", DP1), null, false, false), 1e-9);
        LinkModels.Display on = new LinkModels.Display("edid:giga", "Monitor 1", "G32QC", "DP-1",
                2560, 1440, 59.94, true, null);
        src = v110(false, new LinkModels.Screen.Mode(2560, 1440, 120), "fixed", on);
        assertEquals(59.94, HighFrameRate.sourceRefreshHz(src, null, false, true), 1e-9);
    }

    @Test
    public void aV19HostAnswersAsBefore() {
        LinkModels.Display lg = new LinkModels.Display("edid:lg", "Monitor 2", "LG", "DP-2", 2560, 1440, 59.94, true, null);
        LinkModels.Screen screen = new LinkModels.Screen(1920, 1080, 120, Collections.emptyList());
        LinkModels.Sources src = new LinkModels.Sources(Arrays.asList(lg), Collections.emptyList(), screen);
        for (boolean streaming : new boolean[]{false, true}) {
            for (boolean monitor : new boolean[]{false, true}) {
                assertEquals(59.94, HighFrameRate.sourceRefreshHz(src, null, streaming, monitor), 1e-9);
                assertEquals(120, HighFrameRate.sourceRefreshHz(src, new LinkModels.SourceRef("program", "w"),
                        streaming, monitor), 1e-9);
            }
        }
        assertEquals(59.94, HighFrameRate.sourceRefreshHz(src, null), 1e-9);
    }
}

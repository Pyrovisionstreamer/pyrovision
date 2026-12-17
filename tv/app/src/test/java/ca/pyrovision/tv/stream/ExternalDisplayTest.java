package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.Arrays;

import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;
import ca.pyrovision.tv.stream.DisplayModes.Mode;

public class ExternalDisplayTest {
    static final int PRESENTATION = ExternalDisplay.FLAG_PRESENTATION;

    static ExternalDisplay.Info phonePanel() {
        ExternalDisplay.Info d = new ExternalDisplay.Info();
        d.id = 0;
        d.name = "Built-in Screen";
        d.isDefault = true;
        d.type = "INTERNAL";
        d.flags = ExternalDisplay.FLAG_SECURE;
        d.modes.add(new Mode(1, 1440, 3168, 120f));
        d.modes.add(new Mode(2, 1440, 3168, 60f));
        d.current = d.modes.get(0);
        return d;
    }

    static ExternalDisplay.Info fireTvDisplay() {
        ExternalDisplay.Info d = new ExternalDisplay.Info();
        d.id = 0;
        d.name = "Built-in Screen";
        d.isDefault = true;
        d.type = "INTERNAL";
        d.flags = ExternalDisplay.FLAG_SECURE;
        d.modes.add(new Mode(1, 3840, 2160, 60f));
        d.modes.add(new Mode(2, 3840, 2160, 59.94f));
        d.modes.add(new Mode(3, 1920, 1080, 60f));
        d.current = d.modes.get(0);
        return d;
    }

    static ExternalDisplay.Info hdmiTv(int id, Mode... modes) {
        ExternalDisplay.Info d = new ExternalDisplay.Info();
        d.id = id;
        d.name = "HDMI Screen";
        d.type = "EXTERNAL";
        d.flags = PRESENTATION | ExternalDisplay.FLAG_SECURE;
        d.modes.addAll(Arrays.asList(modes));
        d.current = modes.length > 0 ? modes[0] : null;
        return d;
    }

    static final Mode K60 = new Mode(11, 3840, 2160, 60f);
    static final Mode K5994 = new Mode(12, 3840, 2160, 59.94f);
    static final Mode K30 = new Mode(13, 3840, 2160, 30f);
    static final Mode K24 = new Mode(14, 3840, 2160, 24f);
    static final Mode HD60 = new Mode(15, 1920, 1080, 60f);
    static final Mode HD120 = new Mode(16, 1920, 1080, 120f);
    static final Mode HD50 = new Mode(17, 1920, 1080, 50f);
    static final Mode QHD60 = new Mode(18, 2560, 1440, 60f);
    static final Mode WIDE5K = new Mode(19, 5120, 2160, 60f);

    static ExternalDisplay.Inputs phoneWith(ExternalDisplay.Info... extra) {
        ExternalDisplay.Inputs in = new ExternalDisplay.Inputs();
        in.displays.add(phonePanel());
        in.displays.addAll(Arrays.asList(extra));
        return in;
    }

    @Test
    public void aDeviceWithNoExtraDisplayTakesTheOldPath() {
        ExternalDisplay.Decision d = ExternalDisplay.decide(phoneWith());
        assertFalse(d.external);
        assertNull(d.display);
        assertTrue(d.reason, d.reason.contains("no external display"));
    }

    @Test
    public void theFireTvTakesTheOldPath() {
        ExternalDisplay.Inputs in = new ExternalDisplay.Inputs();
        in.television = true;
        in.displays.add(fireTvDisplay());
        assertFalse(ExternalDisplay.decide(in).external);
        in.displays.add(hdmiTv(2, K60));
        ExternalDisplay.Decision d = ExternalDisplay.decide(in);
        assertFalse(d.external);
        assertEquals("a TV device", d.reason);
        in.television = false;
        in.displays.remove(1);
        assertFalse(ExternalDisplay.decide(in).external);
    }

    @Test
    public void aPhoneWithAnHdmiTvPlaysOnTheTv() {
        ExternalDisplay.Decision d = ExternalDisplay.decide(phoneWith(hdmiTv(2, K60, HD60)));
        assertTrue(d.external);
        assertEquals(2, d.display.id);
        assertTrue(d.toString(), d.toString().startsWith("play on the TV: display 2"));
    }

    @Test
    public void theSettingOffMirrorsAsBefore() {
        ExternalDisplay.Inputs in = phoneWith(hdmiTv(2, K60));
        in.settingOn = false;
        ExternalDisplay.Decision d = ExternalDisplay.decide(in);
        assertFalse(d.external);
        assertTrue(d.reason, d.reason.contains("setting off"));
    }

    @Test
    public void theSettingIsOnByDefault() {
        assertTrue(ExternalDisplay.PREF_DEFAULT);
        assertTrue(new ExternalDisplay.Inputs().settingOn);
    }

    @Test
    public void afterAnUnplugTheChainStaysOnThePhone() {
        ExternalDisplay.Inputs in = phoneWith(hdmiTv(2, K60));
        in.lostTvThisSession = true;
        assertFalse(ExternalDisplay.decide(in).external);
    }

    @Test
    public void unusableDisplaysAreSkipped() {
        ExternalDisplay.Info priv = hdmiTv(2, K60);
        priv.flags |= ExternalDisplay.FLAG_PRIVATE;
        ExternalDisplay.Info off = hdmiTv(3, K60);
        off.state = 1;
        ExternalDisplay.Info notPresentation = hdmiTv(4, K60);
        notPresentation.flags = 0;
        ExternalDisplay.Info miracast = hdmiTv(5, HD60);
        miracast.type = "WIFI";
        ExternalDisplay.Info virtual = hdmiTv(6, HD60);
        virtual.type = "VIRTUAL";
        ExternalDisplay.Info unknown = hdmiTv(7, HD60);
        unknown.type = null;
        ExternalDisplay.Info noModes = hdmiTv(8);
        ExternalDisplay.Decision d = ExternalDisplay.decide(
                phoneWith(priv, off, notPresentation, miracast, virtual, unknown, noModes));
        assertFalse(d.reason, d.external);
        for (String s : new String[]{"2 private", "3 not on", "4 not a presentation display", "5 type WIFI",
                "6 type VIRTUAL", "7 type null", "8 no modes"}) {
            assertTrue(d.reason, d.reason.contains(s));
        }
    }

    @Test
    public void emulatorOverlayDisplaysOnlyInDebug() {
        ExternalDisplay.Info overlay = hdmiTv(2, HD60);
        overlay.type = "OVERLAY";
        assertFalse(ExternalDisplay.decide(phoneWith(overlay)).external);
        ExternalDisplay.Inputs in = phoneWith(overlay);
        in.allowOverlay = true;
        assertTrue(ExternalDisplay.decide(in).external);
    }

    @Test
    public void twoTvsPickTheLargest() {
        ExternalDisplay.Decision d = ExternalDisplay.decide(phoneWith(hdmiTv(2, HD60), hdmiTv(3, K60, HD60)));
        assertEquals(3, d.display.id);
    }

    @Test
    public void readsTheTypeFromTheDisplayDescription() {
        String hdmi = "Display id 2: DisplayInfo{\"HDMI Screen\", displayId 2\", displayGroupId 0, FLAG_SECURE, "
                + "FLAG_SUPPORTS_PROTECTED_BUFFERS, FLAG_PRESENTATION, real 3840 x 2160, largest app 3840 x 2160, "
                + "smallest app 3840 x 2160, appVsyncOff 1000000, presDeadline 16666666, mode 11, defaultMode 11, "
                + "modes [{id=11, width=3840, height=2160, fps=60.0}], type EXTERNAL, address {port=1}, state ON}";
        assertEquals("EXTERNAL", ExternalDisplay.typeFromDescription(hdmi));
        assertEquals("WIFI", ExternalDisplay.typeFromDescription("DisplayInfo{\"x\", type WIFI, state ON}"));
        assertEquals("OVERLAY", ExternalDisplay.typeFromDescription("..., type OVERLAY, ..."));
        assertNull(ExternalDisplay.typeFromDescription("no type here"));
        assertNull(ExternalDisplay.typeFromDescription(null));
    }

    @Test
    public void nativeModeAtTheStreamRate() {
        assertSame(K60, ExternalDisplay.chooseMode(Arrays.asList(HD60, K24, K30, K60), 60, true));
        assertSame(K60, ExternalDisplay.chooseMode(Arrays.asList(HD60, K60), 60, true));
    }

    @Test
    public void exactSixtyBeatsNtsc() {
        assertSame(K60, ExternalDisplay.chooseMode(Arrays.asList(K5994, K60), 60, true));
        assertSame(K60, ExternalDisplay.chooseMode(Arrays.asList(K60, K5994), 60, false));
        assertSame(K5994, ExternalDisplay.chooseMode(Arrays.asList(HD50, K5994), 60, true));
    }

    @Test
    public void aFourKThirtyHubLinkRunsSixtyFpsAt1080p60() {
        assertSame(HD60, ExternalDisplay.chooseMode(Arrays.asList(K30, HD60), 60, true));
        assertSame(K30, ExternalDisplay.chooseMode(Arrays.asList(K30, HD60), 30, true));
    }

    @Test
    public void lowestDelayTakes120WhenSmoothPacingTakes60() {
        assertSame(HD120, ExternalDisplay.chooseMode(Arrays.asList(HD60, HD120), 60, true));
        assertSame(HD60, ExternalDisplay.chooseMode(Arrays.asList(HD60, HD120), 60, false));
    }

    @Test
    public void nothingFitsFallsBackToTheLargestFastest() {
        Mode k50 = new Mode(20, 3840, 2160, 50f);
        assertSame(k50, ExternalDisplay.chooseMode(Arrays.asList(HD50, k50), 60, true));
    }

    @Test
    public void modesWiderThan4096AreIgnored() {
        assertSame(K60, ExternalDisplay.chooseMode(Arrays.asList(WIDE5K, K60), 60, true));
        assertNull(ExternalDisplay.chooseMode(Arrays.<Mode>asList(), 60, true));
    }

    @Test
    public void plannerSizeIsTheTvModeNotThePanel() {
        assertArrayEquals(new int[]{3840, 2160}, ExternalDisplay.planningSize(hdmiTv(2, HD60, K60), 60));
        assertArrayEquals(new int[]{1920, 1080}, ExternalDisplay.planningSize(hdmiTv(2, K30, HD60), 60));
        assertArrayEquals(new int[]{3840, 2160}, ExternalDisplay.planningSize(hdmiTv(2, K30, HD60), 30));
        assertArrayEquals(new int[]{0, 0}, ExternalDisplay.planningSize(null, 60));
    }

    @Test
    public void nativeSettingBecomesTheTvSize() {
        assertArrayEquals(new int[]{3840, 2160}, ExternalDisplay.streamSize(3168, 1440, true, K60));
        assertArrayEquals(new int[]{1920, 1080}, ExternalDisplay.streamSize(3168, 1440, true, HD60));
        assertArrayEquals(new int[]{3840, 2160}, ExternalDisplay.streamSize(3168, 1440, true, WIDE5K));
        assertArrayEquals(new int[]{1920, 1080}, ExternalDisplay.streamSize(1920, 1080, false, K60));
        assertArrayEquals(new int[]{3168, 1440}, ExternalDisplay.streamSize(3168, 1440, true, null));
    }

    @Test
    public void sessionPlanningUsesTheTv() {
        PreferenceConfiguration prefs = new PreferenceConfiguration();
        prefs.width = 3168;
        prefs.height = 1440;
        prefs.fps = 60;
        ExternalDisplay.Decision tv = ExternalDisplay.decide(phoneWith(hdmiTv(2, HD60, QHD60, K60)));
        assertArrayEquals(new int[]{3840, 2160}, SessionSettings.tvPlanning(prefs, tv));
        assertEquals(3840, prefs.width);
        assertEquals(2160, prefs.height);

        PreferenceConfiguration standard = new PreferenceConfiguration();
        standard.width = 1920;
        standard.height = 1080;
        standard.fps = 60;
        assertArrayEquals(new int[]{3840, 2160}, SessionSettings.tvPlanning(standard, tv));
        assertEquals(1920, standard.width);
    }

    @Test
    public void sessionPlanningWithoutATvChangesNothing() {
        PreferenceConfiguration prefs = new PreferenceConfiguration();
        prefs.width = 3168;
        prefs.height = 1440;
        prefs.fps = 60;
        assertNull(SessionSettings.tvPlanning(prefs, null));
        assertNull(SessionSettings.tvPlanning(prefs, ExternalDisplay.decide(phoneWith())));
        assertEquals(3168, prefs.width);
        assertEquals(1440, prefs.height);
    }
}

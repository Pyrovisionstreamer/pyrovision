package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;

import org.junit.Test;

import java.util.List;

import ca.pyrovision.tv.BuildConfig;
import ca.pyrovision.tv.settings.Caps;
import ca.pyrovision.tv.settings.Section;
import ca.pyrovision.tv.settings.SettingsCatalog;

public class Ac3GateTest {
    @Test
    public void onlyDebugBuildsWithTheLibrariesHaveAc3Output() {
        boolean libraries = Boolean.parseBoolean(System.getProperty("pyro.ac3Libraries", "true"));
        assertEquals("AC-3 output in a " + BuildConfig.BUILD_TYPE + " build, encoder libraries in the source: " + libraries,
                libraries && "debug".equals(BuildConfig.BUILD_TYPE), BuildConfig.AC3_OUTPUT);
    }

    @Test
    public void withoutTheBuildFlagEverySettingIsPcm() {
        for (String v : new String[]{null, "", "pcm", "auto", "ac3", "junk"}) {
            assertEquals(v, SurroundRoute.Mode.PCM_ONLY, SurroundRoute.modeFor(false, v));
        }
    }

    @Test
    public void withTheBuildFlagTheDefaultIsStillPcm() {
        assertEquals(SurroundRoute.Mode.PCM_ONLY, SurroundRoute.modeFor(true, SurroundRoute.PREF_DEFAULT));
        assertEquals(SurroundRoute.Mode.PCM_ONLY, SurroundRoute.modeFor(true, null));
        assertEquals(SurroundRoute.Mode.PCM_ONLY, SurroundRoute.modeFor(true, "junk"));
        assertEquals(SurroundRoute.Mode.AUTOMATIC, SurroundRoute.modeFor(true, SurroundRoute.PREF_AUTO));
        assertEquals(SurroundRoute.Mode.AC3, SurroundRoute.modeFor(true, SurroundRoute.PREF_AC3));
    }

    @Test
    public void defaultModeNeverPicksAc3EvenOnTheHisenseRoute() {
        SurroundRoute.Route r = new SurroundRoute.Route();
        r.sdk = 30;
        r.deviceType = SurroundRoute.TYPE_HDMI_ARC;
        r.encodings = new int[]{SurroundRoute.ENCODING_AC3};
        r.ac3DirectLegacy = true;
        r.encoderAvailable = true;
        r.hearingConfirmed = true;
        SurroundRoute.Mode release = SurroundRoute.modeFor(false, SurroundRoute.PREF_AC3);
        assertEquals(SurroundRoute.Output.PCM, SurroundRoute.decide(release, 6, r).output);
        SurroundRoute.Mode byDefault = SurroundRoute.modeFor(true, SurroundRoute.PREF_DEFAULT);
        assertEquals(SurroundRoute.Output.PCM, SurroundRoute.decide(byDefault, 6, r).output);
        assertEquals(SurroundRoute.Output.AC3,
                SurroundRoute.decide(SurroundRoute.modeFor(true, SurroundRoute.PREF_AUTO), 6, r).output);
    }

    @Test
    public void settingsRowOnlyWithTheFlagAndDefaultsToPcm() {
        Caps off = Caps.everything();
        assertFalse(off.ac3Output);
        assertNull(SettingsCatalog.find(SettingsCatalog.build(off), SurroundRoute.PREF_KEY));
        Caps on = Caps.fireTv();
        on.ac3Output = true;
        List<Section> s = SettingsCatalog.build(on);
        assertNotNull(SettingsCatalog.find(s, SurroundRoute.PREF_KEY));
        assertEquals(SurroundRoute.PREF_PCM, String.valueOf(SettingsCatalog.find(s, SurroundRoute.PREF_KEY).def));
    }
}

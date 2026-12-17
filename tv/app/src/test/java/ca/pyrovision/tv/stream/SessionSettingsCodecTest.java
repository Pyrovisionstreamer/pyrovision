package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;
import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;
import ca.pyrovision.tv.settings.MapPrefs;
import ca.pyrovision.tv.pyrowave.CodecPlanner;

public class SessionSettingsCodecTest {
    static CodecPlanner.Plan plan(boolean ethernet, boolean av1, boolean hevc) {
        CodecPlanner.Inputs in = new CodecPlanner.Inputs();
        in.capable = true;
        in.ethernet = ethernet;
        in.hostHevc = hevc;
        if (av1) in.preference = CodecPlanner.PREF_AV1;
        return CodecPlanner.plan(in);
    }

    @Test
    public void theFormatSettingFollowsThePlansCodec() {
        assertEquals(PreferenceConfiguration.FormatOption.FORCE_AV1, SessionSettings.formatOption(CodecPlanner.Codec.AV1));
        assertEquals(PreferenceConfiguration.FormatOption.FORCE_HEVC, SessionSettings.formatOption(CodecPlanner.Codec.HEVC));
        assertEquals(PreferenceConfiguration.FormatOption.FORCE_H264, SessionSettings.formatOption(CodecPlanner.Codec.H264));
        assertEquals(CodecPlanner.Codec.HEVC, plan(true, false, true).fallback);
        assertEquals(CodecPlanner.Codec.HEVC, plan(false, false, true).fallback);
        assertEquals(CodecPlanner.Codec.H264, plan(true, false, false).fallback);
        assertEquals(CodecPlanner.Codec.AV1, plan(false, true, true).codec);
    }

    @Test
    public void av1LearnsUnderItsOwnKey() {
        PreferenceConfiguration prefs = new PreferenceConfiguration();
        prefs.videoFormat = PreferenceConfiguration.FormatOption.FORCE_HEVC;
        assertSame(BitrateTuner.Profile.AV1, SessionSettings.profile(prefs, plan(false, true, true)));
        assertSame(BitrateTuner.Profile.HEVC, SessionSettings.profile(prefs, plan(false, false, true)));
        assertSame(BitrateTuner.Profile.H264, SessionSettings.profile(prefs, plan(false, false, false)));
        assertEquals("av1", BitrateTuner.Profile.AV1.codec);
        assertNotEquals(BitrateTuner.Profile.HEVC.codec, BitrateTuner.Profile.AV1.codec);
        assertEquals(BitrateTuner.Profile.PYROWAVE, SessionSettings.profile(prefs, plan(true, false, true)));
    }

    @Test
    public void anAv1PlanKeepsHevcAsTheHandshakeFallback() {
        PreferenceConfiguration prefs = new PreferenceConfiguration();
        SessionSettings.applyFormat(prefs, plan(true, false, true), true, null);
        assertEquals(PreferenceConfiguration.FormatOption.FORCE_HEVC, prefs.videoFormat);
        assertFalse(prefs.pyroHevcFallback);
        PreferenceConfiguration chosen = new PreferenceConfiguration();
        chosen.videoFormat = PreferenceConfiguration.FormatOption.FORCE_AV1;
        SessionSettings.applyFormat(chosen, plan(false, true, true), false, null);
        assertTrue(chosen.pyroHevcFallback);
        SessionSettings.applyFormat(prefs, plan(false, false, true), true, null);
        assertEquals(PreferenceConfiguration.FormatOption.FORCE_HEVC, prefs.videoFormat);
        assertFalse(prefs.pyroHevcFallback);
        SessionSettings.applyFormat(prefs, plan(false, false, false), true, null);
        assertEquals(PreferenceConfiguration.FormatOption.FORCE_H264, prefs.videoFormat);
        assertFalse(prefs.pyroHevcFallback);
        SessionSettings.applyFormat(prefs, plan(false, false, true), false, CodecPlanner.PREF_HEVC);
        assertEquals(PreferenceConfiguration.FormatOption.FORCE_HEVC, prefs.videoFormat);
    }

    @Test
    public void theTunerLearnsUnderTheNegotiatedCodec() {
        assertEquals("av1", SessionSettings.codecKey(MoonBridge.VIDEO_FORMAT_AV1_MAIN8));
        assertEquals("av1", SessionSettings.codecKey(MoonBridge.VIDEO_FORMAT_AV1_MAIN10));
        assertEquals("hevc", SessionSettings.codecKey(MoonBridge.VIDEO_FORMAT_H265));
        assertEquals("h264", SessionSettings.codecKey(MoonBridge.VIDEO_FORMAT_H264));
        assertNull(SessionSettings.codecKey(MoonBridge.VIDEO_FORMAT_PYROWAVE));
        assertNull(SessionSettings.codecKey(0));
        MapPrefs p = new MapPrefs();
        TunerMemory memory = new TunerMemory(p);
        BitrateTuner t = new BitrateTuner(BitrateTuner.Profile.AV1, 40000, 0, 0, 60000, true, 0);
        memory.save("wifi@x", t, "hevc");
        assertTrue(p.map.containsKey(TunerMemory.key("wifi@x", "hevc")));
        assertFalse(p.map.containsKey(TunerMemory.key("wifi@x", "av1")));
        memory.save("wifi@y", t, null);
        assertTrue(p.map.containsKey(TunerMemory.key("wifi@y", "av1")));
    }

    @Test
    public void av1SharesHevcsCapsAndFloor() {
        assertEquals(SessionSettings.MAX_ASK_KBPS, SessionSettings.maxAskKbps(false, 0));
        assertEquals(BitrateTuner.Profile.HEVC.floorKbps, BitrateTuner.Profile.AV1.floorKbps);
        assertEquals(BitrateTuner.Profile.HEVC.downFactor, BitrateTuner.Profile.AV1.downFactor, 0);
    }
}

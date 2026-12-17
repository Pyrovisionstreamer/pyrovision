package ca.pyrovision.tv.pyrowave;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;

public class CodecOrderTest {
    static final CodecPlanner.Codec AV1 = CodecPlanner.Codec.AV1;
    static final CodecPlanner.Codec HEVC = CodecPlanner.Codec.HEVC;
    static final CodecPlanner.Codec H264 = CodecPlanner.Codec.H264;

    static final long SCM_H264 = 0x1, SCM_HEVC = 0x100, SCM_HEVC_MAIN10 = 0x200,
            SCM_AV1_MAIN8 = 0x10000, SCM_AV1_MAIN10 = 0x20000;
    static final long RDNA4 = SCM_H264 | SCM_HEVC | SCM_HEVC_MAIN10 | SCM_AV1_MAIN8 | SCM_AV1_MAIN10
            | MoonBridge.SCM_PYROWAVE;
    static final long AMPERE = SCM_H264 | SCM_HEVC | SCM_HEVC_MAIN10 | MoonBridge.SCM_PYROWAVE;

    static final int ALL_DECODERS = MoonBridge.VIDEO_FORMAT_H264 | MoonBridge.VIDEO_FORMAT_H265
            | MoonBridge.VIDEO_FORMAT_AV1_MAIN8;

    static CodecPlanner.Inputs auto(long scm, boolean capable, boolean ethernet) {
        CodecPlanner.Inputs in = new CodecPlanner.Inputs();
        in.preference = CodecPlanner.PREF_AUTO;
        in.capable = capable;
        in.ethernet = ethernet;
        CodecPlanner.hostCodecs(in, scm);
        return in;
    }

    static int mask(CodecPlanner.Plan p) {
        return CodecPlanner.withPlannedFormats(p, ALL_DECODERS);
    }

    @Test
    public void autoNeverPlansAv1EvenWhereBothEndsHaveIt() {
        CodecPlanner.Inputs wifi = auto(RDNA4, true, false);
        CodecPlanner.Plan p = CodecPlanner.plan(wifi);
        assertEquals(HEVC, p.codec);
        assertEquals(HEVC, p.fallback);
        assertEquals("Auto: PyroWave needs wired Ethernet", p.reason);
        assertEquals(0, mask(p) & MoonBridge.VIDEO_FORMAT_MASK_AV1);
        assertEquals(MoonBridge.VIDEO_FORMAT_H264 | MoonBridge.VIDEO_FORMAT_H265, mask(p));
        assertEquals(HEVC, CodecPlanner.plan(auto(RDNA4, false, false)).codec);
        CodecPlanner.Inputs desk = auto(RDNA4, true, true);
        desk.desktopSource = true;
        assertEquals(HEVC, CodecPlanner.plan(desk).codec);
        assertEquals(HEVC, CodecPlanner.autoCodec(desk));
        for (long scm : new long[]{AMPERE, -1, 0}) {
            assertEquals(String.valueOf(scm), HEVC, CodecPlanner.plan(auto(scm, false, false)).codec);
        }
    }

    @Test
    public void h264OnlyWhenHevcDoesntWorkOnBothEnds() {
        CodecPlanner.Inputs pcNoHevc = auto(SCM_H264 | SCM_AV1_MAIN8 | MoonBridge.SCM_PYROWAVE, false, false);
        CodecPlanner.Plan p = CodecPlanner.plan(pcNoHevc);
        assertEquals(H264, p.codec);
        assertTrue(p.reason, p.reason.contains("H.264: HEVC doesn't work on both ends"));
        assertEquals(MoonBridge.VIDEO_FORMAT_H264, mask(p));
        CodecPlanner.Inputs old = auto(RDNA4, false, false);
        old.deviceHevc = false;
        assertEquals(H264, CodecPlanner.plan(old).codec);
        old.deviceHevc = true;
        assertEquals(HEVC, CodecPlanner.plan(old).codec);
    }

    @Test
    public void pyroWaveStaysFirstWithHevcBehindIt() {
        CodecPlanner.Plan p = CodecPlanner.plan(auto(RDNA4, true, true));
        assertTrue(p.pyrowave());
        assertEquals(HEVC, p.fallback);
        assertEquals(MoonBridge.VIDEO_FORMAT_H264 | MoonBridge.VIDEO_FORMAT_H265 | MoonBridge.VIDEO_FORMAT_PYROWAVE,
                mask(p));
        assertEquals(CodecPlanner.PREF_HEVC, p.fallbackPreference());
        assertTrue(p.toString(), p.toString().contains("else HEVC"));
        CodecPlanner.Inputs chosen = auto(RDNA4, true, false);
        chosen.preference = CodecPlanner.PREF_PYROWAVE;
        assertEquals(HEVC, CodecPlanner.plan(chosen).fallback);
        CodecPlanner.Inputs cant = auto(RDNA4, false, true);
        cant.preference = CodecPlanner.PREF_PYROWAVE;
        CodecPlanner.Plan c = CodecPlanner.plan(cant);
        assertEquals(HEVC, c.codec);
        assertEquals("PyroWave chosen, but this device can't decode it", c.reason);
    }

    @Test
    public void aPyroWaveFailureReconnectsWithHevc() {
        CodecPlanner.Plan failed = CodecPlanner.plan(auto(RDNA4, true, true));
        CodecPlanner.Inputs next = auto(RDNA4, true, true);
        next.preference = failed.fallbackPreference();
        CodecPlanner.Plan p = CodecPlanner.plan(next);
        assertEquals(HEVC, p.codec);
        assertFalse(CodecPlanner.auto(next.preference));
        assertEquals(0, mask(p) & MoonBridge.VIDEO_FORMAT_MASK_AV1);
        CodecPlanner.Inputs blocked = auto(RDNA4, true, true);
        blocked.blockedHere = true;
        assertEquals(HEVC, CodecPlanner.plan(blocked).codec);
        blocked.blockedHere = false;
        blocked.blockedOnPc = true;
        assertEquals(HEVC, CodecPlanner.plan(blocked).codec);
        CodecPlanner.Plan pw = CodecPlanner.plan(auto(SCM_H264 | MoonBridge.SCM_PYROWAVE, true, true));
        assertTrue(pw.pyrowave());
        assertEquals(H264, pw.fallback);
        assertEquals(CodecPlanner.PREF_H264, pw.fallbackPreference());
        assertEquals(MoonBridge.VIDEO_FORMAT_H264 | MoonBridge.VIDEO_FORMAT_PYROWAVE, mask(pw));
    }

    @Test
    public void av1ChosenInSettingsIsKept() {
        for (boolean ethernet : new boolean[]{true, false}) {
            CodecPlanner.Inputs in = auto(RDNA4, true, ethernet);
            in.preference = CodecPlanner.PREF_AV1;
            CodecPlanner.Plan p = CodecPlanner.plan(in);
            assertEquals(AV1, p.codec);
            assertEquals("chosen in Settings", p.reason);
            assertEquals(ALL_DECODERS, mask(p));
            assertFalse(CodecPlanner.auto(in.preference));
        }
        CodecPlanner.Inputs hevc = auto(RDNA4, true, true);
        hevc.preference = CodecPlanner.PREF_HEVC;
        assertEquals(0, mask(CodecPlanner.plan(hevc)) & MoonBridge.VIDEO_FORMAT_MASK_AV1);
    }

    @Test
    public void theHostsCodecList() {
        CodecPlanner.Inputs in = new CodecPlanner.Inputs();
        CodecPlanner.hostCodecs(in, RDNA4);
        assertTrue(in.hostHevc);
        assertFalse(in.hostLacksPyroWave);
        for (long scm : new long[]{-1, 0}) {
            CodecPlanner.hostCodecs(in, scm);
            assertTrue(in.hostHevc);
        }
        CodecPlanner.hostCodecs(in, SCM_H264);
        assertFalse(in.hostHevc);
        assertTrue(in.hostLacksPyroWave);
        assertEquals(MoonBridge.VIDEO_FORMAT_MASK_AV1, CodecPlanner.VIDEO_FORMAT_MASK_AV1);
        assertEquals(MoonBridge.VIDEO_FORMAT_MASK_H265, CodecPlanner.VIDEO_FORMAT_MASK_H265);
        assertEquals(HEVC, CodecPlanner.autoCodec(new CodecPlanner.Inputs()));
    }

    @Test
    public void h264IsNeverNamed() {
        assertEquals(null, CodecPlanner.announced(H264));
        assertEquals("AV1", CodecPlanner.announced(AV1));
        assertEquals("HEVC", CodecPlanner.announced(HEVC));
    }
}

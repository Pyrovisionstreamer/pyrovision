package ca.pyrovision.tv.pyrowave;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;
import ca.pyrovision.tv.settings.MapPrefs;

public class CodecPlannerTest {
    static final int HEVC_FORMATS = MoonBridge.VIDEO_FORMAT_H264 | MoonBridge.VIDEO_FORMAT_H265;

    static CodecPlanner.Inputs in(String pref, boolean capable, boolean ethernet) {
        CodecPlanner.Inputs in = new CodecPlanner.Inputs();
        in.preference = pref;
        in.capable = capable;
        in.ethernet = ethernet;
        return in;
    }

    @Test
    public void fireTvNeverOffersPyroWave() {
        for (String pref : new String[]{"auto", "forceh265", "neverh265", "forceav1", "pyrowave", null, "garbage"}) {
            for (boolean eth : new boolean[]{false, true}) {
                CodecPlanner.Plan p = CodecPlanner.plan(in(pref, false, eth));
                assertFalse(pref + " " + eth, p.pyrowave());
                int formats = CodecPlanner.withPlannedFormats(p, HEVC_FORMATS);
                assertEquals(pref, 0, formats & MoonBridge.VIDEO_FORMAT_MASK_PYROWAVE);
                assertEquals(pref, "neverh265".equals(pref) ? MoonBridge.VIDEO_FORMAT_H264 : HEVC_FORMATS, formats);
                assertEquals(0, p.linkClaimMbps);
                assertEquals(0, p.paceMbps);
            }
        }
    }

    private static CodecPlanner.Plan picked(String pref, int w, int h, int fps, long p1440Us, long p2160Us) {
        return CodecPlanner.plan(pickedInputs(pref, w, h, fps, p1440Us, p2160Us));
    }

    private static CodecPlanner.Inputs pickedInputs(String pref, int w, int h, int fps, long p1440Us, long p2160Us) {
        CodecPlanner.Inputs i = in(pref, true, true);
        i.width = w;
        i.height = h;
        i.fps = fps;
        i.displayWidth = 3840;
        i.displayHeight = 2160;
        i.decode = PyroModesTest.decode(p1440Us, p2160Us);
        i.sizePick = CodecPlanner.SizePick.NEW;
        return i;
    }

    @Test
    public void aPickedSizePyroWaveCantCarryStreamsInTheNormalFormat() {
        for (CodecPlanner.Plan p : new CodecPlanner.Plan[]{
                picked("auto", 2560, 1440, 120, 8000, 16000),
                picked("auto", 2560, 1440, 120, -1, -1),
                picked("auto", 3840, 2160, 120, 2000, 2000)}) {
            assertEquals(p.toString(), CodecPlanner.Codec.HEVC, p.codec);
            assertTrue(p.offForSize);
        }
    }

    @Test
    public void pyroWaveChosenInSettingsIsNeverLeftForASizeOrFrameRate() {
        for (CodecPlanner.SizePick pick : CodecPlanner.SizePick.values()) {
            for (int fps : new int[]{30, 60, 90, 120}) {
                for (boolean free : new boolean[]{false, true}) {
                    CodecPlanner.Inputs i = pickedInputs("pyrowave", 3840, 2160, fps, 8000, 16000);
                    i.sizePick = pick;
                    i.fpsFree = free;
                    i.blockedHere = i.blockedOnPc = true;
                    i.tierBlocks = t -> true;
                    CodecPlanner.Plan p = CodecPlanner.plan(i);
                    assertTrue(pick + " " + fps + ": " + p, p.pyrowave());
                    assertFalse(p.offForSize);
                    if (!free) assertEquals("a fixed rate is never lowered", fps, p.fps);
                }
            }
        }
    }

    @Test
    public void anAutomaticFrameRateDropsForAPickedSize() {
        CodecPlanner.Inputs i = pickedInputs("pyrowave", 2560, 1440, 120, 8000, 16000);
        i.fpsFree = true;
        CodecPlanner.Plan p = CodecPlanner.plan(i);
        assertEquals(p.toString(), 2560, p.width);
        assertEquals(60, p.fps);
        assertNull(p.stepDown);
        i = pickedInputs("pyrowave", 3840, 2160, 120, 8000, 16000);
        i.fpsFree = true;
        assertEquals(30, CodecPlanner.plan(i).fps);
        i.sizePick = CodecPlanner.SizePick.NONE;
        p = CodecPlanner.plan(i);
        assertEquals("a size from Settings steps down", 1920, p.width);
        assertEquals(120, p.fps);
        i = pickedInputs("auto", 2560, 1440, 120, 8000, 16000);
        i.fpsFree = true;
        assertEquals("Automatic takes HEVC", CodecPlanner.Codec.HEVC, CodecPlanner.plan(i).codec);
    }

    @Test
    public void aFormatThePcOrDeviceLacksStillFallsBack() {
        CodecPlanner.Inputs i = pickedInputs("pyrowave", 1920, 1080, 60, 8000, 16000);
        i.hostLacksPyroWave = true;
        assertEquals(CodecPlanner.Codec.HEVC, CodecPlanner.plan(i).codec);
        i.hostLacksPyroWave = false;
        i.capable = false;
        assertEquals(CodecPlanner.Codec.HEVC, CodecPlanner.plan(i).codec);
    }

    @Test
    public void aPickedSizePyroWaveCanCarryStaysPyroWave() {
        CodecPlanner.Plan p = picked("pyrowave", 2560, 1440, 120, 4000, 16000);
        assertTrue(p.pyrowave());
        assertEquals(2560, p.width);
        assertFalse(p.offForSize);
        assertTrue(picked("pyrowave", 1920, 1080, 120, 8000, 16000).pyrowave());
        assertTrue(picked("pyrowave", 1280, 720, 120, -1, -1).pyrowave());
    }

    @Test
    public void aSizeFromSettingsStillStepsDownInPyroWave() {
        CodecPlanner.Inputs i = in("pyrowave", true, true);
        i.width = 2560;
        i.height = 1440;
        i.fps = 120;
        CodecPlanner.Plan p = CodecPlanner.plan(i);
        assertTrue(p.pyrowave());
        assertEquals(1920, p.width);
    }

    @Test
    public void aLoweredPickDoesntReturnToPyroWave() {
        CodecPlanner.Inputs i = in("auto", true, true);
        i.sizePick = CodecPlanner.SizePick.LOWERED;
        CodecPlanner.Plan p = CodecPlanner.plan(i);
        assertEquals(CodecPlanner.Codec.HEVC, p.codec);
        assertTrue(p.offForSize);
    }

    @Test
    public void aPickLastsThroughReconnects() {
        assertEquals(CodecPlanner.SizePick.KEPT, CodecPlanner.SizePick.NEW.afterRestart());
        assertEquals(CodecPlanner.SizePick.KEPT, CodecPlanner.SizePick.KEPT.afterRestart());
        assertEquals(CodecPlanner.SizePick.LOWERED, CodecPlanner.SizePick.LOWERED.afterRestart());
        for (CodecPlanner.SizePick p : CodecPlanner.SizePick.values()) {
            assertEquals(p, CodecPlanner.SizePick.of(p.name()));
        }
        assertEquals(CodecPlanner.SizePick.NONE, CodecPlanner.SizePick.NONE.afterRestart());
        assertEquals(CodecPlanner.SizePick.NONE, CodecPlanner.SizePick.of(null));
    }

    @Test
    public void graphicsMemoryComesBeforeAPickedSize() {
        CodecPlanner.Inputs i = in("auto", true, true);
        i.width = 2560;
        i.height = 1440;
        i.desktopSource = true;
        i.desktopPyroWave = true;
        i.sizePick = CodecPlanner.SizePick.KEPT;
        assertTrue(CodecPlanner.plan(i).pyrowave());
    }

    @Test
    public void autoIsPyroWaveOnlyOnEthernetWithACapableGpu() {
        assertTrue(CodecPlanner.plan(in("auto", true, true)).pyrowave());
        assertEquals(CodecPlanner.Codec.HEVC, CodecPlanner.plan(in("auto", true, false)).codec);
        assertEquals(CodecPlanner.Codec.HEVC, CodecPlanner.plan(in("auto", false, true)).codec);
        CodecPlanner.Inputs blocked = in("auto", true, true);
        blocked.blockedHere = true;
        assertEquals(CodecPlanner.Codec.HEVC, CodecPlanner.plan(blocked).codec);
    }

    @Test
    public void autoNeverPicksPyroWaveForAWholeDisplay() {
        CodecPlanner.Inputs desktop = in("auto", true, true);
        desktop.desktopSource = true;
        CodecPlanner.Plan p = CodecPlanner.plan(desktop);
        assertEquals(CodecPlanner.Codec.HEVC, p.codec);
        assertTrue(p.reason, p.reason.contains("not a whole display"));
        assertEquals(0, CodecPlanner.withPlannedFormats(p, HEVC_FORMATS) & MoonBridge.VIDEO_FORMAT_MASK_PYROWAVE);
        assertEquals(0, p.linkClaimMbps);
        desktop.measuredLinkMbps = 0;
        desktop.width = 3840;
        desktop.height = 2160;
        desktop.decode = t -> 2000;
        assertFalse(CodecPlanner.plan(desktop).pyrowave());
        assertTrue(CodecPlanner.plan(in("auto", true, true)).pyrowave());
        CodecPlanner.Inputs forced = in("pyrowave", true, true);
        forced.desktopSource = true;
        assertTrue(CodecPlanner.plan(forced).pyrowave());
        for (boolean d : new boolean[]{false, true}) {
            CodecPlanner.Inputs fire = in("auto", false, false);
            fire.desktopSource = d;
            assertEquals(CodecPlanner.Codec.HEVC, CodecPlanner.plan(fire).codec);
            assertTrue(CodecPlanner.plan(fire).reason, CodecPlanner.plan(fire).reason.contains("can't decode"));
        }
    }

    @Test
    public void autoKeepsPyroWaveOnADisplayAfterHevcRanOutOfGraphicsMemory() {
        CodecPlanner.Inputs desktop = in("auto", true, true);
        desktop.desktopSource = true;
        desktop.desktopPyroWave = true;
        CodecPlanner.Plan p = CodecPlanner.plan(desktop);
        assertTrue(p.pyrowave());
        assertTrue(p.reason, p.reason.contains("graphics memory"));
        assertEquals(CodecPlanner.PYROWAVE_START_KBPS, p.startKbps);
        desktop.width = 3840;
        desktop.height = 2160;
        desktop.displayWidth = 1920;
        desktop.displayHeight = 1080;
        desktop.decode = t -> 2000;
        assertEquals(PyroModes.Tier.P1080, CodecPlanner.plan(desktop).tier);
        CodecPlanner.Inputs wifi = in("auto", true, false);
        wifi.desktopSource = true;
        wifi.desktopPyroWave = true;
        assertEquals(CodecPlanner.Codec.HEVC, CodecPlanner.plan(wifi).codec);
        CodecPlanner.Inputs blocked = in("auto", true, true);
        blocked.desktopSource = true;
        blocked.desktopPyroWave = true;
        blocked.blockedHere = true;
        assertEquals(CodecPlanner.Codec.HEVC, CodecPlanner.plan(blocked).codec);
        CodecPlanner.Inputs program = in("auto", true, true);
        program.desktopPyroWave = true;
        assertEquals("Auto: Ethernet and a capable GPU", CodecPlanner.plan(program).reason);
        CodecPlanner.Inputs hevc = in("forceh265", true, true);
        hevc.desktopSource = true;
        hevc.desktopPyroWave = true;
        assertEquals(CodecPlanner.Codec.HEVC, CodecPlanner.plan(hevc).codec);
    }

    @Test
    public void autoIsWhatThePlannerTreatsAsAuto() {
        assertTrue(CodecPlanner.auto(null));
        assertTrue(CodecPlanner.auto("auto"));
        assertTrue(CodecPlanner.auto("garbage"));
        for (String pref : new String[]{"forceh265", "neverh265", "forceav1", "pyrowave"}) {
            assertFalse(pref, CodecPlanner.auto(pref));
        }
        for (String pref : new String[]{"auto", "forceh265", "neverh265", "forceav1", "pyrowave", null, "garbage"}) {
            for (boolean capable : new boolean[]{false, true}) {
                for (boolean eth : new boolean[]{false, true}) {
                    String reason = CodecPlanner.plan(in(pref, capable, eth)).reason;
                    assertEquals(pref + " " + reason, CodecPlanner.auto(pref), reason.startsWith("Auto:"));
                }
            }
        }
    }

    @Test
    public void aCopyPlansAVariantWithoutTouchingTheOriginal() {
        CodecPlanner.Inputs a = in("auto", true, true);
        a.measuredLinkMbps = 400;
        a.learnedCeilingKbps = 120000;
        CodecPlanner.Inputs b = a.copy();
        b.desktopSource = true;
        assertFalse(a.desktopSource);
        assertEquals(400, b.measuredLinkMbps);
        assertEquals(120000, b.learnedCeilingKbps);
        assertEquals("auto", b.preference);
        assertTrue(CodecPlanner.plan(a).pyrowave());
        assertFalse(CodecPlanner.plan(b).pyrowave());
    }

    @Test
    public void forcedCodecs() {
        assertEquals(CodecPlanner.Codec.HEVC, CodecPlanner.plan(in("forceh265", true, true)).codec);
        assertEquals(CodecPlanner.Codec.H264, CodecPlanner.plan(in("neverh265", true, true)).codec);
        assertEquals(CodecPlanner.Codec.AV1, CodecPlanner.plan(in("forceav1", true, true)).codec);
        assertTrue(CodecPlanner.plan(in("pyrowave", true, false)).pyrowave());
        CodecPlanner.Inputs blocked = in("pyrowave", true, true);
        blocked.blockedHere = true;
        assertTrue(CodecPlanner.plan(blocked).pyrowave());
        assertEquals(CodecPlanner.Codec.HEVC, CodecPlanner.plan(in("pyrowave", false, true)).codec);
    }

    @Test
    public void pyroWavePlanOffersPyroWavePlusTheFallbacks() {
        CodecPlanner.Plan p = CodecPlanner.plan(in("auto", true, true));
        int formats = CodecPlanner.withPlannedFormats(p, HEVC_FORMATS);
        assertEquals(MoonBridge.VIDEO_FORMAT_PYROWAVE, formats & MoonBridge.VIDEO_FORMAT_MASK_PYROWAVE);
        assertEquals(HEVC_FORMATS, formats & ~MoonBridge.VIDEO_FORMAT_MASK_PYROWAVE);
        assertEquals(MoonBridge.VIDEO_FORMAT_PYROWAVE, CodecPlanner.VIDEO_FORMAT_PYROWAVE);
        assertEquals(MoonBridge.VIDEO_FORMAT_MASK_PYROWAVE, CodecPlanner.VIDEO_FORMAT_MASK_PYROWAVE);
    }

    @Test
    public void linkClaimIsLatencyFirstUntilTheStreamOutgrowsIt() {
        CodecPlanner.Plan first = CodecPlanner.plan(in("auto", true, true));
        assertEquals(600, first.linkClaimMbps);
        assertEquals(0, first.paceMbps);
        CodecPlanner.Inputs at120 = in("auto", true, true);
        at120.learnedCeilingKbps = 120_000;
        assertEquals(600, CodecPlanner.plan(at120).linkClaimMbps);
        CodecPlanner.Inputs at150 = in("auto", true, true);
        at150.learnedCeilingKbps = 150_000;
        assertEquals(300, CodecPlanner.plan(at150).linkClaimMbps);
        CodecPlanner.Inputs paced = in("auto", true, true);
        paced.learnedPaceMbps = 240;
        assertEquals(240, CodecPlanner.plan(paced).paceMbps);
    }

    @Test
    public void maximumFollowsTheGuideAndTheClaim() {
        assertEquals(220_000, CodecPlanner.maxKbps(1920, 1080, 60));
        assertEquals(110_000, CodecPlanner.maxKbps(1920, 1080, 30));
        assertEquals(390_000, CodecPlanner.maxKbps(2560, 1440, 60));
        assertEquals(440_000, CodecPlanner.maxKbps(3840, 2160, 30));
        assertEquals(500_000, CodecPlanner.maxKbps(3840, 2160, 60));
        assertEquals(80_000, CodecPlanner.maxKbps(1280, 720, 10));
        CodecPlanner.Inputs fast = in("auto", true, true);
        fast.fps = 120;
        fast.learnedCeilingKbps = 200_000;
        CodecPlanner.Plan p = CodecPlanner.plan(fast);
        assertEquals(300, p.linkClaimMbps);
        assertEquals(240_000, p.maxKbps);
        CodecPlanner.Plan p1080 = CodecPlanner.plan(in("auto", true, true));
        assertEquals(220_000, p1080.maxKbps);
        assertEquals(100_000, p1080.startKbps);
        assertEquals(80_000, p1080.floorKbps);
        assertEquals(PyroModes.Tier.P1080, p1080.tier);
        assertEquals(1920, p1080.width);
    }

    static CodecPlanner.Inputs at(String pref, int w, int h, int fps, long p1440Us, long p2160Us) {
        CodecPlanner.Inputs i = in(pref, true, true);
        i.width = w;
        i.height = h;
        i.fps = fps;
        i.decode = PyroModesTest.decode(p1440Us, p2160Us);
        return i;
    }

    @Test
    public void largerSizesGetTheirOwnRatesAndAOneGigabitClaim() {
        CodecPlanner.Plan k30 = CodecPlanner.plan(at("auto", 3840, 2160, 30, 8_000, 16_000));
        assertTrue(k30.pyrowave());
        assertEquals(PyroModes.Tier.P2160, k30.tier);
        assertEquals(3840, k30.width);
        assertEquals(2160, k30.height);
        assertEquals(CodecPlanner.LINK_CLAIM_LARGE_MBPS, k30.linkClaimMbps);
        assertEquals(1000, k30.linkClaimMbps);
        assertEquals(0, k30.paceMbps);
        assertEquals(200_000, k30.startKbps);
        assertEquals(160_000, k30.floorKbps);
        assertEquals(440_000, k30.maxKbps);
        CodecPlanner.Plan k60 = CodecPlanner.plan(at("auto", 3840, 2160, 60, 8_000, 16_000));
        assertEquals(PyroModes.Tier.P1440, k60.tier);
        assertEquals(2560, k60.width);
        assertEquals(180_000, k60.startKbps);
        assertEquals(140_000, k60.floorKbps);
        assertEquals(390_000, k60.maxKbps);
        assertTrue(k60.toString(), k60.toString().contains("stepped down"));
        CodecPlanner.Plan fast = CodecPlanner.plan(at("pyrowave", 3840, 2160, 60, 5_000, 9_000));
        assertEquals(PyroModes.Tier.P2160, fast.tier);
        assertEquals(400_000, fast.startKbps);
        assertEquals(320_000, fast.floorKbps);
        assertEquals(500_000, fast.maxKbps);
        CodecPlanner.Plan none = CodecPlanner.plan(in("auto", true, true));
        CodecPlanner.Inputs unmeasured = in("auto", true, true);
        unmeasured.width = 3840;
        unmeasured.height = 2160;
        CodecPlanner.Plan p = CodecPlanner.plan(unmeasured);
        assertEquals(PyroModes.Tier.P1080, p.tier);
        assertEquals(1920, p.width);
        assertEquals(1080, p.height);
        assertEquals(none.linkClaimMbps, p.linkClaimMbps);
        assertEquals(none.maxKbps, p.maxKbps);
    }

    @Test
    public void learnedCeilingPerSizeOnlyMovesThe1080pClaim() {
        CodecPlanner.Inputs i = at("auto", 1920, 1080, 60, 8_000, 16_000);
        i.learnedCeilings = t -> t == PyroModes.Tier.P1080 ? 150_000 : 0;
        assertEquals(300, CodecPlanner.plan(i).linkClaimMbps);
        i.learnedCeilings = t -> t == PyroModes.Tier.P1080 ? 0 : 400_000;
        assertEquals(600, CodecPlanner.plan(i).linkClaimMbps);
    }

    @Test
    public void fireTvNeverGetsALargePyroWavePlanEither() {
        for (int[] size : new int[][]{{1920, 1080}, {2560, 1440}, {3840, 2160}}) {
            CodecPlanner.Inputs i = at("auto", size[0], size[1], 60, 1_000, 2_000);
            i.capable = false;
            i.ethernet = false;
            CodecPlanner.Plan p = CodecPlanner.plan(i);
            assertFalse(p.pyrowave());
            assertEquals(0, CodecPlanner.withPlannedFormats(p, HEVC_FORMATS) & MoonBridge.VIDEO_FORMAT_MASK_PYROWAVE);
            assertEquals(null, p.tier);
            assertEquals(0, p.linkClaimMbps);
            assertEquals(0, p.width);
        }
    }

    @Test
    public void blocksPerSize() {
        CodecBlocks b = new CodecBlocks(new MapPrefs());
        long now = 1_800_000_000_000L;
        b.block("eth", PyroModes.Tier.P2160, now);
        assertTrue(b.blocked("eth", PyroModes.Tier.P2160, now + 1));
        assertFalse(b.blocked("eth", PyroModes.Tier.P1440, now + 1));
        assertFalse(b.blocked("eth", now + 1));
        assertTrue(b.tiers("eth", now + 1).blocked(PyroModes.Tier.P2160));
        assertFalse(b.tiers("eth", now + 1).blocked(PyroModes.Tier.P1080));
        assertFalse(b.blocked("eth", PyroModes.Tier.P2160, now + CodecBlocks.BLOCK_MS));
        b.block("eth", PyroModes.Tier.P1080, now);
        assertTrue(b.blocked("eth", now + 1));
        assertEquals(CodecBlocks.key("eth"), CodecBlocks.key("eth", PyroModes.Tier.P1080));
        CodecPlanner.Inputs i = at("auto", 3840, 2160, 30, 8_000, 16_000);
        CodecBlocks only4k = new CodecBlocks(new MapPrefs());
        only4k.block("eth", PyroModes.Tier.P2160, now);
        i.tierBlocks = only4k.tiers("eth", now + 1);
        assertEquals(PyroModes.Tier.P1440, CodecPlanner.plan(i).tier);
    }

    @Test
    public void blocksExpireAfterADay() {
        CodecBlocks b = new CodecBlocks(new MapPrefs());
        long now = 1_800_000_000_000L;
        assertFalse(b.blocked("eth", now));
        b.block("eth", now);
        assertTrue(b.blocked("eth", now + 1000));
        assertFalse(b.blocked("wifi@192.0.2.1", now + 1000));
        assertFalse(b.blocked("eth", now + CodecBlocks.BLOCK_MS));
        assertFalse(b.blocked("eth", now + 1000));
        b.block("eth", now);
        b.unblock("eth");
        assertFalse(b.blocked("eth", now + 1));
        b.block("eth", now);
        assertFalse(b.blocked("eth", now - CodecBlocks.BLOCK_MS - 1));
    }

    @Test
    public void aHostWithoutPyroWaveGetsHevcUpFront() {
        long stockSunshine = 0x1 | 0x100 | 0x200;
        assertTrue(CodecPlanner.hostLacksPyroWave(stockSunshine));
        assertTrue(CodecPlanner.hostLacksPyroWave(0));
        assertFalse(CodecPlanner.hostLacksPyroWave(stockSunshine | MoonBridge.SCM_PYROWAVE));
        assertFalse(CodecPlanner.hostLacksPyroWave(-1));
        assertEquals(MoonBridge.SCM_PYROWAVE, CodecPlanner.SCM_PYROWAVE);

        for (String pref : new String[]{"auto", "pyrowave"}) {
            CodecPlanner.Inputs in = in(pref, true, true);
            assertTrue(pref, CodecPlanner.plan(in).pyrowave());
            in.hostLacksPyroWave = true;
            CodecPlanner.Plan p = CodecPlanner.plan(in);
            assertEquals(pref, CodecPlanner.Codec.HEVC, p.codec);
            assertTrue(p.reason, p.reason.contains("doesn't offer"));
            assertEquals(0, p.startKbps);
            assertEquals(0, p.floorKbps);
            assertEquals(0, CodecPlanner.withPlannedFormats(p, HEVC_FORMATS) & MoonBridge.VIDEO_FORMAT_MASK_PYROWAVE);
        }
    }
}

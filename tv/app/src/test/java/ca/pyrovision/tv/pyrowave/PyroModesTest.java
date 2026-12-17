package ca.pyrovision.tv.pyrowave;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.EnumMap;
import java.util.Map;

import ca.pyrovision.tv.pyrowave.PyroModes.Tier;

public class PyroModesTest {

    public static PyroModes.DecodeTimes decode(long p1440Us, long p2160Us) {
        Map<Tier, Long> m = new EnumMap<>(Tier.class);
        m.put(Tier.P1440, p1440Us);
        m.put(Tier.P2160, p2160Us);
        return t -> m.getOrDefault(t, -1L);
    }

    static PyroModes.Inputs in(int w, int h, int fps, PyroModes.DecodeTimes d) {
        PyroModes.Inputs in = new PyroModes.Inputs();
        in.width = w;
        in.height = h;
        in.fps = fps;
        in.decode = d;
        return in;
    }

    @Test
    public void sizeClassesByPixelCount() {
        assertEquals(Tier.P1080, PyroModes.tierFor(1280, 720));
        assertEquals(Tier.P1080, PyroModes.tierFor(1920, 1080));
        assertEquals(Tier.P1440, PyroModes.tierFor(1920, 1200));
        assertEquals(Tier.P1440, PyroModes.tierFor(2560, 1440));
        assertEquals(Tier.P2160, PyroModes.tierFor(3168, 1440));
        assertEquals(Tier.P2160, PyroModes.tierFor(3840, 2160));
        assertNull(PyroModes.tierFor(5120, 2880));
        assertEquals(Tier.P1440, Tier.P2160.lower());
        assertEquals(Tier.P1080, Tier.P1440.lower());
        assertNull(Tier.P1080.lower());
        assertEquals("pyrowave", Tier.P1080.codecKey);
    }

    @Test
    public void ratesKeep1080pAndScaleBitsPerPixelAbove() {
        PyroModes.Limits p1080 = PyroModes.limits(Tier.P1080, 60);
        assertEquals(100_000, p1080.startKbps);
        assertEquals(80_000, p1080.floorKbps);
        assertEquals(220_000, p1080.maxKbps);
        assertEquals(110_000, PyroModes.limits(Tier.P1080, 30).maxKbps);
        assertEquals(80_000, PyroModes.limits(Tier.P1080, 10).maxKbps);
        assertEquals(440_000, PyroModes.limits(Tier.P1080, 120).maxKbps);
        for (int fps : new int[] {144, 165, 240, 1000}) {
            for (Tier tier : Tier.values()) {
                PyroModes.Limits l = PyroModes.limits(tier, fps);
                if (!l.feasible()) continue;
                assertTrue(tier + "@" + fps, l.maxKbps <= PyroModes.ENGINE_MAX_KBPS);
                assertTrue(tier + "@" + fps, l.startKbps <= PyroModes.ENGINE_MAX_KBPS);
            }
        }
        assertEquals(PyroModes.ENGINE_MAX_KBPS, PyroModes.limits(Tier.P1080, 144).maxKbps);
        assertEquals(PyroModes.ENGINE_MAX_KBPS, PyroModes.limits(Tier.P1080, 165).maxKbps);

        PyroModes.Limits p1440 = PyroModes.limits(Tier.P1440, 60);
        assertEquals(180_000, p1440.startKbps);
        assertEquals(140_000, p1440.floorKbps);
        assertEquals(390_000, p1440.maxKbps);

        PyroModes.Limits k30 = PyroModes.limits(Tier.P2160, 30);
        assertEquals(200_000, k30.startKbps);
        assertEquals(160_000, k30.floorKbps);
        assertEquals(440_000, k30.maxKbps);

        PyroModes.Limits k60 = PyroModes.limits(Tier.P2160, 60);
        assertEquals(400_000, k60.startKbps);
        assertEquals(320_000, k60.floorKbps);
        assertEquals(500_000, k60.maxKbps);
        assertTrue(k60.feasible());

        assertFalse(PyroModes.limits(Tier.P2160, 120).feasible());
        assertTrue(PyroModes.limits(Tier.P1440, 120).feasible());
    }

    @Test
    public void decodeGatePerSizeAndFrameRate() {
        assertTrue(PyroModes.decodeFits(Tier.P1080, -1, 60));
        assertTrue(PyroModes.decodeFits(Tier.P1440, 8_400, 60));
        assertFalse(PyroModes.decodeFits(Tier.P1440, 10_100, 60));
        assertFalse(PyroModes.decodeFits(Tier.P2160, 16_000, 60));
        assertTrue(PyroModes.decodeFits(Tier.P2160, 16_000, 30));
        assertFalse(PyroModes.decodeFits(Tier.P2160, 21_000, 30));
        assertFalse(PyroModes.decodeFits(Tier.P2160, -1, 30));
        assertFalse(PyroModes.decodeFits(Tier.P2160, 0, 30));
    }

    @Test
    public void onePlus12LikeDecodeGives4K30And1440p60() {
        PyroModes.DecodeTimes d = decode(8_000, 16_000);
        PyroModes.Choice k60 = PyroModes.choose(in(3840, 2160, 60, d));
        assertEquals(Tier.P1440, k60.tier);
        assertEquals(2560, k60.width);
        assertEquals(1440, k60.height);
        assertTrue(k60.stepDown, k60.stepDown.contains("4K: decode p95 16.0 ms"));

        PyroModes.Choice k30 = PyroModes.choose(in(3840, 2160, 30, d));
        assertEquals(Tier.P2160, k30.tier);
        assertEquals(3840, k30.width);
        assertNull(k30.stepDown);

        assertEquals(PyroModes.bestFps(Tier.P2160, d), 30);
        assertEquals(PyroModes.bestFps(Tier.P1440, d), 60);
    }

    @Test
    public void unmeasuredSizesStayAt1080p() {
        PyroModes.Choice c = PyroModes.choose(in(3840, 2160, 60, PyroModes.DecodeTimes.NONE));
        assertEquals(Tier.P1080, c.tier);
        assertEquals(1920, c.width);
        assertEquals(1080, c.height);
        assertTrue(c.stepDown.contains("4K: decode not measured"));
        assertTrue(c.stepDown.contains("1440p: decode not measured"));
        PyroModes.Choice small = PyroModes.choose(in(1280, 720, 60, PyroModes.DecodeTimes.NONE));
        assertEquals(1280, small.width);
        assertEquals(720, small.height);
        assertNull(small.stepDown);
    }

    @Test
    public void autoNeedsADisplayAtLeastThatSize() {
        PyroModes.DecodeTimes fast = decode(5_000, 8_000);
        PyroModes.Inputs phone = in(3840, 2160, 60, fast);
        phone.displayWidth = 1440;
        phone.displayHeight = 3168;
        PyroModes.Choice c = PyroModes.choose(phone);
        assertEquals(Tier.P1440, c.tier);
        assertTrue(c.stepDown.contains("display is 3168x1440"));
        PyroModes.Inputs tv = in(3840, 2160, 60, fast);
        tv.displayWidth = 3840;
        tv.displayHeight = 2160;
        assertEquals(Tier.P2160, PyroModes.choose(tv).tier);
        phone.auto = false;
        assertEquals(Tier.P2160, PyroModes.choose(phone).tier);
        PyroModes.Inputs nativeSize = in(3168, 1440, 60, fast);
        nativeSize.displayWidth = 3168;
        nativeSize.displayHeight = 1440;
        PyroModes.Choice n = PyroModes.choose(nativeSize);
        assertEquals(Tier.P2160, n.tier);
        assertEquals(3168, n.width);
        assertEquals(1440, n.height);
    }

    @Test
    public void autoSkipsSizesThatFailedOnThisNetwork() {
        PyroModes.Inputs i = in(3840, 2160, 60, decode(5_000, 8_000));
        i.blocks = t -> t == Tier.P2160;
        assertEquals(Tier.P1440, PyroModes.choose(i).tier);
        i.blocks = t -> t != Tier.P1080;
        assertEquals(Tier.P1080, PyroModes.choose(i).tier);
        i.auto = false;
        assertEquals(Tier.P2160, PyroModes.choose(i).tier);
    }

    @Test
    public void infeasibleRatesStepDownAndLargerThan4KIs4K() {
        PyroModes.Choice c = PyroModes.choose(in(3840, 2160, 120, decode(1_000, 2_000)));
        assertEquals(Tier.P1440, c.tier);
        assertTrue(c.stepDown.contains("above the engine's 500 Mbps"));
        PyroModes.Choice big = PyroModes.choose(in(5120, 2880, 30, decode(5_000, 9_000)));
        assertEquals(Tier.P2160, big.tier);
        assertEquals(3840, big.width);
        assertTrue(big.stepDown.contains("larger than 4K"));
    }

    @Test
    public void networkFailuresGoStraightTo1080pDecodeFailuresOneSizeDown() {
        assertEquals(Tier.P1080, PyroModes.fallbackStep(Tier.P2160, false));
        assertEquals(Tier.P1080, PyroModes.fallbackStep(Tier.P1440, false));
        assertEquals(Tier.P1440, PyroModes.fallbackStep(Tier.P2160, true));
        assertEquals(Tier.P1080, PyroModes.fallbackStep(Tier.P1440, true));
        assertNull(PyroModes.fallbackStep(Tier.P1080, false));
        assertNull(PyroModes.fallbackStep(Tier.P1080, true));
        assertNull(PyroModes.fallbackStep(null, false));

        assertEquals(java.util.Arrays.asList(Tier.P2160, Tier.P1440), PyroModes.blockAfterFailure(Tier.P2160, false));
        assertEquals(java.util.Arrays.asList(Tier.P2160), PyroModes.blockAfterFailure(Tier.P2160, true));
        assertEquals(java.util.Arrays.asList(Tier.P1440), PyroModes.blockAfterFailure(Tier.P1440, false));
        assertTrue(PyroModes.blockAfterFailure(Tier.P1080, false).isEmpty());
        assertTrue(PyroModes.blockAfterFailure(null, true).isEmpty());

        CodecBlocks b = new CodecBlocks(new ca.pyrovision.tv.settings.MapPrefs());
        long now = 1_800_000_000_000L;
        for (Tier t : PyroModes.blockAfterFailure(Tier.P2160, false)) b.block("eth", t, now);
        PyroModes.Inputs i = in(3840, 2160, 30, decode(8_000, 16_000));
        i.blocks = b.tiers("eth", now + 1);
        assertEquals(Tier.P1080, PyroModes.choose(i).tier);
        assertFalse(b.blocked("eth", now + 1));
    }

    @Test
    public void decodeWatchStepsDownOnlyAfterFiveSlowSeconds() {
        DecodeWatch w = new DecodeWatch(60);
        assertEquals(15.0, w.limitMs(), 0.01);
        for (long t = 0; t < DecodeWatch.WARMUP_MS; t += 1000) assertFalse(w.onSample(t, 30));
        long t = DecodeWatch.WARMUP_MS;
        for (int i = 0; i < DecodeWatch.SECONDS_OVER - 1; i++) assertFalse(w.onSample(t += 1000, 16));
        assertFalse(w.onSample(t += 1000, 14));
        for (int i = 0; i < DecodeWatch.SECONDS_OVER - 1; i++) assertFalse(w.onSample(t += 1000, 16));
        assertFalse(w.onSample(t += 1000, Double.NaN));
        for (int i = 0; i < DecodeWatch.SECONDS_OVER - 1; i++) assertFalse(w.onSample(t += 1000, 16));
        assertTrue(w.onSample(t += 1000, 16));
        assertEquals(30.0, new DecodeWatch(30).limitMs(), 0.01);
        ca.pyrovision.tv.stream.PerfStats withGpu = new ca.pyrovision.tv.stream.PerfStats(3, 0, 16.5f, 2f, 0f, 60f, 60f,
                3840, 2160, "PyroWave (Vulkan)", -1, 0f, 0f, 0f, 15.2f);
        assertEquals(15.2f, withGpu.gpuDecodeMs, 1e-6);
        assertEquals(16.5f, withGpu.decodeMs, 1e-6);
        assertTrue(Float.isNaN(new ca.pyrovision.tv.stream.PerfStats(3, 0, 16.5f, 2f, 0f, 60f, 60f,
                3840, 2160, "PyroWave (Vulkan)", -1, 0f, 0f, 0f).gpuDecodeMs));
        DecodeWatch noGpu = new DecodeWatch(60);
        for (long s = 0; s < 60_000; s += 1000) assertFalse(noGpu.onSample(s, Float.NaN));
    }
}

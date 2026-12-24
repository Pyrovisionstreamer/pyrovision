package ca.pyrovision.tv.pyrowave;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.settings.MapPrefs;

public class ProbeStoreTest {
    static final String KEY = "fp|1|186f0393";

    @Test
    public void unknownUntilProbed() {
        ProbeStore s = new ProbeStore(new MapPrefs());
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
        assertFalse(s.get(KEY).capable());
    }

    @Test
    public void passAndFailAreCachedPerKey() {
        ProbeStore s = new ProbeStore(new MapPrefs());
        s.markRunning(KEY);
        s.record(KEY, true, null, "Adreno (TM) 750");
        assertTrue(s.get(KEY).capable());
        assertEquals("Adreno (TM) 750", s.get(KEY).detail);
        assertEquals(ProbeStore.State.UNKNOWN, s.get("fp2|1|186f0393").state);

        s.record(KEY, false, "decode too slow", null);
        assertEquals(ProbeStore.State.FAIL, s.get(KEY).state);
        assertEquals("decode too slow", s.get(KEY).reason);
    }

    @Test
    public void aProbeThatNeverReportedIsTriedOnceMoreThenFails() {
        ProbeStore s = new ProbeStore(new MapPrefs());
        s.markRunning(KEY);
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
        s.markRunning(KEY);
        ProbeStore.Verdict v = s.get(KEY);
        assertEquals(ProbeStore.State.FAIL, v.state);
        assertTrue(v.reason.contains("did not finish"));
        assertTrue(v.unfinished());
    }

    @Test
    public void aSlowSelfTestIsRetriedOnceAMissingFeatureIsNot() {
        ProbeStore s = new ProbeStore(new MapPrefs());
        s.markRunning(KEY);
        s.record(KEY, false, "decode too slow", null, true);
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
        s.markRunning(KEY);
        s.record(KEY, false, "decode too slow", null, true);
        assertEquals(ProbeStore.State.FAIL, s.get(KEY).state);

        ProbeStore t = new ProbeStore(new MapPrefs());
        t.markRunning(KEY);
        t.record(KEY, false, "no Vulkan 1.3", null, false);
        assertEquals(ProbeStore.State.FAIL, t.get(KEY).state);
        t.markRunning("fp2|1|186f0393");
        t.record("fp2|1|186f0393", false, "decode too slow", null, true);
        assertEquals(ProbeStore.State.UNKNOWN, t.get("fp2|1|186f0393").state);
    }

    @Test
    public void aSecondStreamThatDiedInTheRendererTurnsThePassIntoAFail() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.record(KEY, true, null, null);
        s.rendererStarting();
        ProbeStore again = new ProbeStore(prefs);
        assertTrue(again.get(KEY).capable());
        again.rendererStarting();
        ProbeStore.Verdict v = new ProbeStore(prefs).get(KEY);
        assertEquals(ProbeStore.State.FAIL, v.state);
        assertTrue(v.reason.contains("renderer"));
        assertTrue(v.recheck);
        new ProbeStore(prefs).clear();
        assertEquals(ProbeStore.State.UNKNOWN, new ProbeStore(prefs).get(KEY).state);

        s.record(KEY, true, null, null);
        s.rendererStarting();
        s.rendererOk();
        s.rendererStarting();
        s.rendererOk();
        assertTrue(s.get(KEY).capable());
    }

    @Test
    public void rendererFailuresAreStrikesThatACheckForgets() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.record(KEY, true, null, "Adreno (TM) 750");
        s.rendererStarting();
        s.rendererFailed(KEY, s.streamPath(), "the PyroWave renderer failed during a stream");
        s.rendererOk();
        assertTrue(s.get(KEY).capable());
        s.rendererStarting();
        s.rendererOk();
        assertTrue(s.get(KEY).capable());
        s.rendererFailed("fp2|1|186f0393", null, "the PyroWave renderer failed during a stream");
        assertTrue(s.get(KEY).capable());

        s.rendererStarting();
        s.rendererFailed(KEY, s.streamPath(), "the PyroWave renderer failed during a stream");
        ProbeStore.Verdict v = s.get(KEY);
        assertEquals(ProbeStore.State.FAIL, v.state);
        assertEquals("the PyroWave renderer failed during a stream", v.reason);
        assertEquals("Adreno (TM) 750", v.detail);
        assertTrue(v.recheck);
        s.record(KEY, false, "no Vulkan 1.3", null);
        assertFalse(s.get(KEY).recheck);
        s.record(KEY, false, ProbeStore.RENDERER_DID_NOT_START, null);
        assertTrue(s.get(KEY).recheck);
        s.record(KEY, false, "the PyroWave renderer failed during a stream", null);
        assertEquals(ProbeStore.State.FAIL, s.get(KEY).state);
        assertTrue(s.get(KEY).recheck);
        s.markRunning(KEY);
        s.record(KEY, true, null, null);
        assertTrue(s.get(KEY).capable());
    }

    static PathChoice.PathResult ok(DecodePath p, long p95) {
        PathChoice.PathResult r = new PathChoice.PathResult(p);
        r.finished = true;
        r.checked = true;
        r.correct = true;
        r.marginDb = 4.5;
        r.p95Us = p95;
        r.realFrame = true;
        r.frameBytes = 388_800;
        return r;
    }

    static PathChoice.PathResult closer(DecodePath p, long p95) {
        PathChoice.PathResult r = ok(p, p95);
        r.agreement = p.other().label;
        return r;
    }

    static PathChoice.PathResult okEmptyFrame(DecodePath p, long p95) {
        PathChoice.PathResult r = ok(p, p95);
        r.realFrame = false;
        r.frameBytes = 8;
        return r;
    }

    static PathChoice.PathResult wrong(DecodePath p, String why) {
        PathChoice.PathResult r = new PathChoice.PathResult(p);
        r.finished = true;
        r.checked = true;
        r.marginDb = -9.1;
        r.wrong = why;
        return r;
    }

    static PathChoice.PathResult slow(DecodePath p, long p95) {
        PathChoice.PathResult r = ok(p, p95);
        r.slow = "decode too slow: p95 " + p95 / 1000.0 + " ms at 1080p (limit 8.333 ms)";
        r.retryable = true;
        return r;
    }

    @Test
    public void largerSizesAreStoredPerPathAndFollowTheChoice() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        assertEquals(-1, s.decodeTimes(KEY).p95Us(PyroModes.Tier.P2160));
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "Adreno (TM) 750");
        s.recordDecode(DecodePath.FRAGMENT, PyroModes.Tier.P1440, 8_000);
        s.recordDecode(DecodePath.FRAGMENT, PyroModes.Tier.P2160, 16_000);
        assertEquals(DecodePath.FRAGMENT, s.decodePath(KEY));
        assertEquals(8_000, s.decodeTimes(KEY).p95Us(PyroModes.Tier.P1440));
        s.pathStarted(KEY, DecodePath.COMPUTE);
        s.recordPath(KEY, DecodePath.FRAGMENT, closer(DecodePath.COMPUTE, 2_000), "ignored: the first detail stays");
        s.recordDecode(DecodePath.COMPUTE, PyroModes.Tier.P1440, 5_000);
        PathChoice.Choice c = s.finishPaths(KEY);
        assertEquals(DecodePath.COMPUTE, c.path);

        ProbeStore later = new ProbeStore(prefs);
        assertTrue(later.get(KEY).capable());
        assertEquals(DecodePath.COMPUTE, later.decodePath(KEY));
        assertTrue(later.get(KEY).detail.startsWith("Adreno (TM) 750; hint fragment; "));
        PyroModes.DecodeTimes d = later.decodeTimes(KEY);
        assertEquals(5_000, d.p95Us(PyroModes.Tier.P1440));
        assertEquals(-1, d.p95Us(PyroModes.Tier.P2160));
        assertEquals(-1, d.p95Us(PyroModes.Tier.P1080));
        assertEquals(-1, s.decodeTimes("fp2|1|186f0393").p95Us(PyroModes.Tier.P1440));
        assertNull(s.decodePath("fp2|1|186f0393"));
        s.rendererStarting();
        assertEquals(5_000, new ProbeStore(prefs).decodeTimes(KEY).p95Us(PyroModes.Tier.P1440));
        s.rendererStarting();
        assertEquals(DecodePath.FRAGMENT, new ProbeStore(prefs).decodePath(KEY));
        assertEquals(8_000, new ProbeStore(prefs).decodeTimes(KEY).p95Us(PyroModes.Tier.P1440));
    }

    @Test
    public void aCrashInTheHintedPathsSizesKeepsIts1080pPass() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.COMPUTE, ok(DecodePath.COMPUTE, 3_000), null);
        s.recordDecode(DecodePath.COMPUTE, PyroModes.Tier.P1440, 7_500);
        ProbeStore later = new ProbeStore(prefs);
        assertTrue(later.get(KEY).capable());
        assertEquals(DecodePath.COMPUTE, later.decodePath(KEY));
        assertEquals(7_500, later.decodeTimes(KEY).p95Us(PyroModes.Tier.P1440));
        assertEquals(-1, later.decodeTimes(KEY).p95Us(PyroModes.Tier.P2160));
        later.recordDecode(DecodePath.COMPUTE, PyroModes.Tier.P2160, -1);
        assertEquals(-1, later.decodeTimes(KEY).p95Us(PyroModes.Tier.P2160));
        later.markRunning(KEY);
        assertNull(later.skipPath());
        assertEquals(-1, later.decodeTimes(KEY).p95Us(PyroModes.Tier.P1440));
        later.recordPath(KEY, DecodePath.COMPUTE, ok(DecodePath.COMPUTE, 3_000), null);
        later.recordDecode(DecodePath.COMPUTE, PyroModes.Tier.P1440, 7_000);
        later.clear();
        assertEquals(-1, later.decodeTimes(KEY).p95Us(PyroModes.Tier.P1440));
        assertEquals(ProbeStore.State.UNKNOWN, later.get(KEY).state);
    }

    @Test
    public void hintedPassAndTheOtherPathCrashesOrHangs() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "Mali-G710");
        s.recordDecode(DecodePath.FRAGMENT, PyroModes.Tier.P1440, 9_000);
        s.pathStarted(KEY, DecodePath.COMPUTE);
        ProbeStore later = new ProbeStore(prefs);
        ProbeStore.Verdict v = later.get(KEY);
        assertEquals(ProbeStore.State.PASS, v.state);
        assertTrue(v.detail, v.detail.contains("compute: did not finish"));
        assertEquals(DecodePath.FRAGMENT, later.decodePath(KEY));
        assertEquals(9_000, later.decodeTimes(KEY).p95Us(PyroModes.Tier.P1440));
        assertEquals(1, prefs.getInt(ProbeStore.K_ATTEMPTS, 0));
        later.rendererStarting();
        later.rendererStarting();
        assertEquals(ProbeStore.State.FAIL, new ProbeStore(prefs).get(KEY).state);
        later.clear();
        later.markRunning(KEY);
        assertEquals(DecodePath.COMPUTE, later.skipPath());
        later.markRunning("fp2|1|186f0393");
        assertNull(later.skipPath());
    }

    @Test
    public void hintedFailsAndTheOtherPathCrashes() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, wrong(DecodePath.FRAGMENT, "Y top 31.9 dB < 41.0"), null);
        s.pathStarted(KEY, DecodePath.COMPUTE);
        for (int i = 0; i < 3; i++) {
            ProbeStore.Verdict v = new ProbeStore(prefs).get(KEY);
            assertEquals(ProbeStore.State.FAIL, v.state);
            assertTrue(v.reason, v.reason.contains("fragment path decodes wrong: Y top 31.9 dB < 41.0"));
            assertTrue(v.reason, v.reason.contains("compute path did not finish"));
            assertFalse(v.reason.contains("GPU check did not finish"));
            assertFalse(v.recheck);
        }
        assertEquals(1, prefs.getInt(ProbeStore.K_ATTEMPTS, 0));
        assertNull(new ProbeStore(prefs).decodePath(KEY));
    }

    @Test
    public void hintedSlowAndTheOtherPathCrashesTriesOnceMoreWithoutIt() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, slow(DecodePath.FRAGMENT, 9_000), null);
        s.pathStarted(KEY, DecodePath.COMPUTE);
        assertEquals(ProbeStore.State.UNKNOWN, new ProbeStore(prefs).get(KEY).state);
        ProbeStore again = new ProbeStore(prefs);
        again.markRunning(KEY);
        assertEquals(DecodePath.COMPUTE, again.skipPath());
        again.recordPath(KEY, DecodePath.FRAGMENT, slow(DecodePath.FRAGMENT, 9_500), null);
        PathChoice.Choice c = again.finishPaths(KEY);
        assertNull(c.path);
        ProbeStore.Verdict v = new ProbeStore(prefs).get(KEY);
        assertEquals(ProbeStore.State.FAIL, v.state);
        assertTrue(v.reason.contains("decode too slow"));
        again.markRunning(KEY);
        assertEquals(DecodePath.COMPUTE, again.skipPath());
        again.markRunning("fp2|1|186f0393");
        assertNull(again.skipPath());
    }

    @Test
    public void aFinalTimingFailureOffersCheckAgain() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        for (int attempt = 1; attempt <= ProbeStore.MAX_ATTEMPTS; attempt++) {
            ProbeStore.Verdict before = s.get(KEY);
            assertFalse(before.recheck);
            assertTrue(s.beginRun(KEY, false, skip -> true));
            s.recordPath(KEY, DecodePath.FRAGMENT, slow(DecodePath.FRAGMENT, 9_000), "GPU");
            s.pathStarted(KEY, DecodePath.COMPUTE);
            s.recordPath(KEY, DecodePath.FRAGMENT, slow(DecodePath.COMPUTE, 10_000), "GPU");
            s.finishPaths(KEY);
        }
        ProbeStore.Verdict v = s.get(KEY);
        assertEquals(ProbeStore.State.FAIL, v.state);
        assertTrue(v.reason, v.reason.contains("decode too slow"));
        assertTrue(v.recheck);
        assertTrue(v.slow);
        assertEquals(ProbeStore.State.FAIL, new ProbeStore(prefs).get(KEY).state);
        assertEquals(ProbeStore.MAX_ATTEMPTS, prefs.getInt(ProbeStore.K_ATTEMPTS, 0));

        assertTrue(s.beginRun(KEY, true, skip -> {
            assertNull(skip);
            return true;
        }));
        assertEquals(1, prefs.getInt(ProbeStore.K_ATTEMPTS, 0));
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
        s.recordPath(KEY, DecodePath.FRAGMENT, slow(DecodePath.FRAGMENT, 9_100), "GPU");
        s.finishPaths(KEY);
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
        s.beginRun(KEY, false, skip -> true);
        s.recordPath(KEY, DecodePath.FRAGMENT, slow(DecodePath.FRAGMENT, 9_200), "GPU");
        s.finishPaths(KEY);
        v = s.get(KEY);
        assertEquals(ProbeStore.State.FAIL, v.state);
        assertTrue(v.recheck && v.slow);
        assertTrue(v.reason, v.reason.contains("decode too slow"));

        MapPrefs crashed = new MapPrefs();
        ProbeStore c = new ProbeStore(crashed);
        for (int attempt = 1; attempt <= ProbeStore.MAX_ATTEMPTS; attempt++) {
            c.beginRun(KEY, false, skip -> true);
            c.recordPath(KEY, DecodePath.FRAGMENT, slow(DecodePath.FRAGMENT, 9_000), "GPU");
            if (attempt == 1) c.pathStarted(KEY, DecodePath.COMPUTE);
            else c.finishPaths(KEY);
        }
        assertTrue(c.get(KEY).recheck);
        assertTrue(c.beginRun(KEY, true, skip -> skip == DecodePath.COMPUTE));
        assertEquals(DecodePath.COMPUTE, c.skipPath());

        ProbeStore cut = new ProbeStore(new MapPrefs());
        for (int attempt = 1; attempt <= ProbeStore.MAX_ATTEMPTS; attempt++) {
            cut.beginRun(KEY, false, skip -> true);
            cut.recordPath(KEY, DecodePath.FRAGMENT, cutShort(DecodePath.FRAGMENT), "GPU");
            cut.finishPaths(KEY);
        }
        ProbeStore.Verdict cv = cut.get(KEY);
        assertEquals(ProbeStore.State.FAIL, cv.state);
        assertTrue(cv.reason, cv.reason.contains("the timing run was cut short"));
        assertTrue(cv.recheck && cv.slow);
        ProbeStore hs = new ProbeStore(new MapPrefs());
        hs.markRunning(KEY);
        hs.hang(KEY, PyroWaveNative.PATH_HINT);
        hs.beginRun(KEY, false, skip -> true);
        hs.recordPath(KEY, DecodePath.FRAGMENT, slow(DecodePath.FRAGMENT, 9_000), "GPU");
        hs.finishPaths(KEY);
        assertTrue(hs.get(KEY).recheck && hs.get(KEY).slow);

        ProbeStore f = new ProbeStore(new MapPrefs());
        f.markRunning(KEY);
        f.record(KEY, false, "no Vulkan 1.3", null, false);
        assertFalse(f.get(KEY).recheck);
        assertFalse(f.get(KEY).slow);
        ProbeStore w = new ProbeStore(new MapPrefs());
        w.markRunning(KEY);
        w.recordPath(KEY, DecodePath.FRAGMENT, wrong(DecodePath.FRAGMENT, "Y top 31.9 dB < 41.0"), null);
        w.pathStarted(KEY, DecodePath.COMPUTE);
        w.recordPath(KEY, DecodePath.FRAGMENT, wrong(DecodePath.COMPUTE, "U left 30.0 dB < 38.5"), null);
        w.finishPaths(KEY);
        assertEquals(ProbeStore.State.FAIL, w.get(KEY).state);
        assertFalse(w.get(KEY).recheck);
        ProbeStore h = new ProbeStore(new MapPrefs());
        h.markRunning(KEY);
        h.hang(KEY, PyroWaveNative.PATH_HINT);
        h.markRunning(KEY);
        h.markRunning(KEY);
        assertEquals(ProbeStore.State.FAIL, h.get(KEY).state);
        assertFalse(h.get(KEY).recheck);
        assertFalse(h.get(KEY).slow);
        ProbeStore r = new ProbeStore(new MapPrefs());
        r.markRunning(KEY);
        r.record(KEY, false, ProbeStore.RENDERER_DID_NOT_START, null);
        assertTrue(r.get(KEY).recheck);
        assertFalse(r.get(KEY).slow);
    }

    @Test
    public void anEarlierTimingFailureLeavesNothingBehind() {
        ProbeStore w = slowOnce();
        w.recordPath(KEY, DecodePath.FRAGMENT, wrong(DecodePath.FRAGMENT, "Y top 31.9 dB < 41.0"), "GPU");
        w.pathStarted(KEY, DecodePath.COMPUTE);
        w.recordPath(KEY, DecodePath.FRAGMENT, wrong(DecodePath.COMPUTE, "U left 30.0 dB < 38.5"), "GPU");
        w.finishPaths(KEY);
        ProbeStore.Verdict v = w.get(KEY);
        assertEquals(ProbeStore.State.FAIL, v.state);
        assertFalse(v.reason, v.reason.contains("too slow"));
        assertFalse(v.recheck);
        assertFalse(v.slow);
        ProbeStore f = slowOnce();
        f.record(KEY, false, "no Vulkan 1.3", null, false);
        assertEquals("no Vulkan 1.3", f.get(KEY).reason);
        assertFalse(f.get(KEY).recheck);
        assertFalse(f.get(KEY).slow);
        ProbeStore s = slowOnce();
        s.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "GPU");
        s.finishPaths(KEY);
        assertTrue(s.get(KEY).capable());
        for (int i = 0; i < ProbeStore.MAX_ATTEMPTS; i++) {
            s.rendererStarting(DecodePath.FRAGMENT);
            s.rendererFailed(KEY, DecodePath.FRAGMENT, ProbeStore.RENDERER_FAILED);
        }
        v = s.get(KEY);
        assertEquals(ProbeStore.State.FAIL, v.state);
        assertTrue(v.recheck);
        assertFalse(v.slow);
        ProbeStore d = slowOnce();
        d.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "GPU");
        d.finishPaths(KEY);
        d.record(KEY, false, ProbeStore.RENDERER_DID_NOT_START, null);
        assertTrue(d.get(KEY).recheck);
        assertFalse(d.get(KEY).slow);
    }

    private static ProbeStore slowOnce() {
        ProbeStore s = new ProbeStore(new MapPrefs());
        s.beginRun(KEY, false, skip -> true);
        s.recordPath(KEY, DecodePath.FRAGMENT, slow(DecodePath.FRAGMENT, 9_000), "GPU");
        s.finishPaths(KEY);
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
        assertTrue(s.beginRun(KEY, false, skip -> true));
        return s;
    }

    static PathChoice.PathResult cutShort(DecodePath p) {
        PathChoice.PathResult r = ok(p, 4_000);
        r.slow = "the timing run was cut short: 7 of 30 decodes in its time budget";
        r.retryable = true;
        return r;
    }

    @Test
    public void hintedFailsAndTheOtherPathPasses() {
        ProbeStore s = new ProbeStore(new MapPrefs());
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, wrong(DecodePath.FRAGMENT, "U left 30.2 dB < 40.0"), null);
        assertEquals(ProbeStore.State.FAIL, s.get(KEY).state);
        s.pathStarted(KEY, DecodePath.COMPUTE);
        s.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.COMPUTE, 6_000), null);
        s.recordDecode(DecodePath.COMPUTE, PyroModes.Tier.P1440, 11_000);
        s.finishPaths(KEY);
        assertTrue(s.get(KEY).capable());
        assertEquals(DecodePath.COMPUTE, s.decodePath(KEY));
        assertEquals(11_000, s.decodeTimes(KEY).p95Us(PyroModes.Tier.P1440));
    }

    @Test
    public void hintedPassesAndTheOtherPathFails() {
        ProbeStore s = new ProbeStore(new MapPrefs());
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.COMPUTE, ok(DecodePath.COMPUTE, 6_000), null);
        s.pathStarted(KEY, DecodePath.FRAGMENT);
        PathChoice.PathResult unmet = new PathChoice.PathResult(DecodePath.FRAGMENT);
        unmet.finished = true;
        unmet.wrong = "can't run here: no R16G16_SFLOAT render targets (fragment path)";
        s.recordPath(KEY, DecodePath.COMPUTE, unmet, null);
        s.finishPaths(KEY);
        assertTrue(s.get(KEY).capable());
        assertEquals(DecodePath.COMPUTE, s.decodePath(KEY));
    }

    @Test
    public void pathResultsOnlyCountForTheRunningKey() {
        ProbeStore s = new ProbeStore(new MapPrefs());
        s.recordPath(KEY, DecodePath.COMPUTE, ok(DecodePath.COMPUTE, 6_000), null);
        s.pathStarted(KEY, DecodePath.FRAGMENT);
        assertNull(s.finishPaths(KEY));
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
        s.markRunning(KEY);
        s.recordPath("fp2|1|186f0393", DecodePath.COMPUTE, ok(DecodePath.COMPUTE, 6_000), null);
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
        s.recordPath(KEY, DecodePath.COMPUTE, ok(DecodePath.COMPUTE, 6_000), null);
        s.finishPaths(KEY);
        s.recordPath(KEY, DecodePath.COMPUTE, wrong(DecodePath.FRAGMENT, "late"), null);
        assertTrue(s.get(KEY).capable());
        s.record(KEY, true, null, null);
        assertTrue(s.get(KEY).capable());
        assertEquals(DecodePath.COMPUTE, s.decodePath(KEY));
        s.markRunning(KEY);
        s.record(KEY, true, null, null);
        assertNull(s.decodePath(KEY));
    }

    @Test
    public void anOlderProbesVerdictAndSizesAreNotRead() {
        MapPrefs prefs = new MapPrefs();
        String old = "OnePlus/CPH2581/OP5929L1:14/UKQ1/1:user/release-keys|1|186f0393|sizes2";
        prefs.putString(ProbeStore.K_KEY, old);
        prefs.putString(ProbeStore.K_STATE, ProbeStore.PASS);
        prefs.putInt(ProbeStore.K_DECODE + "2560x1440", 8_000);
        prefs.putBoolean(ProbeStore.K_SIZES_RUNNING, true);
        ProbeStore s = new ProbeStore(prefs);
        String now = PyroCapability.cacheKey("OnePlus/CPH2581/OP5929L1:14/UKQ1/1:user/release-keys", 1, "186f0393", "lib");
        assertEquals(ProbeStore.State.UNKNOWN, s.get(now).state);
        assertNull(s.decodePath(now));
        s.markRunning(now);
        assertFalse(prefs.contains(ProbeStore.K_DECODE + "2560x1440"));
        assertFalse(prefs.contains(ProbeStore.K_SIZES_RUNNING));
    }

    @Test
    public void aBuildWithoutTheReferenceFrameIsNotKeptAndUsesNoAttempts() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        for (int i = 0; i < 3; i++) {
            s.markRunning(KEY);
            s.record(KEY, false, ProbeStore.NO_REFERENCE, "Adreno (TM) 750");
            assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
            assertFalse(s.get(KEY).capable());
        }
        assertEquals(0, prefs.getInt(ProbeStore.K_ATTEMPTS, 0));
        s.markRunning(KEY);
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
    }

    @Test
    public void aHangGetsOneMoreRunThanACrash() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.hang(KEY, PyroWaveNative.PATH_HINT);
        s.markRunning(KEY);
        s.hang(KEY, PyroWaveNative.PATH_HINT);
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
        s.markRunning(KEY);
        s.hang(KEY, PyroWaveNative.PATH_HINT);
        ProbeStore.Verdict v = s.get(KEY);
        assertEquals(ProbeStore.State.FAIL, v.state);
        assertTrue(v.reason.contains("did not finish"));
        ProbeStore t = new ProbeStore(new MapPrefs());
        t.hang(KEY, PyroWaveNative.PATH_HINT);
        t.markRunning(KEY);
        t.markRunning(KEY);
        assertEquals(ProbeStore.State.FAIL, t.get(KEY).state);
    }

    static ProbeStore choseTheOtherPath(MapPrefs prefs, boolean hintedUsable) {
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, hintedUsable ? ok(DecodePath.FRAGMENT, 4_000)
                : wrong(DecodePath.FRAGMENT, "Y top 31.9 dB < 41.0"), "GPU");
        s.recordDecode(DecodePath.FRAGMENT, PyroModes.Tier.P1440, 7_000);
        s.pathStarted(KEY, DecodePath.COMPUTE);
        s.recordDecode(DecodePath.COMPUTE, PyroModes.Tier.P1440, 5_000);
        s.recordPath(KEY, DecodePath.FRAGMENT, closer(DecodePath.COMPUTE, 2_000), "GPU");
        s.finishPaths(KEY);
        assertEquals(DecodePath.COMPUTE, s.decodePath(KEY));
        return s;
    }

    @Test
    public void streamsThatDieOnTheChosenOtherPathSwitchToTheHint() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = choseTheOtherPath(prefs, true);
        s.rendererStarting();
        s.rendererStarting();
        ProbeStore later = new ProbeStore(prefs);
        assertTrue(later.get(KEY).capable());
        assertEquals(DecodePath.FRAGMENT, later.decodePath(KEY));
        later.rendererStarting();
        assertEquals(0, prefs.getInt(ProbeStore.K_STRIKES, 0));
        assertEquals(DecodePath.FRAGMENT, later.decodePath(KEY));
        assertEquals(7_000, later.decodeTimes(KEY).p95Us(PyroModes.Tier.P1440));
        assertTrue(later.get(KEY).detail.contains("compute path dropped after streams failed on it"));
        later.rendererOk();
        assertEquals(DecodePath.COMPUTE, later.skipPath());
        later.clear();
        later.markRunning(KEY);
        assertNull(later.skipPath());
        later.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "GPU");
        later.pathStarted(KEY, DecodePath.COMPUTE);
        later.recordPath(KEY, DecodePath.FRAGMENT, wrong(DecodePath.COMPUTE, "V whole 12.0 dB < 32.0"), "GPU");
        later.finishPaths(KEY);
        later.rendererStarting();
        later.rendererFailed(KEY, later.streamPath(), ProbeStore.RENDERER_FAILED);
        later.rendererStarting();
        later.rendererFailed(KEY, later.streamPath(), ProbeStore.RENDERER_FAILED);
        assertEquals(ProbeStore.State.FAIL, later.get(KEY).state);
    }

    @Test
    public void strikesAreChargedToThePathTheStreamRanOn() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.COMPUTE, ok(DecodePath.COMPUTE, 4_000), "GPU");
        s.recordDecode(DecodePath.COMPUTE, PyroModes.Tier.P2160, 15_000);
        s.pathStarted(KEY, DecodePath.FRAGMENT);
        s.recordDecode(DecodePath.FRAGMENT, PyroModes.Tier.P2160, 8_000);
        s.recordPath(KEY, DecodePath.COMPUTE, closer(DecodePath.FRAGMENT, 2_000), "GPU");
        s.finishPaths(KEY);
        DecodePath p1 = s.decodePath(KEY);
        assertEquals(DecodePath.FRAGMENT, p1);
        s.rendererStarting(p1);
        s.rendererFailed(KEY, s.streamPath(), ProbeStore.RENDERER_FAILED);
        assertEquals(DecodePath.FRAGMENT, s.decodePath(KEY));
        assertEquals(8_000, s.decodeTimes(KEY).p95Us(PyroModes.Tier.P2160));
        DecodePath p2 = s.decodePath(KEY);
        s.rendererStarting(p2);
        assertEquals(DecodePath.FRAGMENT, p2);
        assertEquals(DecodePath.COMPUTE, s.decodePath(KEY));
        assertEquals(15_000, s.decodeTimes(KEY).p95Us(PyroModes.Tier.P2160));
        DecodePath p3 = s.decodePath(KEY);
        s.rendererStarting(p3);
        assertEquals(DecodePath.COMPUTE, p3);
        assertEquals(DecodePath.FRAGMENT, s.skipPath());
        assertEquals(ProbeStore.SKIP_STREAMS, prefs.getString(ProbeStore.K_SKIP_REASON, null));
        assertEquals(DecodePath.COMPUTE, s.decodePath(KEY));
        assertTrue(s.get(KEY).capable());
    }

    @Test
    public void aCrashOfAStreamOnTheInterimVerdictIsNotChargedToTheChosenPath() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "GPU");
        s.rendererStarting(s.decodePath(KEY));
        s.pathStarted(KEY, DecodePath.COMPUTE);
        s.recordPath(KEY, DecodePath.FRAGMENT, closer(DecodePath.COMPUTE, 2_000), "GPU");
        s.finishPaths(KEY);
        assertEquals(DecodePath.COMPUTE, s.decodePath(KEY));
        s.rendererStarting(s.decodePath(KEY));
        s.rendererFailed(KEY, s.streamPath(), ProbeStore.RENDERER_FAILED);
        assertEquals(DecodePath.COMPUTE, s.decodePath(KEY));
        assertNull(s.skipPath());
        assertTrue(s.get(KEY).capable());
        s.rendererStarting(s.decodePath(KEY));
        s.rendererFailed(KEY, s.streamPath(), ProbeStore.RENDERER_FAILED);
        assertEquals(DecodePath.FRAGMENT, s.decodePath(KEY));
    }

    @Test
    public void aPathReadAsCrashedThatThenFinishesIsNotDropped() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        PathChoice.PathResult slowFragment = wrong(DecodePath.FRAGMENT, "Y top 31.9 dB < 41.0");
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, slowFragment, "GPU");
        s.pathStarted(KEY, DecodePath.COMPUTE);
        ProbeStore n = new ProbeStore(prefs);
        n.markRunning(KEY);
        assertEquals(DecodePath.COMPUTE, n.skipPath());
        n.recordPath(KEY, DecodePath.FRAGMENT, slowFragment, "GPU");
        n.pathStarted(KEY, DecodePath.COMPUTE);
        n.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.COMPUTE, 3_000), "GPU");
        n.finishPaths(KEY);
        ProbeStore.Verdict v = n.get(KEY);
        assertEquals(ProbeStore.State.PASS, v.state);
        assertEquals(DecodePath.COMPUTE, n.decodePath(KEY));
        assertFalse(v.detail, v.detail.contains("dropped"));
        assertNull(n.skipPath());
    }

    @Test
    public void checkAgainKeepsAPathTheProbeDiedInAndRetestsOneStreamsDropped() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "GPU");
        s.pathStarted(KEY, DecodePath.COMPUTE);
        s.clear();
        s.markRunning(KEY);
        assertEquals(DecodePath.COMPUTE, s.skipPath());
        assertEquals(ProbeStore.SKIP_PROBE, prefs.getString(ProbeStore.K_SKIP_REASON, null));
        s.clear();
        s.markRunning(KEY);
        assertEquals(DecodePath.COMPUTE, s.skipPath());

        ProbeStore t = choseTheOtherPath(new MapPrefs(), true);
        t.rendererStarting();
        t.rendererDidNotStart(KEY, t.streamPath());
        assertEquals(DecodePath.COMPUTE, t.skipPath());
        t.clear();
        t.markRunning(KEY);
        assertNull(t.skipPath());
    }

    @Test
    public void onlyTheHintedPathsHangsGetAnExtraRun() {
        for (int code : new int[] {DecodePath.COMPUTE.code, DecodePath.FRAGMENT.code, PyroWaveNative.PATH_HINT}) {
            ProbeStore s = new ProbeStore(new MapPrefs());
            s.markRunning(KEY);
            s.recordPath(KEY, DecodePath.FRAGMENT, slow(DecodePath.FRAGMENT, 30_000), "GPU");
            s.pathStarted(KEY, DecodePath.COMPUTE);
            s.hang(KEY, code);
            assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
            s.markRunning(KEY);
            ProbeStore.State expected = code == DecodePath.COMPUTE.code ? ProbeStore.State.FAIL : ProbeStore.State.UNKNOWN;
            assertEquals("hang in path " + code, expected, s.get(KEY).state);
        }
        ProbeStore t = new ProbeStore(new MapPrefs());
        t.markRunning(KEY);
        t.hang(KEY, DecodePath.COMPUTE.code);
        t.markRunning(KEY);
        assertEquals(ProbeStore.State.UNKNOWN, t.get(KEY).state);
    }

    @Test
    public void aStreamsFailureIsChargedToItsPlannedPathNotTheOneChosenSince() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "GPU");
        DecodePath planned = s.decodePath(KEY);
        assertEquals(DecodePath.FRAGMENT, planned);
        s.rendererStarting(planned);
        s.rendererOk();
        s.pathStarted(KEY, DecodePath.COMPUTE);
        s.recordPath(KEY, DecodePath.FRAGMENT, closer(DecodePath.COMPUTE, 2_000), "GPU");
        s.finishPaths(KEY);
        s.rendererFailed(KEY, planned, ProbeStore.RENDERER_FAILED);
        assertEquals(0, prefs.getInt(ProbeStore.strikesKey("compute"), 0));
        assertEquals(1, prefs.getInt(ProbeStore.strikesKey("fragment"), 0));
        DecodePath p2 = s.decodePath(KEY);
        assertEquals(DecodePath.COMPUTE, p2);
        s.rendererStarting(p2);
        s.rendererFailed(KEY, p2, ProbeStore.RENDERER_FAILED);
        assertEquals(DecodePath.COMPUTE, s.decodePath(KEY));
        assertNull(s.skipPath());
    }

    @Test
    public void strikesOnAPathNotChosenNeverDropTheChosenOne() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = choseTheOtherPath(prefs, true);
        s.rendererFailed(KEY, DecodePath.FRAGMENT, ProbeStore.RENDERER_FAILED);
        s.rendererFailed(KEY, DecodePath.FRAGMENT, ProbeStore.RENDERER_FAILED);
        s.rendererFailed(KEY, DecodePath.FRAGMENT, ProbeStore.RENDERER_FAILED);
        assertEquals(DecodePath.COMPUTE, s.decodePath(KEY));
        assertNull(s.skipPath());
        assertTrue(s.get(KEY).capable());
        assertEquals(3, prefs.getInt(ProbeStore.strikesKey("fragment"), 0));
    }

    @Test
    public void aRendererThatCannotStartOnAPathNoLongerChosenLeavesTheVerdict() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = choseTheOtherPath(prefs, true);
        s.rendererStarting(DecodePath.FRAGMENT);
        s.rendererDidNotStart(KEY, DecodePath.FRAGMENT);
        assertTrue(s.get(KEY).capable());
        assertEquals(DecodePath.COMPUTE, s.decodePath(KEY));
        assertEquals(1, prefs.getInt(ProbeStore.strikesKey("fragment"), 0));
        assertFalse(prefs.getBoolean(ProbeStore.K_RENDERER, false));
        ProbeStore t = new ProbeStore(new MapPrefs());
        t.markRunning(KEY);
        t.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "GPU");
        t.finishPaths(KEY);
        t.rendererStarting(DecodePath.COMPUTE);
        t.rendererDidNotStart(KEY, DecodePath.COMPUTE);
        assertTrue(t.get(KEY).capable());
        assertEquals(DecodePath.FRAGMENT, t.decodePath(KEY));
        assertEquals(DecodePath.COMPUTE, t.skipPath());
    }

    @Test
    public void aSkipWithoutAReasonCountsAsAStreamsDrop() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = choseTheOtherPath(prefs, true);
        prefs.putString(ProbeStore.K_SKIP, "compute");
        prefs.putString(ProbeStore.K_SKIP_KEY, KEY);
        prefs.remove(ProbeStore.K_CHOSEN);
        assertEquals(DecodePath.FRAGMENT, s.decodePath(KEY));
        s.markRunning(KEY);
        assertEquals(DecodePath.COMPUTE, s.skipPath());
        s.clear();
        s.markRunning(KEY);
        assertNull(s.skipPath());
    }

    @Test
    public void renderFailuresOnTheLastUsablePathFailPyroWave() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = choseTheOtherPath(prefs, false);
        s.rendererStarting();
        s.rendererFailed(KEY, s.streamPath(), ProbeStore.RENDERER_FAILED);
        s.rendererStarting();
        s.rendererFailed(KEY, s.streamPath(), ProbeStore.RENDERER_FAILED);
        ProbeStore.Verdict v = s.get(KEY);
        assertEquals(ProbeStore.State.FAIL, v.state);
        assertTrue(v.recheck);
    }

    @Test
    public void aRendererThatCannotStartOnTheOtherPathSwitchesToTheHint() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = choseTheOtherPath(prefs, true);
        s.rendererStarting();
        s.rendererDidNotStart(KEY, s.streamPath());
        assertTrue(s.get(KEY).capable());
        assertEquals(DecodePath.FRAGMENT, s.decodePath(KEY));
        assertFalse(prefs.getBoolean(ProbeStore.K_RENDERER, false));
        s.rendererStarting();
        s.rendererDidNotStart(KEY, s.streamPath());
        ProbeStore.Verdict v = s.get(KEY);
        assertEquals(ProbeStore.State.FAIL, v.state);
        assertEquals(ProbeStore.RENDERER_DID_NOT_START, v.reason);
        assertTrue(v.recheck);
    }

    @Test
    public void finishingTheProbeKeepsTheCrashMarkOfAStreamOnTheInterimVerdict() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "GPU");
        s.rendererStarting();
        s.pathStarted(KEY, DecodePath.COMPUTE);
        s.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.COMPUTE, 3_900), "GPU");
        s.finishPaths(KEY);
        assertTrue(prefs.getBoolean(ProbeStore.K_RENDERER, false));
    }

    @Test
    public void aPassWhoseChosenPathWasNotWrittenTakesItFromTheResults() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = choseTheOtherPath(prefs, false);
        prefs.remove(ProbeStore.K_CHOSEN);
        assertEquals(DecodePath.COMPUTE, new ProbeStore(prefs).decodePath(KEY));
    }

    @Test
    public void aRefusedStartKeepsThePreviousVerdict() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = choseTheOtherPath(prefs, true);
        int attempts = prefs.getInt(ProbeStore.K_ATTEMPTS, 0);
        assertFalse(s.beginRun(KEY, true, skip -> false));
        assertTrue(s.get(KEY).capable());
        assertEquals(DecodePath.COMPUTE, s.decodePath(KEY));
        assertEquals(attempts, prefs.getInt(ProbeStore.K_ATTEMPTS, 0));
        DecodePath[] handed = new DecodePath[1];
        assertTrue(s.beginRun(KEY, true, skip -> {
            handed[0] = skip;
            return true;
        }));
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
        assertEquals(1, prefs.getInt(ProbeStore.K_ATTEMPTS, 0));
        assertNull(handed[0]);
    }

    @Test
    public void theSkipHandedToTheProbeIsTheOneMarkRunningStores() {
        for (boolean fresh : new boolean[] {false, true}) {
            MapPrefs prefs = new MapPrefs();
            ProbeStore s = new ProbeStore(prefs);
            s.markRunning(KEY);
            s.recordPath(KEY, DecodePath.FRAGMENT, slow(DecodePath.FRAGMENT, 9_000), "GPU");
            s.pathStarted(KEY, DecodePath.COMPUTE);
            DecodePath[] handed = new DecodePath[1];
            s.beginRun(KEY, fresh, skip -> {
                handed[0] = skip;
                return true;
            });
            assertEquals(DecodePath.COMPUTE, handed[0]);
            assertEquals(handed[0], s.skipPath());
        }
        for (boolean fresh : new boolean[] {false, true}) {
            ProbeStore t = choseTheOtherPath(new MapPrefs(), true);
            t.rendererStarting(DecodePath.COMPUTE);
            t.rendererDidNotStart(KEY, DecodePath.COMPUTE);
            DecodePath[] handed = new DecodePath[1];
            t.beginRun(KEY, fresh, skip -> {
                handed[0] = skip;
                return true;
            });
            assertEquals(fresh ? null : DecodePath.COMPUTE, handed[0]);
            assertEquals(handed[0], t.skipPath());
        }
    }

    @Test
    public void theHintedPathHasOneStrikeCounterWhateverItIsCalled() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "GPU");
        s.finishPaths(KEY);
        s.rendererFailed(KEY, null, ProbeStore.RENDERER_FAILED);
        s.rendererFailed(KEY, DecodePath.FRAGMENT, ProbeStore.RENDERER_FAILED);
        assertEquals(2, prefs.getInt(ProbeStore.strikesKey("fragment"), 0));
        assertEquals(0, prefs.getInt(ProbeStore.strikesKey(ProbeStore.HINTED), 0));
        assertEquals(ProbeStore.State.FAIL, s.get(KEY).state);
    }

    @Test
    public void aPlanSnapshotIsCapableOnlyWithAPath() {
        ProbeStore s = choseTheOtherPath(new MapPrefs(), true);
        ProbeStore.Snapshot snap = s.snapshot(KEY);
        assertTrue(snap.capable);
        assertEquals(DecodePath.COMPUTE, snap.path);
        assertEquals(5_000, snap.decode.p95Us(PyroModes.Tier.P1440));
        ProbeStore t = new ProbeStore(new MapPrefs());
        t.record(KEY, true, null, null);
        assertTrue(t.get(KEY).capable());
        assertFalse(t.snapshot(KEY).capable);
        assertNull(t.snapshot(KEY).path);
        assertFalse(new ProbeStore(new MapPrefs()).snapshot(KEY).capable);
    }

    @Test
    public void theSkipHandedToTheProbeMatchesTheStoreInRandomStates() {
        String[] keys = {null, "A", "B"};
        String[] labels = {null, "compute", "fragment"};
        String[] reasons = {null, ProbeStore.SKIP_PROBE, ProbeStore.SKIP_STREAMS};
        java.util.Random r = new java.util.Random(1);
        for (int i = 0; i < 400; i++) {
            MapPrefs base = new MapPrefs();
            String k = keys[r.nextInt(3)];
            if (k != null) base.map.put(ProbeStore.K_KEY, k);
            String sk = keys[r.nextInt(3)];
            if (sk != null) base.map.put(ProbeStore.K_SKIP_KEY, sk);
            String sl = labels[r.nextInt(3)];
            if (sl != null) base.map.put(ProbeStore.K_SKIP, sl);
            String sr = reasons[r.nextInt(3)];
            if (sr != null) base.map.put(ProbeStore.K_SKIP_REASON, sr);
            for (DecodePath d : DecodePath.values()) {
                int c = r.nextInt(3);
                if (c == 0) continue;
                PathChoice.PathResult pr = new PathChoice.PathResult(d);
                pr.finished = c == 2;
                base.map.put(ProbeStore.K_PATH + d.label, pr.encode());
            }
            if (r.nextBoolean()) base.map.put(ProbeStore.K_HINT, labels[1 + r.nextInt(2)]);
            String key = r.nextBoolean() ? "A" : "B";
            boolean fresh = r.nextBoolean();
            String state = base.map.toString();

            MapPrefs p = copy(base);
            ProbeStore s = new ProbeStore(p);
            DecodePath[] handed = new DecodePath[1];
            assertTrue(s.beginRun(key, fresh, d -> {
                handed[0] = d;
                return true;
            }));
            assertEquals(state, handed[0], s.skipPath());
            if (handed[0] != null) assertEquals(state, key, p.getString(ProbeStore.K_SKIP_KEY, null));
            if (fresh) {
                MapPrefs q = copy(base);
                ProbeStore t = new ProbeStore(q);
                t.clear();
                t.markRunning(key);
                assertEquals(state, t.skipPath(), s.skipPath());
                assertEquals(state, q.getString(ProbeStore.K_SKIP_REASON, null), p.getString(ProbeStore.K_SKIP_REASON, null));
            }
        }
    }

    static MapPrefs copy(MapPrefs from) {
        MapPrefs to = new MapPrefs();
        to.map.putAll(from.map);
        return to;
    }

    static final class OpPrefs implements ca.pyrovision.tv.settings.Prefs {
        final MapPrefs inner;
        final java.util.List<Object[]> ops = new java.util.ArrayList<>();

        OpPrefs(MapPrefs inner) {
            this.inner = inner;
        }

        @Override public boolean contains(String key) { return inner.contains(key); }
        @Override public String getString(String key, String def) { return inner.getString(key, def); }
        @Override public int getInt(String key, int def) { return inner.getInt(key, def); }
        @Override public boolean getBoolean(String key, boolean def) { return inner.getBoolean(key, def); }
        @Override public void putString(String key, String value) { ops.add(new Object[] {key, value}); inner.putString(key, value); }
        @Override public void putInt(String key, int value) { ops.add(new Object[] {key, value}); inner.putInt(key, value); }
        @Override public void putBoolean(String key, boolean value) { ops.add(new Object[] {key, value}); inner.putBoolean(key, value); }
        @Override public void remove(String key) { ops.add(new Object[] {key, null}); inner.remove(key); }

        static void apply(MapPrefs to, Object[] op) {
            String k = (String) op[0];
            if (op[1] == null) to.remove(k);
            else if (op[1] instanceof Integer) to.putInt(k, (Integer) op[1]);
            else if (op[1] instanceof Boolean) to.putBoolean(k, (Boolean) op[1]);
            else to.putString(k, (String) op[1]);
        }
    }

    static MapPrefs passedAfter(String key, int attempts) {
        MapPrefs base = new MapPrefs();
        ProbeStore p = new ProbeStore(base);
        for (int i = 0; i < attempts; i++) p.markRunning(key);
        p.recordPath(key, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "GPU");
        p.recordDecode(DecodePath.FRAGMENT, PyroModes.Tier.P1440, 7_000);
        p.finishPaths(key);
        return base;
    }

    @Test
    public void aStartCutAfterAnyWriteNeverReadsOldDataForTheNewKey() {
        String old = "fp-old|1|186f0393";
        for (int attempts = 1; attempts <= 2; attempts++) {
            Object[][] cases = {{old, KEY, false, false}, {old, KEY, false, true}, {KEY, KEY, true, false}, {KEY, KEY, false, false}};
            for (Object[] c : cases) {
                String from = (String) c[0], to = (String) c[1];
                boolean fresh = (Boolean) c[2], crashed = (Boolean) c[3];
                MapPrefs base;
                if (crashed) {
                    base = new MapPrefs();
                    ProbeStore p = new ProbeStore(base);
                    for (int i = 0; i < attempts; i++) p.markRunning(from);
                    p.recordPath(from, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "GPU");
                    p.pathStarted(from, DecodePath.COMPUTE);
                } else {
                    base = passedAfter(from, attempts);
                }
                ProbeStore.Verdict was = new ProbeStore(copy(base)).get(to);

                OpPrefs rec = new OpPrefs(copy(base));
                new ProbeStore(rec).beginRun(to, fresh, skip -> true);
                assertEquals(ProbeStore.K_STATE, rec.ops.get(0)[0]);
                assertEquals(ProbeStore.K_ATTEMPTS, rec.ops.get(1)[0]);
                assertEquals(ProbeStore.K_HINT, rec.ops.get(2)[0]);
                int keyAt = -1;
                for (int i = 0; i < rec.ops.size(); i++) {
                    if (ProbeStore.K_KEY.equals(rec.ops.get(i)[0])) keyAt = i;
                }
                if (!from.equals(to) || fresh) {
                    java.util.List<String> before = new java.util.ArrayList<>();
                    for (int i = 0; i < keyAt; i++) {
                        if (rec.ops.get(i)[1] == null) before.add((String) rec.ops.get(i)[0]);
                    }
                    for (DecodePath d : DecodePath.values()) assertTrue(d.label, before.contains(ProbeStore.K_PATH + d.label));
                    assertTrue(before.contains(ProbeStore.K_HANGS));
                }
                for (int n = 0; n <= rec.ops.size(); n++) {
                    MapPrefs cut = copy(base);
                    for (int i = 0; i < n; i++) OpPrefs.apply(cut, rec.ops.get(i));
                    ProbeStore s = new ProbeStore(cut);
                    ProbeStore.Verdict v = s.get(to);
                    ProbeStore.Snapshot snap = s.snapshot(to);
                    String at = from + "->" + to + " fresh=" + fresh + " crashed=" + crashed + " attempts=" + attempts
                            + " cut " + n + ": " + v;
                    if (!from.equals(to)) {
                        assertEquals(at, ProbeStore.State.UNKNOWN, v.state);
                        assertFalse(at, snap.capable);
                        assertEquals(at, -1, snap.decode.p95Us(PyroModes.Tier.P1440));
                        assertNull(at, s.nextSkipPath(to));
                    } else if (n <= 2) {
                        assertEquals(at, was.state, v.state);
                        assertEquals(at, DecodePath.FRAGMENT, snap.path);
                    } else if (fresh) {
                        assertEquals(at, ProbeStore.State.UNKNOWN, v.state);
                    } else {
                        assertFalse(at, snap.capable);
                        assertTrue(at, v.state == ProbeStore.State.UNKNOWN
                                || (v.state == ProbeStore.State.FAIL && v.reason.contains("did not finish")));
                    }
                }
            }
        }
    }

    @Test
    public void aFinishedResultOfAnExpiredRunLiftsOnlyItsProbeSkip() {
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.markRunning(KEY);
        s.recordPath(KEY, DecodePath.FRAGMENT, ok(DecodePath.FRAGMENT, 4_000), "GPU");
        s.pathStarted(KEY, DecodePath.COMPUTE);
        assertTrue(s.beginRun(KEY, true, skip -> skip == DecodePath.COMPUTE));
        assertEquals(DecodePath.COMPUTE, s.skipPath());
        s.liftProbeSkip(KEY, DecodePath.FRAGMENT);
        assertEquals(DecodePath.COMPUTE, s.skipPath());
        s.liftProbeSkip("fp2|1|186f0393", DecodePath.COMPUTE);
        assertEquals(DecodePath.COMPUTE, s.skipPath());
        s.liftProbeSkip(KEY, DecodePath.COMPUTE);
        assertNull(s.skipPath());
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
        s.markRunning(KEY);
        assertNull(s.skipPath());
        ProbeStore t = choseTheOtherPath(new MapPrefs(), true);
        t.rendererStarting(DecodePath.COMPUTE);
        t.rendererDidNotStart(KEY, DecodePath.COMPUTE);
        t.liftProbeSkip(KEY, DecodePath.COMPUTE);
        assertEquals(DecodePath.COMPUTE, t.skipPath());
    }

    @Test
    public void aPaths3ChoiceIsNotReadByPaths4() {
        MapPrefs prefs = new MapPrefs();
        String fp = "OnePlus/CPH2581/OP5929L1:15/AP3A/1:user/release-keys";
        String paths3 = fp + "|1|186f0393|paths3";
        ProbeStore old = new ProbeStore(prefs);
        old.markRunning(paths3);
        old.recordPath(paths3, DecodePath.FRAGMENT, okEmptyFrame(DecodePath.FRAGMENT, 3_650), "Adreno (TM) 750");
        old.pathStarted(paths3, DecodePath.COMPUTE);
        old.recordDecode(DecodePath.COMPUTE, PyroModes.Tier.P1440, 2_400);
        PathChoice.PathResult compute = okEmptyFrame(DecodePath.COMPUTE, 1_360);
        prefs.putString(ProbeStore.K_PATH + "compute", compute.encode());
        prefs.putString(ProbeStore.K_STATE, ProbeStore.PASS);
        prefs.putString(ProbeStore.K_CHOSEN, "compute");
        assertEquals(DecodePath.COMPUTE, new ProbeStore(prefs).decodePath(paths3));

        String paths4 = PyroCapability.cacheKey(fp, 1, "186f0393", "1a2b3c4d-1282192");
        ProbeStore now = new ProbeStore(prefs);
        assertEquals(ProbeStore.State.UNKNOWN, now.get(paths4).state);
        assertNull(now.decodePath(paths4));
        assertFalse(now.snapshot(paths4).capable);
        now.markRunning(paths4);
        assertFalse(prefs.contains(ProbeStore.K_CHOSEN));
        assertFalse(prefs.contains(ProbeStore.K_PATH + "compute"));
        assertEquals(-1, prefs.getInt(ProbeStore.sizeKey(DecodePath.COMPUTE, PyroModes.Tier.P1440), -1));
        now.recordPath(paths4, DecodePath.FRAGMENT, okEmptyFrame(DecodePath.FRAGMENT, 3_650), "Adreno (TM) 750");
        now.pathStarted(paths4, DecodePath.COMPUTE);
        now.recordPath(paths4, DecodePath.FRAGMENT, okEmptyFrame(DecodePath.COMPUTE, 1_360), "Adreno (TM) 750");
        PathChoice.Choice c = now.finishPaths(paths4);
        assertEquals(DecodePath.FRAGMENT, c.path);
        assertTrue(c.summary, c.summary.contains("chosen fragment (the library's hint; probe timings don't rank paths)"));
    }

    @Test
    public void aPaths4VerdictIsNotReadByPaths5() {
        String fp = "OnePlus/CPH2583/OP595DL1:16/BP2A/1:user/release-keys";
        String lib = "9ab62635-1120096+e461414b-366";
        String paths4 = fp + "|11|186f0393|" + lib + "|paths4";
        String paths5 = PyroCapability.cacheKey(fp, 11, "186f0393", lib);
        assertEquals(paths4.replace("|paths4", "|" + PyroCapability.PROBE_SCHEMA), paths5);

        MapPrefs prefs = new MapPrefs();
        ProbeStore old = new ProbeStore(prefs);
        old.markRunning(paths4);
        old.recordPath(paths4, DecodePath.FRAGMENT, okEmptyFrame(DecodePath.FRAGMENT, 3_697), "Adreno (TM) 750");
        old.recordDecode(DecodePath.FRAGMENT, PyroModes.Tier.P1440, 6_202);
        old.recordDecode(DecodePath.FRAGMENT, PyroModes.Tier.P2160, 14_761);
        old.pathStarted(paths4, DecodePath.COMPUTE);
        old.recordDecode(DecodePath.COMPUTE, PyroModes.Tier.P2160, 4_984);
        old.recordPath(paths4, DecodePath.FRAGMENT, okEmptyFrame(DecodePath.COMPUTE, 1_467), "Adreno (TM) 750");
        assertEquals(DecodePath.FRAGMENT, old.finishPaths(paths4).path);
        assertTrue(old.snapshot(paths4).capable);
        assertEquals(4_984, old.decodeTimes(paths4, DecodePath.COMPUTE).p95Us(PyroModes.Tier.P2160));

        ProbeStore now = new ProbeStore(prefs);
        assertEquals(ProbeStore.State.UNKNOWN, now.get(paths5).state);
        assertNull(now.decodePath(paths5));
        assertFalse(now.snapshot(paths5).capable);
        assertEquals(-1, now.decodeTimes(paths5, DecodePath.FRAGMENT).p95Us(PyroModes.Tier.P1440));
        assertNull(now.nextSkipPath(paths5));
        now.markRunning(paths5);
        assertEquals(1, prefs.getInt(ProbeStore.K_ATTEMPTS, 0));
        assertFalse(prefs.contains(ProbeStore.K_CHOSEN));
        for (DecodePath d : DecodePath.values()) assertFalse(d.label, prefs.contains(ProbeStore.K_PATH + d.label));
        for (PyroModes.Tier t : PyroCapability.SIZE_TESTS) {
            for (DecodePath d : DecodePath.values()) assertEquals(-1, prefs.getInt(ProbeStore.sizeKey(d, t), -1));
        }

        MapPrefs crashed = new MapPrefs();
        ProbeStore c = new ProbeStore(crashed);
        c.markRunning(paths4);
        c.hang(paths4, PyroWaveNative.PATH_HINT);
        c.markRunning(paths4);
        c.recordPath(paths4, DecodePath.FRAGMENT, okEmptyFrame(DecodePath.FRAGMENT, 3_697), "Adreno (TM) 750");
        c.pathStarted(paths4, DecodePath.COMPUTE);
        assertEquals(2, crashed.getInt(ProbeStore.K_ATTEMPTS, 0));
        assertEquals(DecodePath.COMPUTE, new ProbeStore(crashed).nextSkipPath(paths4));
        ProbeStore c5 = new ProbeStore(crashed);
        assertNull(c5.nextSkipPath(paths5));
        assertEquals(ProbeStore.State.UNKNOWN, c5.get(paths5).state);
        c5.markRunning(paths5);
        assertEquals(1, crashed.getInt(ProbeStore.K_ATTEMPTS, 0));
        assertFalse(crashed.contains(ProbeStore.K_HANGS));
        assertNull(c5.skipPath());

        PathChoice.PathResult f = okEmptyFrame(DecodePath.FRAGMENT, 3_880);
        f.submitP95Us = 4_300;
        now.recordPath(paths5, DecodePath.FRAGMENT, f, "Adreno (TM) 750");
        PathChoice.PathResult stored = PathChoice.PathResult.decode(prefs.getString(ProbeStore.K_PATH + "fragment", null));
        assertEquals(3_880, stored.p95Us);
        assertEquals(4_300, stored.submitP95Us);
    }

    @Test
    public void clearForgets() {
        ProbeStore s = new ProbeStore(new MapPrefs());
        s.record(KEY, false, "no Vulkan 1.3", null);
        s.clear();
        assertEquals(ProbeStore.State.UNKNOWN, s.get(KEY).state);
    }

    @Test
    public void aSlowCheckBesideAStreamIsNoFinalFailure() {
        ProbeStore s = new ProbeStore(new MapPrefs());
        int runs = 0;
        while (s.get(KEY).state == ProbeStore.State.UNKNOWN && runs < 20) {
            s.markRunning(KEY);
            s.record(KEY, false, "decode too slow", null, true);
            s.slowWhileDisturbed(KEY);
            runs++;
        }
        assertEquals("the usual tries and the extra ones", ProbeStore.MAX_ATTEMPTS + ProbeStore.MAX_REMEASURED, runs);
        assertTrue(s.get(KEY).recheck);
        s = new ProbeStore(new MapPrefs());
        s.markRunning(KEY);
        s.record(KEY, false, "no Vulkan 1.3", null, false);
        s.slowWhileDisturbed(KEY);
        assertEquals("a missing feature stays one", ProbeStore.State.FAIL, s.get(KEY).state);
        s.record(KEY, true, null, null);
        s.slowWhileDisturbed(KEY);
        assertTrue(s.get(KEY).capable());
    }

    // source-text: the check runs in its own process
    @Test
    public void aDeadCheckEndsTheWaitAndAStreamMarksTheCheck() {
        String probe = "java/ca/pyrovision/tv/pyrowave/PyroProbe.java";
        String check = ca.pyrovision.tv.ui.Res.body(probe, "private static void startCheck(");
        assertTrue(check.contains("if (waiters.current(run[0])) callWaiters(app, run[0]);"));
        assertTrue(check.contains("if (disturbed) store.slowWhileDisturbed(key);"));
        assertTrue(ca.pyrovision.tv.ui.Res.body("java/ca/pyrovision/tv/pyrowave/PyroProbeService.java",
                "public int onStartCommand(").contains("broadcast(CODE_ALIVE, alive)"));
        assertTrue(ca.pyrovision.tv.ui.Res.body("java/ca/pyrovision/tv/core/Game.java", "protected void onCreate(")
                .contains("PyroProbe.streamStarts();"));
        assertTrue(ca.pyrovision.tv.ui.Res.body("java/ca/pyrovision/tv/core/Game.java", "protected void onDestroy(")
                .contains("PyroProbe.streamEnds();"));
        String home = "java/ca/pyrovision/tv/HomeActivity.java";
        assertTrue(ca.pyrovision.tv.ui.Res.body(home, "protected void onResume(").contains("main.postDelayed(whenIdle, IDLE_MS);"));
        String pause = ca.pyrovision.tv.ui.Res.body(home, "protected void onPause(");
        assertTrue(pause.contains("main.removeCallbacks(whenIdle);") && pause.contains("PyroProbe.disturb();"));
        assertTrue(ca.pyrovision.tv.ui.Res.text(home).contains("if (!startPending()) ca.pyrovision.tv.pyrowave.PyroProbe.whenIdle(this);"));
        String settings = "java/ca/pyrovision/tv/core/preferences/StreamSettings.java";
        assertTrue(ca.pyrovision.tv.ui.Res.body(settings, "protected void onPause(").contains("PyroProbe.disturb();"));
        assertTrue(ca.pyrovision.tv.ui.Res.body(settings, "private boolean readPyroWave(").contains("PyroProbe.slowSizeClosed(this"));
        assertTrue(ca.pyrovision.tv.ui.Res.body("java/ca/pyrovision/tv/pyrowave/PyroProbeService.java",
                "public int onStartCommand(").contains("receiver.send(CODE_JOINED"));
        assertTrue(check.contains("CODE_JOINED"));
        String idle = ca.pyrovision.tv.ui.Res.body(probe, "public static void whenIdle(");
        assertTrue(idle.contains("CODE_JOINED) disturb();"));
        assertTrue(idle.contains("if (streams > 0 || running()) return;"));
        assertTrue(ca.pyrovision.tv.ui.Res.body(probe, "private static int runStarted(").contains("disturbed = streams > 0;"));
        assertTrue(ca.pyrovision.tv.ui.Res.body(probe, "static void progress(").contains("p95, disturbed)"));
    }

    @Test
    public void aSizeThatWasSlowBesideAStreamIsMeasuredAgain() {
        PyroModes.Tier p1440 = PyroModes.Tier.P1440, p2160 = PyroModes.Tier.P2160;
        MapPrefs prefs = new MapPrefs();
        ProbeStore s = new ProbeStore(prefs);
        s.record(KEY, true, null, null);
        DecodePath path = DecodePath.COMPUTE;
        s.recordPath(KEY, path, PathChoice.PathResult.started(path), null);
        s.markRunning(KEY);
        PathChoice.PathResult r = new PathChoice.PathResult(path);
        r.finished = r.checked = r.correct = true;
        r.p95Us = 2000;
        s.recordPath(KEY, path, r, null);
        s.finishPaths(KEY);
        assertEquals(path, s.decodePath(KEY));

        s.recordDecode(path, p1440, 3000, true);
        s.recordDecode(path, p2160, 30_000, true);
        assertEquals("a pass counts at once", 3000, s.decodeTimes(KEY).p95Us(p1440));
        assertEquals(java.util.List.of(p2160), s.openSizes(KEY));
        assertFalse("one is due", s.slowSizeClosed(KEY, 60));
        s.remeasureStarted();
        s.recordDecode(path, p2160, 4500, false);
        assertEquals(4500, s.decodeTimes(KEY).p95Us(p2160));
        assertTrue(s.openSizes(KEY).isEmpty());

        assertFalse(s.slowSizeClosed(KEY, 120));

        s.recordDecode(path, p2160, 12_000, false);
        assertTrue("slow undisturbed is final", s.openSizes(KEY).isEmpty());
        assertTrue(s.slowSizeClosed(KEY, 60));
        assertFalse("fast enough for this screen", s.slowSizeClosed(KEY, 30));

        int runs = 1;
        s.recordDecode(path, p2160, 30_000, true);
        while (!s.openSizes(KEY).isEmpty() && runs < 20) {
            s.remeasureStarted();
            s.recordDecode(path, p2160, 30_000, true);
            runs++;
        }
        assertEquals(ProbeStore.MAX_REMEASURED, runs);
        assertEquals("as last measured", 30_000, s.decodeTimes(KEY).p95Us(p2160));
        assertTrue("Settings offers the check", s.slowSizeClosed(KEY, 60));
        assertTrue("the verdict stands", s.get(KEY).capable());

        s.beginRun(KEY, true, skip -> true);
        assertFalse(s.slowSizeClosed(KEY, 60));
        assertEquals("a check by hand adds no tries", ProbeStore.MAX_REMEASURED, prefs.getInt(ProbeStore.K_REMEASURED, 0));
        s.markRunning("another version");
        assertEquals(0, prefs.getInt(ProbeStore.K_REMEASURED, 0));
    }

    @Test
    public void theChecksBinderIsHeldSoItsDeathIsReported() {
        android.os.IBinder b = (android.os.IBinder) java.lang.reflect.Proxy.newProxyInstance(getClass().getClassLoader(),
                new Class<?>[]{android.os.IBinder.class}, (p, m, a) -> null);
        PyroProbe.onDeath(b, () -> { });
        assertTrue(b == PyroProbe.alive);
        PyroProbe.onDeath(null, () -> { });
        assertEquals(null, PyroProbe.alive);
        assertTrue(ca.pyrovision.tv.ui.Res.body("java/ca/pyrovision/tv/pyrowave/PyroProbe.java",
                "private static void callWaiters(").contains("alive = null;"));
    }
}

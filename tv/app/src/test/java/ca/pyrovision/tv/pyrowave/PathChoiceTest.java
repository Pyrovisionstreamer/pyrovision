package ca.pyrovision.tv.pyrowave;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import static ca.pyrovision.tv.pyrowave.DecodePath.COMPUTE;
import static ca.pyrovision.tv.pyrowave.DecodePath.FRAGMENT;
import static ca.pyrovision.tv.pyrowave.ProbeStoreTest.ok;
import static ca.pyrovision.tv.pyrowave.ProbeStoreTest.slow;
import static ca.pyrovision.tv.pyrowave.ProbeStoreTest.wrong;

public class PathChoiceTest {
    @Test
    public void theHintedPathWhenUsableWhateverTheTimings() {
        assertFalse(PathChoice.TIMING_CAN_CHOOSE);
        PathChoice.Choice c = PathChoice.choose(FRAGMENT, ok(FRAGMENT, 4_000), ok(COMPUTE, 3_000));
        assertEquals(FRAGMENT, c.path);
        assertTrue(c.summary, c.summary.endsWith("; chosen fragment (the library's hint; probe timings don't rank paths)"));
        c = PathChoice.choose(FRAGMENT, ProbeStoreTest.okEmptyFrame(FRAGMENT, 3_650), ProbeStoreTest.okEmptyFrame(COMPUTE, 1_360));
        assertEquals(FRAGMENT, c.path);
        assertTrue(c.summary, c.summary.contains("p95 1.36 ms (empty frame, 8 bytes)"));
        assertEquals(COMPUTE, PathChoice.choose(COMPUTE, ok(COMPUTE, 5_000), ok(FRAGMENT, 1_000)).path);
        assertEquals(COMPUTE, PathChoice.choose(COMPUTE, ok(COMPUTE, 3_000), null).path);
        c = PathChoice.choose(COMPUTE, ok(COMPUTE, 3_000), PathChoice.PathResult.started(FRAGMENT));
        assertEquals(COMPUTE, c.path);
        assertNull(c.reason);
        assertEquals("hint compute; compute: ok, margin 4.5 dB, p95 3.00 ms (real frame, 388800 bytes); fragment: did not finish"
                + " (driver crash or hang?); chosen compute (the library's hint; probe timings don't rank paths)", c.summary);
        c = PathChoice.choose(FRAGMENT, wrong(FRAGMENT, "Y top 31.9 dB < 41.0"), ProbeStoreTest.okEmptyFrame(COMPUTE, 1_360));
        assertEquals(COMPUTE, c.path);
        assertTrue(c.summary, c.summary.endsWith("chosen compute (the hinted path can't be used)"));
        assertEquals(COMPUTE, PathChoice.choose(FRAGMENT, null, ok(COMPUTE, 3_000)).path);
        assertNull(PathChoice.choose(FRAGMENT, wrong(FRAGMENT, "a"), wrong(COMPUTE, "b")).path);
    }

    @Test
    public void correctPathsOnly() {
        assertEquals(COMPUTE, PathChoice.choose(FRAGMENT, wrong(FRAGMENT, "Y top 31.9 dB < 41.0"), ok(COMPUTE, 7_000)).path);
        PathChoice.Choice c = PathChoice.choose(FRAGMENT, wrong(FRAGMENT, "Y top 31.9 dB < 41.0"), slow(COMPUTE, 9_000));
        assertNull(c.path);
        assertEquals("compute path decode too slow: p95 9.0 ms at 1080p (limit 8.333 ms)", c.reason);
        assertTrue(c.summary, c.summary.endsWith("compute chosen (the hinted path can't be used) but not capable"));
        assertTrue(c.retryable);
        c = PathChoice.choose(FRAGMENT, wrong(FRAGMENT, "Y top 31.9 dB < 41.0"), wrong(COMPUTE, "V whole 12.0 dB < 40.0"));
        assertNull(c.path);
        assertFalse(c.retryable);
        assertNull(PathChoice.choose(FRAGMENT, null, null).path);
    }

    @Test
    public void aCorrectHintedPathOverTheBudgetIsChosenAndNotCapable() {
        PathChoice.Choice c = PathChoice.choose(FRAGMENT, slow(FRAGMENT, 9_000), ok(COMPUTE, 3_000));
        assertNull(c.path);
        assertTrue(c.retryable);
        assertTrue(c.reason, c.reason.startsWith("fragment path decode too slow"));
        assertTrue(c.summary, c.summary.endsWith("fragment chosen (the library's hint; probe timings don't rank paths) but not capable"));
        PathChoice.Choice zero = PathChoice.choose(FRAGMENT, ok(FRAGMENT, 0), ok(COMPUTE, 3_000));
        assertEquals(FRAGMENT, zero.path);
        assertNull(PyroCapability.judgeSelfTest(PyroCapability.parseSelfTest("encoder=1\ndecodeMedianUs=0\ndecodeP95Us=0\n"
                + "roundTripPsnrY=40\nok=1\n")));
        PathChoice.PathResult noTime = ok(FRAGMENT, -1);
        c = PathChoice.choose(FRAGMENT, noTime, ok(COMPUTE, 3_000));
        assertNull(c.path);
        assertEquals("fragment path reported no decode time", c.reason);
        assertFalse(c.retryable);
    }

    @Test
    public void whenThePathsDisagreeTheOneCloserToTheSourceWins() {
        PathChoice.PathResult other = ok(COMPUTE, 4_000);
        other.agreement = "fragment";
        PathChoice.Choice c = PathChoice.choose(FRAGMENT, ok(FRAGMENT, 2_000), other);
        assertEquals(COMPUTE, c.path);
        assertTrue(c.summary, c.summary.endsWith("chosen compute (closer to the source than the hinted path)"));
        other.agreement = "compute";
        assertEquals(FRAGMENT, PathChoice.choose(FRAGMENT, ok(FRAGMENT, 5_000), other).path);
        PathChoice.PathResult slowOther = slow(COMPUTE, 9_000);
        slowOther.agreement = "fragment";
        assertEquals(FRAGMENT, PathChoice.choose(FRAGMENT, ok(FRAGMENT, 2_000), slowOther).path);
        other.agreement = "agree";
        assertEquals(FRAGMENT, PathChoice.choose(FRAGMENT, ok(FRAGMENT, 6_000), other).path);
    }

    @Test
    public void pathResultsRoundTrip() {
        PathChoice.PathResult r = wrong(FRAGMENT, "Y top 31.9 dB < 41.0; U left 30.0 dB < 38.5\nsecond line");
        r.agreement = "fragment";
        PathChoice.PathResult back = PathChoice.PathResult.decode(r.encode());
        assertEquals(FRAGMENT, back.path);
        assertTrue(back.finished);
        assertTrue(back.checked);
        assertFalse(back.correct);
        assertEquals(-9.1, back.marginDb, 1e-9);
        assertEquals("Y top 31.9 dB < 41.0; U left 30.0 dB < 38.5 second line", back.wrong);
        assertEquals(-1, back.p95Us);
        assertEquals("fragment", back.agreement);
        PathChoice.PathResult s = PathChoice.PathResult.decode(slow(COMPUTE, 9_000).encode());
        assertTrue(s.retryable);
        assertEquals(9_000, s.p95Us);
        assertTrue(s.slow.startsWith("decode too slow"));
        assertTrue(Double.isNaN(PathChoice.PathResult.decode(PathChoice.PathResult.started(COMPUTE).encode()).marginDb));
        assertFalse(PathChoice.PathResult.decode(PathChoice.PathResult.started(COMPUTE).encode()).finished);
        assertNull(PathChoice.PathResult.decode(null));
        assertNull(PathChoice.PathResult.decode("path=vertex\n"));
    }

    @Test
    public void theWholeSubmissionsTimeRoundTripsAndIsOnlyShown() {
        PathChoice.PathResult r = ok(FRAGMENT, 4_040);
        assertFalse(r.encode().contains("submitP95Us"));
        assertEquals(-1, PathChoice.PathResult.decode(r.encode()).submitP95Us);
        r.submitP95Us = 4_460;
        assertTrue(r.encode().contains("submitP95Us=4460\n"));
        PathChoice.PathResult back = PathChoice.PathResult.decode(r.encode());
        assertEquals(4_460, back.submitP95Us);
        assertEquals(4_040, back.p95Us);
        assertEquals("fragment: ok, margin 4.5 dB, p95 4.04 ms (real frame, 388800 bytes), submission p95 4.46 ms", back.toString());
        back.submitP95Us = 9_000;
        assertTrue(back.usable());
        assertEquals(FRAGMENT, PathChoice.choose(FRAGMENT, back, null).path);
    }

    @Test
    public void parsesTheNativeReferenceCheck() {
        PathChoice.RefCheck c = PathChoice.parseReference(
                "reference=1\ndevice=Adreno (TM) 750\nhint=fragment\npath=fragment\nfragment.src.Y.whole=46.10\n"
                        + "fragment.src.Y.top=31.90\nfragment.src.pass=0\nfragment.src.marginDb=-9.10\n"
                        + "fragment.src.fail=Y top 31.9 dB < 41.0\nok=1\n");
        assertTrue(c.ok);
        assertFalse(c.placeholder);
        assertEquals("Adreno (TM) 750", c.device);
        assertEquals(FRAGMENT, c.hint);
        assertEquals(FRAGMENT, c.path);
        assertFalse(c.correct);
        assertEquals(-9.1, c.marginDb, 1e-9);
        assertEquals("Y top 31.9 dB < 41.0", c.fail);
        assertNull(c.agreement);
        assertEquals("31.90", c.all.get("fragment.src.Y.top"));

        c = PathChoice.parseReference("reference=1\nhint=fragment\npath=compute\ncompute.src.pass=1\ncompute.src.marginDb=5.00\n"
                + "fragment.src.pass=1\nagree.Y.top=33.0\nagree.pass=0\nagree.marginDb=-7.00\nagree.fail=Y top 33.0 dB < 40.0\n"
                + "agree.loser=fragment\nok=1\n");
        assertTrue(c.correct);
        assertEquals(COMPUTE, c.path);
        assertEquals("fragment", c.agreement);
        c = PathChoice.parseReference("reference=1\npath=compute\ncompute.src.pass=1\nagree.pass=1\nok=1\n");
        assertEquals("agree", c.agreement);

        c = PathChoice.parseReference("reference=placeholder\nok=0\nerror=no reference frame in this build\n");
        assertTrue(c.placeholder);
        assertFalse(c.ok);
        assertNull(c.path);
        c = PathChoice.parseReference("reference=1\nhint=fragment\npath=fragment\nreference=bad\nok=0\nerror=x\n");
        assertTrue(c.badReference);
        c = PathChoice.parseReference("reference=1\nhint=compute\npath=fragment\nunmet=no R16G16_SFLOAT render targets"
                + " (fragment path)\nok=0\nerror=renderer setup failed\n");
        assertEquals("no R16G16_SFLOAT render targets (fragment path)", c.unmet);
        assertFalse(c.correct);
        assertFalse(PathChoice.parseReference("path=compute\ncompute.src.pass=1\n").correct);
    }

    @Test
    public void decodePathLabels() {
        assertEquals(0, COMPUTE.code);
        assertEquals(1, FRAGMENT.code);
        assertEquals(FRAGMENT, COMPUTE.other());
        assertEquals(COMPUTE, DecodePath.of("compute"));
        assertNull(DecodePath.of(null));
        assertEquals(-1, PyroWaveNative.PATH_HINT);
        assertEquals(-2, PyroWaveNative.PATH_NONE);
    }
}

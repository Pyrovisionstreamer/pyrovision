package ca.pyrovision.tv.pyrowave;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import static ca.pyrovision.tv.pyrowave.DecodePath.COMPUTE;
import static ca.pyrovision.tv.pyrowave.DecodePath.FRAGMENT;

import org.junit.Test;

import java.util.ArrayList;
import java.util.EnumMap;
import java.util.List;
import java.util.Map;

import ca.pyrovision.tv.settings.MapPrefs;

public class PathProbeTest {
    static final String KEY = ProbeStoreTest.KEY;
    static final long SUBMIT_EXTRA_US = 400;

    static final class Crash extends RuntimeException {}

    static final class FakeGpu implements PathProbe.Gpu {
        final List<String> events;
        DecodePath hint = FRAGMENT;
        boolean placeholder;
        final Map<DecodePath, Boolean> correct = new EnumMap<>(DecodePath.class);
        final Map<DecodePath, long[]> p95 = new EnumMap<>(DecodePath.class);
        final Map<DecodePath, Integer> timed = new EnumMap<>(DecodePath.class);
        String crashAt;
        DecodePath forced;
        String agreeLoser;
        boolean emptyFrame;
        long usedApiVersion = -1;

        FakeGpu(List<String> events) {
            this.events = events;
            for (DecodePath p : DecodePath.values()) {
                correct.put(p, true);
                p95.put(p, new long[] {p == FRAGMENT ? 4_000 : 3_000});
                timed.put(p, 0);
            }
        }

        private DecodePath actual(int path) {
            if (forced != null) return forced;
            return path == PyroWaveNative.PATH_HINT ? hint : path == 0 ? COMPUTE : FRAGMENT;
        }

        private void event(String e) {
            events.add(e);
            if (e.equals(crashAt)) throw new Crash();
        }

        @Override
        public String checkReference(int path, int comparePath) {
            event("ref " + path + " " + comparePath);
            if (placeholder) return "reference=placeholder\nok=0\nerror=no reference frame in this build\n";
            DecodePath p = actual(path);
            StringBuilder b = new StringBuilder("reference=1\ndevice=Test GPU\nhint=" + hint.label + "\npath=" + p.label + "\n");
            boolean ok = correct.get(p);
            b.append(p.label).append(".src.Y.top=").append(ok ? "45.00" : "31.90").append('\n');
            b.append(p.label).append(".src.pass=").append(ok ? 1 : 0).append('\n');
            b.append(p.label).append(".src.marginDb=").append(ok ? "4.00" : "-9.10").append('\n');
            if (!ok) b.append(p.label).append(".src.fail=Y top 31.9 dB < 41.0\n");
            if (comparePath >= 0) {
                b.append("agree.pass=").append(agreeLoser == null ? 1 : 0).append('\n');
                if (agreeLoser != null) b.append("agree.loser=").append(agreeLoser).append('\n');
            }
            return b.append("ok=1\n").toString();
        }

        @Override
        public String selfTest(int width, int height, int iterations, int path) {
            DecodePath p = actual(path);
            event("time " + height + " " + path);
            long us;
            if (height == PyroCapability.SELF_TEST_HEIGHT) {
                long[] t = p95.get(p);
                us = t[Math.min(timed.get(p), t.length - 1)];
                timed.put(p, timed.get(p) + 1);
            } else {
                us = (p == FRAGMENT ? 4_000 : 3_000) * height / 1080;
            }
            return "device=Test GPU\nfragmentPath=" + p.code + (usedApiVersion >= 0 ? "\nusedApiVersion=" + usedApiVersion : "")
                    + "\nhint=" + hint.label + "\npath=" + p.label
                    + "\nencoder=" + (emptyFrame ? 0 : 1) + "\nframeBytes=" + (emptyFrame ? 8 : 388_800) + "\ndecodeMedianUs=" + us + "\ndecodeP95Us=" + us
                    + "\nsubmitMedianUs=" + (us + SUBMIT_EXTRA_US) + "\nsubmitP95Us=" + (us + SUBMIT_EXTRA_US)
                    + "\ntimedDecodes=30\nwarmUpDecodes=8\ncapped=0\nskippedTicks=0\ngpuTimestamps=1\nroundTripPsnrY=40.0\nok=1\n";
        }
    }

    static final class StoringSink implements PathProbe.Sink {
        final List<String> events;
        final ProbeStore store;
        final List<String> logs = new ArrayList<>();
        boolean stores = true;

        StoringSink(List<String> events, ProbeStore store) {
            this.events = events;
            this.store = store;
        }

        @Override
        public void pathStarted(DecodePath path) {
            events.add("started " + path.label);
            store.pathStarted(KEY, path);
        }

        @Override
        public void pathResult(DecodePath hint, PathChoice.PathResult result) {
            events.add("result " + result.path.label + (result.usable() ? " usable" : " unusable"));
            store.recordPath(KEY, hint, result, "Test GPU");
        }

        @Override
        public boolean flush() {
            events.add("flush");
            return stores;
        }

        @Override
        public void size(DecodePath path, PyroModes.Tier tier, long p95Us, String detail) {
            events.add("size " + path.label + " " + tier.height + " " + p95Us);
            store.recordDecode(path, tier, p95Us);
        }

        @Override
        public void log(String line) {
            logs.add(line);
        }
    }

    final List<String> events = new ArrayList<>();
    final MapPrefs prefs = new MapPrefs();
    final ProbeStore store = new ProbeStore(prefs);
    final FakeGpu gpu = new FakeGpu(events);
    final StoringSink sink = new StoringSink(events, store);

    PathProbe.Outcome run(DecodePath skip) {
        store.markRunning(KEY);
        return new PathProbe(gpu, sink).run(skip);
    }

    @Test
    public void theHintedPathIsStoredWithItsSizesBeforeTheOtherPathStarts() {
        PathProbe.Outcome out = run(null);
        assertEquals(List.of(
                "ref -1 -2", "time 1080 1", "result fragment usable",
                "time 1440 1", "size fragment 1440 5333",
                "time 2160 1", "size fragment 2160 8000",
                "flush", "started compute",
                "ref 0 1", "time 1080 0",
                "time 1440 0", "size compute 1440 4000",
                "time 2160 0", "size compute 2160 6000",
                "result compute usable"), events);
        assertNull(out.failure);
        assertEquals(FRAGMENT, out.hint);
        assertEquals(FRAGMENT, out.choice().path);
        assertEquals(FRAGMENT, store.finishPaths(KEY).path);
        assertEquals(FRAGMENT, store.decodePath(KEY));
        assertEquals(5_333, store.decodeTimes(KEY).p95Us(PyroModes.Tier.P1440));
        assertTrue(sink.logs.stream().anyMatch(l -> l.contains("fragment.src.Y.top=45.00")));
        assertTrue(sink.logs.stream().anyMatch(l -> l.contains("compute path 1080p") && l.contains("p95=3000us")));
        assertTrue(sink.logs.stream().anyMatch(l -> l.contains("compute path 1080p") && l.contains("encoder=true frameBytes=388800")));
    }

    @Test
    public void aPlaceholderBuildFailsWithoutTouchingAPath() {
        gpu.placeholder = true;
        PathProbe.Outcome out = run(null);
        assertEquals(ProbeStore.NO_REFERENCE, out.failure);
        assertEquals(List.of("ref -1 -2"), events);
        assertNull(out.choice());
    }

    @Test
    public void aWrongHintedPathIsNotTimedAndTheOtherPathDecides() {
        gpu.correct.put(FRAGMENT, false);
        PathProbe.Outcome out = run(null);
        assertEquals("result fragment unusable", events.get(1));
        assertEquals("started compute", events.get(3));
        assertEquals("ref 0 1", events.get(4));
        assertEquals("Y top 31.9 dB < 41.0", out.hinted.wrong);
        assertEquals(COMPUTE, out.choice().path);
        store.finishPaths(KEY);
        assertEquals(COMPUTE, store.decodePath(KEY));
    }

    @Test
    public void aSkippedPathIsNotRun() {
        PathProbe.Outcome out = run(COMPUTE);
        assertFalse(events.stream().anyMatch(e -> e.contains("compute") || e.startsWith("ref 0")));
        assertNull(out.other);
        assertEquals(FRAGMENT, out.choice().path);
        assertTrue(sink.logs.stream().anyMatch(l -> l.contains("compute path not tested")));
    }

    @Test
    public void aCrashInTheOtherPathsReferenceDecodeLeavesTheHintedVerdict() {
        gpu.crashAt = "ref 0 1";
        try {
            run(null);
            fail("no crash");
        } catch (Crash expected) {
        }
        ProbeStore later = new ProbeStore(prefs);
        ProbeStore.Verdict v = later.get(KEY);
        assertTrue(v.capable());
        assertEquals(FRAGMENT, later.decodePath(KEY));
        assertEquals(8_000, later.decodeTimes(KEY).p95Us(PyroModes.Tier.P2160));
        assertTrue(v.detail, v.detail.contains("compute: did not finish"));
        later.markRunning(KEY);
        assertEquals(COMPUTE, later.skipPath());
    }

    @Test
    public void aCrashInTheOtherPathsLargerSizesLeavesItUnavailable() {
        gpu.crashAt = "time 2160 0";
        try {
            run(null);
            fail("no crash");
        } catch (Crash expected) {
        }
        ProbeStore later = new ProbeStore(prefs);
        assertTrue(later.get(KEY).capable());
        assertEquals(FRAGMENT, later.decodePath(KEY));
        assertEquals(5_333, later.decodeTimes(KEY).p95Us(PyroModes.Tier.P1440));
        later.markRunning(KEY);
        assertEquals(COMPUTE, later.skipPath());
    }

    @Test
    public void theOtherPathWaitsForTheHintedResultToBeStored() {
        sink.stores = false;
        PathProbe.Outcome out = run(null);
        assertNull(out.other);
        assertFalse(events.contains("started compute"));
        assertFalse(events.stream().anyMatch(e -> e.startsWith("ref 0")));
        assertEquals(FRAGMENT, out.choice().path);
        assertTrue(sink.logs.stream().anyMatch(l -> l.contains("not confirmed stored")));
    }

    @Test
    public void aCrashInTheOtherPathsTimingLeavesTheHintedVerdict() {
        gpu.crashAt = "time 1080 0";
        try {
            run(null);
            fail("no crash");
        } catch (Crash expected) {
        }
        assertEquals(FRAGMENT, new ProbeStore(prefs).decodePath(KEY));
    }

    @Test
    public void aCrashInTheHintedPathBeforeItReportedIsTheOldNeverReported() {
        gpu.crashAt = "time 1080 1";
        try {
            run(null);
            fail("no crash");
        } catch (Crash expected) {
        }
        assertEquals(ProbeStore.State.UNKNOWN, new ProbeStore(prefs).get(KEY).state);
        assertNull(new ProbeStore(prefs).skipPath());
    }

    @Test
    public void aPathThatDidNotRunAsAskedIsNotUsable() {
        gpu.forced = FRAGMENT;
        PathProbe.Outcome out = run(null);
        assertFalse(out.other.usable());
        assertEquals("the fragment path ran instead", out.other.wrong);
        assertEquals(FRAGMENT, out.choice().path);
        assertFalse(events.contains("time 1080 0"));
    }

    @Test
    public void aSecondPathWithoutARendererIsUnavailable() {
        PathProbe probe = new PathProbe(new PathProbe.Gpu() {
            @Override
            public String checkReference(int path, int comparePath) {
                if (path == PyroWaveNative.PATH_HINT) return gpu.checkReference(path, comparePath);
                return "reference=1\nok=0\nerror=renderer setup failed\n";
            }

            @Override
            public String selfTest(int width, int height, int iterations, int path) {
                return gpu.selfTest(width, height, iterations, path);
            }
        }, sink);
        store.markRunning(KEY);
        PathProbe.Outcome out = probe.run(null);
        assertEquals("renderer setup failed", out.other.wrong);
        assertEquals(FRAGMENT, out.choice().path);
    }

    @Test
    public void withoutTheEncoderTheHintIsKept() {
        gpu.emptyFrame = true;
        PathProbe.Outcome out = run(null);
        assertFalse(out.hinted.realFrame);
        assertEquals(8, out.other.frameBytes);
        assertEquals(FRAGMENT, out.choice().path);
        assertTrue(sink.logs.stream().anyMatch(l -> l.contains("encoder=false frameBytes=8 (empty frame timed)")));
        assertTrue(sink.logs.stream().anyMatch(l -> l.contains("1080p: ") && l.contains(
                "(decode timed as a stream submits it: with the conversion pass, paced at 60 fps; an empty frame, which reads below a real frame)")));
        assertTrue(sink.logs.stream().anyMatch(l -> l.contains("2560x1440 decode p95 4000 us (") && l.contains(
                "submission median=4400us p95=4400us n=30") && l.contains("an empty frame, which reads below a real frame)")));
        assertFalse(sink.logs.stream().anyMatch(l -> l.contains("4x")));
        assertTrue(out.choice().summary.contains("chosen fragment (the library's hint; probe timings don't rank paths)"));
        store.finishPaths(KEY);
        assertEquals(FRAGMENT, store.decodePath(KEY));
        PathChoice.PathResult compute = PathChoice.PathResult.decode(prefs.getString(ProbeStore.K_PATH + "compute", null));
        assertFalse(compute.realFrame);
        assertEquals(compute.p95Us + SUBMIT_EXTRA_US, compute.submitP95Us);
        assertTrue(out.choice().summary, out.choice().summary.contains(String.format(java.util.Locale.ROOT,
                "(empty frame, 8 bytes), submission p95 %.2f ms", (out.hinted.p95Us + SUBMIT_EXTRA_US) / 1000.0)));
    }

    @Test
    public void withoutTheEncoderOnVulkan11TheLargerSizesAreNotOffered() {
        gpu.emptyFrame = true;
        gpu.usedApiVersion = 4198578;
        PathProbe.Outcome out = run(null);
        assertTrue(out.hinted.usable());
        assertTrue(events.toString(), events.containsAll(List.of(
                "size fragment 1440 -1", "size fragment 2160 -1", "size compute 1440 -1", "size compute 2160 -1")));
        assertTrue(sink.logs.stream().anyMatch(l -> l.contains("3840x2160 decode p95 -1 us (") && l.contains("p95=8000us")
                && l.contains("an empty frame, which reads below a real frame, so on Vulkan below 1.3 no size above 1080p uses it")));
        store.finishPaths(KEY);
        assertEquals(-1, store.decodeTimes(KEY).p95Us(PyroModes.Tier.P2160));

        events.clear();
        gpu.usedApiVersion = 4206720;
        new PathProbe(gpu, sink).run(null);
        assertTrue(events.toString(), events.contains("size fragment 2160 8000"));
    }

    @Test
    public void disagreementGoesToThePathCloserToTheSource() {
        gpu.agreeLoser = "compute";
        PathProbe.Outcome out = run(null);
        assertEquals("compute", out.other.agreement);
        assertEquals(FRAGMENT, out.choice().path);
    }

    @Test
    public void aSlowTimingIsNotMeasuredAgainInTheProbe() {
        gpu.p95.put(FRAGMENT, new long[] {9_000, 5_000});
        PathProbe.Outcome out = run(null);
        assertEquals(1, events.stream().filter(e -> e.equals("time 1080 1")).count());
        assertFalse(out.hinted.usable());
        assertTrue(out.hinted.retryable);
        assertEquals(9_000, out.hinted.p95Us);

        events.clear();
        FakeGpu slow = new FakeGpu(events);
        slow.p95.put(FRAGMENT, new long[] {9_000, 9_500});
        slow.correct.put(COMPUTE, false);
        store.markRunning(KEY);
        PathProbe.Outcome s = new PathProbe(slow, sink).run(null);
        assertFalse(s.hinted.usable());
        assertTrue(s.hinted.retryable);
        assertFalse(events.stream().anyMatch(e -> e.startsWith("time 1440")));
        PathChoice.Choice c = s.choice();
        assertNull(c.path);
        assertTrue(c.retryable);
    }

    @Test
    public void measuringASizeAgainRunsOnlyThatSize() {
        new PathProbe(gpu, sink).sizes(DecodePath.FRAGMENT, PyroModes.Tier.P1440);
        assertEquals(List.of("time 1440 1", "size fragment 1440 5333"), events);
    }
}

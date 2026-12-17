package ca.pyrovision.tv.netcheck;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import java.io.IOException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

import org.junit.Test;

public class NetTestTest {
    static final long KB = 1024;
    static final int[] LENGTHS = {NetTest.STEP_MS, NetTest.DURATION_MS};

    static NetTest.Result run(NetTest.Transport t, LinkSim sim, List<Integer> asked) throws Exception {
        return NetTest.run(t, (kbps, ms) -> {
            assertEquals(NetTest.STEP_MS, ms);
            asked.add(kbps / 1000);
            return sim.step(kbps, ms);
        }, null, 1_000_000L, null);
    }

    @Test
    public void expectedPacketsMatchesTheEngine() {
        assertEquals(32765, NetTest.expectedPackets(200_000));
        assertEquals(131061, NetTest.expectedPackets(800_000));
        assertEquals(32765, NetTest.expectedPackets(200_000, 2000));
        assertEquals(13106, NetTest.expectedPackets(200_000, 800));
        assertEquals(52424, NetTest.expectedPackets(800_000, 800));
        assertEquals(8191, NetTest.expectedPackets(200_000, 500));
    }

    @Test
    public void theTestTakesAboutFourSecondsOnGigabit() {
        double seconds = 3 * (NetTest.STEP_MS + 500) / 1000.0;
        assertTrue(seconds + " s", seconds >= 3.5 && seconds <= 4.5);
        assertTrue(NetTest.STEP_MS >= NetTest.MIN_DURATION_MS && NetTest.STEP_MS < NetTest.DURATION_MS);
    }

    @Test
    public void anOlderEngineKeepsItsTwoSecondSteps() throws Exception {
        for (LinkSim sim : new LinkSim[]{new LinkSim(1000, 256 * KB), new LinkSim(170, 32 * KB), new LinkSim(300, 64 * KB)}) {
            List<Integer> asked = new ArrayList<>();
            NetTest.Result old = NetTest.run(NetTest.Transport.ETHERNET, (kbps, ms) -> {
                asked.add(kbps / 1000);
                return sim.step(kbps, NetTest.DURATION_MS);
            }, null, 0, null);
            NetTest.Result now = run(NetTest.Transport.ETHERNET, sim, new ArrayList<>());
            assertEquals(asked, stepsOf(now));
            assertEquals(now.toString(), now.linkMbps, old.linkMbps, 4);
            assertEquals(now.cleanMbps, old.cleanMbps);
            assertEquals(now.atLeast, old.atLeast);
            for (int i = 0; i < now.steps.size(); i++) {
                assertEquals(now.steps.get(i).outcome, old.steps.get(i).outcome);
            }
        }
    }

    static List<Integer> stepsOf(NetTest.Result r) {
        List<Integer> out = new ArrayList<>();
        for (NetTest.Step s : r.steps) out.add(s.offeredMbps);
        return out;
    }

    @Test
    public void gigabitReceiverIsCleanAtEveryStep() throws Exception {
        List<Integer> asked = new ArrayList<>();
        NetTest.Result r = run(NetTest.Transport.ETHERNET, new LinkSim(1000, 256 * KB), asked);
        assertEquals(Arrays.asList(200, 400, 800), asked);
        assertNotNull(r);
        assertEquals(800, r.cleanMbps);
        assertEquals(800, r.linkMbps);
        assertTrue(r.atLeast);
        for (NetTest.Step s : r.steps) {
            assertEquals(s.toString(), NetTest.Outcome.CLEAN, s.outcome);
            assertEquals(s.toString(), s.offeredMbps, s.receivedMbps, s.offeredMbps * 0.01);
            assertTrue(s.toString(), s.growthMs < 2);
        }
        assertEquals(NetTest.Verdict.FINE, NetTest.verdict(r));
        assertEquals(0, NetTest.limitMbps(r));
    }

    @Test
    public void hubOnUsb2StopsAtTheFirstStepAtAbout170() throws Exception {
        List<Integer> asked = new ArrayList<>();
        NetTest.Result r = run(NetTest.Transport.ETHERNET, new LinkSim(170, 32 * KB), asked);
        assertEquals(Arrays.asList(200), asked);
        NetTest.Step s = r.steps.get(0);
        assertEquals(NetTest.Outcome.LIMITED, s.outcome);
        assertEquals(15, s.lossPct, 1.5);
        assertEquals(170, s.receivedMbps, 4);
        assertEquals(0, r.cleanMbps);
        assertEquals(170, r.linkMbps, 4);
        assertFalse(r.atLeast);
        assertEquals(NetTest.Verdict.SLOW_HUB, NetTest.verdict(r));
        assertEquals(r.linkMbps, NetTest.limitMbps(r));
    }

    @Test
    public void hubInFirstRunsAtAbout300() throws Exception {
        List<Integer> asked = new ArrayList<>();
        NetTest.Result r = run(NetTest.Transport.ETHERNET, new LinkSim(300, 64 * KB), asked);
        assertEquals(Arrays.asList(200, 400), asked);
        assertEquals(NetTest.Outcome.CLEAN, r.steps.get(0).outcome);
        assertEquals(NetTest.Outcome.LIMITED, r.steps.get(1).outcome);
        assertEquals(200, r.cleanMbps);
        assertEquals(300, r.linkMbps, 6);
        assertEquals(NetTest.Verdict.FINE, NetTest.verdict(r));
    }

    @Test
    public void fastEthernetAdapterIsAbout95() throws Exception {
        List<Integer> asked = new ArrayList<>();
        NetTest.Result r = run(NetTest.Transport.ETHERNET, new LinkSim(95, 512 * KB), asked);
        assertEquals(Arrays.asList(200), asked);
        NetTest.Step s = r.steps.get(0);
        assertEquals(NetTest.Outcome.LIMITED, s.outcome);
        assertTrue(s.toString(), s.growthMs > 20);
        assertEquals(95, r.linkMbps, 3);
        assertEquals(NetTest.Verdict.SLOW_100, NetTest.verdict(r));
    }

    @Test
    public void aDeepBufferThatOnlyDelaysStillStops() throws Exception {
        for (int ms : LENGTHS) {
            NetTest.Step s = NetTest.analyze(new LinkSim(300, 64 * 1024 * KB).step(400_000, ms));
            assertEquals(0, s.lossPct, 0.01);
            assertTrue(ms + " ms: " + s, s.growthMs > ms / 4.0);
            assertEquals(NetTest.Outcome.LIMITED, s.outcome);
            assertEquals(300, s.receivedMbps, 6);
        }
    }

    @Test
    public void aLinkAFewPercentSlowerIsLateAtTheShorterStep() {
        NetTest.Step s = NetTest.analyze(new LinkSim(384, 64 * 1024 * KB).step(400_000, NetTest.STEP_MS));
        assertEquals(0, s.lossPct, 0.01);
        assertTrue(s.toString(), s.growthMs > NetTest.MAX_GROWTH_MS);
        assertEquals(NetTest.Outcome.LIMITED, s.outcome);
        assertTrue(NetTest.looksLikeNoise(s));
    }

    @Test
    public void aReceiverPauseLateInTheStepIsNotALimit() {
        for (int ms : LENGTHS) {
            for (double pause : new double[]{50, 100}) {
                LinkSim sim = new LinkSim(1000, 256 * KB);
                sim.pauseAtMs = ms * 0.90;
                sim.pauseMs = pause;
                NetTest.Step s = NetTest.analyze(sim.step(400_000, ms));
                assertEquals(ms + " ms, " + pause + " ms pause: " + s, NetTest.Outcome.CLEAN, s.outcome);
            }
        }
    }

    @Test
    public void aReceiverThatPausesInEveryStepGetsNoFalseLimit() throws Exception {
        LinkSim sim = new LinkSim(1000, 256 * KB) {
            @Override
            NetTest.Measurement step(int kbps, int durationMs) {
                pauseAtMs = durationMs * 0.90;
                pauseMs = 50;
                return super.step(kbps, durationMs);
            }
        };
        List<Integer> asked = new ArrayList<>();
        NetTest.Result r = run(NetTest.Transport.ETHERNET, sim, asked);
        assertEquals(Arrays.asList(200, 400, 800), asked);
        assertTrue(r.toString(), r.atLeast);
        assertEquals(800, r.cleanMbps);
        assertEquals(0, NetTest.limitMbps(r));
        assertEquals(NetTest.Verdict.FINE, NetTest.verdict(r));
    }

    @Test
    public void aPcThatCannotSendIsNotTheNetwork() throws Exception {
        LinkSim sim = new LinkSim(1000, 256 * KB) {
            @Override
            NetTest.Measurement step(int kbps, int durationMs) {
                hostShare = kbps >= 800_000 ? 0.6 : 1;
                return super.step(kbps, durationMs);
            }
        };
        NetTest.Result r = run(NetTest.Transport.ETHERNET, sim, new ArrayList<>());
        assertEquals(NetTest.Outcome.HOST_LIMITED, r.steps.get(2).outcome);
        assertEquals(400, r.linkMbps);
        assertTrue(r.atLeast);
        assertTrue(r.hostLimited);
        assertEquals(0, NetTest.limitMbps(r));
        assertEquals(NetTest.Verdict.FINE, NetTest.verdict(r));
    }

    @Test
    public void aReceiverPauseIsNotQueueing() {
        for (int ms : LENGTHS) {
            for (double at : new double[]{ms / 2.0, ms * 0.95}) {
                LinkSim sim = new LinkSim(1000, 256 * KB);
                sim.pauseAtMs = at;
                sim.pauseMs = 30;
                NetTest.Step s = NetTest.analyze(sim.step(400_000, ms));
                assertEquals(ms + " ms, pause at " + at + ": " + s, NetTest.Outcome.CLEAN, s.outcome);
            }
        }
    }

    @Test
    public void lossJustOverHalfAPercentStops() {
        for (int ms : LENGTHS) {
            LinkSim sim = new LinkSim(1000, 256 * KB);
            sim.randomLossEvery = 150;
            assertEquals(NetTest.Outcome.LIMITED, NetTest.analyze(sim.step(200_000, ms)).outcome);
            sim.randomLossEvery = 400;
            assertEquals(NetTest.Outcome.CLEAN, NetTest.analyze(sim.step(200_000, ms)).outcome);
        }
    }

    @Test
    public void nothingArrivedIsNoResult() throws Exception {
        int[] calls = {0};
        NetTest.Result r = NetTest.run(NetTest.Transport.ETHERNET, (kbps, ms) -> {
            calls[0]++;
            NetTest.Measurement m = new NetTest.Measurement(kbps, ms);
            m.sent = NetTest.expectedPackets(kbps, ms);
            m.expected = m.sent;
            return m;
        }, null, 0, null);
        assertNull(r);
        assertEquals(1, calls[0]);
    }

    @Test
    public void nothingArrivingAfterACleanStepIsTriedAgainThenNoLimit() {
        List<NetTest.Step> steps = new ArrayList<>();
        steps.add(new NetTest.Step(200, NetTest.Outcome.CLEAN, 200, 0, 0, 1, 1));
        steps.add(new NetTest.Step(400, NetTest.Outcome.NO_DATA, 0, 100, 0, 0, 1));
        assertEquals(400, NetTest.nextMbps(NetTest.Transport.ETHERNET, steps));
        steps.add(new NetTest.Step(400, NetTest.Outcome.NO_DATA, 0, 100, 0, 0, 1));
        assertEquals(0, NetTest.nextMbps(NetTest.Transport.ETHERNET, steps));
        NetTest.Result r = NetTest.result(NetTest.Transport.ETHERNET, steps, 0);
        assertEquals(200, r.linkMbps);
        assertTrue(r.atLeast);
        assertEquals(NetTest.Verdict.FINE, NetTest.verdict(r));
        assertEquals(0, NetTest.limitMbps(r));
    }

    @Test
    public void aGigabitLinkWithALittleRandomLossIsNotSlow() {
        LinkSim sim = new LinkSim(1000, 256 * KB);
        sim.randomLossEvery = 150;
        List<Integer> asked = new ArrayList<>();
        NetTest.Result r;
        try {
            r = run(NetTest.Transport.ETHERNET, sim, asked);
        } catch (Exception e) {
            throw new AssertionError(e);
        }
        assertEquals(Arrays.asList(200, 200), asked);
        assertTrue(r.atLeast);
        assertEquals(199, r.linkMbps, 1);
        assertEquals(NetTest.Verdict.FINE, NetTest.verdict(r));
        assertEquals(0, NetTest.limitMbps(r));
    }

    @Test
    public void aBlipIsTriedAgainAndTheLadderGoesOn() throws Exception {
        LinkSim clean = new LinkSim(1000, 256 * KB);
        LinkSim lossy = new LinkSim(1000, 256 * KB);
        lossy.randomLossEvery = 100;
        List<Integer> asked = new ArrayList<>();
        boolean[] blipped = {false};
        NetTest.Result r = NetTest.run(NetTest.Transport.ETHERNET, (kbps, ms) -> {
            asked.add(kbps / 1000);
            if (kbps == 400_000 && !blipped[0]) {
                blipped[0] = true;
                return lossy.step(kbps, ms);
            }
            return clean.step(kbps, ms);
        }, null, 0, null);
        assertEquals(Arrays.asList(200, 400, 400, 800), asked);
        assertEquals(800, r.linkMbps);
        assertTrue(r.atLeast);
    }

    @Test
    public void aSlowerLinkIsNotTriedAgain() {
        for (int ms : LENGTHS) {
            assertFalse(NetTest.looksLikeNoise(NetTest.analyze(new LinkSim(170, 32 * KB).step(200_000, ms))));
            assertFalse(NetTest.looksLikeNoise(NetTest.analyze(new LinkSim(185, 32 * KB).step(200_000, ms))));
            assertFalse(NetTest.looksLikeNoise(NetTest.analyze(new LinkSim(300, 64 * KB).step(400_000, ms))));
        }
    }

    @Test
    public void duplicatesStrayAndReorderedPacketsAreHandled() {
        NetTest.Measurement clean = new LinkSim(1000, 256 * KB).step(200_000, NetTest.STEP_MS);
        NetTest.Measurement m = new NetTest.Measurement(200_000, NetTest.STEP_MS);
        m.expected = clean.expected;
        m.sent = clean.sent;
        for (int i = clean.count - 1; i >= 0; i--) {
            m.add(clean.seq[i], clean.atNs[i]);
            if (i % 200 == 0) m.add(clean.seq[i], clean.atNs[i] + 5_000_000);
        }
        m.add(-1, clean.atNs[0]);
        m.add(clean.expected + 7, clean.atNs[0]);
        NetTest.Step s = NetTest.analyze(m);
        assertEquals(NetTest.Outcome.CLEAN, s.outcome);
        assertEquals(clean.count, s.received);
    }

    @Test
    public void wifiIsTestedLower() throws Exception {
        List<Integer> asked = new ArrayList<>();
        NetTest.Result r = run(NetTest.Transport.WIFI, new LinkSim(150, 1024 * KB), asked);
        assertEquals(Arrays.asList(50, 100, 200), asked);
        assertEquals(100, r.cleanMbps);
        assertEquals(150, r.linkMbps, 4);
        assertEquals(NetTest.Verdict.FINE, NetTest.verdict(r));
    }

    @Test
    public void verdictThresholds() {
        assertEquals(NetTest.Verdict.SLOW_100, NetTest.verdict(result(NetTest.Transport.ETHERNET, 119, false)));
        assertEquals(NetTest.Verdict.SLOW_HUB, NetTest.verdict(result(NetTest.Transport.ETHERNET, 120, false)));
        assertEquals(NetTest.Verdict.SLOW_HUB, NetTest.verdict(result(NetTest.Transport.ETHERNET, 249, false)));
        assertEquals(NetTest.Verdict.FINE, NetTest.verdict(result(NetTest.Transport.ETHERNET, 250, false)));
        assertEquals(NetTest.Verdict.FINE, NetTest.verdict(result(NetTest.Transport.ETHERNET, 200, true)));
        assertEquals(NetTest.Verdict.FINE, NetTest.verdict(result(NetTest.Transport.OTHER, 90, false)));
        assertEquals(NetTest.Verdict.FINE, NetTest.verdict(null));
    }

    static NetTest.Result result(NetTest.Transport t, int link, boolean atLeast) {
        return new NetTest.Result(t, 0, atLeast ? link : 0, link, atLeast, false, new ArrayList<>());
    }

    @Test
    public void jsonRoundTrip() throws Exception {
        NetTest.Result r = run(NetTest.Transport.ETHERNET, new LinkSim(300, 64 * KB), new ArrayList<>());
        NetTest.Result back = NetTest.fromJson(NetTest.toJson(r));
        assertEquals(r.transport, back.transport);
        assertEquals(r.testedAtMs / 1000 * 1000, back.testedAtMs);
        assertEquals(r.linkMbps, back.linkMbps);
        assertEquals(r.cleanMbps, back.cleanMbps);
        assertEquals(r.atLeast, back.atLeast);
        assertEquals(r.steps.size(), back.steps.size());
        assertEquals(r.steps.get(1).outcome, back.steps.get(1).outcome);
        assertEquals(r.steps.get(1).receivedMbps, back.steps.get(1).receivedMbps, 0.06);
        assertEquals("slow_hub", NetTest.toJson(result(NetTest.Transport.ETHERNET, 170, false)).getString("verdict"));
        assertNull(NetTest.fromJson(new org.json.JSONObject("{\"link_mbps\": 0, \"tested_at\": 1}")));
    }

    @Test
    public void anInterruptedRunStops() {
        Thread.currentThread().interrupt();
        try {
            NetTest.run(NetTest.Transport.ETHERNET, (kbps, ms) -> {
                throw new IOException("not reached");
            }, null, 0, null);
            throw new AssertionError("expected InterruptedException");
        } catch (InterruptedException expected) {
        } catch (IOException e) {
            throw new AssertionError(e);
        } finally {
            Thread.interrupted();
        }
    }
}

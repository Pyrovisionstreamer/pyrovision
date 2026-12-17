package ca.pyrovision.tv.pyrowave;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;

import ca.pyrovision.tv.netcheck.NetTest;
import ca.pyrovision.tv.netcheck.NetTestStore;
import ca.pyrovision.tv.settings.MapPrefs;

public class CodecPlannerMeasuredLinkTest {
    static CodecPlanner.Inputs auto(int measuredMbps) {
        CodecPlanner.Inputs in = CodecPlannerTest.in("auto", true, true);
        in.measuredLinkMbps = measuredMbps;
        return in;
    }

    @Test
    public void thresholds() {
        assertEquals(125, PyroModes.linkNeededMbps(PyroModes.Tier.P1080, 60));
        assertEquals(125, PyroModes.linkNeededMbps(PyroModes.Tier.P1080, 30));
        assertEquals(225, PyroModes.linkNeededMbps(PyroModes.Tier.P1440, 60));
        assertEquals(250, PyroModes.linkNeededMbps(PyroModes.Tier.P2160, 30));
        assertEquals(500, PyroModes.linkNeededMbps(PyroModes.Tier.P2160, 60));
        assertTrue(PyroModes.linkFits(PyroModes.Tier.P1080, 60, 125));
        assertFalse(PyroModes.linkFits(PyroModes.Tier.P1080, 60, 124));
        assertTrue(PyroModes.linkFits(PyroModes.Tier.P2160, 60, 0));
    }

    @Test
    public void noResultChangesNothing() {
        CodecPlanner.Plan p = CodecPlanner.plan(auto(0));
        assertEquals(CodecPlanner.LINK_CLAIM_FAST_MBPS, p.linkClaimMbps);
        assertEquals(PyroModes.MAX_1080P60_KBPS, p.maxKbps);
    }

    @Test
    public void theHubAfterTheMonitorClaims170() {
        CodecPlanner.Plan p = CodecPlanner.plan(auto(170));
        assertTrue(p.pyrowave());
        assertEquals(170, p.linkClaimMbps);
        assertEquals(136_000, p.maxKbps);
        assertEquals(100_000, p.startKbps);
    }

    @Test
    public void aLimitNeverRaisesTheRule() {
        CodecPlanner.Inputs in = auto(300);
        in.learnedCeilingKbps = 200_000;
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertEquals(CodecPlanner.LINK_CLAIM_SAFE_MBPS, p.linkClaimMbps);
        assertEquals(PyroModes.MAX_1080P60_KBPS, p.maxKbps);
        assertEquals(CodecPlanner.LINK_CLAIM_FAST_MBPS, CodecPlanner.plan(auto(790)).linkClaimMbps);
    }

    @Test
    public void fastEthernetGetsHevcOnAuto() {
        CodecPlanner.Plan p = CodecPlanner.plan(auto(95));
        assertEquals(CodecPlanner.Codec.HEVC, p.codec);
        assertTrue(p.reason, p.reason.contains("network test measured 95"));
        assertEquals(0, p.linkClaimMbps);
    }

    @Test
    public void aForcedPyroWaveIgnoresTheGateButKeepsTheClaim() {
        CodecPlanner.Inputs in = CodecPlannerTest.in("pyrowave", true, true);
        in.measuredLinkMbps = 95;
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertTrue(p.pyrowave());
        assertEquals(95, p.linkClaimMbps);
        assertEquals(PyroModes.FLOOR_1080P_KBPS, p.maxKbps);
        assertEquals(PyroModes.FLOOR_1080P_KBPS, p.startKbps);
    }

    @Test
    public void autoStepsDownToTheSizeTheLinkCarries() {
        CodecPlanner.Inputs in = auto(300);
        in.width = 3840;
        in.height = 2160;
        in.fps = 60;
        in.displayWidth = 3840;
        in.displayHeight = 2160;
        in.decode = t -> 2000;
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertTrue(p.pyrowave());
        assertEquals(PyroModes.Tier.P1440, p.tier);
        assertTrue(p.stepDown, p.stepDown.contains("network test measured 300"));
        assertEquals(300, p.linkClaimMbps);
        assertEquals(240_000, p.maxKbps);
        assertEquals(180_000, p.startKbps);
        in.measuredLinkMbps = 0;
        CodecPlanner.Plan free = CodecPlanner.plan(in);
        assertEquals(PyroModes.Tier.P2160, free.tier);
        assertEquals(CodecPlanner.LINK_CLAIM_LARGE_MBPS, free.linkClaimMbps);
    }

    static NetTest.Step step(int mbps, NetTest.Outcome outcome, double arrived) {
        int sent = NetTest.expectedPackets(mbps * 1000);
        int received = (int) (sent * arrived / mbps);
        return new NetTest.Step(mbps, outcome, arrived, 100.0 * (sent - received) / sent, 0.3, received, sent);
    }

    static NetTest.Result result(NetTest.Transport t, NetTest.Step... steps) {
        List<NetTest.Step> list = new ArrayList<>();
        for (NetTest.Step s : steps) list.add(s);
        return NetTest.result(t, list, 1_000_000L);
    }

    static NetTest.Result gigabit() {
        return result(NetTest.Transport.ETHERNET, step(200, NetTest.Outcome.CLEAN, 200),
                step(400, NetTest.Outcome.CLEAN, 400), step(800, NetTest.Outcome.CLEAN, 800));
    }

    static CodecPlanner.Inputs passed(int passedMbps) {
        CodecPlanner.Inputs in = CodecPlannerTest.in("auto", true, true);
        in.passedLinkMbps = passedMbps;
        return in;
    }

    @Test
    public void onlyATopStepThatArrivedCleanOnEthernetIsAGigabitPass() {
        NetTest.Result pass = gigabit();
        assertTrue(pass.atLeast);
        assertEquals(0, NetTest.limitMbps(pass));
        assertEquals(800, CodecPlanner.passedLinkMbps(pass));
        NetTest.Result noise = result(NetTest.Transport.ETHERNET, step(200, NetTest.Outcome.CLEAN, 200),
                step(400, NetTest.Outcome.CLEAN, 400), step(800, NetTest.Outcome.LIMITED, 790),
                step(800, NetTest.Outcome.LIMITED, 792));
        assertTrue(noise.atLeast);
        assertEquals(0, CodecPlanner.passedLinkMbps(noise));
        NetTest.Result blip = result(NetTest.Transport.ETHERNET, step(200, NetTest.Outcome.CLEAN, 200),
                step(400, NetTest.Outcome.CLEAN, 400), step(800, NetTest.Outcome.LIMITED, 790),
                step(800, NetTest.Outcome.CLEAN, 800));
        assertEquals(800, CodecPlanner.passedLinkMbps(blip));
        NetTest.Result host = result(NetTest.Transport.ETHERNET, step(200, NetTest.Outcome.CLEAN, 200),
                step(400, NetTest.Outcome.CLEAN, 400), step(800, NetTest.Outcome.HOST_LIMITED, 700));
        assertTrue(host.hostLimited);
        assertEquals(0, CodecPlanner.passedLinkMbps(host));
        NetTest.Result wifi = result(NetTest.Transport.WIFI, step(50, NetTest.Outcome.CLEAN, 50),
                step(100, NetTest.Outcome.CLEAN, 100), step(200, NetTest.Outcome.CLEAN, 200));
        assertEquals(0, CodecPlanner.passedLinkMbps(wifi));
        NetTest.Result hub = result(NetTest.Transport.ETHERNET, step(200, NetTest.Outcome.LIMITED, 170));
        assertEquals(170, NetTest.limitMbps(hub));
        assertEquals(0, CodecPlanner.passedLinkMbps(hub));
        NetTest.Result at300 = result(NetTest.Transport.ETHERNET, step(200, NetTest.Outcome.CLEAN, 200),
                step(400, NetTest.Outcome.LIMITED, 300));
        assertEquals(0, CodecPlanner.passedLinkMbps(at300));
        assertEquals(0, CodecPlanner.passedLinkMbps(null));
        assertEquals(800, CodecPlanner.passedLinkMbps(NetTest.fromJson(NetTest.toJson(pass))));
    }

    @Test
    public void aGigabitPassSurvivesTheStoreAsSessionSettingsReadsIt() {
        NetTestStore store = new NetTestStore(new MapPrefs());
        store.put("eth|pc-1|192.0.2.10", gigabit(), "102", "eth0", "pc-1");
        NetTest.Result back = store.usable("eth|pc-1|192.0.2.10", "102", "eth0", "pc-1", 1_000_000L + 60_000);
        assertEquals(3, back.steps.size());
        assertEquals(0, NetTest.limitMbps(back));
        assertEquals(800, CodecPlanner.passedLinkMbps(back));
        CodecPlanner.Inputs in = passed(CodecPlanner.passedLinkMbps(back));
        in.learnedCeilingKbps = 150_000;
        assertEquals(800, CodecPlanner.plan(in).linkClaimMbps);
        assertNull(store.usable("eth|pc-1|192.0.2.10", "117", "eth0", "pc-1", 1_000_000L + 60_000));
    }

    @Test
    public void aGigabitPassRaisesThe1080pClaimWhereTheRuleSaysSafe() {
        CodecPlanner.Inputs in = passed(800);
        in.learnedCeilingKbps = 150_000;
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertTrue(p.pyrowave());
        assertEquals(800, p.linkClaimMbps);
        assertEquals(PyroModes.MAX_1080P60_KBPS, p.maxKbps);
        assertEquals(100_000, p.startKbps);
        in.passedLinkMbps = 0;
        assertEquals(CodecPlanner.LINK_CLAIM_SAFE_MBPS, CodecPlanner.plan(in).linkClaimMbps);
        assertEquals(800, CodecPlanner.plan(passed(800)).linkClaimMbps);
        CodecPlanner.Inputs forced = CodecPlannerTest.in("pyrowave", true, true);
        forced.passedLinkMbps = 800;
        assertEquals(800, CodecPlanner.plan(forced).linkClaimMbps);
    }

    @Test
    public void aGigabitPassChangesNothingElse() {
        CodecPlanner.Inputs k = passed(800);
        k.width = 3840;
        k.height = 2160;
        k.displayWidth = 3840;
        k.displayHeight = 2160;
        k.decode = t -> 2000;
        CodecPlanner.Plan large = CodecPlanner.plan(k);
        assertEquals(PyroModes.Tier.P2160, large.tier);
        assertEquals(CodecPlanner.LINK_CLAIM_LARGE_MBPS, large.linkClaimMbps);
        assertEquals(CodecPlanner.LINK_CLAIM_FAST_MBPS, CodecPlanner.plan(passed(400)).linkClaimMbps);
        CodecPlanner.Inputs both = passed(800);
        both.measuredLinkMbps = 300;
        assertEquals(300, CodecPlanner.plan(both).linkClaimMbps);
        assertEquals(PyroModes.MAX_1080P60_KBPS, CodecPlanner.plan(both).maxKbps);
        CodecPlanner.Inputs desktop = passed(800);
        desktop.desktopSource = true;
        assertEquals(0, CodecPlanner.plan(desktop).linkClaimMbps);
    }
}

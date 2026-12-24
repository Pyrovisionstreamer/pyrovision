package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.pyrowave.CodecPlanner;
import ca.pyrovision.tv.pyrowave.PyroModes;

public class SessionSettingsCapTest {
    @Test
    public void hevcIsCappedOnlyAtTheProductsTop() {
        assertEquals(SessionSettings.MAX_ASK_KBPS, SessionSettings.maxAskKbps(false, 0));
        assertEquals(SessionSettings.MAX_ASK_KBPS, SessionSettings.maxAskKbps(false, 80000));
    }

    @Test
    public void pyroWaveKeepsItsPlanCap() {
        assertEquals(240000, SessionSettings.maxAskKbps(true, 240000));
        assertEquals(80000, SessionSettings.maxAskKbps(true, 80000));
    }

    @Test
    public void noAskGoesAboveTheEnginesCeiling() {
        int ceiling = ca.pyrovision.tv.pyrowave.PyroModes.ENGINE_MAX_KBPS;
        assertEquals(ceiling, SessionSettings.maxAskKbps(true, 605000));
        assertEquals(ceiling, SessionSettings.withinEngineCeiling(605000));
        assertEquals(ceiling, SessionSettings.withinEngineCeiling(ceiling));
        assertEquals(220000, SessionSettings.withinEngineCeiling(220000));
        BitrateTuner.Profile p = BitrateTuner.Profile.PYROWAVE;
        assertEquals(ceiling, BitrateTuner.startKbps(p, 0, 605000, 605000));
        assertEquals(ceiling, BitrateTuner.startKbps(p, 700000, 100000, 605000));
        assertEquals(ceiling, BitrateTuner.startKbps(BitrateTuner.Profile.pyrowave(ca.pyrovision.tv.pyrowave.PyroModes.Tier.P2160, 640000), 0, 100000, 605000));
        assertEquals(ceiling, StreamRecovery.resumeKbps(true, 605000));
        assertEquals(0, StreamRecovery.resumeKbps(false, 605000));
    }

    @Test
    public void everyOfferedPyroWaveBitrateIsUsedAsPicked() {
        for (int fps : new int[]{30, 60, 90, 120}) {
            for (PyroModes.Tier t : PyroModes.Tier.values()) {
                PyroModes.Limits l = PyroModes.limits(t, fps);
                if (!l.feasible()) continue;
                CodecPlanner.Inputs in = new CodecPlanner.Inputs();
                in.preference = CodecPlanner.PREF_PYROWAVE;
                in.capable = true;
                in.width = t.width;
                in.height = t.height;
                in.fps = fps;
                in.decode = x -> 1000;
                CodecPlanner.Plan p = CodecPlanner.plan(in);
                assertEquals(t, p.tier);
                int max = SessionSettings.maxAskKbps(true, p.maxKbps);
                int[] rates = Bitrates.pyroWave(p.floorKbps, max, 0);
                assertTrue(t + " " + fps, rates.length > 1);
                for (int r : rates) {
                    assertEquals(r, Bitrates.used(r, true, p.floorKbps, max));
                    assertTrue(r + " at " + t + " " + fps, r <= l.maxKbps && r <= PyroModes.ENGINE_MAX_KBPS);
                    assertTrue("the engine paces at 80 % of the claim", r <= p.linkClaimMbps * 800);
                }
            }
        }
    }

    @Test
    public void aFixedBitrateFollowsTheFormatThatRuns() {
        assertArrayEquals(new int[]{0, 80000, 100000, 150000, 200000}, Bitrates.pyroWave(80000, 220000, 0));
        assertArrayEquals(new int[]{0, 80000, 100000, 136000}, Bitrates.pyroWave(80000, 136000, 136000));
        assertEquals(150000, Bitrates.normal(0)[Bitrates.normal(0).length - 1]);
        assertEquals("a PyroWave rate in HEVC", 0, Bitrates.used(400000, false, 0, 150000));
        assertEquals("under PyroWave's floor", 0, Bitrates.used(20000, true, 80000, 440000));
        assertEquals(20000, Bitrates.used(20000, false, 0, 150000));
    }
}

package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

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
}

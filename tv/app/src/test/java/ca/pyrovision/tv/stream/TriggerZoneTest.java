package ca.pyrovision.tv.stream;

import org.junit.Test;

import static org.junit.Assert.assertEquals;

public class TriggerZoneTest {
    private static float rest(float v) {
        return TriggerZone.apply(v, TriggerZone.REST);
    }

    @Test
    public void lightPressesUnderUpstreamsThirteenPercentReachThePc() {
        assertEquals(0.05f, rest(0.05f), 0);
        assertEquals(0.10f, rest(0.10f), 0);
        assertEquals(0.12f, rest(0.12f), 0);
        assertEquals(1.0f, rest(1.0f), 0);
    }

    @Test
    public void aRestingTriggerReadsReleased() {
        assertEquals(0f, rest(0f), 0);
        assertEquals(0f, rest(0.01f), 0);
        assertEquals(0f, rest(TriggerZone.REST), 0);
        assertEquals(0, (byte) (rest(0.015f) * 0xFF));
    }

    @Test
    public void theAxisFlatCountsBetweenTwoAndThirteenPercent() {
        assertEquals(TriggerZone.REST, TriggerZone.zone(0f), 0);
        assertEquals(TriggerZone.REST, TriggerZone.zone(0.01f), 0);
        assertEquals(TriggerZone.REST, TriggerZone.zone(Float.NaN), 0);
        assertEquals(0.0625f, TriggerZone.zone(0.0625f), 0);
        assertEquals(TriggerZone.MAX, TriggerZone.zone(0.25f), 0);
        assertEquals(0f, TriggerZone.apply(0.05f, TriggerZone.zone(0.0625f)), 0);
    }

    @Test
    public void forwardTriggersKeepThirtyPercent() {
        assertEquals(0f, TriggerZone.apply(0.25f, 0.30f), 0);
        assertEquals(0.31f, TriggerZone.apply(0.31f, 0.30f), 0);
    }
}

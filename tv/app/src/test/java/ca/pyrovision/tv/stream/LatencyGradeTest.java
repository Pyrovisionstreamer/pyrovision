package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

public class LatencyGradeTest {
    @Test
    public void grades() {
        assertEquals(LatencyGrade.GREAT, LatencyGrade.of(6.5));
        assertEquals(LatencyGrade.GREAT, LatencyGrade.of(9.99));
        assertEquals(LatencyGrade.OK, LatencyGrade.of(10));
        assertEquals(LatencyGrade.OK, LatencyGrade.of(19.9));
        assertEquals(LatencyGrade.LAGGY, LatencyGrade.of(20));
        assertEquals(LatencyGrade.LAGGY, LatencyGrade.of(32));
        assertEquals(LatencyGrade.UNKNOWN, LatencyGrade.of(Double.NaN));
        assertEquals(LatencyGrade.UNKNOWN, LatencyGrade.of(0));
    }

    @Test
    public void formatting() {
        assertEquals("6.5", LatencyGrade.format(6.49));
        assertEquals("14", LatencyGrade.format(14.2));
        assertEquals("–", LatencyGrade.format(Double.NaN));
    }
}

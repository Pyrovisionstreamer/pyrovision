package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;

public class SessionLatencyTest {
    private final List<float[]> saved = new ArrayList<>();
    private final List<String> resolutions = new ArrayList<>();
    private final List<String> transports = new ArrayList<>();
    private final SessionLatency.Sink sink = (total, host, net, decode, resolution, transport) -> {
        saved.add(new float[]{total, host, net, decode});
        resolutions.add(resolution);
        transports.add(transport);
    };

    @Test
    public void savesTheAverages() {
        SessionLatency s = new SessionLatency();
        s.add(10, 3, 2, 5);
        s.add(14, 5, 4, 5);
        assertTrue(s.saveOnce("1080p", "eth", sink));
        assertEquals(1, saved.size());
        assertEquals(12f, saved.get(0)[0], 1e-6);
        assertEquals(4f, saved.get(0)[1], 1e-6);
        assertEquals(3f, saved.get(0)[2], 1e-6);
        assertEquals(5f, saved.get(0)[3], 1e-6);
        assertEquals("1080p", resolutions.get(0));
        assertEquals("eth", transports.get(0));
    }

    @Test
    public void anUnknownHostTimeCountsAsZero() {
        SessionLatency s = new SessionLatency();
        s.add(7, Double.NaN, 2, 5);
        s.add(11, 4, 2, 5);
        s.saveOnce("720p", "wifi", sink);
        assertEquals(2f, saved.get(0)[1], 1e-6);
    }

    @Test
    public void nothingWithoutASample() {
        SessionLatency s = new SessionLatency();
        assertFalse(s.saveOnce("1080p", "wifi", sink));
        assertTrue(saved.isEmpty());
        s.add(9, 3, 1, 5);
        assertTrue(s.saveOnce("1080p", "wifi", sink));
        assertEquals(1, saved.size());
    }

    @Test
    public void theFirstWriteWins() {
        SessionLatency s = new SessionLatency();
        s.add(10, 3, 2, 5);
        assertTrue(s.saveOnce("1080p", "wifi", sink));
        s.add(30, 3, 22, 5);
        assertFalse(s.saveOnce("1080p", "wifi", sink));
        assertEquals(1, saved.size());
        assertEquals(10f, saved.get(0)[0], 1e-6);
    }
}

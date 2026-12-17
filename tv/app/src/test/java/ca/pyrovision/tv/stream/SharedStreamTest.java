package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.link.LinkJson;
import ca.pyrovision.tv.link.LinkModels.Status;
import ca.pyrovision.tv.stream.SharedStream.QuitChoice;

public class SharedStreamTest {
    private static final double FRAME_MS = 4.2;

    private static Status status(String latency, String sessions) throws Exception {
        return LinkJson.status("{\"streaming\": true, \"engine\": {\"running\": true, \"version\": \"x\"},"
                + "\"source\": null, \"session\": {\"client_name\": \"Fire TV\", \"app\": \"Desktop\","
                + " \"width\": 1920, \"height\": 1080, \"fps\": 60, \"codec\": \"hevc\", \"bitrate_kbps\": 20000},"
                + "\"latency_ms\": " + latency + ", \"health\": \"fair\""
                + (sessions != null ? ", \"sessions\": " + sessions : "") + "}");
    }

    private static String session(String name, double hostMs, boolean you) {
        return "{\"client_name\": \"" + name + "\", \"width\": 1920, \"height\": 1080, \"fps\": 60,"
                + " \"codec\": \"hevc\", \"bitrate_kbps\": 20000,"
                + " \"host_latency_ms\": {\"host_avg\": " + hostMs + ", \"host_max\": 9.0}, \"you\": " + you + "}";
    }

    private static final String LAT_7 = "{\"host_avg\": 7.0, \"host_max\": 11.7}";

    @Test
    public void ownLatencyFromAV17Host() throws Exception {
        Status s = status(LAT_7, "[" + session("Fire TV", 7.0, true) + "," + session("Phone", 3.0, false) + "]");
        assertEquals(7.0, SharedStream.hostMs(s, true, FRAME_MS), 1e-9);
        assertEquals(2, s.deviceCount());
        assertEquals("Fire TV", s.own().clientName);
    }

    @Test
    public void severalDevicesWithoutOursMarkedUseTheFrameHeaders() throws Exception {
        Status s = status(LAT_7, "[" + session("Fire TV", 7.0, false) + "," + session("Phone", 3.0, false) + "]");
        assertEquals(FRAME_MS, SharedStream.hostMs(s, true, FRAME_MS), 1e-9);
        s = status("null", "[" + session("Fire TV", 7.0, false) + "," + session("Phone", 3.0, false) + "]");
        assertEquals(FRAME_MS, SharedStream.hostMs(s, true, FRAME_MS), 1e-9);
    }

    @Test
    public void oneDeviceOrAnOlderHostAsBefore() throws Exception {
        assertEquals(7.0, SharedStream.hostMs(status(LAT_7, "[" + session("Fire TV", 7.0, false) + "]"), true, FRAME_MS), 1e-9);
        Status old = status(LAT_7, null);
        assertNull(old.sessions);
        assertEquals(1, old.deviceCount());
        assertEquals(7.0, SharedStream.hostMs(old, true, FRAME_MS), 1e-9);
    }

    @Test
    public void linkOfflineOrNoStatusUsesTheFrameHeaders() throws Exception {
        Status s = status(LAT_7, "[" + session("Fire TV", 7.0, true) + "]");
        assertEquals(FRAME_MS, SharedStream.hostMs(s, false, FRAME_MS), 1e-9);
        assertEquals(FRAME_MS, SharedStream.hostMs(null, true, FRAME_MS), 1e-9);
        assertTrue(Double.isNaN(SharedStream.hostMs(null, true, Double.NaN)));
    }

    @Test
    public void quitOffersLeaveOnlyWhileOthersWatch() throws Exception {
        Status two = status(LAT_7, "[" + session("Fire TV", 7.0, true) + "," + session("Phone", 3.0, false) + "]");
        assertEquals(QuitChoice.LEAVE_OR_END_ALL, SharedStream.quitChoice(two, true));
        assertEquals(QuitChoice.CONFIRM_QUIT, SharedStream.quitChoice(two, false));
        assertEquals(QuitChoice.CONFIRM_QUIT, SharedStream.quitChoice(null, true));
        Status one = status(LAT_7, "[" + session("Fire TV", 7.0, true) + "]");
        assertEquals(QuitChoice.CONFIRM_QUIT, SharedStream.quitChoice(one, true));
        assertEquals(QuitChoice.CONFIRM_QUIT, SharedStream.quitChoice(status(LAT_7, null), true));
        Status idle = LinkJson.status("{\"streaming\": false, \"engine\": {\"running\": true}, \"source\": null,"
                + " \"session\": null, \"latency_ms\": null, \"health\": \"unknown\", \"sessions\": []}");
        assertEquals(0, idle.deviceCount());
        assertEquals(QuitChoice.CONFIRM_QUIT, SharedStream.quitChoice(idle, true));
    }

    @Test
    public void othersAreNamedWhenOursIsKnown() throws Exception {
        assertEquals("Phone", SharedStream.othersText(status(LAT_7,
                "[" + session("Fire TV", 7.0, true) + "," + session("Phone", 3.0, false) + "]")));
        assertEquals("Phone and Tablet", SharedStream.othersText(status(LAT_7,
                "[" + session("Fire TV", 7.0, true) + "," + session("Phone", 3.0, false) + "," + session("Tablet", 3.0, false) + "]")));
        assertEquals("Phone, Tablet and Laptop", SharedStream.othersText(status(LAT_7,
                "[" + session("Phone", 3.0, false) + "," + session("Tablet", 3.0, false) + ","
                        + session("Fire TV", 7.0, true) + "," + session("Laptop", 3.0, false) + "]")));
        assertNull(SharedStream.othersText(status(LAT_7,
                "[" + session("Fire TV", 7.0, false) + "," + session("Phone", 3.0, false) + "]")));
        assertFalse(SharedStream.figureIsOurs(status(LAT_7,
                "[" + session("Fire TV", 7.0, false) + "," + session("Phone", 3.0, false) + "]")));
    }
}

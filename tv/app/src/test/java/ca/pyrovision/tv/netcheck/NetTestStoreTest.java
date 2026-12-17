package ca.pyrovision.tv.netcheck;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import java.util.ArrayList;

import org.json.JSONObject;
import org.junit.Test;

import ca.pyrovision.tv.settings.MapPrefs;

public class NetTestStoreTest {
    static final long DAY = 24L * 3600 * 1000;
    static final long T0 = 1_761_000_000_000L;

    static NetTest.Result eth(int link, long at) {
        return new NetTest.Result(NetTest.Transport.ETHERNET, at, 0, link, false, false, new ArrayList<>());
    }

    @Test
    public void firstEthernetConnectIsDue() {
        NetTestStore s = new NetTestStore(new MapPrefs());
        assertTrue(s.due("eth", "102", "eth0", "pc-1", T0));
        assertNull(s.get("eth"));
        assertNull(s.usable("eth", "102", "eth0", "pc-1", T0));
    }

    @Test
    public void aWifiResultKeepsTheBandItWasMeasuredOn() {
        NetTestStore s = new NetTestStore(new MapPrefs());
        NetTest.Result wifi = new NetTest.Result(NetTest.Transport.WIFI, T0, 100, 101, false, false, new ArrayList<>());
        s.put("wifi@g", wifi, "102", "wlan0", "pc-1", "5");
        assertEquals("5", s.get("wifi@g").band);
        s.put("eth", eth(300, T0), "102", "eth0", "pc-1");
        assertNull(s.get("eth").band);
    }

    @Test
    public void aResultHoldsUntilTheLinkChanges() {
        NetTestStore s = new NetTestStore(new MapPrefs());
        s.put("eth", eth(300, T0), "102", "eth0", "pc-1");
        assertFalse(s.due("eth", "102", "eth0", "pc-1", T0 + 5 * DAY));
        assertTrue(s.due("eth", "117", "eth0", "pc-1", T0 + DAY));
        assertTrue(s.due("eth", "102", "eth1", "pc-1", T0 + DAY));
        assertTrue(s.due("eth", "102", "eth0", "pc-2", T0 + DAY));
        assertTrue(s.due("eth", "102", "eth0", "pc-1", T0 + 31 * DAY));
        assertTrue(s.due("eth", "102", "eth0", "pc-1", T0 - DAY));
    }

    @Test
    public void planningUsesResultsUpTo30Days() {
        NetTestStore s = new NetTestStore(new MapPrefs());
        s.put("eth", eth(170, T0), "102", "eth0", "pc-1");
        assertEquals(170, s.usable("eth", "102", "eth0", "pc-1", T0 + 29 * DAY).linkMbps);
        assertNull(s.usable("eth", "102", "eth0", "pc-1", T0 + 31 * DAY));
        assertNull(s.usable("wifi@192.0.2.1", "102", "eth0", "pc-1", T0));
    }

    @Test
    public void anEthernetResultOnlyLimitsTheLinkItWasMeasuredOn() {
        NetTestStore s = new NetTestStore(new MapPrefs());
        s.put("eth", eth(95, T0), "102", "eth0", "pc-1");
        assertEquals(95, s.usable("eth", "102", "eth0", "pc-1", T0 + DAY).linkMbps);
        assertNull(s.usable("eth", "117", "eth0", "pc-1", T0 + DAY));
        assertNull(s.usable("eth", "102", "eth1", "pc-1", T0 + DAY));
        assertNull(s.usable("eth", "102", "eth0", "pc-2", T0 + DAY));
        assertTrue(s.due("eth", "117", "eth0", "pc-1", T0 + DAY));
        assertFalse(s.due("eth", "102", "eth0", "pc-1", T0 + DAY));
        s.attempted("eth", "117", T0 + DAY);
        assertFalse(s.due("eth", "117", "eth0", "pc-1", T0 + DAY + 60_000));
        assertNull(s.usable("eth", "117", "eth0", "pc-1", T0 + DAY + 60_000));
    }

    @Test
    public void aWifiResultIsKeptAcrossReconnects() {
        NetTestStore s = new NetTestStore(new MapPrefs());
        s.put("wifi", new NetTest.Result(NetTest.Transport.WIFI, T0, 0, 160, false, false, new ArrayList<>()),
                "102", "wlan0", "pc-1");
        assertEquals(160, s.usable("wifi", "130", "wlan0", "pc-1", T0 + DAY).linkMbps);
    }

    @Test
    public void aFailedAttemptWaitsTenMinutesOnThatNetwork() {
        NetTestStore s = new NetTestStore(new MapPrefs());
        s.attempted("eth", "102", T0);
        assertFalse(s.due("eth", "102", "eth0", "pc-1", T0 + 60_000));
        assertTrue(s.due("eth", "102", "eth0", "pc-1", T0 + 11 * 60_000));
        assertTrue(s.due("eth", "118", "eth0", "pc-1", T0 + 60_000));
        s.put("eth", eth(300, T0 + 1), "102", "eth0", "pc-1");
        assertFalse(s.due("eth", "102", "eth0", "pc-1", T0 + 2));
    }

    @Test
    public void theNoticeIsShownOncePerKindUntilAFastResult() {
        NetTestStore s = new NetTestStore(new MapPrefs());
        s.put("eth", eth(170, T0), "102", "eth0", "pc-1");
        assertEquals(NetTest.Verdict.SLOW_HUB, s.noticeDue("eth"));
        s.noticeShown("eth", NetTest.Verdict.SLOW_HUB);
        assertNull(s.noticeDue("eth"));
        s.put("eth", eth(165, T0 + DAY), "105", "eth0", "pc-1");
        assertNull(s.noticeDue("eth"));
        s.put("eth", eth(95, T0 + DAY), "106", "eth0", "pc-1");
        assertEquals(NetTest.Verdict.SLOW_100, s.noticeDue("eth"));
        s.noticeShown("eth", NetTest.Verdict.SLOW_100);
        s.put("eth", eth(300, T0 + 2 * DAY), "107", "eth0", "pc-1");
        assertNull(s.noticeDue("eth"));
        s.put("eth", eth(170, T0 + 3 * DAY), "108", "eth0", "pc-1");
        assertEquals(NetTest.Verdict.SLOW_HUB, s.noticeDue("eth"));
    }

    @Test
    public void theLinkReportCarriesNoNetworkDetails() throws Exception {
        NetTestStore s = new NetTestStore(new MapPrefs());
        assertNull(s.lastReport());
        s.put("wifi:Home", new NetTest.Result(NetTest.Transport.WIFI, T0, 100, 150, false, false, new ArrayList<>()),
                "103", "wlan0", "pc-1");
        JSONObject o = new JSONObject(s.lastReport());
        assertEquals("wifi", o.getString("transport"));
        assertEquals(150, o.getInt("link_mbps"));
        assertFalse(o.has("network"));
        assertFalse(o.has("iface"));
        assertFalse(o.toString().contains("Home"));
        assertEquals("103", s.get("wifi:Home").network);
    }

    @Test
    public void aBrokenRecordIsNoResult() {
        MapPrefs p = new MapPrefs();
        p.putString(NetTestStore.resultKey("eth"), "{not json");
        NetTestStore s = new NetTestStore(p);
        assertNull(s.get("eth"));
        assertTrue(s.due("eth", "1", "eth0", null, T0));
        p.putString(NetTestStore.attemptKey("eth"), "garbage");
        assertTrue(s.due("eth", "1", "eth0", null, T0));
    }
}

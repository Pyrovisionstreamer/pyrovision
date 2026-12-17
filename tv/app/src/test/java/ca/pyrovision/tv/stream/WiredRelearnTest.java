package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;

public class WiredRelearnTest {
    private static final String ETH = NetworkKey.of("eth", "9B29", "192.0.2.218");
    private static final String WIFI = NetworkKey.of("wifi", "9B29", "192.0.2.218");

    @Test
    public void wiredKeysInEveryStoreAreStale() {
        assertTrue(WiredRelearn.stale(NetworkKey.link(ETH, "eth0"), "160"));
        assertTrue(WiredRelearn.stale("t|" + ETH + "|hevc", "30000"));
        assertTrue(WiredRelearn.stale("pwblock|" + NetworkKey.link(ETH, "eth0"), "x"));
        assertTrue(WiredRelearn.stale("r|" + ETH, "{}"));
        assertTrue(WiredRelearn.stale("n|" + ETH, "slow_100"));
        assertTrue(WiredRelearn.stale("rec." + ETH, 21));
        assertTrue(WiredRelearn.stale("low." + ETH, "1080p60@0"));
        assertTrue(WiredRelearn.stale("t|eth|hevc", "1"));
        assertTrue(WiredRelearn.stale("eth", "160"));
        assertTrue(WiredRelearn.stale("r|eth", "{}"));
        assertTrue(WiredRelearn.stale("rec.eth", 21));
        assertTrue(WiredRelearn.stale("pwblock|eth", "x"));
        assertFalse(WiredRelearn.stale("wifi:home", "1"));
        assertFalse(WiredRelearn.stale("ethernet", "1"));
    }

    @Test
    public void otherKeysStay() {
        assertFalse(WiredRelearn.stale(NetworkKey.link(WIFI, "wlan0"), "400"));
        assertFalse(WiredRelearn.stale("t|" + WIFI + "|hevc", "30000"));
        assertFalse(WiredRelearn.stale("r|" + NetworkKey.of("vpn", "9B29", "198.51.100.2"), "{}"));
        assertFalse(WiredRelearn.stale("pc|9B29", "x"));
        assertFalse(WiredRelearn.stale("epoch", 3));
        assertFalse(WiredRelearn.stale(NetworkKey.link(WIFI, "eth0"), "1"));
        assertFalse(WiredRelearn.stale(WiredRelearn.DONE, true));
        assertFalse(WiredRelearn.stale(null, null));
    }

    @Test
    public void theLastNetworkTestCountsWhenWired() {
        assertTrue(WiredRelearn.stale("last", "{\"transport\":\"ethernet\",\"link_mbps\":21}"));
        assertFalse(WiredRelearn.stale("last", "{\"transport\":\"wifi\",\"link_mbps\":300}"));
        assertFalse(WiredRelearn.stale("last", null));
    }

    @Test
    public void staleNamesPicksFromAFile() {
        Map<String, Object> all = new LinkedHashMap<>();
        all.put("r|" + ETH, "{}");
        all.put("a|wifi|9B29|192.0.2.218", "146,1794191986088");
        all.put("n|" + ETH, "slow_100");
        all.put("last", "{\"transport\":\"ethernet\"}");
        assertEquals(new HashSet<>(Arrays.asList("r|" + ETH, "n|" + ETH, "last")),
                new HashSet<>(WiredRelearn.staleNames(all)));
        assertEquals(Collections.emptyList(), WiredRelearn.staleNames(null));
    }
}

package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.netcheck.NetTest;
import ca.pyrovision.tv.netcheck.NetTestStore;
import ca.pyrovision.tv.pyrowave.BurstPacing;
import ca.pyrovision.tv.pyrowave.CodecBlocks;
import ca.pyrovision.tv.pyrowave.PyroModes;
import ca.pyrovision.tv.settings.MapPrefs;

public class NetworkKeyTest {
    static final String PC = "6F1A2B3C-0000-4000-8000-00000000AAAA";
    static final String HOME_PC_IP = "10.0.0.50";
    static final List<String> HOME_LINK = Arrays.asList("10.0.0.0/24", "fe80::/64");
    static final long T0 = 1_761_000_000_000L;

    @Test
    public void theKeyNamesTransportPcAndAddress() {
        assertEquals("wifi|" + PC + "|10.0.0.50", NetworkKey.of("wifi", PC, HOME_PC_IP));
        assertEquals("eth|?|?", NetworkKey.of("eth", null, ""));
        assertEquals("wifi|a_b|fe80::1", NetworkKey.of("wifi", "a|b", "fe80::1"));
    }

    @Test
    public void networksThatSharedAnOldKeyNoLongerDo() {
        assertEquals(NetworkState.localName(true, false, null, "10.0.0.1"),
                NetworkState.localName(true, false, "<unknown ssid>", "10.0.0.1"));
        String home = NetworkKey.of("wifi", PC, HOME_PC_IP);
        assertNotEquals(home, NetworkKey.of("wifi", "FRIEND-PC", HOME_PC_IP));
        assertNotEquals(home, NetworkKey.of("wifi", PC, "100.64.0.7"));
        assertNotEquals(home, NetworkKey.of("eth", PC, HOME_PC_IP));
        assertNotEquals(home, NetworkKey.of("vpn", PC, HOME_PC_IP));
    }

    @Test
    public void transportNames() {
        assertEquals("eth", NetworkKey.transport(false, true, false, false));
        assertEquals("wifi", NetworkKey.transport(true, false, false, false));
        assertEquals("wifi", NetworkKey.transport(true, true, false, false));
        assertEquals("vpn", NetworkKey.transport(true, false, true, false));
        assertEquals("cell", NetworkKey.transport(false, false, false, true));
        assertEquals("other", NetworkKey.transport(false, false, false, false));
    }

    @Test
    public void theLatencyDetailsNameTheRealNetwork() {
        assertEquals("eth", NetworkKey.transportOf(NetworkKey.of("eth", PC, HOME_PC_IP)));
        assertEquals("wifi", NetworkKey.transportOf(NetworkKey.link(NetworkKey.of("wifi", PC, HOME_PC_IP), "wlan0")));
        assertNull(NetworkKey.transportOf(null));
        assertEquals(R.string.pyro_net_ethernet, NetworkKey.legName("eth"));
        assertEquals(R.string.pyro_net_wifi, NetworkKey.legName("wifi"));
        assertEquals(R.string.pyro_net_other, NetworkKey.legName("vpn"));
        assertEquals(R.string.pyro_net_other, NetworkKey.legName("cell"));
        assertEquals(R.string.pyro_net_other, NetworkKey.legName("other"));
        assertEquals(R.string.pyro_net_other, NetworkKey.legName(null));
    }

    @Test
    public void theOldLocalNameIsUnchanged() {
        assertEquals("eth", NetworkState.localName(false, true, null, "10.0.0.1"));
        assertEquals("wifi@10.0.0.1", NetworkState.localName(true, false, "<unknown ssid>", "10.0.0.1"));
        assertEquals("wifi:Home", NetworkState.localName(true, false, "\"Home\"", "10.0.0.1"));
        assertEquals("wifi", NetworkState.localName(true, false, null, null));
        assertEquals("other", NetworkState.localName(false, false, null, null));
    }

    @Test
    public void numericAddressesOnly() {
        assertArrayEquals(new byte[]{(byte) 198, 51, 100, 50}, NetworkKey.literal("198.51.100.50"));
        assertNull(NetworkKey.literal("10.0.0"));
        assertNull(NetworkKey.literal("10.0.0.256"));
        assertNull(NetworkKey.literal("my-pc.local"));
        assertNull(NetworkKey.literal(null));
        byte[] v6 = NetworkKey.literal("fe80::1%wlan0");
        assertEquals(16, v6.length);
        assertEquals((byte) 0xfe, v6[0]);
        assertEquals(1, v6[15]);
        assertArrayEquals(NetworkKey.literal("::ffff:198.51.100.50"), NetworkKey.literal("[0:0:0:0:0:ffff:c633:6432]"));
        assertNull(NetworkKey.literal("1::2::3"));
        assertNull(NetworkKey.literal("1:2:3"));
        assertNull(NetworkKey.literal("fe80::zz"));
    }

    @Test
    public void onLinkMatchesThePrefix() {
        assertTrue(NetworkKey.onLink(HOME_PC_IP, HOME_LINK));
        assertFalse(NetworkKey.onLink("10.0.2.50", HOME_LINK));
        assertFalse(NetworkKey.onLink("100.64.0.7", HOME_LINK));
        assertTrue(NetworkKey.onLink("fe80::1234%wlan0", HOME_LINK));
        assertFalse(NetworkKey.onLink("fd00::5", HOME_LINK));
        assertTrue(NetworkKey.onLink("10.1.2.3", Collections.singletonList("10.0.0.0/8")));
        assertTrue(NetworkKey.onLink("172.20.0.9", Collections.singletonList("172.16.0.0/12")));
        assertFalse(NetworkKey.onLink("my-pc.local", HOME_LINK));
        assertFalse(NetworkKey.onLink(HOME_PC_IP, Collections.singletonList("garbage")));
    }

    @Test
    public void privateAddresses() {
        for (String a : new String[]{"10.0.0.1", "172.16.0.1", "172.31.255.1", "192.168.0.50", "169.254.3.4",
                "fd00::1", "fc00::1", "fe80::1"}) {
            assertTrue(a, NetworkKey.isPrivate(NetworkKey.literal(a)));
        }
        for (String a : new String[]{"172.32.0.1", "100.64.0.7", "8.8.8.8", "2001:db8::1"}) {
            assertFalse(a, NetworkKey.isPrivate(NetworkKey.literal(a)));
        }
    }

    @Test
    public void migrationOnlyForThePairedPcAtTheLinksLanAddress() {
        assertTrue(NetworkKey.migrationSafe(PC, HOME_PC_IP, PC, HOME_PC_IP, false, HOME_LINK));
        assertFalse(NetworkKey.migrationSafe("OTHER", HOME_PC_IP, PC, HOME_PC_IP, false, HOME_LINK));
        assertFalse(NetworkKey.migrationSafe(PC, HOME_PC_IP, null, HOME_PC_IP, false, HOME_LINK));
        assertFalse(NetworkKey.migrationSafe(PC, "10.0.0.51", PC, HOME_PC_IP, false, HOME_LINK));
        assertFalse(NetworkKey.migrationSafe(PC, HOME_PC_IP, PC, HOME_PC_IP, true, HOME_LINK));
        assertFalse(NetworkKey.migrationSafe(PC, HOME_PC_IP, PC, HOME_PC_IP, false,
                Collections.singletonList("172.16.0.0/12")));
        assertFalse(NetworkKey.migrationSafe(PC, HOME_PC_IP, PC, HOME_PC_IP, false, Collections.emptyList()));
        assertFalse(NetworkKey.migrationSafe(PC, "100.64.0.7", PC, "100.64.0.7", false,
                Collections.singletonList("100.64.0.0/10")));
        assertFalse(NetworkKey.migrationSafe(PC, "pc.local", PC, "pc.local", false, HOME_LINK));
    }

    private static void oldValues(MapPrefs tuner, MapPrefs pacing, MapPrefs netTest) {
        TunerMemory m = new TunerMemory(tuner);
        m.put("wifi@10.0.0.1", "hevc", new TunerMemory.Entry(45000, 50000, 240_000));
        m.put("wifi@10.0.0.1", "pyrowave", new TunerMemory.Entry(150000, 160000, 120_000));
        m.put("wifi@10.0.0.1", PyroModes.Tier.P2160.codecKey, new TunerMemory.Entry(300000, 320000, 120_000));
        CodecBlocks b = new CodecBlocks(tuner);
        b.block("wifi@10.0.0.1", T0);
        b.block("wifi@10.0.0.1", PyroModes.Tier.P1440, T0);
        new BurstPacing.Memory(pacing).put("wifi@10.0.0.1", 240);
        NetTestStore s = new NetTestStore(netTest);
        s.put("wifi@10.0.0.1", new NetTest.Result(NetTest.Transport.WIFI, T0, 0, 160, false, false,
                new ArrayList<>()), "102", "wlan0", PC);
        s.noticeShown("wifi@10.0.0.1", NetTest.Verdict.SLOW_HUB);
        s.attempted("wifi@10.0.0.1", "102", T0);
        m.put("eth", "hevc", new TunerMemory.Entry(80000, 90000, 120_000));
    }

    @Test
    public void aMoveTakesEveryStoreAndLeavesNothingBehind() {
        MapPrefs tuner = new MapPrefs(), pacing = new MapPrefs(), netTest = new MapPrefs();
        oldValues(tuner, pacing, netTest);
        String key = NetworkKey.of("wifi", PC, HOME_PC_IP);
        String link = NetworkKey.link(key, "wlan0");
        assertEquals(9, NetworkKey.move("wifi@10.0.0.1", key, link, tuner, pacing, netTest));

        TunerMemory m = new TunerMemory(tuner);
        assertEquals(45000, m.get(key, "hevc").lastGoodKbps);
        assertEquals(50000, m.get(key, "hevc").ceilingKbps);
        assertEquals(240_000, m.get(key, "hevc").probeWaitMs);
        assertEquals(160000, m.get(key, "pyrowave").ceilingKbps);
        assertEquals(320000, m.get(key, PyroModes.Tier.P2160.codecKey).ceilingKbps);
        CodecBlocks b = new CodecBlocks(tuner);
        assertTrue(b.blocked(link, T0 + 1));
        assertTrue(b.blocked(link, PyroModes.Tier.P1440, T0 + 1));
        assertEquals(240, new BurstPacing.Memory(pacing).get(link));
        NetTestStore s = new NetTestStore(netTest);
        assertEquals(160, s.get(key).result.linkMbps);
        assertEquals("slow_hub", netTest.map.get("n|" + key));
        assertFalse(s.due(key, "102", "wlan0", PC, T0 + 60_000));

        assertEquals(0, m.get("wifi@10.0.0.1", "hevc").lastGoodKbps);
        assertEquals(0, m.get("wifi@10.0.0.1", "pyrowave").ceilingKbps);
        assertFalse(b.blocked("wifi@10.0.0.1", T0 + 1));
        assertEquals(0, new BurstPacing.Memory(pacing).get("wifi@10.0.0.1"));
        assertNull(s.get("wifi@10.0.0.1"));
        assertEquals(80000, m.get("eth", "hevc").lastGoodKbps);
    }

    @Test
    public void aMoveHappensOnce() {
        MapPrefs tuner = new MapPrefs(), pacing = new MapPrefs(), netTest = new MapPrefs();
        oldValues(tuner, pacing, netTest);
        String key = NetworkKey.of("wifi", PC, HOME_PC_IP);
        String link = NetworkKey.link(key, "wlan0");
        NetworkKey.move("wifi@10.0.0.1", key, link, tuner, pacing, netTest);
        new TunerMemory(tuner).put(key, "hevc", new TunerMemory.Entry(52000, 60000, 120_000));
        int writes = tuner.writes.size() + pacing.writes.size() + netTest.writes.size();
        assertEquals(0, NetworkKey.move("wifi@10.0.0.1", key, link, tuner, pacing, netTest));
        assertEquals(writes, tuner.writes.size() + pacing.writes.size() + netTest.writes.size());
        assertEquals(52000, new TunerMemory(tuner).get(key, "hevc").lastGoodKbps);
    }

    @Test
    public void whatTheNewKeyLearnedAlreadyWins() {
        MapPrefs tuner = new MapPrefs(), pacing = new MapPrefs(), netTest = new MapPrefs();
        String key = NetworkKey.of("wifi", PC, HOME_PC_IP);
        new TunerMemory(tuner).put(key, "hevc", new TunerMemory.Entry(52000, 60000, 120_000));
        oldValues(tuner, pacing, netTest);
        NetworkKey.move("wifi@10.0.0.1", key, NetworkKey.link(key, "wlan0"), tuner, pacing, netTest);
        assertEquals(52000, new TunerMemory(tuner).get(key, "hevc").lastGoodKbps);
        assertEquals(0, new TunerMemory(tuner).get("wifi@10.0.0.1", "hevc").lastGoodKbps);
        assertEquals(150000, new TunerMemory(tuner).get(key, "pyrowave").lastGoodKbps);
    }

    @Test
    public void anUnsafePathLeavesTheOldValuesForLater() {
        MapPrefs tuner = new MapPrefs(), pacing = new MapPrefs(), netTest = new MapPrefs();
        oldValues(tuner, pacing, netTest);
        assertFalse(NetworkKey.migrationSafe("FRIEND-PC", HOME_PC_IP, PC, HOME_PC_IP, false, HOME_LINK));
        String friend = NetworkKey.of("wifi", "FRIEND-PC", HOME_PC_IP);
        assertEquals(0, new TunerMemory(tuner).get(friend, "hevc").lastGoodKbps);
        assertEquals(45000, new TunerMemory(tuner).get("wifi@10.0.0.1", "hevc").lastGoodKbps);
        assertEquals(0, NetworkKey.move("wifi@10.0.0.1", "wifi@10.0.0.1", "x", tuner, pacing, netTest));
    }

    @Test
    public void aDocksPaceAndBlockStayWithTheDock() {
        String key = NetworkKey.of("eth", PC, HOME_PC_IP);
        String dock = NetworkKey.link(key, "eth0"), direct = NetworkKey.link(key, "usb0");
        assertNotEquals(dock, direct);
        assertEquals(key + "|?", NetworkKey.link(key, null));
        MapPrefs tuner = new MapPrefs(), pacing = new MapPrefs();
        new BurstPacing.Memory(pacing).put(dock, 160);
        new CodecBlocks(tuner).block(dock, T0);
        assertEquals(0, new BurstPacing.Memory(pacing).get(direct));
        assertFalse(new CodecBlocks(tuner).blocked(direct, T0 + 1));
    }

    @Test
    public void aBitstreamBlockIsThePcsOnEveryNetwork() {
        MapPrefs tuner = new MapPrefs();
        CodecBlocks b = new CodecBlocks(tuner);
        b.block(CodecBlocks.pc(PC), T0);
        assertTrue(b.blocked(CodecBlocks.pc(PC), T0 + 1));
        assertFalse(b.blocked(CodecBlocks.pc("OTHER-PC"), T0 + 1));
        assertFalse(b.blocked(NetworkKey.link(NetworkKey.of("eth", PC, HOME_PC_IP), "eth0"), T0 + 1));
        ca.pyrovision.tv.pyrowave.CodecPlanner.Inputs in = new ca.pyrovision.tv.pyrowave.CodecPlanner.Inputs();
        in.capable = true;
        in.ethernet = true;
        assertTrue(ca.pyrovision.tv.pyrowave.CodecPlanner.plan(in).pyrowave());
        in.blockedOnPc = true;
        ca.pyrovision.tv.pyrowave.CodecPlanner.Plan plan = ca.pyrovision.tv.pyrowave.CodecPlanner.plan(in);
        assertEquals(ca.pyrovision.tv.pyrowave.CodecPlanner.Codec.HEVC, plan.codec);
        assertTrue(plan.reason, plan.reason.contains("bitstream"));
    }
}

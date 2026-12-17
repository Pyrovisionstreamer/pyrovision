package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.Arrays;
import java.util.Collections;
import java.util.List;

public class NetChoiceTest {
    private static final List<String> LAN = Collections.singletonList("10.0.1.0/24");
    private static final String PC = "10.0.1.218";

    private static NetChoice.Net eth(String id, boolean validated, List<String> onLink) {
        return new NetChoice.Net(id, false, true, false, false, validated, "eth0", onLink);
    }

    private static NetChoice.Net wifi(String id, boolean validated, List<String> onLink) {
        return new NetChoice.Net(id, true, false, false, false, validated, "wlan0", onLink);
    }

    private static NetChoice.Net cell(String id) {
        return new NetChoice.Net(id, false, false, false, true, true, "rmnet_data0", Collections.singletonList("10.1.2.0/24"));
    }

    private static NetChoice.Net vpn(String id) {
        return new NetChoice.Net(id, false, false, true, false, true, "tun0", Collections.singletonList("10.8.0.0/24"));
    }

    @Test
    public void phoneWithHubBindsToTheDefaultEthernet() {
        NetChoice.Net e = eth("272", true, LAN);
        NetChoice.Decision d = NetChoice.choose(Arrays.asList(wifi("100", true, LAN), e, cell("101")), "272", PC, null);
        assertSame(e, d.bind);
        assertEquals("272", d.bindId());
        assertTrue(d.toString(), d.toString().startsWith("bind Ethernet eth0 (net 272)"));
    }

    @Test
    public void validatedEthernetIsPreferredWhenWifiIsTheDefault() {
        NetChoice.Net e = eth("272", true, LAN);
        NetChoice.Decision d = NetChoice.choose(Arrays.asList(wifi("100", true, LAN), e), "100", PC, null);
        assertSame(e, d.bind);
    }

    @Test
    public void anUnvalidatedHubIsNotBound() {
        assertNull(NetChoice.choose(Arrays.asList(wifi("100", true, LAN), eth("272", false, LAN)), "100", PC, null).bind);
        assertNull(NetChoice.choose(Arrays.asList(wifi("100", true, LAN), eth("272", false, LAN)), "272", PC, null).bind);
    }

    @Test
    public void wifiOnlyAndWifiWithCellularStayUnbound() {
        assertNull(NetChoice.choose(Collections.singletonList(wifi("100", true, LAN)), "100", PC, null).bind);
        assertNull(NetChoice.choose(Arrays.asList(wifi("100", true, LAN), cell("101")), "100", PC, null).bind);
        assertNull(NetChoice.choose(Arrays.asList(wifi("100", true, LAN), cell("101")), "101", PC, null).bind);
    }

    @Test
    public void ethernetOnlyTvStaysUnbound() {
        NetChoice.Decision d = NetChoice.choose(Collections.singletonList(eth("272", true, LAN)), "272", PC, null);
        assertNull(d.bind);
        assertEquals("the only network", d.reason);
        assertNull(NetChoice.choose(Arrays.asList(eth("272", true, LAN), vpn("300")), "272", PC, null).bind);
    }

    @Test
    public void aVpnDefaultIsNeverSteppedAround() {
        NetChoice.Decision d = NetChoice.choose(
                Arrays.asList(wifi("100", true, LAN), eth("272", true, LAN), vpn("300")), "300", PC, null);
        assertNull(d.bind);
        assertEquals("the default network is a VPN", d.reason);
    }

    @Test
    public void aVpnOverEthernetIsNotWired() {
        NetChoice.Net v = new NetChoice.Net("300", false, true, true, false, true, "tun0", LAN);
        assertNull(NetChoice.choose(Arrays.asList(wifi("100", true, LAN), v), "100", PC, null).bind);
    }

    @Test
    public void noDefaultOrNoNetworksStayUnbound() {
        assertNull(NetChoice.choose(Collections.<NetChoice.Net>emptyList(), null, PC, null).bind);
        assertNull(NetChoice.choose(null, null, PC, null).bind);
        assertNull(NetChoice.choose(Arrays.asList(wifi("100", true, LAN), eth("272", true, LAN)), null, PC, null).bind);
        assertNull(NetChoice.choose(Arrays.asList(wifi("100", true, LAN), eth("272", true, LAN)), "999", PC, null).bind);
    }

    @Test
    public void ethernetLostLeavesTheProcessUnbound() {
        NetChoice.Decision d = NetChoice.choose(Collections.singletonList(wifi("100", true, LAN)), "100", PC, null);
        assertNull(d.bind);
        assertNull(d.bindId());
    }

    @Test
    public void aHubOnAnotherSubnetDoesNotTakeThePc() {
        List<String> other = Collections.singletonList("10.0.0.0/24");
        NetChoice.Decision d = NetChoice.choose(Arrays.asList(wifi("100", true, LAN), eth("272", true, other)), "272", PC, null);
        assertNull(d.bind);
        assertTrue(d.reason, d.reason.contains("another network's link"));
        assertEquals("272", NetChoice.choose(Arrays.asList(wifi("100", true, LAN), eth("272", true, other)), "272",
                "203.0.113.5", null).bindId());
        assertNull(NetChoice.choose(Arrays.asList(wifi("100", true, LAN), eth("272", true, other)), "272",
                null, null).bind);
        assertEquals("272", NetChoice.choose(Arrays.asList(wifi("100", true, LAN), eth("272", true, LAN)), "272",
                null, null).bindId());
    }

    @Test
    public void linkLocalPrefixesAreNoSharedLan() {
        List<String> wifiRoutes = Arrays.asList("10.0.1.0/24", "fe80::/64");
        List<String> ethRoutes = Arrays.asList("10.0.0.0/24", "fe80::/64");
        assertNull(NetChoice.choose(Arrays.asList(wifi("100", true, wifiRoutes), eth("272", true, ethRoutes)), "272",
                null, null).bind);
        assertTrue(NetChoice.overlap(LAN, Collections.singletonList("10.0.1.0/25")));
        assertTrue(!NetChoice.overlap(Collections.singletonList("fe80::/64"), Collections.singletonList("fe80::/64")));
    }

    @Test
    public void theBoundNetworkStaysWhileItIsUp() {
        NetChoice.Decision d = NetChoice.choose(Arrays.asList(wifi("100", true, LAN), eth("272", false, LAN)), "100",
                PC, "272");
        assertEquals("272", d.bindId());
        assertEquals("kept while it is up", d.reason);
        NetChoice.Decision v = NetChoice.choose(Arrays.asList(wifi("100", true, LAN), eth("272", true, LAN), vpn("300")),
                "300", PC, "272");
        assertNull(v.bind);
        assertTrue(v.urgent);
        assertNull(NetChoice.choose(Collections.singletonList(wifi("100", true, LAN)), "100", PC, "272").bind);
        assertEquals("272", NetChoice.choose(Collections.singletonList(eth("272", false, LAN)), "272", PC, "272").bindId());
        assertNull(NetChoice.choose(Arrays.asList(wifi("100", true, LAN), eth("272", false,
                Collections.singletonList("10.0.0.0/24"))), "100", PC, "272").bind);
        assertNull(NetChoice.choose(Arrays.asList(wifi("100", true, LAN), eth("272", false, LAN)), "100", PC, "100").bind);
    }

    @Test
    public void ipv6OnLinkCounts() {
        List<String> v6 = Arrays.asList("10.0.1.0/24", "fd00:1::/64");
        assertEquals("272", NetChoice.choose(Arrays.asList(wifi("100", true, v6), eth("272", true, v6)), "272",
                "fd00:1::20", null).bindId());
    }

    @Test
    public void ownerFindsTheNetworkOfTheLocalAddress() {
        List<NetChoice.Net> nets = Arrays.asList(wifi("100", true, LAN), eth("272", true, LAN));
        List<List<String>> addrs = Arrays.asList(Arrays.asList("10.0.1.116", "fe80::1"),
                Collections.singletonList("10.0.1.237"));
        assertEquals("100", NetChoice.owner(nets, addrs, "10.0.1.116").id);
        assertEquals("272", NetChoice.owner(nets, addrs, "10.0.1.237").id);
        assertNull(NetChoice.owner(nets, addrs, "10.9.9.9"));
        assertNull(NetChoice.owner(nets, addrs, null));
    }

    @Test
    public void labelsAreLogWords() {
        assertEquals("Ethernet", NetChoice.label(false, true, false, false));
        assertEquals("Wi-Fi", NetChoice.label(true, false, false, false));
        assertEquals("VPN", NetChoice.label(false, true, true, false));
        assertEquals("cellular", NetChoice.label(false, false, false, true));
        assertEquals("other", NetChoice.label(false, false, false, false));
    }
}

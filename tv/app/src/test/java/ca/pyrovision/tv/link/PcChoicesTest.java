package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;

public class PcChoicesTest {
    private static LinkDiscovery.Found f(String id, String name, String address, int port, String via) {
        return new LinkDiscovery.Found(id, name, address, port, via);
    }

    private static List<String> shown(PcChoices c) {
        List<String> out = new ArrayList<>();
        for (LinkDiscovery.Found r : c.rows()) out.add(r.name + " · " + r.address + " " + r.id);
        return out;
    }

    @Test
    public void onePcWithFourIdentitiesIsOneRow() {
        PcChoices c = new PcChoices();
        assertTrue(c.add(f("id-1", "UBUNTUVM", "192.0.2.147", 47970, "mdns")));
        assertTrue(c.add(f("id-2", "UBUNTUVM", "192.0.2.147", 47970, "mdns")));
        assertTrue(c.add(f("id-3", "UBUNTUVM", "192.0.2.147", 47971, "mdns")));
        assertTrue(c.add(f("id-4", "UBUNTUVM", "192.0.2.147", 47970, "moonlight")));
        assertEquals(List.of("UBUNTUVM · 192.0.2.147 id-4", "UBUNTUVM · 192.0.2.147 id-3"), shown(c));
    }

    @Test
    public void theSameAnswerAgainChangesNothing() {
        PcChoices c = new PcChoices();
        assertTrue(c.add(f("id-1", "gaming-pc", "192.0.2.20", 47970, "mdns")));
        assertFalse(c.add(f("id-1", "gaming-pc", "192.0.2.20", 47970, "moonlight")));
        assertEquals(1, c.size());
    }

    @Test
    public void anAddressIsNeverShownTwice() {
        PcChoices c = new PcChoices();
        c.add(f("a", "office", "192.0.2.30", 47970, "mdns"));
        c.add(f("b", "gaming-pc", "192.0.2.20", 47970, "mdns"));
        c.add(f("c", "new-pc", "192.0.2.20", 47970, "moonlight"));
        assertEquals(List.of("office · 192.0.2.30 a", "new-pc · 192.0.2.20 c"), shown(c));
        c.add(f("d", "v6", "2001:db8::1", 47970, "mdns"));
        c.add(f("e", "v6 again", "2001:DB8::1%wlan0", 47970, "mdns"));
        assertEquals(3, c.size());
        assertEquals("v6 again · 2001:DB8::1%wlan0 e", shown(c).get(2));
    }

    @Test
    public void anotherPortAtTheSameAddressIsAnotherRow() {
        PcChoices c = new PcChoices();
        c.add(f("a", "gaming-pc", "192.0.2.20", 47970, "mdns"));
        assertTrue(c.add(f("b", "test-host", "192.0.2.20", 47971, "mdns")));
        assertEquals(List.of("gaming-pc · 192.0.2.20 a", "test-host · 192.0.2.20 b"), shown(c));
        assertTrue(c.add(f("c", "test-host-2", "192.0.2.20", 47971, "mdns")));
        assertEquals(List.of("gaming-pc · 192.0.2.20 a", "test-host-2 · 192.0.2.20 c"), shown(c));
    }

    @Test
    public void anIdIsNeverShownTwice() {
        PcChoices c = new PcChoices();
        c.add(f("pc", "gaming-pc", "192.0.2.20", 47970, "mdns"));
        c.add(f("x", "office", "192.0.2.30", 47970, "mdns"));
        c.add(f("pc", "gaming-pc", "192.0.2.21", 47970, "mdns"));
        assertEquals(List.of("gaming-pc · 192.0.2.21 pc", "office · 192.0.2.30 x"), shown(c));
        assertFalse(c.add(f("pc", "gaming-pc", "2001:db8::21", 47970, "moonlight")));
        assertEquals("gaming-pc · 192.0.2.21 pc", shown(c).get(0));
    }

    @Test
    public void matchingOneRowByIdAndAnotherByAddressLeavesOne() {
        PcChoices c = new PcChoices();
        c.add(f("pc", "gaming-pc", "192.0.2.20", 47970, "mdns"));
        c.add(f("old", "stale", "192.0.2.21", 47970, "mdns"));
        c.add(f("pc", "gaming-pc", "192.0.2.21", 47970, "mdns"));
        assertEquals(List.of("gaming-pc · 192.0.2.21 pc"), shown(c));
    }

    private static LinkDiscovery.Unreachable u(String address, int port, String id) {
        return new LinkDiscovery.Unreachable(address, port, "ubuntuvm", id, "moonlight", "timeout");
    }

    @Test
    public void onlyTheRetriedPcPairsByItself() {
        List<LinkDiscovery.Unreachable> retried = List.of(u("192.0.2.147", 47970, null));
        assertFalse(PcChoices.answersForAny(f("main", "desktop", "192.0.2.218", 47970, "mdns"), retried));
        assertTrue(PcChoices.answersForAny(f("vm", "UBUNTUVM", "192.0.2.147", 47970, "moonlight"), retried));
        assertFalse(PcChoices.answersFor(f("vm", "UBUNTUVM", "192.0.2.147", 47971, "mdns"), retried.get(0)));
    }

    @Test
    public void theRetriedPcAtANewAddressIsKnownByItsId() {
        LinkDiscovery.Unreachable vm = u("192.0.2.147", 47970, "vm-id");
        assertTrue(PcChoices.answersFor(f("vm-id", "UBUNTUVM", "192.0.2.150", 47970, "mdns"), vm));
        assertFalse(PcChoices.answersFor(f("other", "UBUNTUVM", "192.0.2.150", 47970, "mdns"), vm));
        assertFalse(PcChoices.answersForAny(f("vm-id", "UBUNTUVM", "192.0.2.150", 47970, "mdns"), List.of()));
    }
}

package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;

import org.junit.Test;

public class HostAddressTest {
    @Test
    public void parsesTypedAddresses() {
        HostAddress a = HostAddress.parse(" 192.0.2.20 ", 47989);
        assertEquals("192.0.2.20", a.host);
        assertEquals(47989, a.port);
        assertEquals(48000, HostAddress.parse("192.0.2.20:48000", 47989).port);
        assertEquals("mypc.lan", HostAddress.parse("http://mypc.lan:47990/pin", 1).host);
        HostAddress v6 = HostAddress.parse("[2001:db8::1]:47989", 1);
        assertEquals("2001:db8::1", v6.host);
        assertEquals(47989, v6.port);
        assertEquals("2001:db8::1", HostAddress.parse("2001:db8::1", 5).host);
        assertEquals(5, HostAddress.parse("2001:db8::1", 5).port);
        assertEquals("[2001:db8::1]:5", HostAddress.parse("2001:db8::1", 5).toString());
        assertNull(HostAddress.parse("", 1));
        assertNull(HostAddress.parse("my pc", 1));
        assertNull(HostAddress.parse("pc:99999", 1));
        assertNull(HostAddress.parse("pc:abc", 1));
        assertNull(HostAddress.parse(":47989", 1));
        assertNull(HostAddress.parse("pc;rm", 1));
        assertNull(HostAddress.parse(null, 1));
    }
}

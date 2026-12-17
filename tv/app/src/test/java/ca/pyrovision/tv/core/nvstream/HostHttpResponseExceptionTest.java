package ca.pyrovision.tv.core.nvstream;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

import ca.pyrovision.tv.core.nvstream.http.HostHttpResponseException;

public class HostHttpResponseExceptionTest {
    @Test
    public void thePcsMessageEndsWithItsCode() {
        assertEquals("The PC's identity changed. Pair it again. (code 401)",
                new HostHttpResponseException(401, "The PC's identity changed. Pair it again.").getMessage());
    }

    @Test
    public void noMessageIsStillASentence() {
        assertEquals("The PC refused (code 599).", new HostHttpResponseException(599, "").getMessage());
        assertEquals("The PC refused (code 503).", new HostHttpResponseException(503, null).getMessage());
        assertEquals("The PC refused (code 500).", new HostHttpResponseException(500, "  ").getMessage());
    }
}

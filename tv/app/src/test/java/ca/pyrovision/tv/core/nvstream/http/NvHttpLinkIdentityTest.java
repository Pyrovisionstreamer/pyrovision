package ca.pyrovision.tv.core.nvstream.http;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.fail;

import org.junit.Test;

import java.io.IOException;
import java.util.Arrays;
import java.util.Collections;

/** The engine's link-identity answer (link design §6, engine patch 0261). */
public class NvHttpLinkIdentityTest {
    private static final String A = "878a4c3e4d822575821e0e5427eef5a55ee5b117041219dec4d071b4afedcd65";
    private static final String B = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

    @Test
    public void readsTheKeyList() throws Exception {
        assertEquals(Arrays.asList(A, B), NvHTTP.parseLinkIdentity("{\"spki\": [\"" + A + "\", \"" + B + "\"]}"));
        assertEquals("before the Host posts its key", Collections.emptyList(), NvHTTP.parseLinkIdentity("{\"spki\": []}"));
    }

    @Test
    public void aBadAnswerIsAnIoError() {
        for (String body : new String[]{"", "<root/>", "{}", "{\"spki\": \"" + A + "\"}"}) {
            try {
                NvHTTP.parseLinkIdentity(body);
                fail(body);
            } catch (IOException expected) {
            }
        }
    }
}

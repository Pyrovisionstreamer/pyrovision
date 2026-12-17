package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.assertNull;

import org.junit.AfterClass;
import org.junit.BeforeClass;
import org.junit.Test;

import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;

public class PinnedEngineTest {
    private static TestTls.Identity engine;
    private static TestTls.Identity other;
    private static TestTls.Identity tv;

    @BeforeClass
    public static void identities() throws Exception {
        engine = TestTls.identity("engine");
        other = TestTls.identity("another engine");
        tv = TestTls.identity("tv");
    }

    @AfterClass
    public static void done() {
        engine = other = tv = null;
    }

    private static javax.net.ssl.KeyManager[] tvKeys() {
        return PinnedEngine.clientKey(tv.cert, tv.keys.getPrivate());
    }

    @Test
    public void thePinnedEngineIsProven() throws Exception {
        try (TestTls.Server s = new TestTls.Server(engine)) {
            assertEquals(PinnedEngine.Result.PROVEN,
                    PinnedEngine.check("127.0.0.1", s.port(), engine.cert, tvKeys(), 3000));
            assertEquals(PinnedEngine.Result.PROVEN,
                    PinnedEngine.check("127.0.0.1", s.port(), engine.cert, null, 3000));
        }
    }

    @Test
    public void anotherCertificateIsNotTheEngine() throws Exception {
        try (TestTls.Server s = new TestTls.Server(other)) {
            assertEquals(PinnedEngine.Result.OTHER_CERTIFICATE,
                    PinnedEngine.check("127.0.0.1", s.port(), engine.cert, tvKeys(), 3000));
        }
    }

    @Test
    public void plainHttpOrNothingIsNoAnswer() throws Exception {
        MockWebServer http = new MockWebServer();
        http.enqueue(new MockResponse().setBody("<root status_code=\"200\"><uniqueid>X</uniqueid></root>"));
        http.start();
        try {
            assertEquals(PinnedEngine.Result.NO_ANSWER,
                    PinnedEngine.check("127.0.0.1", http.getPort(), engine.cert, tvKeys(), 3000));
        } finally {
            http.shutdown();
        }
        MockWebServer closed = new MockWebServer();
        closed.start();
        int port = closed.getPort();
        closed.shutdown();
        assertEquals(PinnedEngine.Result.NO_ANSWER,
                PinnedEngine.check("127.0.0.1", port, engine.cert, tvKeys(), 3000));
    }

    private static String reply(String xml) {
        return "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: " + xml.length()
                + "\r\n\r\n" + xml;
    }

    @Test
    public void thePinnedEngineSaysWhoItIs() throws Exception {
        String xml = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"200\">"
                + "<hostname>pc</hostname><uniqueid>NEW-UUID</uniqueid><PairStatus>1</PairStatus></root>";
        try (TestTls.Server s = new TestTls.Server(engine, reply(xml))) {
            PinnedEngine.Answer a = PinnedEngine.serverInfo("127.0.0.1", s.port(), engine.cert, tvKeys(), "tv-id", 3000);
            assertEquals(PinnedEngine.Result.PROVEN, a.result);
            assertEquals("NEW-UUID", a.uuid);
            assertFalse(a.refusesThisDevice);
            String request = s.requests.poll(5, java.util.concurrent.TimeUnit.SECONDS);
            assertTrue(request, request.startsWith("GET /serverinfo?uniqueid=tv-id&uuid="));
        }
    }

    @Test
    public void thePinnedEngineRefusingThisDeviceIsSaid() throws Exception {
        String xml = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"401\" query=\"/serverinfo\" "
                + "status_message=\"The client is not authorized. Certificate verification failed.\"/>";
        try (TestTls.Server s = new TestTls.Server(engine, reply(xml))) {
            PinnedEngine.Answer a = PinnedEngine.serverInfo("127.0.0.1", s.port(), engine.cert, tvKeys(), "tv-id", 3000);
            assertEquals(PinnedEngine.Result.PROVEN, a.result);
            assertNull(a.uuid);
            assertTrue(a.refusesThisDevice);
        }
        for (int i = 0; i < 5; i++) {
            try (TestTls.Server s = new TestTls.Server(engine, reply(xml), false)) {
                PinnedEngine.Answer a = PinnedEngine.serverInfo("127.0.0.1", s.port(), engine.cert, tvKeys(), "tv-id", 3000);
                assertEquals(PinnedEngine.Result.PROVEN, a.result);
                assertTrue(a.refusesThisDevice);
            }
        }
    }

    @Test
    public void aRefusalWithoutThisTvsKeyIsNotTrusted() throws Exception {
        String xml = "<root status_code=\"401\" query=\"/serverinfo\"/>";
        for (javax.net.ssl.KeyManager[] none : new javax.net.ssl.KeyManager[][]{null, new javax.net.ssl.KeyManager[0],
                PinnedEngine.clientKey(null, null)}) {
            for (boolean readFirst : new boolean[]{true, false}) {
                try (TestTls.Server s = new TestTls.Server(engine, reply(xml), readFirst)) {
                    PinnedEngine.Answer a = PinnedEngine.serverInfo("127.0.0.1", s.port(), engine.cert, none, "tv-id", 3000);
                    assertEquals(PinnedEngine.Result.PROVEN, a.result);
                    assertNull(a.uuid);
                    assertFalse(a.refusesThisDevice);
                    assertFalse(ca.pyrovision.tv.MoonlightPinRelay.mayReplace(true, a, "OLD"));
                }
            }
        }
        try (TestTls.Server s = new TestTls.Server(other, reply(xml))) {
            PinnedEngine.Answer a = PinnedEngine.serverInfo("127.0.0.1", s.port(), engine.cert, null, "tv-id", 3000);
            assertEquals(PinnedEngine.Result.OTHER_CERTIFICATE, a.result);
            assertFalse(a.refusesThisDevice);
        }
    }

    @Test
    public void nothingIsReadFromAnotherCertificate() throws Exception {
        String xml = "<root status_code=\"401\"/>";
        try (TestTls.Server s = new TestTls.Server(other, reply(xml))) {
            PinnedEngine.Answer a = PinnedEngine.serverInfo("127.0.0.1", s.port(), engine.cert, tvKeys(), "tv-id", 3000);
            assertEquals(PinnedEngine.Result.OTHER_CERTIFICATE, a.result);
            assertNull(a.uuid);
            assertFalse(a.refusesThisDevice);
            assertNull(s.requests.poll(500, java.util.concurrent.TimeUnit.MILLISECONDS));
        }
    }

    @Test
    public void repliesItCantReadGiveNoUuid() {
        assertNull(PinnedEngine.parseServerInfo(null).uuid);
        assertNull(PinnedEngine.parseServerInfo("HTTP/1.1 200 OK\r\n").uuid);
        PinnedEngine.Answer a = PinnedEngine.parseServerInfo(reply("<root status_code=\"503\"><uniqueid>X</uniqueid></root>"));
        assertNull(a.uuid);
        assertFalse(a.refusesThisDevice);
        assertNull(PinnedEngine.parseServerInfo(reply("<root><uniqueid>X</uniqueid></root>")).uuid);
    }

    @Test
    public void nothingToCheckWithIsNoAnswer() {
        assertEquals(PinnedEngine.Result.NO_ANSWER, PinnedEngine.check("127.0.0.1", 47984, null, null, 100));
        assertEquals(PinnedEngine.Result.NO_ANSWER, PinnedEngine.check(null, 47984, engine.cert, null, 100));
        assertEquals(PinnedEngine.Result.NO_ANSWER, PinnedEngine.check("127.0.0.1", 0, engine.cert, null, 100));
        assertNull(PinnedEngine.clientKey(null, null));
    }
}

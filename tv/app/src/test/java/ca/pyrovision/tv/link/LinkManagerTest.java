package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.After;
import org.junit.Before;
import org.junit.BeforeClass;
import org.junit.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;

import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;
import okhttp3.mockwebserver.RecordedRequest;

public class LinkManagerTest {
    private static final String HOST_ID = "8f3c0d6a-host";
    private static TestTls.Identity engine;
    private static TestTls.Identity stranger;

    private final List<MockWebServer> servers = new ArrayList<>();
    private LinkDiscovery discovery;
    private final BlockingQueue<LinkDiscovery.Found> found = new LinkedBlockingQueue<>();

    @BeforeClass
    public static void identities() throws Exception {
        engine = TestTls.identity("engine");
        stranger = TestTls.identity("stranger");
    }

    @Before
    public void setUp() {
        discovery = new LinkDiscovery(null, LinkClient.defaultHttpClient(), found::add, Runnable::run);
    }

    @After
    public void tearDown() throws Exception {
        discovery.stop();
        for (MockWebServer s : servers) s.shutdown();
    }

    private MockWebServer responder() throws Exception {
        MockWebServer s = new MockWebServer();
        for (int i = 0; i < 4; i++) {
            s.enqueue(new MockResponse().setResponseCode(200).setHeader("Content-Type", "application/json")
                    .setBody("{\"api\": 1, \"id\": \"" + HOST_ID + "\", \"name\": \"gaming-pc\", \"version\": \"0.2.3\"}"));
        }
        s.start();
        servers.add(s);
        return s;
    }

    private LinkDiscovery.Found discover(MockWebServer s) throws Exception {
        discovery.probe("127.0.0.1", s.getPort(), "mdns", "gaming-pc", HOST_ID);
        LinkDiscovery.Found f = found.poll(10, TimeUnit.SECONDS);
        assertNotNull(f);
        assertEquals(HOST_ID, f.id);
        return f;
    }

    private static HostMove.Proof prove(LinkDiscovery.Found f, HostMove.Pin pin) {
        return HostMove.prove(f.address, null, pin,
                (address, port, cert) -> PinnedEngine.check(address, port, cert, null, 2000));
    }

    private static void assertNoTokenSent(MockWebServer s) throws Exception {
        RecordedRequest r;
        while ((r = s.takeRequest(200, TimeUnit.MILLISECONDS)) != null) {
            assertNull(r.getPath(), r.getHeader("Authorization"));
        }
    }

    @Test
    public void aResponderWithTheRightIdIsNotFollowed() throws Exception {
        MockWebServer fake = responder();
        LinkDiscovery.Found f = discover(fake);
        HostMove move = new HostMove();
        HostMove.Proof p = prove(f, new HostMove.Pin(engine.cert, fake.getPort()));
        assertEquals(HostMove.Proof.NO_ANSWER, p);
        assertFalse(move.onProof(p, 0));
        try (TestTls.Server tls = new TestTls.Server(stranger)) {
            p = prove(f, new HostMove.Pin(engine.cert, tls.port()));
            assertEquals(HostMove.Proof.OTHER_CERTIFICATE, p);
            assertFalse(move.onProof(p, 1000));
        }
        assertNoTokenSent(fake);
    }

    @Test
    public void aRealMoveIsFollowedOnceTheEngineAnswers() throws Exception {
        LinkDiscovery.Found f = discover(responder());
        HostMove move = new HostMove();
        MockWebServer closed = new MockWebServer();
        closed.start();
        int enginePort = closed.getPort();
        closed.shutdown();
        HostMove.Proof p = prove(f, new HostMove.Pin(engine.cert, enginePort));
        assertEquals(HostMove.Proof.NO_ANSWER, p);
        assertFalse(move.onProof(p, 0));
        assertEquals(HostMove.SOON_MS, HostMove.retryMs(p, 1));
        try (TestTls.Server tls = new TestTls.Server(engine)) {
            p = prove(f, new HostMove.Pin(engine.cert, tls.port()));
            assertEquals(HostMove.Proof.PROVEN, p);
            assertTrue(move.onProof(p, 5000));
        }
        assertFalse(move.suggestPairAgain(Long.MAX_VALUE / 2));
    }

    @Test
    public void withoutAPinnedEntryTheLinkStays() throws Exception {
        LinkDiscovery.Found f = discover(responder());
        HostMove move = new HostMove();
        assertEquals(HostMove.Proof.NO_PIN, prove(f, null));
        assertEquals(HostMove.Proof.NO_PIN, prove(f, new HostMove.Pin(null, 47984)));
        assertFalse(move.onProof(HostMove.Proof.NO_PIN, 0));
        assertEquals(HostMove.LATER_MS, HostMove.retryMs(HostMove.Proof.NO_PIN, 1));
        assertFalse(move.suggestPairAgain(LinkRejection.PAIR_AGAIN_MS - 1));
        assertFalse(move.onProof(HostMove.Proof.NO_PIN, LinkRejection.PAIR_AGAIN_MS));
        assertTrue(move.suggestPairAgain(LinkRejection.PAIR_AGAIN_MS));
        move.reset();
        assertFalse(move.suggestPairAgain(LinkRejection.PAIR_AGAIN_MS));
    }

    @Test
    public void noAnswerForTenMinutesSuggestsPairingAgain() {
        HostMove move = new HostMove();
        long t = 0;
        for (; t < LinkRejection.PAIR_AGAIN_MS; t += 30_000) {
            assertFalse(move.onProof(HostMove.Proof.NO_ANSWER, t));
            assertFalse(move.suggestPairAgain(t));
        }
        assertFalse(move.onProof(HostMove.Proof.NO_ANSWER, t));
        assertTrue(move.suggestPairAgain(t));
        move.reset();
        assertFalse(move.suggestPairAgain(t));
        assertEquals(HostMove.SOON_MS, HostMove.retryMs(HostMove.Proof.NO_ANSWER, HostMove.SOON_TRIES));
        assertEquals(HostMove.LATER_MS, HostMove.retryMs(HostMove.Proof.NO_ANSWER, HostMove.SOON_TRIES + 1));
        assertEquals(HostMove.LATER_MS, HostMove.retryMs(HostMove.Proof.OTHER_CERTIFICATE, 1));
    }

    private static HostMove.Prover at(java.util.Map<String, Integer> ports, List<String> asked) {
        return (address, port, cert) -> {
            asked.add(address);
            Integer p = ports.get(address);
            return p == null ? PinnedEngine.Result.NO_ANSWER
                    : PinnedEngine.check("127.0.0.1", p, cert, null, 2000);
        };
    }

    @Test
    public void theLinkStaysWhileTheEngineStillAnswersAtTheOldAddress() throws Exception {
        try (TestTls.Server tls = new TestTls.Server(engine)) {
            java.util.Map<String, Integer> ports = new java.util.HashMap<>();
            ports.put("192.0.2.20", tls.port());
            ports.put("192.0.2.10", tls.port());
            List<String> asked = new ArrayList<>();
            HostMove.Proof p = HostMove.prove("192.0.2.20", "192.0.2.10",
                    new HostMove.Pin(engine.cert, 47984), at(ports, asked));
            assertEquals(HostMove.Proof.STILL_AT_OLD_ADDRESS, p);
            assertEquals(java.util.Arrays.asList("192.0.2.20", "192.0.2.10"), asked);
            HostMove move = new HostMove();
            assertFalse(move.onProof(p, 0));
            assertEquals(HostMove.LATER_MS, HostMove.retryMs(p, 1));
            assertFalse(move.onProof(p, 2 * LinkRejection.PAIR_AGAIN_MS));
            assertFalse(move.suggestPairAgain(2 * LinkRejection.PAIR_AGAIN_MS));
            HostMove after = new HostMove();
            assertFalse(after.onProof(HostMove.Proof.NO_ANSWER, 0));
            assertFalse(after.onProof(HostMove.Proof.STILL_AT_OLD_ADDRESS, 60_000));
            assertFalse(after.suggestPairAgain(LinkRejection.PAIR_AGAIN_MS));
            assertFalse(after.onProof(HostMove.Proof.NO_ANSWER, LinkRejection.PAIR_AGAIN_MS));
            assertFalse(after.suggestPairAgain(LinkRejection.PAIR_AGAIN_MS + 60_000));
            assertTrue(after.suggestPairAgain(2 * LinkRejection.PAIR_AGAIN_MS));

            ports.remove("192.0.2.10");
            p = HostMove.prove("192.0.2.20", "192.0.2.10", new HostMove.Pin(engine.cert, 47984), at(ports, asked));
            assertEquals(HostMove.Proof.PROVEN, p);
            assertTrue(move.onProof(p, 2 * LinkRejection.PAIR_AGAIN_MS));
            try (TestTls.Server other = new TestTls.Server(stranger)) {
                ports.put("192.0.2.10", other.port());
                assertEquals(HostMove.Proof.PROVEN, HostMove.prove("192.0.2.20", "192.0.2.10",
                        new HostMove.Pin(engine.cert, 47984), at(ports, asked)));
            }
        }
    }

    @Test
    public void theOldAddressIsCheckedOnlyAfterTheNewOneProves() throws Exception {
        try (TestTls.Server tls = new TestTls.Server(stranger)) {
            java.util.Map<String, Integer> ports = new java.util.HashMap<>();
            ports.put("192.0.2.20", tls.port());
            List<String> asked = new ArrayList<>();
            assertEquals(HostMove.Proof.OTHER_CERTIFICATE, HostMove.prove("192.0.2.20", "192.0.2.10",
                    new HostMove.Pin(engine.cert, 47984), at(ports, asked)));
            assertEquals(java.util.Collections.singletonList("192.0.2.20"), asked);
        }
    }

    @Test
    public void onlyThePortChangedAtTheSameAddress() throws Exception {
        try (TestTls.Server tls = new TestTls.Server(engine)) {
            java.util.Map<String, Integer> ports = new java.util.HashMap<>();
            ports.put("192.0.2.10", tls.port());
            List<String> asked = new ArrayList<>();
            assertEquals(HostMove.Proof.PROVEN, HostMove.prove("192.0.2.10", "192.0.2.10",
                    new HostMove.Pin(engine.cert, 47984), at(ports, asked)));
            assertEquals(java.util.Collections.singletonList("192.0.2.10"), asked);
        }
    }

    @Test
    public void everyAddressClaimingTheIdIsReported() throws Exception {
        LinkDiscovery.Found first = discover(responder());
        LinkDiscovery.Found second = discover(responder());
        assertEquals(first.id, second.id);
        assertTrue(first.port != second.port);
        discovery.probe("127.0.0.1", first.port, "moonlight", null, null);
        assertNull(found.poll(1500, TimeUnit.MILLISECONDS));
    }

    @Test
    public void thePinUsesTheEnginesDefaultPort() {
        assertEquals(PinnedEngine.DEFAULT_HTTPS_PORT, new HostMove.Pin(engine.cert, 0).httpsPort);
        assertEquals(47990, new HostMove.Pin(engine.cert, 47990).httpsPort);
    }
}

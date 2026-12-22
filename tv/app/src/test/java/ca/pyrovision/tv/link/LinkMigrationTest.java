package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.json.JSONObject;
import org.junit.After;
import org.junit.BeforeClass;
import org.junit.Test;

import java.io.Closeable;
import java.io.IOException;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.atomic.AtomicInteger;

import javax.net.ssl.X509KeyManager;

import ca.pyrovision.tv.link.LinkMigration.Result;
import okhttp3.mockwebserver.Dispatcher;
import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;
import okhttp3.mockwebserver.RecordedRequest;
import okhttp3.mockwebserver.SocketPolicy;

/** Design §6: a paired TV without a pin moves to the pinned link without pairing again. */
public class LinkMigrationTest {
    private static final String OLD = "old-token-123";
    private static final String NEW = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";
    private static final String DEVICE = "tv-device-1";
    private static TestTls.Identity host;
    private static TestTls.Identity impostor;
    private static TestTls.Identity tv;

    private final List<MockWebServer> servers = new ArrayList<>();

    @BeforeClass
    public static void identities() throws Exception {
        host = TestTls.identity("Pyrovision Host");
        impostor = TestTls.identity("Pyrovision Host");
        tv = TestTls.identity("NVIDIA GameStream Client");
    }

    @After
    public void tearDown() throws Exception {
        for (MockWebServer s : servers) s.shutdown();
    }

    private static String spki(TestTls.Identity id) {
        return LinkTls.spkiSha256Hex(id.cert);
    }

    private static X509KeyManager tvKey() {
        return LinkTls.clientKey(tv.cert, tv.keys.getPrivate());
    }

    private static MockResponse json(int code, String body) {
        return new MockResponse().setResponseCode(code).setHeader("Content-Type", "application/json").setBody(body);
    }

    private static byte[] sha256(byte[] b) throws Exception {
        return MessageDigest.getInstance("SHA-256").digest(b);
    }

    /** The Host's move-over routes over TLS (link-api.md "Encrypted link"). */
    private static final class FakeHost extends Dispatcher {
        final TestTls.Identity id;
        final List<RecordedRequest> got = new CopyOnWriteArrayList<>();
        final Map<String, MockResponse> override = new ConcurrentHashMap<>();
        final AtomicInteger dropUpgrades = new AtomicInteger();
        volatile String proofToken = OLD;

        FakeHost(TestTls.Identity id) {
            this.id = id;
        }

        @Override
        public MockResponse dispatch(RecordedRequest r) {
            got.add(r);
            String key = r.getMethod() + " " + r.getPath();
            MockResponse o = override.get(key);
            if (o != null) return o;
            try {
                if (key.equals("POST /v1/link/prove")) {
                    JSONObject b = new JSONObject(r.getBody().clone().readUtf8());
                    byte[] certC = sha256(r.getHandshake().peerCertificates().get(0).getEncoded());
                    byte[] proof = PairCodes.proof(PairCodes.tokenSha256(proofToken), PairCodes.fromHex(spki(id)),
                            certC, PairCodes.fromHex(b.getString("nonce")));
                    return json(200, "{\"proof\": \"" + PairCodes.hex(proof) + "\"}");
                }
                if (key.equals("POST /v1/link/upgrade")) {
                    if (!("Bearer " + OLD).equals(r.getHeader("Authorization"))) {
                        return json(401, "{\"error\": \"unauthorized\", \"message\": \"no\"}");
                    }
                    MockResponse ok = json(200, "{\"token\": \"" + NEW + "\"}");
                    if (dropUpgrades.getAndDecrement() > 0) ok.setSocketPolicy(SocketPolicy.DISCONNECT_DURING_RESPONSE_BODY);
                    return ok;
                }
            } catch (Exception e) {
                return json(500, "{\"error\": \"internal\", \"message\": \"" + e + "\"}");
            }
            return json(404, "{\"error\": \"not_found\", \"message\": \"no route\"}");
        }

        long count(String key) {
            return got.stream().filter(r -> key.equals(r.getMethod() + " " + r.getPath())).count();
        }
    }

    private MockWebServer tlsServer(FakeHost h) throws Exception {
        MockWebServer s = new MockWebServer();
        s.useHttps(TestTls.serverSocketFactory(h.id), false);
        s.requestClientAuth();
        s.setDispatcher(h);
        s.start();
        servers.add(s);
        return s;
    }

    /** The plain side of the same Host: the tokenless hello with its tls hint. */
    private LinkClient plainHost(String tlsField) throws Exception {
        MockWebServer s = new MockWebServer();
        s.setDispatcher(new Dispatcher() {
            @Override
            public MockResponse dispatch(RecordedRequest r) {
                return json(200, "{\"api\": 1, \"id\": \"host-1\", \"name\": \"PC\", \"version\": \"0.9.0\", \"minor\": 16"
                        + tlsField + "}");
            }
        });
        s.start();
        servers.add(s);
        return new LinkClient(LinkClient.defaultHttpClient(), LinkClient.baseUrlFor("127.0.0.1", s.getPort()), OLD);
    }

    private static LinkMigration migration(int tlsPort) {
        return new LinkMigration(LinkClient.defaultHttpClient(), DEVICE,
                LinkClient.baseUrlFor("127.0.0.1", tlsPort, true));
    }

    @Test
    public void viaEngineChannelPins() throws Exception {
        FakeHost h = new FakeHost(host);
        MockWebServer s = tlsServer(h);
        LinkMigration m = migration(s.getPort());
        Result r = m.run(plainHost(", \"tls\": 1"), () -> Collections.singletonList(spki(host)), tvKey());
        assertEquals(Result.PINNED, r);
        assertEquals(NEW, m.token());
        assertEquals(Collections.singleton(spki(host)), m.pins());
        assertEquals("the engine vouched for the key, so no proof", 0, h.count("POST /v1/link/prove"));
        assertEquals(1, h.count("POST /v1/link/upgrade"));
    }

    @Test
    public void viaProofPins() throws Exception {
        FakeHost h = new FakeHost(host);
        MockWebServer s = tlsServer(h);
        LinkMigration m = migration(s.getPort());
        assertEquals(Result.PINNED, m.run(plainHost(", \"tls\": 1"), null, tvKey()));
        assertEquals(NEW, m.token());
        assertEquals(Collections.singleton(spki(host)), m.pins());
        RecordedRequest prove = h.got.get(0);
        assertEquals("/v1/link/prove", prove.getPath());
        assertNull("prove carries no token", prove.getHeader("Authorization"));
        JSONObject body = new JSONObject(prove.getBody().readUtf8());
        assertEquals(DEVICE, body.getString("device_id"));
        assertTrue(body.getString("nonce").matches("[0-9a-f]{64}"));
        assertEquals("Bearer " + OLD, h.got.get(1).getHeader("Authorization"));
    }

    @Test
    public void emptyEngineChannelFallsBackToProof() throws Exception {
        for (List<String> answer : Arrays.asList(Collections.<String>emptyList(),
                Collections.singletonList("NOT-A-KEY"), new ArrayList<>(LinkStoreTest.keys(9)))) {
            FakeHost h = new FakeHost(host);
            MockWebServer s = tlsServer(h);
            LinkMigration m = migration(s.getPort());
            assertEquals(String.valueOf(answer), Result.PINNED, m.run(plainHost(", \"tls\": 1"), () -> answer, tvKey()));
            assertEquals(1, h.count("POST /v1/link/prove"));
        }
        FakeHost h = new FakeHost(host);
        MockWebServer s = tlsServer(h);
        LinkMigration m = migration(s.getPort());
        assertEquals("an engine that doesn't answer", Result.PINNED, m.run(plainHost(", \"tls\": 1"), () -> {
            throw new IOException("engine down");
        }, tvKey()));
        assertEquals(1, h.count("POST /v1/link/prove"));
    }

    @Test
    public void engineChannelMayNameUpToEightKeys() throws Exception {
        // Engine patch 0261 takes up to 8 keys from the Host; one of them is the link's.
        List<String> eight = new ArrayList<>(LinkStoreTest.keys(7));
        eight.add(spki(host));
        FakeHost h = new FakeHost(host);
        MockWebServer s = tlsServer(h);
        LinkMigration m = migration(s.getPort());
        assertEquals(Result.PINNED, m.run(plainHost(", \"tls\": 1"), () -> eight, tvKey()));
        assertEquals("the engine vouched for the key, so no proof", 0, h.count("POST /v1/link/prove"));
        assertEquals(8, m.pins().size());
    }

    @Test
    public void badProofRefuses() throws Exception {
        FakeHost h = new FakeHost(host);
        h.proofToken = "someone-elses-token";
        MockWebServer s = tlsServer(h);
        LinkMigration m = migration(s.getPort());
        assertEquals(Result.IDENTITY_CHANGED, m.run(plainHost(", \"tls\": 1"), null, tvKey()));
        assertEquals(0, h.count("POST /v1/link/upgrade"));
        assertNull(m.token());
        assertTrue(m.pins().isEmpty());
    }

    @Test
    public void engineKeyDiffersFromTlsKeyRefuses() throws Exception {
        FakeHost h = new FakeHost(host);
        MockWebServer s = tlsServer(h);
        LinkMigration m = migration(s.getPort());
        Result r = m.run(plainHost(", \"tls\": 1"), () -> Collections.singletonList(spki(impostor)), tvKey());
        assertEquals(Result.IDENTITY_CHANGED, r);
        assertEquals("the handshake fails before any request, so no token and no proof", 0, h.got.size());
        assertNull(m.token());
    }

    @Test
    public void lostUpgradeAnswerRetriesWithOldToken() throws Exception {
        FakeHost h = new FakeHost(host);
        h.dropUpgrades.set(1);
        MockWebServer s = tlsServer(h);
        LinkMigration m = migration(s.getPort());
        assertEquals(Result.PINNED, m.run(plainHost(", \"tls\": 1"), null, tvKey()));
        assertEquals(2, h.count("POST /v1/link/upgrade"));
        for (RecordedRequest r : h.got) {
            if (r.getPath().equals("/v1/link/upgrade")) assertEquals("Bearer " + OLD, r.getHeader("Authorization"));
        }
        assertEquals(NEW, m.token());
    }

    @Test
    public void lostUpgradeAnswerTwiceIsRetryLater() throws Exception {
        FakeHost h = new FakeHost(host);
        h.dropUpgrades.set(5);
        MockWebServer s = tlsServer(h);
        LinkMigration m = migration(s.getPort());
        assertEquals(Result.RETRY_LATER, m.run(plainHost(", \"tls\": 1"), null, tvKey()));
        assertEquals("one retry, no more", 2, h.count("POST /v1/link/upgrade"));
        assertNull(m.token());
    }

    /** An old Host answers a ClientHello as a bad HTTP request and closes. */
    private static final class OldHostPort implements Closeable {
        final ServerSocket socket = new ServerSocket(0, 8, InetAddress.getLoopbackAddress());
        final List<Integer> firstBytes = new CopyOnWriteArrayList<>();
        final Thread thread = new Thread(() -> {
            while (!socket.isClosed()) {
                try (Socket s = socket.accept()) {
                    s.setSoTimeout(5000);
                    firstBytes.add(s.getInputStream().read());
                    s.getOutputStream().write("HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                            .getBytes(StandardCharsets.US_ASCII));
                } catch (IOException ignored) {
                }
            }
        });

        OldHostPort() throws IOException {
            thread.start();
        }

        @Override
        public void close() throws IOException {
            socket.close();
        }
    }

    @Test
    public void plainOnlyHostAfterPinIsUpdatePc() throws Exception {
        try (OldHostPort old = new OldHostPort()) {
            LinkClient plain = plainHost(", \"tls\": 1");
            List<Result> got = new ArrayList<>();
            for (int i = 0; i < LinkTls.TLS_FAILURES_BEFORE_UPDATE; i++) {
                got.add(migration(old.socket.getLocalPort()).run(plain, null, tvKey()));
            }
            List<Result> want = new ArrayList<>(Collections.nCopies(LinkTls.TLS_FAILURES_BEFORE_UPDATE - 1,
                    Result.RETRY_LATER));
            want.add(Result.UPDATE_PC);
            assertEquals("one failed handshake is not yet 'update the PC'", want, got);
            for (int b : old.firstBytes) assertEquals("only ClientHellos reached the old Host", 0x16, b);
        }
    }

    @Test
    public void unpinnedOldHostStaysPlain() throws Exception {
        FakeHost h = new FakeHost(host);
        MockWebServer s = tlsServer(h);
        LinkMigration m = migration(s.getPort());
        assertEquals(Result.RETRY_LATER, m.run(plainHost(""), () -> Collections.singletonList(spki(host)), tvKey()));
        assertEquals(Result.RETRY_LATER, migration(s.getPort()).run(plainHost(", \"tls\": 0"), null, tvKey()));
        assertEquals(0, s.getRequestCount());
        assertNull(m.token());
    }

    @Test
    public void laterTlsValuesMoveToo() throws Exception {
        // link-api v1.16: any tls >= 1 means TLS on this port, as pairing reads it.
        FakeHost h = new FakeHost(host);
        MockWebServer s = tlsServer(h);
        assertEquals(Result.PINNED, migration(s.getPort()).run(plainHost(", \"tls\": 2"), null, tvKey()));
        assertTrue(new LinkModels.Hello(1, "h", "PC", "", 16, 2).offersTls());
        assertTrue(!new LinkModels.Hello(1, "h", "PC", "", 16, 0).offersTls());
    }

    @Test
    public void proveNotFoundStaysPlain() throws Exception {
        // A v1.16 Host sends tls but serves no move-over routes yet.
        FakeHost h = new FakeHost(host);
        h.override.put("POST /v1/link/prove", json(404, "{\"error\": \"not_found\", \"message\": \"no route\"}"));
        MockWebServer s = tlsServer(h);
        LinkMigration m = migration(s.getPort());
        assertEquals(Result.RETRY_LATER, m.run(plainHost(", \"tls\": 1"), null, tvKey()));
        assertEquals(0, h.count("POST /v1/link/upgrade"));
    }

    @Test
    public void wrongClientRefuses() throws Exception {
        FakeHost h = new FakeHost(host);
        h.override.put("POST /v1/link/upgrade", json(403, "{\"error\": \"wrong_client\", \"message\": \"no\"}"));
        MockWebServer s = tlsServer(h);
        LinkMigration m = migration(s.getPort());
        assertEquals(Result.IDENTITY_CHANGED, m.run(plainHost(", \"tls\": 1"), null, tvKey()));
        assertNull(m.token());
    }

    @Test
    public void badUpgradeAnswerStoresNothing() throws Exception {
        FakeHost h = new FakeHost(host);
        h.override.put("POST /v1/link/upgrade", json(200, "{\"token\": \"\"}"));
        MockWebServer s = tlsServer(h);
        LinkMigration m = migration(s.getPort());
        assertEquals(Result.RETRY_LATER, m.run(plainHost(", \"tls\": 1"), null, tvKey()));
        assertNull(m.token());
        assertTrue(m.pins().isEmpty());
    }
}

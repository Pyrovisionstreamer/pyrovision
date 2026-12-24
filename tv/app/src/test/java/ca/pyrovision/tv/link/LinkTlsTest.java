package ca.pyrovision.tv.link;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.bouncycastle.asn1.x500.X500Name;
import org.bouncycastle.asn1.x509.SubjectPublicKeyInfo;
import org.bouncycastle.cert.X509v3CertificateBuilder;
import org.bouncycastle.cert.jcajce.JcaX509CertificateConverter;
import org.bouncycastle.operator.jcajce.JcaContentSignerBuilder;
import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.After;
import org.junit.AfterClass;
import org.junit.BeforeClass;
import org.junit.Test;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.math.BigInteger;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.security.MessageDigest;
import java.security.cert.Certificate;
import java.security.cert.X509Certificate;
import java.util.ArrayList;
import java.util.Base64;
import java.util.Collections;
import java.util.Date;
import java.util.List;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

import javax.net.ssl.SSLHandshakeException;
import javax.net.ssl.X509KeyManager;

import ca.pyrovision.tv.stream.HomePick;
import ca.pyrovision.tv.stream.SourcePick;
import okhttp3.OkHttpClient;
import okhttp3.Response;
import okhttp3.WebSocket;
import okhttp3.WebSocketListener;
import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;
import okhttp3.mockwebserver.RecordedRequest;
import okhttp3.mockwebserver.SocketPolicy;

public class LinkTlsTest {
    private static final String TOKEN = "tok-123";
    private static TestTls.Identity host;
    private static TestTls.Identity impostor;
    private static TestTls.Identity tv;
    private static ScheduledExecutorService scheduler;

    private final List<MockWebServer> servers = new ArrayList<>();

    @BeforeClass
    public static void identities() throws Exception {
        host = TestTls.identity("Pyrovision Host");
        impostor = TestTls.identity("Pyrovision Host");
        tv = TestTls.identity("NVIDIA GameStream Client");
        scheduler = Executors.newSingleThreadScheduledExecutor();
    }

    @AfterClass
    public static void stopScheduler() {
        scheduler.shutdownNow();
    }

    @After
    public void tearDown() throws Exception {
        for (MockWebServer s : servers) s.shutdown();
    }

    private MockWebServer server(TestTls.Identity id) throws Exception {
        MockWebServer s = new MockWebServer();
        if (id != null) {
            s.useHttps(TestTls.serverSocketFactory(id), false);
            s.requestClientAuth();
        }
        s.start();
        servers.add(s);
        return s;
    }

    private static MockResponse json(String body) {
        return new MockResponse().setResponseCode(200).setHeader("Content-Type", "application/json").setBody(body);
    }

    private static MockResponse status() {
        return json("{\"health\": \"ok\", \"engine\": {\"state\": \"running\"}, \"streaming\": false}");
    }

    private static String spki(TestTls.Identity id) {
        return LinkTls.spkiSha256Hex(id.cert);
    }

    private static X509KeyManager tvKey() {
        return LinkTls.clientKey(tv.cert, tv.keys.getPrivate());
    }

    private static OkHttpClient pinnedTo(TestTls.Identity id) {
        return LinkTls.pinnedClient(LinkClient.defaultHttpClient(), Collections.singleton(spki(id)), tvKey());
    }

    private static String httpsBase(MockWebServer s) {
        return LinkClient.baseUrlFor("127.0.0.1", s.getPort(), true);
    }

    private static String httpBase(MockWebServer s) {
        return LinkClient.baseUrlFor("127.0.0.1", s.getPort(), false);
    }

    static JSONObject vectors() throws Exception {
        String path = System.getProperty("pyro.linkVectors");
        File f = path != null ? new File(path) : null;
        if (f == null || !f.isFile()) fail("link-encryption-vectors.json not found at " + path + ": run from the full repository");
        return new JSONObject(new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8));
    }

    @Test
    public void spkiMatchesVectors() throws Exception {
        JSONArray cases = vectors().getJSONArray("spki");
        assertTrue(cases.length() > 0);
        for (int i = 0; i < cases.length(); i++) {
            JSONObject c = cases.getJSONObject(i);
            byte[] der = Base64.getDecoder().decode(c.getString("spki_der_b64"));
            // A certificate around the vector's key, signed by an unrelated key: the pin covers the key only.
            X500Name name = new X500Name("CN=Pyrovision Host");
            long now = System.currentTimeMillis();
            X509v3CertificateBuilder b = new X509v3CertificateBuilder(name, BigInteger.ONE,
                    new Date(now - 86_400_000L), new Date(now + 86_400_000L), name, SubjectPublicKeyInfo.getInstance(der));
            X509Certificate cert = new JcaX509CertificateConverter()
                    .getCertificate(b.build(new JcaContentSignerBuilder("SHA256withRSA").build(host.keys.getPrivate())));
            assertArrayEquals(der, cert.getPublicKey().getEncoded());
            assertEquals(c.getString("host_spki"), LinkTls.spkiSha256Hex(cert));
        }
    }

    @Test
    public void pinAcceptsPinnedKey() throws Exception {
        MockWebServer s = server(host);
        s.enqueue(status());
        LinkClient c = new LinkClient(pinnedTo(host), httpsBase(s), TOKEN, true);
        assertNotNull(c.status());
        RecordedRequest r = s.takeRequest(5, TimeUnit.SECONDS);
        assertEquals("Bearer " + TOKEN, r.getHeader("Authorization"));
    }

    @Test
    public void pinRefusesOtherKey() throws Exception {
        MockWebServer s = server(impostor);
        s.enqueue(status());
        LinkClient c = new LinkClient(pinnedTo(host), httpsBase(s), TOKEN, true);
        try {
            c.status();
            fail("expected the pin to refuse the impostor's key");
        } catch (LinkException e) {
            assertEquals("pin_mismatch", e.code);
            assertEquals(0, e.httpStatus);
            assertTrue(String.valueOf(e.getCause()), e.getCause() instanceof SSLHandshakeException);
        }
        assertEquals(0, s.getRequestCount());

        try {
            LinkTls.pinTrustManager(Collections.emptySet());
            fail("an empty pin set must not trust anything");
        } catch (IllegalArgumentException expected) {
        }
    }

    @Test
    public void pinnedClientNeverSendsTokenToPlainServer() throws Exception {
        MockWebServer s = server(null);
        for (int i = 0; i < 4; i++) s.enqueue(status());
        LinkClient c = new LinkClient(pinnedTo(host), httpBase(s), TOKEN, true);
        try {
            c.status();
            fail("a pinned client must refuse http://");
        } catch (LinkException e) {
            assertEquals("tls_required_local", e.code);
        }
        try {
            c.thumbnail("/v1/thumbnails/a.jpg");
            fail("a pinned client must refuse an http:// thumbnail");
        } catch (LinkException e) {
            assertEquals("tls_required_local", e.code);
        }
        // Also with a plain OkHttpClient: the flag alone refuses.
        LinkClient bare = new LinkClient(LinkClient.defaultHttpClient(), httpBase(s), TOKEN, true);
        try {
            bare.withToken("tok-456").hello();
            fail("withToken must keep the pin");
        } catch (LinkException e) {
            assertEquals("tls_required_local", e.code);
        }
        LinkClientTest.RecordingListener l = new LinkClientTest.RecordingListener();
        LinkEventStream events = bare.openEvents(l, scheduler);
        assertTrue(l.next().startsWith("disconnected"));
        events.close();
        assertEquals(0, s.getRequestCount());
    }

    @Test
    public void plainOnlyHostIsTlsUnavailable() throws Exception {
        // An old Host answers the ClientHello as a bad HTTP request, as hyper does, and closes.
        int tries = LinkTls.TLS_FAILURES_BEFORE_UPDATE;
        try (ServerSocket plain = new ServerSocket(0, 4, InetAddress.getLoopbackAddress())) {
            ByteArrayOutputStream got = new ByteArrayOutputStream();
            Thread t = new Thread(() -> {
                for (int i = 0; i < tries; i++) {
                    try (Socket sock = plain.accept()) {
                        sock.setSoTimeout(5000);
                        byte[] buf = new byte[4096];
                        int n = sock.getInputStream().read(buf);
                        synchronized (got) {
                            if (n > 0) got.write(buf, 0, n);
                        }
                        sock.getOutputStream().write(
                                "HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                                        .getBytes(StandardCharsets.US_ASCII));
                    } catch (IOException ignored) {
                    }
                }
            });
            t.start();
            LinkClient c = new LinkClient(pinnedTo(host), LinkClient.baseUrlFor("127.0.0.1", plain.getLocalPort(), true),
                    TOKEN, true);
            for (int i = 1; i <= tries; i++) {
                try {
                    c.status();
                    fail("a plain-only Host can't be verified");
                } catch (LinkException e) {
                    assertEquals("only the last try says update the PC", tries, i);
                    assertEquals("tls_unavailable", e.code);
                } catch (IOException e) {
                    assertTrue("try " + i + " is an ordinary network failure", i < tries);
                }
            }
            t.join(5000);
            synchronized (got) {
                assertEquals(0x16, got.toByteArray()[0]);
                assertFalse(new String(got.toByteArray(), StandardCharsets.ISO_8859_1).contains(TOKEN));
            }
        }
    }

    @Test
    public void oneFailedHandshakeIsNotUpdatePc() {
        // A Host restart, a connection cap or a Wi-Fi blip resets the handshake: no "update the PC" for that.
        String where = "192.0.2.77:47970";
        IOException blip = new javax.net.ssl.SSLHandshakeException("Remote host terminated the handshake");
        for (int round = 0; round < 2; round++) {
            for (int i = 1; i < LinkTls.TLS_FAILURES_BEFORE_UPDATE; i++) {
                assertSame(blip, LinkTls.classify(blip, where));
            }
            if (round == 0) LinkTls.handshakeOk(where);
        }
        IOException third = LinkTls.classify(blip, where);
        assertTrue(third instanceof LinkException);
        assertEquals(LinkTls.TLS_UNAVAILABLE, ((LinkException) third).code);
        // Another address keeps its own count.
        assertSame(blip, LinkTls.classify(blip, "192.0.2.78:47970"));
        // A key that isn't the pinned one is never a blip.
        javax.net.ssl.SSLHandshakeException other = new javax.net.ssl.SSLHandshakeException("bad key");
        other.initCause(new LinkTls.PinMismatch("not pinned"));
        IOException e = LinkTls.classify(other, "192.0.2.79:47970");
        assertEquals(LinkTls.PIN_MISMATCH, ((LinkException) e).code);
        LinkTls.handshakeOk(where);
    }

    private static Exception failure(LinkClient c) {
        try {
            c.status();
        } catch (IOException e) {
            return e;
        }
        throw new AssertionError("expected no status");
    }

    private static HomePick.Answer home(Exception e) {
        return new HomePick(new LinkModels.SourceRef("program", "p1"), "Discord", true).failed(e, false);
    }

    @Test
    public void onlyAnotherKeyMeansAChangedIdentity() throws Exception {
        assertEquals(ca.pyrovision.tv.R.string.pyro_link_error_identity_changed, SourcePick.Miss.OTHER_KEY.text);
        Exception e = failure(new LinkClient(pinnedTo(host), httpsBase(server(impostor)), TOKEN, true));
        assertEquals(SourcePick.Miss.OTHER_KEY, SourcePick.miss(e, true));
        assertEquals(SourcePick.Miss.OTHER_KEY, SourcePick.miss(e, false));
        assertEquals(HomePick.Answer.OTHER_KEY, home(e));

        MockWebServer brokenOff = server(host);
        MockWebServer silent = server(host);
        for (int i = 0; i < 4; i++) {
            brokenOff.enqueue(new MockResponse().setSocketPolicy(SocketPolicy.FAIL_HANDSHAKE));
            silent.enqueue(new MockResponse().setSocketPolicy(SocketPolicy.NO_RESPONSE));
        }
        MockWebServer off = server(host);
        String offBase = httpsBase(off);
        off.shutdown();
        MockWebServer plain = server(null);
        MockWebServer unpaired = server(host);
        unpaired.enqueue(new MockResponse().setResponseCode(401).setBody("{\"error\": \"unauthorized\"}"));
        OkHttpClient hasty = pinnedTo(host).newBuilder().readTimeout(500, TimeUnit.MILLISECONDS).build();
        LinkClient[] others = {
                new LinkClient(pinnedTo(host), httpsBase(brokenOff), TOKEN, true),
                new LinkClient(hasty, httpsBase(silent), TOKEN, true),
                new LinkClient(pinnedTo(host), offBase, TOKEN, true),
                new LinkClient(pinnedTo(host), LinkClient.baseUrlFor("127.0.0.1", plain.getPort(), true), TOKEN, true),
                new LinkClient(pinnedTo(host), httpsBase(unpaired), TOKEN, true),
                new LinkClient(LinkTls.pinnedOrRefusing(LinkClient.defaultHttpClient(), null, tvKey()),
                        httpsBase(server(host)), TOKEN, true)};
        String[] what = {"broken off", "silent", "refused", "plain", "401", "no stored pin"};
        for (int i = 0; i < others.length; i++) {
            e = failure(others[i]);
            assertFalse(what[i] + ": " + e, LinkTls.isOtherKey(e));
            assertNotEquals(what[i] + ": " + e, SourcePick.Miss.OTHER_KEY, SourcePick.miss(e, true));
            assertNotEquals(what[i] + ": " + e, HomePick.Answer.OTHER_KEY, home(e));
        }
    }

    @Test
    public void messagesComeFromTheStringTable() {
        try {
            LinkTls.useTexts(res -> "text#" + res);
            assertEquals("text#" + ca.pyrovision.tv.R.string.pyro_link_error_identity_changed,
                    LinkTls.pinMismatch().getMessage());
            assertEquals("text#" + ca.pyrovision.tv.R.string.pyro_link_error_plain_refused,
                    LinkTls.plainRefused().getMessage());
            assertEquals("text#" + ca.pyrovision.tv.R.string.pyro_link_error_plain_pairing_refused,
                    LinkTls.plainPairingRefused().getMessage());
            assertEquals("text#" + ca.pyrovision.tv.R.string.pyro_link_error_update_pc,
                    LinkTls.tlsUnavailable().getMessage());
        } finally {
            LinkTls.useTexts(null);
        }
        // Without the app's strings (unit tests) the message is the code, never English text.
        assertEquals(LinkTls.PIN_MISMATCH, LinkTls.pinMismatch().getMessage());
    }

    @Test
    public void rediscoveredImpostorGetsNoToken() throws Exception {
        MockWebServer fake = server(impostor);
        fake.enqueue(json("{\"api\": 1, \"id\": \"host-1\", \"name\": \"PC\"}"));
        HostMove.AddressProbe probe = LinkTls.addressProbe(pinnedTo(host));
        HostMove.Proof p = HostMove.provePinned("127.0.0.1", fake.getPort(), "192.0.2.10", LinkClient.DEFAULT_PORT, probe);
        assertEquals(HostMove.Proof.NOT_PINNED_KEY, p);
        assertFalse(new HostMove().onProof(p, 0));
        assertEquals(0, fake.getRequestCount());

        MockWebServer real = server(host);
        real.enqueue(json("{\"api\": 1, \"id\": \"host-1\", \"name\": \"PC\"}"));
        assertEquals(HostMove.Proof.PROVEN,
                HostMove.provePinned("127.0.0.1", real.getPort(), "192.0.2.10", LinkClient.DEFAULT_PORT,
                        (a, port) -> port == real.getPort() && probe.pinnedHandshakeOk(a, port)));
        RecordedRequest r = real.takeRequest(5, TimeUnit.SECONDS);
        assertNull(r.getHeader("Authorization"));
    }

    @Test
    public void clientCertificatePresented() throws Exception {
        MockWebServer s = server(host);
        s.enqueue(status());
        new LinkClient(pinnedTo(host), httpsBase(s), TOKEN, true).status();
        RecordedRequest r = s.takeRequest(5, TimeUnit.SECONDS);
        List<Certificate> peers = r.getHandshake().peerCertificates();
        assertEquals(1, peers.size());
        assertEquals(tv.cert, peers.get(0));
    }

    @Test
    public void eventsAndThumbnailsUsePinnedClient() throws Exception {
        MockWebServer s = server(host);
        s.enqueue(new MockResponse().withWebSocketUpgrade(new WebSocketListener() {
            @Override
            public void onOpen(WebSocket webSocket, Response response) {
                webSocket.send("{\"type\": \"sources\"}");
            }

            @Override
            public void onClosing(WebSocket webSocket, int code, String reason) {
                webSocket.close(1000, null);
            }
        }));
        s.enqueue(new MockResponse().setResponseCode(200).setHeader("Content-Type", "image/jpeg").setBody("JPEG"));
        LinkClient c = new LinkClient(pinnedTo(host), httpsBase(s), TOKEN, true);
        assertTrue(c.resolve("/v1/thumbnails/a.jpg").startsWith("https://"));

        LinkClientTest.RecordingListener l = new LinkClientTest.RecordingListener();
        LinkEventStream events = c.openEvents(l, scheduler);
        assertEquals("connected", l.next());
        assertEquals("event:sources", l.next());
        events.close();
        RecordedRequest upgrade = s.takeRequest(5, TimeUnit.SECONDS);
        assertEquals("/v1/events", upgrade.getPath());
        assertEquals("Bearer " + TOKEN, upgrade.getHeader("Authorization"));
        assertNotNull(upgrade.getHandshake());

        assertArrayEquals("JPEG".getBytes(StandardCharsets.US_ASCII), c.thumbnail("/v1/thumbnails/a.jpg"));
        RecordedRequest thumb = s.takeRequest(5, TimeUnit.SECONDS);
        assertEquals("/v1/thumbnails/a.jpg", thumb.getPath());
        assertNotNull(thumb.getHandshake());
    }

    @Test
    public void pinSurvivesRestartAndForgetClearsIt() throws Exception {
        MockWebServer s = server(host);
        s.enqueue(status());
        LinkStoreTest.MemPrefs prefs = new LinkStoreTest.MemPrefs();
        LinkStore store = new LinkStore(prefs);
        store.savePairing("host-1", "PC", "127.0.0.1", s.getPort(), TOKEN);
        assertFalse(store.isPinned());
        assertTrue(store.baseUrl().startsWith("http://"));
        store.setHostSpki(Collections.singleton(spki(host)));

        LinkStore again = new LinkStore(prefs);
        assertTrue(again.isPinned());
        assertEquals(Collections.singleton(spki(host)), again.hostSpki());
        assertEquals(httpsBase(s), again.baseUrl());
        LinkClient c = LinkTls.clientFor(LinkClient.defaultHttpClient(), again, tvKey());
        assertTrue(c.isPinned());
        assertNotNull(c.status());

        // Only forget() leaves the pinned state (a plain pairing is refused: plainPairingNeverDropsAPin).
        again.forget();
        assertFalse(again.isPinned());
        assertTrue(again.hostSpki().isEmpty());
        assertFalse(new LinkStore(prefs).isPinned());

        try {
            again.setHostSpki(LinkStoreTest.keys(LinkStore.MAX_PINS + 1));
            fail("at most " + LinkStore.MAX_PINS + " pinned keys");
        } catch (IllegalArgumentException expected) {
        }
        try {
            again.setHostSpki(Collections.emptySet());
            fail("an empty set would unpin and keep the token");
        } catch (IllegalArgumentException expected) {
        }
        try {
            again.setHostSpki(Collections.singleton("ABC"));
            fail("pins are 64 lowercase hex digits");
        } catch (IllegalArgumentException expected) {
        }
    }

    @Test
    public void pinnedIgnoresHelloTlsHint() throws Exception {
        // The mDNS hint says plain; the pinned TV still probes over TLS and adopts the address.
        LinkDiscovery.Found plainHint = new LinkDiscovery.Found("host-1", "PC", "127.0.0.1", 47970, "mdns", false);
        assertEquals(HostMove.Proof.PROVEN,
                HostMove.provePinned(plainHint.address, plainHint.port, null, 0, (a, p) -> true));
        // The hint says TLS; a failed pinned handshake still refuses.
        LinkDiscovery.Found tlsHint = new LinkDiscovery.Found("host-1", "PC", "127.0.0.1", 47970, "mdns", true);
        assertEquals(HostMove.Proof.NOT_PINNED_KEY,
                HostMove.provePinned(tlsHint.address, tlsHint.port, null, 0, (a, p) -> false));

        // A Host whose hello says no TLS still gets TLS, and the client stays pinned.
        MockWebServer s = server(host);
        s.enqueue(json("{\"api\": 1, \"id\": \"host-1\", \"name\": \"PC\", \"tls\": 0}"));
        s.enqueue(status());
        LinkClient c = new LinkClient(pinnedTo(host), httpsBase(s), TOKEN, true);
        assertEquals("host-1", c.hello().id);
        assertNotNull(c.status());
        assertTrue(c.baseUrl().startsWith("https://"));
        s.takeRequest(5, TimeUnit.SECONDS);
        assertNotNull(s.takeRequest(5, TimeUnit.SECONDS).getHandshake());
    }

    @Test
    public void firstContactRecordsTheHostKey() throws Exception {
        MockWebServer s = server(host);
        s.enqueue(json("{\"api\": 1, \"id\": \"host-1\", \"name\": \"PC\"}"));
        AtomicReference<String> seen = new AtomicReference<>();
        OkHttpClient first = LinkTls.firstContactClient(LinkClient.defaultHttpClient(), tvKey(), seen);
        assertEquals("host-1", new LinkClient(first, httpsBase(s), null).hello().id);
        assertEquals(spki(host), seen.get());
        assertEquals(tv.cert, s.takeRequest(5, TimeUnit.SECONDS).getHandshake().peerCertificates().get(0));
    }

    @Test
    public void firstContactKeepsTheFirstKey() throws Exception {
        MockWebServer real = server(host);
        real.enqueue(json("{\"api\": 1, \"id\": \"host-1\", \"name\": \"PC\"}"));
        real.enqueue(json("{\"api\": 1, \"id\": \"host-1\", \"name\": \"PC\"}"));
        MockWebServer other = server(impostor);
        other.enqueue(json("{\"api\": 1, \"id\": \"host-1\", \"name\": \"PC\"}"));
        AtomicReference<String> seen = new AtomicReference<>();
        OkHttpClient first = LinkTls.firstContactClient(LinkClient.defaultHttpClient(), tvKey(), seen);
        assertEquals("host-1", new LinkClient(first, httpsBase(real), null).hello().id);
        // A reset mid-pairing makes OkHttp reconnect; the new handshake must show the same key.
        first.connectionPool().evictAll();
        try {
            new LinkClient(first, httpsBase(other), null).hello();
            fail("a second key in one pairing must fail the handshake");
        } catch (IOException expected) {
        }
        assertEquals(0, other.getRequestCount());
        assertEquals(spki(host), seen.get());
        assertEquals("host-1", new LinkClient(first, httpsBase(real), null).hello().id);
    }

    @Test
    public void redirectToPlainIsNotFollowed() throws Exception {
        MockWebServer plain = server(null);
        plain.enqueue(status());
        MockWebServer s = server(host);
        s.enqueue(new MockResponse().setResponseCode(302).setHeader("Location", httpBase(plain) + "/v1/status"));
        OkHttpClient following = new OkHttpClient.Builder().followRedirects(true).followSslRedirects(true).build();
        OkHttpClient pinned = LinkTls.pinnedClient(following, Collections.singleton(spki(host)), tvKey());
        try {
            new LinkClient(pinned, httpsBase(s), TOKEN, true).status();
            fail("a redirect must come back as an error, not be followed");
        } catch (IOException expected) {
        }
        assertEquals(0, plain.getRequestCount());

        s.enqueue(new MockResponse().setResponseCode(302).setHeader("Location", httpBase(plain) + "/v1/hello"));
        OkHttpClient first = LinkTls.firstContactClient(following, tvKey(), new AtomicReference<>());
        try {
            new LinkClient(first, httpsBase(s), null).hello();
            fail("first contact must not follow a redirect either");
        } catch (IOException expected) {
        }
        assertEquals(0, plain.getRequestCount());
    }

    @Test
    public void halfWrittenPinRefusesAndNeverFallsBackToPlain() throws Exception {
        MockWebServer plain = server(null);
        for (int i = 0; i < 8; i++) plain.enqueue(status());
        String[][] states = {
                {null, spki(host)},
                {"tls1", null},
                {"tls1", ""},
                {"tls1", "zz"},
                {"tls1", spki(host) + ",not-a-key"},
                {"tls1", spki(host) + "," + String.join(",", LinkStoreTest.keys(LinkStore.MAX_PINS))},
                {"plain", spki(host)},
        };
        for (String[] st : states) {
            String what = st[0] + " / " + st[1];
            LinkStoreTest.MemPrefs prefs = new LinkStoreTest.MemPrefs();
            LinkStore store = new LinkStore(prefs);
            store.savePairing("host-1", "PC", "127.0.0.1", plain.getPort(), TOKEN);
            if (st[0] != null) prefs.map.put("link_security", st[0]);
            if (st[1] != null) prefs.map.put("host_spki", st[1]);
            assertTrue(what, store.isPinned());
            assertTrue(what, store.baseUrl().startsWith("https://"));
            LinkClient c = LinkTls.clientFor(LinkClient.defaultHttpClient(), store, tvKey());
            assertTrue(what, c.isPinned());
            try {
                c.status();
                fail("a broken pin must refuse: " + what);
            } catch (LinkException e) {
                assertEquals(what, LinkTls.PIN_MISMATCH, e.code);
            }
            assertFalse(what, LinkTls.addressProbe(LinkTls.pinnedOrRefusing(
                    LinkClient.defaultHttpClient(), store.hostSpki(), tvKey())).pinnedHandshakeOk("127.0.0.1", plain.getPort()));
        }
        assertEquals(0, plain.getRequestCount());
    }

    @Test
    public void plainPairingNeverDropsAPin() throws Exception {
        LinkStoreTest.MemPrefs prefs = new LinkStoreTest.MemPrefs();
        LinkStore store = new LinkStore(prefs);
        store.requirePlainPairingAllowed();
        store.savePairing("host-1", "PC", "127.0.0.1", 47990, TOKEN, Collections.singleton(spki(host)));
        try {
            store.requirePlainPairingAllowed();
            fail("a pinned TV must refuse a v1 pairing");
        } catch (LinkException e) {
            assertEquals(LinkTls.PLAIN_PAIRING_REFUSED, e.code);
            assertEquals(0, e.httpStatus);
        }
        try {
            store.savePairing("host-1", "PC", "192.0.2.7", 47990, "tok-new");
            fail("the plain savePairing must not clear a pin");
        } catch (IllegalStateException expected) {
        }
        LinkStore again = new LinkStore(prefs);
        assertTrue(again.isPinned());
        assertEquals(Collections.singleton(spki(host)), again.hostSpki());
        assertEquals(TOKEN, again.token());
        assertEquals("127.0.0.1", again.hostAddress());
        again.forget();
        again.requirePlainPairingAllowed();
    }

    @Test
    public void tlsFailuresAreTheOnesRefreshReports() {
        assertTrue(LinkTls.isLinkTlsFailure(new LinkException(0, LinkTls.PIN_MISMATCH, "m")));
        assertTrue(LinkTls.isLinkTlsFailure(new LinkException(0, LinkTls.TLS_UNAVAILABLE, "m")));
        assertTrue(LinkTls.isLinkTlsFailure(LinkTls.plainRefused()));
        assertFalse(LinkTls.isLinkTlsFailure(new LinkException(401, "unauthorized", "m")));
        assertFalse(LinkTls.isLinkTlsFailure(new LinkException(0, "bad_response", "m")));
        assertFalse(LinkTls.isLinkTlsFailure(new LinkException(404, LinkTls.PIN_MISMATCH, "m")));
    }

    @Test
    public void spkiIsSha256OfTheEncodedKey() throws Exception {
        byte[] d = MessageDigest.getInstance("SHA-256").digest(host.cert.getPublicKey().getEncoded());
        StringBuilder hex = new StringBuilder();
        for (byte b : d) hex.append(String.format("%02x", b));
        assertEquals(hex.toString(), spki(host));
    }
}

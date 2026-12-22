package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotSame;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.json.JSONObject;
import org.junit.After;
import org.junit.AfterClass;
import org.junit.BeforeClass;
import org.junit.Test;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.Executors;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.Supplier;

import javax.net.ssl.X509KeyManager;

import ca.pyrovision.tv.link.PairingSession.Failure;
import ca.pyrovision.tv.link.PairingSession.FirstContact;
import ca.pyrovision.tv.link.PairingSession.State;
import okhttp3.OkHttpClient;
import okhttp3.mockwebserver.Dispatcher;
import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;
import okhttp3.mockwebserver.RecordedRequest;

public class PairingSessionV2Test {
    private static TestTls.Identity host;
    private static TestTls.Identity impostor;
    private static TestTls.Identity tv;
    private static ScheduledExecutorService scheduler;

    private final List<MockWebServer> servers = new ArrayList<>();
    private final AtomicLong clock = new AtomicLong(1_000_000);
    private final BlockingQueue<State> transitions = new LinkedBlockingQueue<>();
    private final OkHttpClient base = LinkClient.defaultHttpClient();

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

    private static MockResponse json(String body) {
        return new MockResponse().setResponseCode(200).setHeader("Content-Type", "application/json").setBody(body);
    }

    private static X509KeyManager tvKey() {
        return LinkTls.clientKey(tv.cert, tv.keys.getPrivate());
    }

    private static String spki(TestTls.Identity id) {
        return LinkTls.spkiSha256Hex(id.cert);
    }

    private static byte[] sha256(byte[] b) throws Exception {
        return MessageDigest.getInstance("SHA-256").digest(b);
    }

    /** Answers "METHOD path" from a table and records what it saw. */
    private static class Routes extends Dispatcher {
        final Map<String, Supplier<MockResponse>> table = new ConcurrentHashMap<>();
        final List<String> seen = new CopyOnWriteArrayList<>();
        final Map<String, String> bodies = new ConcurrentHashMap<>();

        Routes on(String route, String body) {
            table.put(route, () -> json(body));
            return this;
        }

        @Override
        public MockResponse dispatch(RecordedRequest r) {
            String route = r.getMethod() + " " + r.getPath();
            seen.add(route);
            bodies.put(route, r.getBody().readUtf8());
            Supplier<MockResponse> s = table.get(route);
            return s != null ? s.get() : new MockResponse().setResponseCode(404);
        }

        boolean saw(String prefix) {
            for (String s : seen) if (s.startsWith(prefix)) return true;
            return false;
        }
    }

    /** A v2 Host: commits to its own nh with its key and the client certificate the handshake showed. */
    private static final class V2Host extends Routes {
        final String spki;
        final byte[] nh = new byte[32];
        volatile byte[] certC;
        volatile String nt;

        V2Host(TestTls.Identity id, String pollBody) {
            spki = spki(id);
            new java.security.SecureRandom().nextBytes(nh);
            table.put("GET /v1/pair/request/r2", () -> json(pollBody));
        }

        @Override
        public MockResponse dispatch(RecordedRequest r) {
            String route = r.getMethod() + " " + r.getPath();
            try {
                if (route.equals("POST /v1/pair/request")) {
                    seen.add(route);
                    certC = sha256(r.getHandshake().peerCertificates().get(0).getEncoded());
                    return json("{\"request_id\": \"r2\", \"pair\": 2, \"expires_in\": 300, \"commit\": \""
                            + PairCodes.hex(PairCodes.commit(PairCodes.fromHex(spki), certC, nh)) + "\"}");
                }
                if (route.equals("POST /v1/pair/request/r2/nonce")) {
                    seen.add(route);
                    nt = new JSONObject(r.getBody().readUtf8()).getString("nt");
                    return json("{\"nh\": \"" + PairCodes.hex(nh) + "\"}");
                }
            } catch (Exception e) {
                return new MockResponse().setResponseCode(500);
            }
            return super.dispatch(r);
        }

        String code() {
            return PairCodes.code(PairCodes.fromHex(spki), certC, PairCodes.fromHex(nt), nh);
        }
    }

    private MockWebServer server(TestTls.Identity id, Dispatcher d) throws Exception {
        MockWebServer s = new MockWebServer();
        if (id != null) {
            s.useHttps(TestTls.serverSocketFactory(id), false);
            s.requestClientAuth();
        }
        s.setDispatcher(d);
        s.start();
        servers.add(s);
        return s;
    }

    private LinkClient plain(MockWebServer s) {
        return new LinkClient(base, LinkClient.baseUrlFor("127.0.0.1", s.getPort(), false), null);
    }

    private static final String HELLO_TLS = "{\"api\": 1, \"id\": \"host-1\", \"name\": \"PC\", \"tls\": 1}";
    private static final String HELLO_OLD = "{\"api\": 1, \"id\": \"host-1\", \"name\": \"PC\"}";
    private static final String APPROVED = "{\"status\": \"approved\", \"token\": \"tok-v2\"}";

    private PairingSession session(LinkClient plain, FirstContact fc, boolean pinned, Supplier<byte[]> nonces) {
        return new PairingSession(plain, fc, pinned, "dev-1", "Living room Fire TV", null, scheduler, 10, clock::get,
                nonces, s -> transitions.add(s.state()));
    }

    private List<State> runUntil(PairingSession s, State stop) throws InterruptedException {
        List<State> seen = new ArrayList<>();
        s.start();
        while (true) {
            State st = transitions.poll(15, TimeUnit.SECONDS);
            if (st == null) fail("no final state; saw " + seen);
            seen.add(st);
            if (st == stop || st.isFinal()) return seen;
        }
    }

    /** Records the vector's S as the key "seen", talks plain http, presents the vector's cert_c. */
    private static FirstContact fake(LinkClient c, String s, String certC, AtomicInteger opens) {
        return new FirstContact() {
            @Override
            public LinkClient open(AtomicReference<String> seenSpki) {
                opens.incrementAndGet();
                seenSpki.set(s);
                return c;
            }

            @Override
            public byte[] clientCertSha256() {
                return PairCodes.fromHex(certC);
            }
        };
    }

    private static JSONObject pairVector(int i) throws Exception {
        return LinkTlsTest.vectors().getJSONArray("pair").getJSONObject(i);
    }

    @Test
    public void goodCommitShowsVectorCode() throws Exception {
        JSONObject v = pairVector(0);
        Routes r = new Routes().on("GET /v1/hello", HELLO_TLS)
                .on("POST /v1/pair/request", "{\"request_id\": \"r1\", \"pair\": 2, \"expires_in\": 300, \"commit\": \""
                        + v.getString("commit") + "\"}")
                .on("POST /v1/pair/request/r1/nonce", "{\"nh\": \"" + v.getString("nh") + "\"}")
                .on("GET /v1/pair/request/r1", "{\"status\": \"pending\"}");
        LinkClient c = plain(server(null, r));
        PairingSession s = session(c, fake(c, v.getString("s"), v.getString("cert_c"), new AtomicInteger()), false,
                () -> PairCodes.fromHex(ntOf(v)));
        assertEquals(State.WAITING, last(runUntil(s, State.WAITING)));
        assertEquals("5109", s.code());
        assertEquals(v.getString("nt"), new JSONObject(r.bodies.get("POST /v1/pair/request/r1/nonce")).getString("nt"));
        s.cancel();
    }

    private static String ntOf(JSONObject v) {
        try {
            return v.getString("nt");
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private static State last(List<State> l) {
        return l.get(l.size() - 1);
    }

    @Test
    public void badCommitEndsInterfered() throws Exception {
        JSONObject v = pairVector(0);
        Routes r = new Routes().on("GET /v1/hello", HELLO_TLS)
                .on("POST /v1/pair/request", "{\"request_id\": \"r1\", \"pair\": 2, \"expires_in\": 300, \"commit\": \""
                        + v.getString("commit") + "\"}")
                .on("POST /v1/pair/request/r1/nonce", "{\"nh\": \"" + pairVector(1).getString("nh") + "\"}")
                .on("GET /v1/pair/request/r1", APPROVED);
        LinkClient c = plain(server(null, r));
        PairingSession s = session(c, fake(c, v.getString("s"), v.getString("cert_c"), new AtomicInteger()), false,
                () -> PairCodes.fromHex(ntOf(v)));
        List<State> seen = runUntil(s, null);
        assertEquals(List.of(State.REQUESTING, State.FAILED), seen);
        assertEquals(Failure.INTERFERED, s.failure());
        assertNull(s.code());
        assertNull(s.hostSpki());
        assertFalse(r.saw("GET /v1/pair/request/r1"));
    }

    @Test
    public void v1AnswerOverTlsShowsNoCode() throws Exception {
        JSONObject v = pairVector(0);
        Routes r = new Routes().on("GET /v1/hello", HELLO_TLS)
                .on("POST /v1/pair/request", "{\"request_id\": \"r1\", \"code\": \"4821\", \"expires_in\": 300}")
                .on("GET /v1/pair/request/r1", APPROVED);
        LinkClient c = plain(server(null, r));
        PairingSession s = session(c, fake(c, v.getString("s"), v.getString("cert_c"), new AtomicInteger()), false, null);
        assertEquals(List.of(State.REQUESTING, State.FAILED), runUntil(s, null));
        assertEquals(Failure.PC_ERROR, s.failure());
        assertNull(s.code());
        assertFalse(r.saw("POST /v1/pair/request/r1/nonce"));
        assertFalse(r.saw("GET /v1/pair/request/r1"));
    }

    @Test
    public void approvalPinsTheSeenKey() throws Exception {
        V2Host h = new V2Host(host, APPROVED);
        MockWebServer tls = server(host, h);
        LinkClient hello = plain(server(null, new Routes().on("GET /v1/hello", HELLO_TLS)));
        FirstContact fc = PairingSession.firstContact(base, tvKey(), "127.0.0.1", tls.getPort());
        PairingSession s = session(hello, fc, false, null);
        assertEquals(List.of(State.REQUESTING, State.WAITING, State.APPROVED), runUntil(s, null));
        assertEquals(spki(host), s.hostSpki());
        assertEquals("tok-v2", s.token());
        assertEquals(h.code(), s.code());
        assertTrue(java.util.Arrays.equals(sha256(tv.cert.getEncoded()), h.certC));
    }

    @Test
    public void oldHostStaysOnV1() throws Exception {
        Routes r = new Routes().on("GET /v1/hello", HELLO_OLD)
                .on("POST /v1/pair/request", "{\"request_id\": \"r1\", \"code\": \"4821\", \"expires_in\": 300}")
                .on("GET /v1/pair/request/r1", APPROVED);
        LinkClient c = plain(server(null, r));
        AtomicInteger opens = new AtomicInteger();
        PairingSession s = session(c, fake(c, spki(host), PairCodes.hex(new byte[32]), opens), false, null);
        assertEquals(List.of(State.REQUESTING, State.WAITING, State.APPROVED), runUntil(s, null));
        assertEquals("4821", s.code());
        assertNull(s.hostSpki());
        assertEquals(0, opens.get());
        assertFalse(r.saw("POST /v1/pair/request/r1/nonce"));
    }

    /** An old Host's TLS port: hyper answers the ClientHello as a bad HTTP request and closes. */
    private static final class OldHostPort implements AutoCloseable {
        final ServerSocket socket = new ServerSocket(0, 4, InetAddress.getLoopbackAddress());
        final ByteArrayOutputStream got = new ByteArrayOutputStream();
        final Thread thread;

        OldHostPort() throws IOException {
            thread = new Thread(() -> {
                while (!socket.isClosed()) {
                    try (Socket sock = socket.accept()) {
                        sock.setSoTimeout(5000);
                        byte[] buf = new byte[4096];
                        int n = sock.getInputStream().read(buf);
                        synchronized (got) {
                            if (n > 0) got.write(buf, 0, n);
                        }
                        sock.getOutputStream().write(("HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\n"
                                + "connection: close\r\n\r\n").getBytes(StandardCharsets.US_ASCII));
                    } catch (IOException ignored) {
                    }
                }
            });
            thread.start();
        }

        int port() {
            return socket.getLocalPort();
        }

        byte[] bytes() {
            synchronized (got) {
                return got.toByteArray();
            }
        }

        @Override
        public void close() throws Exception {
            socket.close();
            thread.join(5000);
        }
    }

    private static Routes plainV1Host() {
        return new Routes().on("GET /v1/hello", HELLO_OLD)
                .on("POST /v1/pair/request", "{\"request_id\": \"r1\", \"code\": \"4821\", \"expires_in\": 300}")
                .on("GET /v1/pair/request/r1", "{\"status\": \"approved\", \"token\": \"tok-v1\"}");
    }

    @Test
    public void pinnedTvNeverAsksAPlainHostToApprove() throws Exception {
        MockWebServer v1 = server(null, plainV1Host());
        try (OldHostPort old = new OldHostPort()) {
            FirstContact fc = PairingSession.firstContact(base, tvKey(), "127.0.0.1", old.port());
            // One failed handshake may be a blip: "update the PC" only from the third in a row.
            for (int i = 1; i <= LinkTls.TLS_FAILURES_BEFORE_UPDATE; i++) {
                PairingSession s = session(plain(v1), fc, true, null);
                assertEquals(List.of(State.REQUESTING, State.FAILED), runUntil(s, null));
                assertEquals("attempt " + i, i < LinkTls.TLS_FAILURES_BEFORE_UPDATE
                        ? Failure.UNREACHABLE : Failure.ENCRYPTED_ONLY, s.failure());
            }
            assertEquals(0, v1.getRequestCount());
            assertEquals(0x16, old.bytes()[0]);
        }
    }

    @Test
    public void pairAgainKeepsThePinUntilAV2PairingSucceeds() throws Exception {
        LinkStore store = new LinkStore(new LinkStoreTest.MemPrefs());
        store.savePairing("host-1", "PC", "192.0.2.9", 47970, "old", Collections.singleton(spki(impostor)));
        // HomeActivity's "Pair again" button.
        if (store.pairAgainForgetsFirst()) store.forget();
        assertTrue("Pair again must not drop the pin", store.isPinned());

        // A rogue that strips tls offers v1: refused before any request reaches it.
        MockWebServer rogue = server(null, plainV1Host());
        try (OldHostPort old = new OldHostPort()) {
            for (int i = 1; i <= LinkTls.TLS_FAILURES_BEFORE_UPDATE; i++) {
                PairingSession s = session(plain(rogue), PairingSession.firstContact(base, tvKey(), "127.0.0.1",
                        old.port()), store.isPinned(), null);
                runUntil(s, null);
                assertEquals(i < LinkTls.TLS_FAILURES_BEFORE_UPDATE ? Failure.UNREACHABLE : Failure.ENCRYPTED_ONLY,
                        s.failure());
            }
        }
        assertEquals(0, rogue.getRequestCount());
        assertEquals(Collections.singleton(spki(impostor)), store.hostSpki());
        assertEquals("old", store.token());

        // A v2 pairing that the PC denies changes nothing either.
        MockWebServer denying = server(host, new V2Host(host, "{\"status\": \"denied\"}"));
        PairingSession d = session(plain(rogue), PairingSession.firstContact(base, tvKey(), "127.0.0.1",
                denying.getPort()), store.isPinned(), null);
        assertEquals(State.DENIED, last(runUntil(d, null)));
        assertEquals(Collections.singleton(spki(impostor)), store.hostSpki());
        assertEquals("old", store.token());

        // Only an approved v2 pairing replaces the pin, with the key it saw.
        MockWebServer real = server(host, new V2Host(host, APPROVED));
        PairingSession ok = session(plain(rogue), PairingSession.firstContact(base, tvKey(), "127.0.0.1",
                real.getPort()), store.isPinned(), null);
        assertEquals(State.APPROVED, last(runUntil(ok, null)));
        store.savePairing("host-1", "PC", "127.0.0.1", real.getPort(), ok.token(), Collections.singleton(ok.hostSpki()));
        assertEquals(Collections.singleton(spki(host)), store.hostSpki());
        assertEquals("tok-v2", store.token());
        assertEquals(0, rogue.getRequestCount());
    }

    @Test
    public void eachAttemptGetsAFreshKeyRecord() throws Exception {
        MockWebServer first = server(impostor, new V2Host(impostor, "{\"status\": \"denied\"}"));
        MockWebServer second = server(host, new V2Host(host, APPROVED));
        LinkClient hello = plain(server(null, new Routes().on("GET /v1/hello", HELLO_TLS)));
        AtomicInteger port = new AtomicInteger(first.getPort());
        List<AtomicReference<String>> refs = new CopyOnWriteArrayList<>();
        List<String> atOpen = new CopyOnWriteArrayList<>();
        FirstContact fc = new FirstContact() {
            @Override
            public LinkClient open(AtomicReference<String> seenSpki) {
                refs.add(seenSpki);
                atOpen.add(String.valueOf(seenSpki.get()));
                return PairingSession.firstContact(base, tvKey(), "127.0.0.1", port.get()).open(seenSpki);
            }

            @Override
            public byte[] clientCertSha256() {
                return PairingSession.firstContact(base, tvKey(), "127.0.0.1", port.get()).clientCertSha256();
            }
        };
        PairingSession a = session(hello, fc, false, null);
        assertEquals(State.DENIED, last(runUntil(a, null)));
        assertEquals(spki(impostor), a.hostSpki());
        // Try again, now reaching another key: a record kept from the first attempt would refuse it.
        port.set(second.getPort());
        PairingSession b = session(hello, fc, false, null);
        assertEquals(State.APPROVED, last(runUntil(b, null)));
        assertEquals(spki(host), b.hostSpki());
        assertEquals(2, refs.size());
        assertNotSame(refs.get(0), refs.get(1));
        assertEquals(List.of("null", "null"), atOpen);
    }

    private static MockResponse error(int status, String code) {
        return new MockResponse().setResponseCode(status).setHeader("Content-Type", "application/json")
                .setBody("{\"error\": \"" + code + "\", \"message\": \"m\"}");
    }

    /** The vector's request and nonce, with one route replaced by a server error. */
    private Routes vectorRoutes(JSONObject v, String route, MockResponse answer) throws Exception {
        Routes r = new Routes().on("GET /v1/hello", HELLO_TLS)
                .on("POST /v1/pair/request", "{\"request_id\": \"r1\", \"pair\": 2, \"expires_in\": 300, \"commit\": \""
                        + v.getString("commit") + "\"}")
                .on("POST /v1/pair/request/r1/nonce", "{\"nh\": \"" + v.getString("nh") + "\"}")
                .on("GET /v1/pair/request/r1", "{\"status\": \"pending\"}");
        r.table.put(route, () -> answer);
        return r;
    }

    private PairingSession vectorSession(Routes r, boolean pinned) throws Exception {
        JSONObject v = pairVector(0);
        LinkClient c = plain(server(null, r));
        return session(c, fake(c, v.getString("s"), v.getString("cert_c"), new AtomicInteger()), pinned,
                () -> PairCodes.fromHex(ntOf(v)));
    }

    @Test
    public void aServerPinMismatchCodeIsAnHttpRefusal() throws Exception {
        Routes r = vectorRoutes(pairVector(0), "POST /v1/pair/request", error(403, LinkTls.PIN_MISMATCH));
        PairingSession s = vectorSession(r, false);
        assertEquals(List.of(State.REQUESTING, State.FAILED), runUntil(s, null));
        assertEquals(Failure.REFUSED, s.failure());
    }

    @Test
    public void aServerTlsUnavailableCodeIsAnHttpRefusal() throws Exception {
        Routes r = vectorRoutes(pairVector(0), "POST /v1/pair/request/r1/nonce", error(403, LinkTls.TLS_UNAVAILABLE));
        PairingSession s = vectorSession(r, true);
        assertEquals(List.of(State.REQUESTING, State.FAILED), runUntil(s, null));
        assertEquals(Failure.REFUSED, s.failure());
    }

    @Test
    public void aServerPinMismatchWhilePollingIsRetried() throws Exception {
        Routes r = vectorRoutes(pairVector(0), "GET /v1/pair/request/r1", error(403, LinkTls.PIN_MISMATCH));
        PairingSession s = vectorSession(r, false);
        assertEquals(State.FAILED, last(runUntil(s, null)));
        assertEquals(Failure.PC_ERROR, s.failure());
        int polls = 0;
        for (String route : r.seen) if (route.equals("GET /v1/pair/request/r1")) polls++;
        assertEquals(PairingSession.MAX_CONSECUTIVE_POLL_ERRORS, polls);
    }

    private static String ticket(String requestId, String pair, String expiresIn) {
        return "{\"request_id\": " + requestId + ", \"pair\": " + pair + ", \"expires_in\": " + expiresIn
                + ", \"commit\": \"" + LinkJsonTest.hex64() + "\"}";
    }

    @Test
    public void v2TicketTakesTheHostsRequestId() throws Exception {
        String id = "\"0123456789abcdef0123456789abcdef\"";
        assertEquals("0123456789abcdef0123456789abcdef", LinkJson.pairTicketV2(ticket(id, "2", "300")).requestId);
        assertEquals(300, LinkJson.pairTicketV2("{\"request_id\": " + id + ", \"pair\": 2, \"commit\": \""
                + LinkJsonTest.hex64() + "\"}").expiresInSec);
    }

    @Test
    public void v2TicketRefusesLooseTypes() {
        String id = "\"r1\"";
        String[] bad = {
            ticket(id, "\"2\"", "300"), ticket(id, "2.0", "300"), ticket(id, "2.9", "300"), ticket(id, "true", "300"),
            ticket(id, "2", "\"300\""), ticket(id, "2", "300.5"), ticket(id, "2", "null"),
            ticket("7", "2", "300"), ticket("\"\"", "2", "300"), ticket("\"..\"", "2", "300"),
            ticket("\"a/b\"", "2", "300"), ticket("\"" + "a".repeat(65) + "\"", "2", "300"),
        };
        for (String body : bad) {
            try {
                LinkJson.pairTicketV2(body);
                fail("accepted " + body);
            } catch (LinkException e) {
                assertEquals(body, "bad_response", e.code);
            }
        }
    }

    @Test
    public void encryptedOnlyTextAsksForAnUpdate() throws Exception {
        String xml = null;
        for (String p : new String[]{"src/main", "app/src/main", "tv/app/src/main"}) {
            java.io.File f = new java.io.File(p, "res/values/pyro_strings.xml");
            if (f.isFile()) xml = new String(java.nio.file.Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
        }
        assertTrue("pyro_strings.xml not found", xml != null);
        assertFalse(xml.contains("\"pyro_pair_encrypted_only\""));
        java.util.regex.Matcher m = java.util.regex.Pattern
                .compile("<string name=\"pyro_pair_error_encrypted_only\">([^<]*)</string>").matcher(xml);
        assertTrue(m.find());
        assertTrue(m.group(1).contains("Update Pyrovision on the PC"));
        assertFalse(m.group(1).toLowerCase(java.util.Locale.ROOT).contains("forget"));
    }
}

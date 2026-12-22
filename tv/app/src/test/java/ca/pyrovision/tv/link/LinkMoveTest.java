package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.junit.After;
import org.junit.Before;
import org.junit.BeforeClass;
import org.junit.Test;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Deque;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ConcurrentLinkedDeque;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.atomic.AtomicLong;

import javax.net.ssl.X509KeyManager;

import okhttp3.OkHttpClient;
import okhttp3.mockwebserver.Dispatcher;
import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;
import okhttp3.mockwebserver.RecordedRequest;

/** Design §6 on the TV: when the move runs, its commit, and the way back to the old token. */
public class LinkMoveTest {
    private static final String OLD = "old-token-123";
    private static final String NEW = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";
    private static final String NEXT = "6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b";
    private static TestTls.Identity hostId;
    private static TestTls.Identity tvId;

    private final List<MockWebServer> servers = new ArrayList<>();
    private final OkHttpClient http = LinkClient.defaultHttpClient();
    private final AtomicLong now = new AtomicLong(1_000_000);
    private Host host;
    private MockWebServer tls;
    private MockWebServer plain;
    private final List<RecordedRequest> plainGot = new CopyOnWriteArrayList<>();
    private LinkStore store;
    private Tv tv;

    @BeforeClass
    public static void identities() throws Exception {
        hostId = TestTls.identity("Pyrovision Host");
        tvId = TestTls.identity("NVIDIA GameStream Client");
    }

    @Before
    public void setUp() throws Exception {
        host = new Host();
        tls = new MockWebServer();
        tls.useHttps(TestTls.serverSocketFactory(hostId), false);
        tls.requestClientAuth();
        tls.setDispatcher(host);
        tls.start();
        servers.add(tls);
        plain = new MockWebServer();
        plain.setDispatcher(new Dispatcher() {
            @Override
            public MockResponse dispatch(RecordedRequest r) {
                plainGot.add(r);
                if ("/v1/hello".equals(r.getPath())) {
                    return json(200, "{\"api\": 1, \"id\": \"host-1\", \"name\": \"PC\", \"version\": \"0.9.0\","
                            + " \"minor\": 16, \"tls\": 1}");
                }
                return json(403, "{\"error\": \"tls_required\", \"message\": \"use the encrypted link\"}");
            }
        });
        plain.start();
        servers.add(plain);
        // The store holds the Host's real port (plain and TLS share it); here TLS has its own server.
        store = new LinkStore(new LinkStoreTest.MemPrefs());
        store.savePairing("host-1", "PC", "127.0.0.1", tls.getPort(), OLD);
        tv = new Tv(Runnable::run);
    }

    @After
    public void tearDown() throws Exception {
        for (MockWebServer s : servers) s.shutdown();
    }

    private static MockResponse json(int code, String body) {
        return new MockResponse().setResponseCode(code).setHeader("Content-Type", "application/json").setBody(body);
    }

    private static String spki(TestTls.Identity id) {
        return LinkTls.spkiSha256Hex(id.cert);
    }

    private static X509KeyManager tvKey() {
        return LinkTls.clientKey(tvId.cert, tvId.keys.getPrivate());
    }

    /** The Host's TLS side: upgrade hands out the queued tokens; status takes only the live ones. */
    private static final class Host extends Dispatcher {
        final List<RecordedRequest> got = new CopyOnWriteArrayList<>();
        final Deque<String> issue = new ConcurrentLinkedDeque<>(Collections.singletonList(NEW));
        final Set<String> live = ConcurrentHashMap.newKeySet();
        volatile String upgradeFrom = OLD;
        volatile int upgradeStatus = 200;

        @Override
        public MockResponse dispatch(RecordedRequest r) {
            got.add(r);
            String key = r.getMethod() + " " + r.getPath();
            String auth = r.getHeader("Authorization");
            if (key.equals("POST /v1/link/upgrade")) {
                if (upgradeStatus != 200) return json(upgradeStatus, "{\"error\": \"busy\", \"message\": \"later\"}");
                if (!("Bearer " + upgradeFrom).equals(auth)) return json(401, "{\"error\": \"unauthorized\", \"message\": \"no\"}");
                String t = issue.size() > 1 ? issue.poll() : issue.peek();
                return json(200, "{\"token\": \"" + t + "\"}");
            }
            if (key.equals("GET /v1/status")) {
                if (auth == null || !live.contains(auth.substring("Bearer ".length()))) {
                    return json(401, "{\"error\": \"unauthorized\", \"message\": \"no\"}");
                }
                return json(200, "{\"health\": \"ok\", \"engine\": {\"state\": \"running\"}, \"streaming\": false}");
            }
            return json(404, "{\"error\": \"not_found\", \"message\": \"no route\"}");
        }

        long count(String key) {
            return got.stream().filter(r -> key.equals(r.getMethod() + " " + r.getPath())).count();
        }
    }

    /** LinkManager's side of the seam, as it wires it. */
    private final class Tv implements LinkMove.Host {
        final LinkMove move;
        LinkClient current;
        LinkMigration.EngineChannel engine = () -> Collections.singletonList(spki(hostId));
        int moved;
        int judged;
        int waited;

        Tv(java.util.concurrent.Executor background) {
            current = new LinkClient(http, LinkClient.baseUrlFor("127.0.0.1", plain.getPort()), store.token());
            move = new LinkMove(store, this, tvKey(), background, Runnable::run, now::get);
        }

        @Override
        public LinkClient client() {
            return current;
        }

        @Override
        public LinkMigration newMigration() {
            return new LinkMigration(http, store.deviceId(),
                    LinkClient.baseUrlFor(store.hostAddress(), store.hostPort(), true));
        }

        @Override
        public LinkMigration.EngineChannel engineChannel() {
            return engine;
        }

        @Override
        public void moved() {
            moved++;
            current = LinkTls.clientFor(http, store, tvKey());
        }

        @Override
        public void unauthorized(LinkClient c) {
            if (!move.recover(c, () -> judged++, () -> waited++)) judged++;
        }
    }

    private void assertNoTokenOnPlain() {
        for (RecordedRequest r : plainGot) assertNull(r.getPath(), r.getHeader("Authorization"));
    }

    @Test
    public void theMoveConfirmsTheNewTokenAtOnce() {
        host.live.add(NEW);
        LinkClient oldClient = tv.current;
        tv.move.migrate(false);
        assertTrue(store.isPinned());
        assertEquals(NEW, store.token());
        assertEquals(1, tv.moved);
        assertTrue(tv.current.isPinned());
        assertEquals("one authenticated call right after the move, with no screen open", 1, host.count("GET /v1/status"));
        assertNull("first use done, so the old token goes", store.previousToken());
        assertEquals(0, tv.judged + tv.waited);

        try {
            oldClient.status();
            fail("the plain client is retired");
        } catch (Exception e) {
            assertTrue(e instanceof LinkException && LinkTls.isLinkTlsFailure((LinkException) e));
        }
        assertNoTokenOnPlain();
    }

    @Test
    public void aLapsedNewTokenFallsBackToTheOldOne() throws Exception {
        // The new token never worked (it lapsed, or the Host restarted): the old one upgrades again.
        host.issue.clear();
        host.issue.add(NEW);
        host.issue.add(NEXT);
        host.live.add(NEXT);
        tv.move.migrate(false);
        assertEquals(NEXT, store.token());
        assertTrue(store.isPinned());
        assertEquals(2, host.count("POST /v1/link/upgrade"));
        assertEquals("the second upgrade uses the old token", "Bearer " + OLD,
                host.got.stream().filter(r -> "/v1/link/upgrade".equals(r.getPath())).skip(1).findFirst()
                        .get().getHeader("Authorization"));
        assertNull("NEXT worked, so the old token goes", store.previousToken());
        assertEquals("no forget, no wait", 0, tv.judged + tv.waited);
        assertNoTokenOnPlain();
    }

    @Test
    public void aMoveLostBeforeFirstUseRecoversOnTheNext401() {
        // Home closed during the move or the TV was killed: the next start finds a pinned store, NEW dead.
        assertTrue(store.pinWithToken(OLD, NEW, Collections.singleton(spki(hostId))));
        tv.current = LinkTls.clientFor(http, store, tvKey());
        host.issue.clear();
        host.issue.add(NEXT);
        host.live.add(NEXT);
        tv.unauthorized(tv.current);
        assertEquals(NEXT, store.token());
        assertNull(store.previousToken());
        assertEquals(0, tv.judged + tv.waited);
    }

    @Test
    public void bothTokensDeadTakesTheUsualPath() {
        assertTrue(store.pinWithToken(OLD, NEW, Collections.singleton(spki(hostId))));
        tv.current = LinkTls.clientFor(http, store, tvKey());
        host.upgradeFrom = "nobody";
        tv.unauthorized(tv.current);
        assertEquals("the usual 401 check decides", 1, tv.judged);
        assertNull("no loop: the old token is gone", store.previousToken());
        assertFalse(tv.move.recover(tv.current, () -> fail(), () -> fail()));
        assertEquals(NEW, store.token());
    }

    @Test
    public void aNetworkFailureKeepsBothTokens() throws Exception {
        assertTrue(store.pinWithToken(OLD, NEW, Collections.singleton(spki(hostId))));
        tv.current = LinkTls.clientFor(http, store, tvKey());
        host.upgradeStatus = 503;
        for (int i = 1; i <= LinkMove.MAX_RECOVERIES + 1; i++) {
            tv.unauthorized(tv.current);
            assertEquals(i, tv.waited);
            assertEquals("each look again tries the old token again", i, host.count("POST /v1/link/upgrade"));
            now.addAndGet(LinkMove.WAIT_MS);
        }
        assertEquals(0, tv.judged);
        assertEquals(NEW, store.token());
        assertEquals(OLD, store.previousToken());
        host.upgradeStatus = 200;
        host.issue.clear();
        host.issue.add(NEXT);
        host.live.add(NEXT);
        tv.unauthorized(tv.current);
        assertEquals("failed answers don't use up the tries", NEXT, store.token());
        assertNull(store.previousToken());
    }

    @Test
    public void aHostThatCantAnswerIsAskedOncePerWait() throws Exception {
        assertTrue(store.pinWithToken(OLD, NEW, Collections.singleton(spki(hostId))));
        tv.current = LinkTls.clientFor(http, store, tvKey());
        servers.remove(tls);
        tls.shutdown();
        for (int i = 0; i < 4; i++) tv.unauthorized(tv.current);
        assertEquals("status, events and actions all get the 401: one wait", 1, tv.waited);
        assertEquals(0, tv.judged);
        assertEquals(OLD, store.previousToken());
        now.addAndGet(LinkMove.WAIT_MS);
        tv.unauthorized(tv.current);
        assertEquals(2, tv.waited);
    }

    @Test
    public void recoveriesAreCapped() {
        // A Host that upgrades the old token but takes none of the new ones: no tight loop.
        host.issue.clear();
        host.issue.add(NEW);
        tv.move.migrate(false);
        assertTrue(store.isPinned());
        assertEquals(1 + LinkMove.MAX_RECOVERIES, host.count("POST /v1/link/upgrade"));
        assertEquals(1, tv.waited);
        assertEquals(0, tv.judged);
        assertEquals(OLD, store.previousToken());
        tv.unauthorized(tv.current);
        assertEquals("no more upgrades in this window", 1 + LinkMove.MAX_RECOVERIES, host.count("POST /v1/link/upgrade"));
        now.addAndGet(LinkMove.EVERY_MS);
        host.live.add(NEW);
        tv.unauthorized(tv.current);
        assertEquals("the tries reopen", 2 + LinkMove.MAX_RECOVERIES, host.count("POST /v1/link/upgrade"));
        assertNull(store.previousToken());
        assertEquals(0, tv.judged);
    }

    @Test
    public void aCrashInTheRunDoesNotWedgeTheMove() {
        host.live.add(NEW);
        tv.engine = () -> {
            throw new IllegalStateException("bad entry");
        };
        tv.move.migrate(false);
        assertFalse(store.isPinned());
        tv.engine = () -> Collections.singletonList(spki(hostId));
        now.addAndGet(LinkMove.EVERY_MS);
        tv.move.migrate(false);
        assertTrue("the next try runs", store.isPinned());
    }

    @Test
    public void oneMoveAtATimeAndOncePerWindow() {
        Deque<Runnable> queued = new ArrayDeque<>();
        tv = new Tv(queued::add);
        host.upgradeStatus = 503;
        tv.move.migrate(false);
        tv.move.migrate(false);
        assertEquals("one in flight", 1, queued.size());
        queued.poll().run();
        assertFalse(store.isPinned());
        now.addAndGet(LinkMove.EVERY_MS - 1);
        tv.move.migrate(false);
        assertEquals("throttled", 0, queued.size());
        now.addAndGet(1);
        tv.move.migrate(false);
        assertEquals(1, queued.size());
    }

    @Test
    public void tlsRequiredTriesOnceEarly() {
        // The Host already moved this TV (a lost upgrade answer): a 403 tls_required skips the wait once.
        host.upgradeStatus = 503;
        tv.move.migrate(false);
        assertEquals(1, host.count("POST /v1/link/upgrade"));
        now.addAndGet(60_000);
        tv.move.migrate(false);
        assertEquals(1, host.count("POST /v1/link/upgrade"));
        tv.move.migrate(true);
        assertEquals(2, host.count("POST /v1/link/upgrade"));
        now.addAndGet(60_000);
        tv.move.migrate(true);
        assertEquals("one early try per window", 2, host.count("POST /v1/link/upgrade"));
        host.upgradeStatus = 200;
        host.live.add(NEW);
        now.addAndGet(LinkMove.EVERY_MS);
        tv.move.migrate(true);
        assertTrue(store.isPinned());
        assertEquals(0, tv.judged);
    }
}

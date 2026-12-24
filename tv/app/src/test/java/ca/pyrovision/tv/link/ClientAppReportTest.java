package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.json.JSONObject;
import org.junit.After;
import org.junit.Before;
import org.junit.Test;

import java.util.ArrayDeque;
import java.util.Queue;
import java.util.concurrent.Executor;
import java.util.concurrent.atomic.AtomicInteger;

import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;
import okhttp3.mockwebserver.RecordedRequest;

public class ClientAppReportTest {
    private static final String TOKEN = LinkJsonTest.hex64();
    private MockWebServer server;
    private LinkClient client;

    @Before
    public void setUp() throws Exception {
        server = new MockWebServer();
        server.start();
        client = new LinkClient(LinkClient.defaultHttpClient(), server.url("/").toString(), TOKEN);
    }

    @After
    public void tearDown() throws Exception {
        server.shutdown();
    }

    private static MockResponse json(int code, String body) {
        return new MockResponse().setResponseCode(code)
                .setHeader("Content-Type", "application/json").setBody(body);
    }

    private static final Executor DIRECT = Runnable::run;

    @Test
    public void sendsTheVersionWithTheToken() throws Exception {
        server.enqueue(json(200, "{}"));
        ClientAppReport r = new ClientAppReport(4, "0.1.0", () -> null, DIRECT);
        assertTrue(r.onLinkUp(client, null, null));
        RecordedRequest req = server.takeRequest();
        assertEquals("POST", req.getMethod());
        assertEquals("/v1/client/app", req.getPath());
        assertEquals("Bearer " + TOKEN, req.getHeader("Authorization"));
        assertTrue(req.getHeader("Content-Type").startsWith("application/json"));
        JSONObject body = new JSONObject(req.getBody().readUtf8());
        assertEquals(4, body.getInt("versionCode"));
        assertEquals("0.1.0", body.getString("versionName"));
        assertEquals(2, body.length());
    }

    @Test
    public void oncePerLinkUp() {
        for (int i = 0; i < 3; i++) server.enqueue(json(200, "{}"));
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, DIRECT);
        for (int i = 0; i < 3; i++) {
            assertTrue(r.onLinkUp(client, null, null));
            assertEquals("one request for link-up " + (i + 1), i + 1, server.getRequestCount());
        }
        assertFalse(r.unsupported());
    }

    @Test
    public void aLinkUpWhileOneIsOnItsWaySendsNothing() {
        Queue<Runnable> queued = new ArrayDeque<>();
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, queued::add);
        assertTrue(r.onLinkUp(client, null, null));
        assertFalse(r.onLinkUp(client, null, null));
        assertFalse(r.onLinkUp(client, null, null));
        assertEquals(1, queued.size());
        server.enqueue(json(200, "{}"));
        queued.poll().run();
        assertEquals(1, server.getRequestCount());
        assertTrue(r.onLinkUp(client, null, null));
        assertEquals(1, queued.size());
    }

    @Test
    public void stopsAfter404UntilANewPairing() {
        server.enqueue(json(404, "{\"error\": {\"code\": \"not_found\", \"message\": \"Not found\"}}"));
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, DIRECT);
        assertTrue(r.onLinkUp(client, null, null));
        assertTrue(r.unsupported());
        for (int i = 0; i < 5; i++) assertFalse(r.onLinkUp(client, null, null));
        assertEquals("nothing sent after the 404", 1, server.getRequestCount());

        r.reset();
        server.enqueue(json(200, "{}"));
        assertTrue(r.onLinkUp(client, null, null));
        assertEquals(2, server.getRequestCount());
        assertFalse(r.unsupported());
    }

    @Test
    public void otherFailuresAreNotRetriedButTheNextLinkUpSends() {
        server.enqueue(json(500, "{\"error\": {\"code\": \"internal\", \"message\": \"Busy\"}}"));
        server.enqueue(json(400, "{\"error\": {\"code\": \"bad_request\", \"message\": \"versionCode\"}}"));
        server.enqueue(json(200, "{}"));
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, DIRECT);
        assertTrue(r.onLinkUp(client, null, null));
        assertEquals("no retry", 1, server.getRequestCount());
        assertFalse(r.unsupported());
        assertTrue(r.onLinkUp(client, null, null));
        assertTrue(r.onLinkUp(client, null, null));
        assertEquals(3, server.getRequestCount());
        assertFalse(r.unsupported());
    }

    @Test
    public void aLate404FromTheOldPairingDoesNotStopTheNewOne() throws Exception {
        Queue<Runnable> queued = new ArrayDeque<>();
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, queued::add);
        assertTrue(r.onLinkUp(client, null, null));
        server.enqueue(json(404, "{\"error\": {\"code\": \"not_found\", \"message\": \"Not found\"}}")
                .setHeadersDelay(300, java.util.concurrent.TimeUnit.MILLISECONDS));
        Runnable old = queued.poll();
        Thread worker = new Thread(old);
        worker.start();
        server.takeRequest();
        r.reset();
        LinkClient paired = client.withToken(LinkJsonTest.hex64().replace('a', 'b'));
        assertTrue("queued behind the old report", r.onLinkUp(paired, null, null));
        assertTrue(queued.isEmpty());
        worker.join(5000);
        assertFalse(worker.isAlive());
        assertFalse("the old Host's 404", r.unsupported());
        assertEquals("the new client's report went out next", 1, queued.size());
        server.enqueue(json(200, "{}"));
        queued.poll().run();
        assertEquals(2, server.getRequestCount());
        assertEquals("Bearer " + paired.token(), server.takeRequest().getHeader("Authorization"));
        assertFalse(r.unsupported());
        assertTrue(queued.isEmpty());
    }

    @Test
    public void aResetWhileAReportIsQueuedDropsItAndTheNewHostStillGetsOne() throws Exception {
        Queue<Runnable> queued = new ArrayDeque<>();
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, queued::add);
        assertTrue(r.onLinkUp(client, null, null));
        server.enqueue(json(404, "{\"error\": {\"code\": \"not_found\", \"message\": \"Not found\"}}")
                .setHeadersDelay(300, java.util.concurrent.TimeUnit.MILLISECONDS));
        Thread a = onTheWire(queued);
        LinkClient moved = client.withToken("1" + TOKEN.substring(1));
        assertTrue(r.onLinkUp(moved, null, null));
        r.reset();
        a.join(5000);
        assertFalse(a.isAlive());
        assertFalse(r.unsupported());
        assertTrue("B went with the reset: nothing more is sent", queued.isEmpty());
        assertEquals(1, server.getRequestCount());

        LinkClient paired = client.withToken("2" + TOKEN.substring(1));
        assertTrue(r.onLinkUp(paired, null, null));
        server.enqueue(json(200, "{}"));
        queued.poll().run();
        assertTrue(queued.isEmpty());
        assertEquals("A and C, never B", 2, server.getRequestCount());
        assertEquals("Bearer " + paired.token(), server.takeRequest().getHeader("Authorization"));
        assertFalse(r.unsupported());
    }

    @Test
    public void aReportHandedToTheExecutorBeforeAResetIsNotSent() throws Exception {
        Queue<Runnable> queued = new ArrayDeque<>();
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, queued::add);
        assertTrue(r.onLinkUp(client, null, null));
        LinkClient moved = client.withToken("1" + TOKEN.substring(1));
        AtomicInteger sent = new AtomicInteger();
        assertTrue(r.onLinkUp(moved, sent::incrementAndGet, null));
        server.enqueue(json(200, "{}"));
        queued.poll().run();
        assertEquals(1, queued.size());
        r.reset();
        server.enqueue(json(200, "{}"));
        queued.poll().run();
        assertEquals("only A's request", 1, server.getRequestCount());
        assertEquals("Bearer " + TOKEN, server.takeRequest().getHeader("Authorization"));
        assertEquals(0, sent.get());
        assertTrue(r.onLinkUp(client, null, null));
        assertEquals(1, queued.size());
    }

    @Test
    public void forgettingTheHostDropsTheQueuedReport() throws Exception {
        Queue<Runnable> queued = new ArrayDeque<>();
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, queued::add);
        assertTrue(r.onLinkUp(client, null, null));
        server.enqueue(json(200, "{}").setHeadersDelay(300, java.util.concurrent.TimeUnit.MILLISECONDS));
        Thread a = onTheWire(queued);
        LinkClient moved = client.withToken("1" + TOKEN.substring(1));
        assertTrue(r.onLinkUp(moved, null, null));
        r.reset();
        a.join(5000);
        assertFalse(a.isAlive());
        assertTrue("nothing for the forgotten Host", queued.isEmpty());
        assertEquals(1, server.getRequestCount());
    }

    @Test
    public void aReportNotYetRunAtAResetIsNotSent() {
        Queue<Runnable> queued = new ArrayDeque<>();
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, queued::add);
        assertTrue(r.onLinkUp(client, null, null));
        r.reset();
        queued.poll().run();
        assertEquals(0, server.getRequestCount());
        assertTrue(r.onLinkUp(client, null, null));
    }

    private Thread onTheWire(Queue<Runnable> queued) throws InterruptedException {
        Thread t = new Thread(queued.poll());
        t.start();
        server.takeRequest(5, java.util.concurrent.TimeUnit.SECONDS);
        return t;
    }

    @Test
    public void aLinkUpForANewClientWhileTheOldOneIsOnItsWayIsSentAfter() {
        Queue<Runnable> queued = new ArrayDeque<>();
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, queued::add);
        assertTrue(r.onLinkUp(client, null, null));
        LinkClient moved = new LinkClient(LinkClient.defaultHttpClient(), server.url("/").toString(), TOKEN);
        AtomicInteger sent = new AtomicInteger();
        assertTrue(r.onLinkUp(moved, sent::incrementAndGet, null));
        assertEquals("not at once", 1, queued.size());
        server.enqueue(json(500, "{\"error\": {\"code\": \"internal\", \"message\": \"Busy\"}}"));
        server.enqueue(json(200, "{}"));
        queued.poll().run();
        assertEquals(1, queued.size());
        queued.poll().run();
        assertEquals(2, server.getRequestCount());
        assertEquals(1, sent.get());
        assertTrue(r.onLinkUp(client, null, null));
        assertTrue(r.onLinkUp(moved, null, null));
        server.enqueue(json(404, "{\"error\": {\"code\": \"not_found\", \"message\": \"Not found\"}}"));
        queued.poll().run();
        assertTrue(r.unsupported());
        assertTrue(queued.isEmpty());
        assertEquals(3, server.getRequestCount());
    }

    @Test
    public void onSentOnlyWhenTheHostTookIt() {
        server.enqueue(json(200, "{}"));
        server.enqueue(json(500, "{\"error\": {\"code\": \"internal\", \"message\": \"Busy\"}}"));
        server.enqueue(json(404, "{\"error\": {\"code\": \"not_found\", \"message\": \"Not found\"}}"));
        AtomicInteger sent = new AtomicInteger();
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, DIRECT);
        for (int i = 0; i < 3; i++) r.onLinkUp(client, sent::incrementAndGet, null);
        assertEquals(1, sent.get());
        assertTrue(r.unsupported());
    }

    @Test
    public void unauthorizedTellsTheCaller() {
        server.enqueue(json(401, "{\"error\": {\"code\": \"unauthorized\", \"message\": \"Not paired\"}}"));
        AtomicInteger unpaired = new AtomicInteger();
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, DIRECT);
        r.onLinkUp(client, null, unpaired::incrementAndGet);
        assertEquals(1, unpaired.get());
        assertFalse(r.unsupported());
    }

    @Test
    public void anUnreachableHostNeitherThrowsNorBlocksTheNextLinkUp() throws Exception {
        MockWebServer gone = new MockWebServer();
        gone.start();
        String url = gone.url("/").toString();
        gone.shutdown();
        LinkClient dead = new LinkClient(LinkClient.defaultHttpClient(), url, TOKEN);
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, DIRECT);
        assertTrue(r.onLinkUp(dead, null, null));
        assertFalse(r.unsupported());
        assertTrue("not stuck in flight", r.onLinkUp(dead, null, null));
    }

    @Test
    public void noClientNoReport() {
        ClientAppReport r = new ClientAppReport(2, "0.1.1", () -> null, DIRECT);
        assertFalse(r.onLinkUp(null, null, null));
    }

    @Test
    public void bodyLeavesOutAnEmptyNameAndCutsALongOne() throws Exception {
        assertEquals("{\"versionCode\":7}", LinkJson.clientAppBody(7, null, null));
        assertEquals("{\"versionCode\":7}", LinkJson.clientAppBody(7, " ", null));
        StringBuilder longName = new StringBuilder();
        for (int i = 0; i < 100; i++) longName.append('9');
        JSONObject o = new JSONObject(LinkJson.clientAppBody(7, longName + "\n", null));
        assertEquals(64, o.getString("versionName").length());
        assertEquals("0.1.2", new JSONObject(LinkJson.clientAppBody(7, "0.1\u0085.\u009B2\u007F", null)).getString("versionName"));
        StringBuilder rockets = new StringBuilder();
        for (int i = 0; i < 70; i++) rockets.append("🚀");
        String cut = new JSONObject(LinkJson.clientAppBody(7, rockets.toString(), null)).getString("versionName");
        assertEquals(64, cut.codePointCount(0, cut.length()));
    }

    @Test
    public void theKindIsReadForEachReport() throws Exception {
        String[] kind = {"phone"};
        ClientAppReport r = new ClientAppReport(7, "0.3.0", () -> kind[0], DIRECT);
        for (String k : new String[] {"phone", "tablet", null}) {
            kind[0] = k;
            server.enqueue(json(200, "{}"));
            assertTrue(r.onLinkUp(client, null, null));
            JSONObject body = new JSONObject(server.takeRequest().getBody().readUtf8());
            assertEquals(k, body.opt("kind"));
            assertEquals(7, body.getInt("versionCode"));
        }
    }
}

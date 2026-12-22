package ca.pyrovision.tv.link;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.json.JSONObject;
import org.junit.After;
import org.junit.Before;
import org.junit.Test;

import java.util.concurrent.BlockingQueue;
import java.util.concurrent.Executors;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;

import ca.pyrovision.tv.link.LinkModels.Event;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import okhttp3.Response;
import okhttp3.WebSocket;
import okhttp3.WebSocketListener;
import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;
import okhttp3.mockwebserver.RecordedRequest;
import okio.Buffer;

public class LinkClientTest {
    private MockWebServer server;
    private LinkClient client;
    private ScheduledExecutorService scheduler;
    private static final String TOKEN = LinkJsonTest.hex64();

    @Before
    public void setUp() throws Exception {
        server = new MockWebServer();
        server.start();
        client = new LinkClient(LinkClient.defaultHttpClient(), server.url("/").toString(), TOKEN);
        scheduler = Executors.newSingleThreadScheduledExecutor();
    }

    @After
    public void tearDown() throws Exception {
        scheduler.shutdownNow();
        server.shutdown();
    }

    private static MockResponse json(int code, String body) {
        return new MockResponse().setResponseCode(code)
                .setHeader("Content-Type", "application/json").setBody(body);
    }

    @Test
    public void helloNeedsNoAuth() throws Exception {
        server.enqueue(json(200, "{\"api\": 1, \"id\": \"abc\", \"name\": \"gaming-pc\", \"version\": \"0.1.0\"}"));
        LinkClient anon = new LinkClient(LinkClient.defaultHttpClient(), server.url("/").toString(), null);
        assertEquals("gaming-pc", anon.hello().name);
        RecordedRequest r = server.takeRequest();
        assertEquals("GET", r.getMethod());
        assertEquals("/v1/hello", r.getPath());
        assertNull(r.getHeader("Authorization"));
    }

    @Test
    public void pairingRequestAndPoll() throws Exception {
        server.enqueue(json(200, "{\"request_id\": \"b2f1\", \"code\": \"4821\", \"expires_in\": 300}"));
        server.enqueue(json(200, "{\"status\": \"pending\"}"));
        LinkModels.PairTicket t = client.requestPairing("dev-1", "Living room Fire TV");
        assertEquals("4821", t.code);
        assertEquals("pending", client.pollPairing(t.requestId).status);

        RecordedRequest r = server.takeRequest();
        assertEquals("POST", r.getMethod());
        assertEquals("/v1/pair/request", r.getPath());
        assertTrue(r.getHeader("Content-Type").startsWith("application/json"));
        JSONObject body = new JSONObject(r.getBody().readUtf8());
        assertEquals("dev-1", body.getString("device_id"));
        assertEquals("Living room Fire TV", body.getString("device_name"));

        r = server.takeRequest();
        assertEquals("GET", r.getMethod());
        assertEquals("/v1/pair/request/b2f1", r.getPath());
    }

    @Test
    public void statusAndSourcesSendBearerToken() throws Exception {
        server.enqueue(json(200, LinkJsonTest.STATUS_STREAMING));
        server.enqueue(json(200, LinkJsonTest.SOURCES));
        assertTrue(client.status().streaming);
        assertEquals("Big LG", client.sources().displays.get(0).name);
        for (String path : new String[]{"/v1/status", "/v1/sources"}) {
            RecordedRequest r = server.takeRequest();
            assertEquals(path, r.getPath());
            assertEquals("Bearer " + TOKEN, r.getHeader("Authorization"));
        }
    }

    @Test
    public void selectPostsKindAndId() throws Exception {
        server.enqueue(json(200, "{\"source\": {\"kind\": \"program\", \"id\": \"win:0x55d1c2a0\"}}"));
        SourceRef got = client.select(new SourceRef("program", "win:0x55d1c2a0")).source;
        assertEquals(new SourceRef("program", "win:0x55d1c2a0"), got);
        RecordedRequest r = server.takeRequest();
        assertEquals("POST", r.getMethod());
        assertEquals("/v1/sources/select", r.getPath());
        JSONObject body = new JSONObject(r.getBody().readUtf8());
        assertEquals("program", body.getString("kind"));
        assertEquals("win:0x55d1c2a0", body.getString("id"));
    }

    @Test
    public void selectAppAnswered202IsALaunch() throws Exception {
        server.enqueue(json(202, "{\"launch\": {\"app_id\": \"app:7f3a\", \"name\": \"Steam Big Picture\","
                + " \"state\": \"starting\", \"message\": null, \"elapsed_s\": 0}}"));
        LinkModels.SelectResult r = client.select(new SourceRef("app", "app:7f3a"));
        assertTrue(r.isLaunching());
        assertEquals("app:7f3a", r.launch.appId);
        assertEquals("Steam Big Picture", r.launch.name);
        assertEquals(LinkModels.Launch.STARTING, r.launch.state);
        JSONObject body = new JSONObject(server.takeRequest().getBody().readUtf8());
        assertEquals("app", body.getString("kind"));
        assertEquals("app:7f3a", body.getString("id"));
    }

    @Test
    public void selectAppAnswered200SelectsItsWindow() throws Exception {
        server.enqueue(json(200, "{\"source\": {\"kind\": \"program\", \"id\": \"win:0x9\"}}"));
        LinkModels.SelectResult r = client.select(new SourceRef("app", "app:7f3a"));
        assertTrue(!r.isLaunching());
        assertEquals(new SourceRef("program", "win:0x9"), r.source);
    }

    @Test
    public void selectAppOnAnOldHostIs400() throws Exception {
        server.enqueue(json(400, "{\"error\": \"bad_request\", \"message\": \"unknown kind\"}"));
        try {
            client.select(new SourceRef("app", "app:7f3a"));
            fail();
        } catch (LinkException e) {
            assertEquals(400, e.httpStatus);
        }
    }

    @Test
    public void selectDisplayWithoutSessionGivesNoSession() throws Exception {
        server.enqueue(json(409, "{\"error\": \"no_session\", \"message\": \"not streaming\"}"));
        try {
            client.select(new SourceRef("display", "d1"));
            fail();
        } catch (LinkException e) {
            assertEquals(409, e.httpStatus);
            assertTrue(e.isNoSession());
        }
    }

    @Test
    public void renameEncodesDisplayIdAsOnePathSegment() throws Exception {
        server.enqueue(json(200, "{\"id\": \"edid:GSM:LG ULTRAGEAR:000NTXX00000\", \"name\": \"Couch LG\", " +
                "\"connector\": \"DP-1\", \"width\": 2560, \"height\": 1440, \"refresh\": 165.0, \"active\": true}"));
        LinkModels.Display d = client.renameDisplay("edid:GSM:LG ULTRAGEAR:000NTXX00000", "Couch LG");
        assertEquals("Couch LG", d.name);
        RecordedRequest r = server.takeRequest();
        assertEquals("PUT", r.getMethod());
        assertEquals("/v1/displays/edid:GSM:LG%20ULTRAGEAR:000NTXX00000/name", r.getPath());
        assertEquals("Couch LG", new JSONObject(r.getBody().readUtf8()).getString("name"));
    }

    @Test
    public void quitAndUnauthorized() throws Exception {
        server.enqueue(json(200, "{}"));
        server.enqueue(json(401, "{\"error\": \"unauthorized\", \"message\": \"unknown token\"}"));
        client.quit();
        RecordedRequest r = server.takeRequest();
        assertEquals("POST", r.getMethod());
        assertEquals("/v1/session/quit", r.getPath());
        try {
            client.status();
            fail();
        } catch (LinkException e) {
            assertTrue(e.isUnauthorized());
        }
    }

    @Test
    public void focusWindowPostsTheWindowWithTheToken() throws Exception {
        server.enqueue(json(200, "{\"focused\": \"foot\", \"windows\": 3}"));
        server.enqueue(json(200, "{\"focused\": \"\", \"windows\": 1}"));
        server.enqueue(new MockResponse().setResponseCode(404).setBody("Not Found"));
        server.enqueue(json(409, "{\"error\": \"conflict\", \"message\": \"No stream from this device.\"}"));
        LinkModels.FocusResult r = client.focusWindow(false);
        assertEquals("foot", r.focused);
        assertEquals(3, r.windows);
        assertEquals(1, client.focusWindow(true).windows);
        RecordedRequest first = server.takeRequest();
        assertEquals("POST", first.getMethod());
        assertEquals("/v1/session/focus", first.getPath());
        assertEquals("Bearer " + TOKEN, first.getHeader("Authorization"));
        assertEquals("{\"window\":\"current\"}", first.getBody().readUtf8());
        assertEquals("{\"window\":\"next\"}", server.takeRequest().getBody().readUtf8());
        try {
            client.focusWindow(true);
            fail();
        } catch (LinkException e) {
            assertTrue(e.isNotFound());
            assertEquals(WindowFocus.Outcome.HIDE, WindowFocus.afterError(e));
        }
        try {
            client.focusWindow(false);
            fail();
        } catch (LinkException e) {
            assertEquals(409, e.httpStatus);
            assertEquals(WindowFocus.Outcome.FAILED, WindowFocus.afterError(e));
        }
    }

    @Test
    public void focusWindowWithTheHostGoneIsNoLink() throws Exception {
        MockWebServer gone = new MockWebServer();
        gone.start();
        String url = gone.url("/").toString();
        gone.shutdown();
        try {
            new LinkClient(LinkClient.defaultHttpClient(), url, TOKEN).focusWindow(false);
            fail();
        } catch (java.io.IOException e) {
            assertEquals(WindowFocus.Outcome.NO_LINK, WindowFocus.afterError(e));
        }
    }

    @Test
    public void quitThatEndedNothingIsAnError() throws Exception {
        server.enqueue(json(200, "{\"ended\": \"device\"}"));
        server.enqueue(json(200, "{\"ended\": \"all\"}"));
        server.enqueue(json(200, "{\"ended\": \"none\"}"));
        server.enqueue(json(409, "{\"error\": \"conflict\", \"message\": \"Couldn't find a stream from this device to end.\"}"));
        client.quit(false);
        client.quit(true);
        assertEquals(0, new JSONObject(server.takeRequest().getBody().readUtf8()).length());
        assertTrue(new JSONObject(server.takeRequest().getBody().readUtf8()).getBoolean("all"));
        for (int i = 0; i < 2; i++) {
            try {
                client.quit(false);
                fail();
            } catch (LinkException e) {
                assertEquals(409, e.httpStatus);
                assertEquals("conflict", e.code);
                assertEquals("Couldn't find a stream from this device to end.", e.getMessage());
            }
        }
    }

    @Test
    public void thumbnailsResolveAgainstBase() throws Exception {
        byte[] jpeg = {(byte) 0xFF, (byte) 0xD8, (byte) 0xFF, 0x00};
        server.enqueue(new MockResponse().setResponseCode(200).setHeader("Content-Type", "image/jpeg")
                .setBody(new Buffer().write(jpeg)));
        server.enqueue(new MockResponse().setResponseCode(404));
        String path = "/v1/thumbnails/display/edid%3AGSM%3ALG%20ULTRAGEAR%3A000NTXX00000";
        assertArrayEquals(jpeg, client.thumbnail(path));
        assertNull(client.thumbnail("/v1/thumbnails/program/win%3A1"));
        RecordedRequest r = server.takeRequest();
        assertEquals(path, r.getPath());
        assertEquals("Bearer " + TOKEN, r.getHeader("Authorization"));
        assertTrue(client.resolve(path).endsWith(path));
    }

    @Test
    public void baseUrlForBracketsIpv6() {
        assertEquals("http://192.0.2.10:47970", LinkClient.baseUrlFor("192.0.2.10", 47970));
        assertEquals("http://[2001:db8::1]:47970", LinkClient.baseUrlFor("2001:db8::1", 47970));
    }

    static class RecordingListener implements LinkEventStream.Listener {
        final BlockingQueue<String> log = new LinkedBlockingQueue<>();

        @Override public void onConnected() { log.add("connected"); }
        @Override public void onEvent(Event event) {
            log.add("event:" + event.type + (event.source != null ? ":" + event.source.id + ":" + event.live : ""));
        }
        @Override public void onDisconnected(boolean willRetry) { log.add("disconnected:" + willRetry); }
        @Override public void onUnpaired() { log.add("unpaired"); }

        String next() throws InterruptedException {
            String s = log.poll(10, TimeUnit.SECONDS);
            if (s == null) fail("timed out waiting for a listener call");
            return s;
        }
    }

    private static MockResponse socket(boolean closeAfter, String... frames) {
        return new MockResponse().withWebSocketUpgrade(new WebSocketListener() {
            @Override
            public void onOpen(WebSocket webSocket, Response response) {
                for (String f : frames) webSocket.send(f);
                if (closeAfter) webSocket.close(1001, "going away");
            }

            @Override
            public void onClosing(WebSocket webSocket, int code, String reason) {
                webSocket.close(1000, null);
            }
        });
    }

    @Test
    public void eventsAuthenticateParseAndReconnect() throws Exception {
        server.enqueue(socket(true,
                "{\"type\": \"sources\"}",
                "{\"type\": \"source_changed\", \"source\": {\"kind\": \"display\", \"id\": \"d1\"}, \"live\": true}"));
        server.enqueue(socket(false, "{\"type\": \"sources\"}"));

        RecordingListener l = new RecordingListener();
        LinkEventStream s = client.openEvents(l, scheduler);
        assertEquals("connected", l.next());
        assertEquals("event:sources", l.next());
        assertEquals("event:source_changed:d1:true", l.next());
        assertEquals("disconnected:true", l.next());
        assertEquals("connected", l.next());
        assertEquals("event:sources", l.next());
        assertEquals(0, s.attempt());

        RecordedRequest r = server.takeRequest();
        assertEquals("/v1/events", r.getPath());
        assertEquals("Bearer " + TOKEN, r.getHeader("Authorization"));
        assertEquals("websocket", r.getHeader("Upgrade"));
        s.close();
        assertTrue(s.isClosed());
        Thread.sleep(200);
    }

    @Test
    public void unpairedEventStopsTheStream() throws Exception {
        server.enqueue(socket(false, "{\"type\": \"unpaired\"}"));
        RecordingListener l = new RecordingListener();
        LinkEventStream s = client.openEvents(l, scheduler);
        assertEquals("connected", l.next());
        assertEquals("unpaired", l.next());
        assertTrue(s.isClosed());
        assertNull(l.log.poll(1500, TimeUnit.MILLISECONDS));
        assertEquals(1, server.getRequestCount());
    }

    @Test
    public void upgradeRefusedWith401MeansUnpaired() throws Exception {
        server.enqueue(json(401, "{\"error\": \"unauthorized\", \"message\": \"unknown token\"}"));
        RecordingListener l = new RecordingListener();
        LinkEventStream s = client.openEvents(l, scheduler);
        assertEquals("unpaired", l.next());
        assertTrue(s.isClosed());
    }

    @Test
    public void closeCancelsPendingReconnect() throws Exception {
        server.enqueue(new MockResponse().setResponseCode(500));
        RecordingListener l = new RecordingListener();
        LinkEventStream s = client.openEvents(l, scheduler);
        assertEquals("disconnected:true", l.next());
        s.close();
        assertNull(l.log.poll(1500, TimeUnit.MILLISECONDS));
        assertEquals(1, server.getRequestCount());
    }

    @Test
    public void moonlightPinPostsThePinWithAuth() throws Exception {
        server.enqueue(json(200, "{\"paired\": true}"));
        client.moonlightPin("0042", "Living room Fire TV");
        RecordedRequest r = server.takeRequest();
        assertEquals("POST", r.getMethod());
        assertEquals("/v1/moonlight/pin", r.getPath());
        assertEquals("Bearer " + TOKEN, r.getHeader("Authorization"));
        assertTrue(r.getHeader("Content-Type").startsWith("application/json"));
        JSONObject body = new JSONObject(r.getBody().readUtf8());
        assertEquals("0042", body.getString("pin"));
        assertEquals("Living room Fire TV", body.getString("name"));
    }

    @Test
    public void moonlightPinOutlastsTheNormalReadTimeout() throws Exception {
        server.enqueue(json(200, "{\"paired\": true}").setHeadersDelay(6, TimeUnit.SECONDS));
        client.moonlightPin("1234", null);
        JSONObject body = new JSONObject(server.takeRequest().getBody().readUtf8());
        assertEquals("1234", body.getString("pin"));
        assertTrue(!body.has("name"));
    }

    @Test
    public void moonlightPinErrorsMeanFallBack() throws Exception {
        server.enqueue(json(404, "{\"error\": \"not_found\", \"message\": \"No such endpoint\"}"));
        server.enqueue(json(409, "{\"error\": \"no_pending_pairing\", \"message\": \"none\"}"));
        server.enqueue(json(502, "{\"error\": \"engine_unavailable\", \"message\": \"down\"}"));
        server.enqueue(json(409, "{\"error\": \"pairing_failed\", \"message\": \"wrong PIN\"}"));
        String[] codes = {"not_found", "no_pending_pairing", "engine_unavailable", "pairing_failed"};
        int[] statuses = {404, 409, 502, 409};
        for (int i = 0; i < codes.length; i++) {
            try {
                client.moonlightPin("1234", null);
                fail(codes[i]);
            } catch (LinkException e) {
                assertEquals(statuses[i], e.httpStatus);
                assertEquals(codes[i], e.code);
            }
        }
        assertEquals(4, server.getRequestCount());
    }

    @Test
    public void clientStatsPostsTheNumbers() throws Exception {
        server.enqueue(json(200, "{}"));
        client.clientStats(new LinkModels.ClientStats(1, 0.5, 2.7, 0, 40000));
        RecordedRequest r = server.takeRequest();
        assertEquals("POST", r.getMethod());
        assertEquals("/v1/client/stats", r.getPath());
        assertEquals("Bearer " + TOKEN, r.getHeader("Authorization"));
        JSONObject body = new JSONObject(r.getBody().readUtf8());
        assertEquals(1.0, body.getDouble("network_ms"), 1e-9);
        assertEquals(0.5, body.getDouble("network_var_ms"), 1e-9);
        assertEquals(2.7, body.getDouble("decode_ms"), 1e-9);
        assertEquals(0.0, body.getDouble("frames_dropped_pct"), 1e-9);
        assertEquals(40000, body.getDouble("bitrate_kbps"), 1e-9);

        server.enqueue(json(404, "{\"error\": \"not_found\", \"message\": \"No such endpoint\"}"));
        try {
            client.clientStats(new LinkModels.ClientStats(1, 0, 2, 0, Double.NaN));
            fail();
        } catch (LinkException e) {
            assertTrue(e.isNotFound());
        }
    }

    @Test
    public void backoffGrowsAndCaps() {
        assertEquals(1000, LinkEventStream.backoffFor(0));
        assertEquals(2000, LinkEventStream.backoffFor(1));
        assertEquals(8000, LinkEventStream.backoffFor(3));
        assertEquals(15000, LinkEventStream.backoffFor(4));
        assertEquals(15000, LinkEventStream.backoffFor(40));
    }

    @Test
    public void timeIsOneAuthorizedClockExchange() throws Exception {
        server.enqueue(json(200, "{'mono_ns_rx': 81234567890123, 'mono_ns_tx': 81234567901456, 'clock': 'CLOCK_MONOTONIC'}".replace("'", "\"")));
        long before = System.nanoTime();
        long[] t = client.time();
        long after = System.nanoTime();
        RecordedRequest r = server.takeRequest();
        assertEquals("GET", r.getMethod());
        assertEquals("/v1/time", r.getPath());
        assertEquals("Bearer " + TOKEN, r.getHeader("Authorization"));
        assertEquals(81234567890123L, t[1]);
        assertEquals(81234567901456L, t[2]);
        assertTrue(before <= t[0] && t[0] <= t[3] && t[3] <= after);
    }

    @Test
    public void timeFromAV15HostIsNotFoundAndBadAnswersAreRefused() throws Exception {
        server.enqueue(json(404, "{'error': 'not_found', 'message': 'No such endpoint'}".replace("'", "\"")));
        try {
            client.time();
            fail();
        } catch (LinkException e) {
            assertTrue(e.isNotFound());
        }
        server.enqueue(json(200, "{'mono_ns_rx': 5}".replace("'", "\"")));
        try {
            client.time();
            fail();
        } catch (LinkException e) {
        }
        server.enqueue(json(200, "{'mono_ns_rx': 9, 'mono_ns_tx': 5}".replace("'", "\"")));
        try {
            client.time();
            fail();
        } catch (LinkException e) {
        }
    }

    @Test
    public void aRetiredPlainClientSendsNoToken() throws Exception {
        // After the move the old token must not go out over plain http again (design §6).
        server.enqueue(json(200, "{\"api\": 1, \"id\": \"abc\", \"name\": \"gaming-pc\", \"version\": \"0.1.0\"}"));
        client.retire();
        try {
            client.status();
            fail("status after retire");
        } catch (LinkException e) {
            assertEquals(LinkTls.TLS_REQUIRED_LOCAL, e.code);
            assertTrue(LinkTls.isLinkTlsFailure(e));
        }
        assertEquals("the tokenless hello still works", "gaming-pc", client.hello().name);
        assertNull(server.takeRequest(5, TimeUnit.SECONDS).getHeader("Authorization"));
        assertEquals(1, server.getRequestCount());
        assertTrue(client.eventsRequest().header("Authorization") != null);
        okhttp3.Call events = LinkClient.defaultHttpClient().newBuilder().addInterceptor(client.retiredGate()).build()
                .newCall(client.eventsRequest());
        try {
            events.execute();
            fail("events after retire");
        } catch (LinkException e) {
            assertEquals(LinkTls.TLS_REQUIRED_LOCAL, e.code);
        }
        assertEquals(1, server.getRequestCount());
    }

    @Test
    public void tlsRequiredIsTheHostsRefusal() {
        LinkException e = LinkJson.error(403, "{\"error\": \"tls_required\", \"message\": \"use the encrypted link\"}");
        assertTrue(e.isTlsRequired());
        assertTrue(!e.isUnauthorized());
        assertTrue(!LinkJson.error(403, "{\"error\": \"wrong_client\"}").isTlsRequired());
        assertTrue("the TV's own refusal is not the Host's", !LinkTls.plainRefused().isTlsRequired());
    }
}

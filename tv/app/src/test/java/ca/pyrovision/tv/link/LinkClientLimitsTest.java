package ca.pyrovision.tv.link;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;

import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;

import okhttp3.OkHttpClient;
import okhttp3.Response;
import okhttp3.WebSocket;
import okhttp3.WebSocketListener;
import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;
import okhttp3.mockwebserver.RecordedRequest;
import okio.Buffer;

public class LinkClientLimitsTest {
    private MockWebServer server;
    private MockWebServer elsewhere;
    private LinkClient client;
    private static final String TOKEN = LinkJsonTest.hex64();

    @Before
    public void setUp() throws Exception {
        server = new MockWebServer();
        server.start();
        elsewhere = new MockWebServer();
        elsewhere.start();
        client = new LinkClient(LinkClient.defaultHttpClient(), server.url("/").toString(), TOKEN);
    }

    @After
    public void tearDown() throws Exception {
        server.shutdown();
        elsewhere.shutdown();
    }

    private static MockResponse json(int code, String body) {
        return new MockResponse().setResponseCode(code)
                .setHeader("Content-Type", "application/json").setBody(body);
    }

    private static Buffer bytes(long n) {
        Buffer b = new Buffer();
        byte[] chunk = new byte[64 * 1024];
        java.util.Arrays.fill(chunk, (byte) ' ');
        while (b.size() < n) b.write(chunk, 0, (int) Math.min(chunk.length, n - b.size()));
        return b;
    }

    @Test
    public void onlyPlainPathsResolve() {
        String other = elsewhere.url("/v1/thumbnails/display/x").toString();
        String host = elsewhere.getHostName() + ":" + elsewhere.getPort();
        String[] refused = {
                other,
                "//" + host + "/v1/thumbnails/display/x",
                "https://" + host + "/x",
                "http:" + host + "/x",
                "http:/x",
                "\\\\" + host + "\\x",
                "/\\" + host + "/x",
                " //" + host + "/x",
                "\t/x",
                "/x\n",
                "data:image/png;base64,AAAA",
                "file:///etc/hosts",
                "javascript:alert(1)",
                "/x/é",
                "",
                null,
        };
        for (String p : refused) {
            assertNull(String.valueOf(p), client.sameOrigin(p));
            assertNull(String.valueOf(p), client.resolve(p));
        }
        String base = server.url("/").toString();
        assertEquals(base + "v1/thumbnails/display/edid%3AGSM%3ALG%20ULTRAGEAR%3A0",
                client.resolve("/v1/thumbnails/display/edid%3AGSM%3ALG%20ULTRAGEAR%3A0"));
        assertNotNull(client.sameOrigin("/v1/thumbnails/program/win:1"));
        assertNotNull(client.sameOrigin("v1/thumbnails/app/steam"));
        assertNotNull(client.sameOrigin("/v1/thumbnails/app/steam?v=2"));
    }

    @Test
    public void anAbsoluteThumbnailNeverLeavesTheHost() throws Exception {
        elsewhere.enqueue(new MockResponse().setBody("x"));
        assertNull(client.thumbnail(elsewhere.url("/v1/thumbnails/display/x").toString()));
        assertNull(client.thumbnail("//" + elsewhere.getHostName() + ":" + elsewhere.getPort() + "/x"));
        assertEquals(0, elsewhere.getRequestCount());
        assertEquals(0, server.getRequestCount());
    }

    @Test
    public void redirectsAreNotFollowed() throws Exception {
        server.enqueue(new MockResponse().setResponseCode(302).setHeader("Location", elsewhere.url("/v1/status")));
        try {
            client.status();
            fail();
        } catch (LinkException e) {
            assertEquals(302, e.httpStatus);
        }
        server.enqueue(new MockResponse().setResponseCode(307).setHeader("Location", elsewhere.url("/img")));
        try {
            client.thumbnail("/v1/thumbnails/display/x");
            fail();
        } catch (LinkException e) {
            assertEquals(307, e.httpStatus);
        }
        assertEquals(0, elsewhere.getRequestCount());
        OkHttpClient http = LinkClient.defaultHttpClient();
        assertFalse(http.followRedirects());
        assertFalse(http.followSslRedirects());
    }

    @Test
    public void anOversizedReplyEndsWithAnError() throws Exception {
        server.enqueue(new MockResponse().setResponseCode(200).setHeader("Content-Type", "application/json")
                .setChunkedBody(bytes(LinkClient.MAX_JSON_BYTES + 1), 64 * 1024));
        try {
            client.status();
            fail();
        } catch (LinkException e) {
            assertEquals("bad_response", e.code);
        }
        server.enqueue(new MockResponse().setResponseCode(200).setHeader("Content-Type", "image/jpeg")
                .setBody(bytes(LinkClient.MAX_IMAGE_BYTES + 1)));
        try {
            client.thumbnail("/v1/thumbnails/display/x");
            fail();
        } catch (LinkException e) {
            assertEquals("bad_response", e.code);
        }
    }

    @Test
    public void repliesUnderTheCapsStillWork() throws Exception {
        byte[] jpeg = bytes(LinkClient.MAX_IMAGE_BYTES).readByteArray();
        server.enqueue(new MockResponse().setResponseCode(200).setHeader("Content-Type", "image/jpeg")
                .setBody(new Buffer().write(jpeg)));
        assertArrayEquals(jpeg, client.thumbnail("/v1/thumbnails/display/x"));
    }

    @Test
    public void anOversizedErrorKeepsItsStatus() throws Exception {
        server.enqueue(json(401, "").setBody(bytes(LinkClient.MAX_JSON_BYTES + 1)));
        try {
            client.status();
            fail();
        } catch (LinkException e) {
            assertTrue(e.isUnauthorized());
        }
    }

    @Test
    public void everyCallHasATimeout() {
        assertEquals(LinkClient.CALL_TIMEOUT_S * 1000, LinkClient.defaultHttpClient().callTimeoutMillis());
    }

    @Test
    public void aSlowReplyEndsAtTheCallTimeout() throws Exception {
        server.enqueue(json(200, "").setBody(bytes(100)).throttleBody(1, 1, TimeUnit.SECONDS));
        OkHttpClient http = LinkClient.defaultHttpClient().newBuilder().callTimeout(1, TimeUnit.SECONDS).build();
        LinkClient quick = new LinkClient(http, server.url("/").toString(), TOKEN);
        long t0 = System.nanoTime();
        try {
            quick.status();
            fail();
        } catch (java.io.IOException e) {
        }
        assertTrue(System.nanoTime() - t0 < TimeUnit.SECONDS.toNanos(10));
    }

    @Test
    public void theEventsSocketOutlivesTheCallTimeout() throws Exception {
        server.enqueue(new MockResponse().withWebSocketUpgrade(new WebSocketListener() {
            @Override
            public void onOpen(WebSocket webSocket, Response response) {
                new Thread(() -> {
                    try {
                        Thread.sleep(2500);
                    } catch (InterruptedException ignored) {
                        return;
                    }
                    webSocket.send("{\"type\": \"sources\"}");
                }).start();
            }

            @Override
            public void onClosing(WebSocket webSocket, int code, String reason) {
                webSocket.close(1000, null);
            }
        }));
        OkHttpClient http = LinkClient.defaultHttpClient().newBuilder().callTimeout(1, TimeUnit.SECONDS).build();
        LinkClient quick = new LinkClient(http, server.url("/").toString(), TOKEN);
        ScheduledExecutorService scheduler = Executors.newSingleThreadScheduledExecutor();
        try {
            LinkClientTest.RecordingListener l = new LinkClientTest.RecordingListener();
            LinkEventStream s = quick.openEvents(l, scheduler);
            assertEquals("connected", l.next());
            assertEquals("event:sources", l.next());
            s.close();
        } finally {
            scheduler.shutdownNow();
        }
        RecordedRequest r = server.takeRequest();
        assertEquals("/v1/events", r.getPath());
    }

    @Test
    public void imagesAreDecodedAtTileSize() {
        assertEquals(1, LinkImages.sampleSize(1280, 720, 1280, 720));
        assertEquals(1, LinkImages.sampleSize(320, 180, 1280, 720));
        assertEquals(2, LinkImages.sampleSize(1920, 1080, 1280, 720));
        assertEquals(4, LinkImages.sampleSize(3840, 2160, 1280, 720));
        assertEquals(16, LinkImages.sampleSize(16384, 16, 1280, 720));
        assertEquals(32, LinkImages.sampleSize(100, 16384, 1280, 720));
        assertEquals(0, LinkImages.sampleSize(0, 0, 1280, 720));
        assertEquals(0, LinkImages.sampleSize(-1, 10, 1280, 720));
        assertEquals(0, LinkImages.sampleSize(16385, 10, 1280, 720));
        assertEquals(0, LinkImages.sampleSize(10, Integer.MAX_VALUE, 1280, 720));
    }

    @Test
    public void homesLimitDecidesOnASlowSelect() throws Exception {
        assertTrue(LinkClient.SELECT_TIMEOUT_S * 1000 > ca.pyrovision.tv.stream.HomePick.WAIT_MS);
        server.enqueue(json(200, "{\"source\":{\"kind\":\"program\",\"id\":\"p1\"}}")
                .setHeadersDelay(6, TimeUnit.SECONDS));
        assertEquals("p1", client.select(new LinkModels.SourceRef("program", "p1")).source.id);
    }
}

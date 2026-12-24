package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;

import java.util.Collections;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.Executors;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;

import okhttp3.Response;
import okhttp3.WebSocket;
import okhttp3.WebSocketListener;
import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;

public class LinkEventStreamUnpairedTest {
    private MockWebServer server;
    private ScheduledExecutorService scheduler;
    private LinkClient client;

    @Before
    public void setUp() throws Exception {
        server = new MockWebServer();
        server.start();
        scheduler = Executors.newSingleThreadScheduledExecutor();
        client = new LinkClient(LinkClient.defaultHttpClient(), server.url("/").toString(), LinkJsonTest.hex64());
    }

    @After
    public void tearDown() throws Exception {
        scheduler.shutdownNow();
        server.shutdown();
    }

    private static MockResponse socket(String... frames) {
        return new MockResponse().withWebSocketUpgrade(new WebSocketListener() {
            @Override
            public void onOpen(WebSocket webSocket, Response response) {
                for (String f : frames) webSocket.send(f);
            }

            @Override
            public void onClosing(WebSocket webSocket, int code, String reason) {
                webSocket.close(1000, null);
            }
        });
    }

    static class CheckingListener implements LinkEventStream.Listener {
        final BlockingQueue<String> log = new LinkedBlockingQueue<>();
        @Override public void onConnected() { log.add("connected"); }
        @Override public void onEvent(LinkModels.Event event) { log.add("event:" + event.type); }
        @Override public void onDisconnected(boolean willRetry) { log.add("disconnected"); }
        @Override public void onUnpaired() { log.add("forget"); }
        @Override public void onRejected() { log.add("check"); }

        String next() throws InterruptedException {
            String s = log.poll(10, TimeUnit.SECONDS);
            assertTrue("timed out waiting for a listener call", s != null);
            return s;
        }
    }

    @Test
    public void anUnpairedFrameIsCheckedNotObeyed() throws Exception {
        server.enqueue(socket("{\"type\": \"unpaired\"}"));
        CheckingListener l = new CheckingListener();
        LinkEventStream s = client.openEvents(l, scheduler);
        assertEquals("connected", l.next());
        assertEquals("check", l.next());
        assertTrue(s.isClosed());
        assertNull(l.log.poll(1500, TimeUnit.MILLISECONDS));
    }

    @Test
    public void theFrameHasItsOwnCallback() throws Exception {
        server.enqueue(socket("{\"type\": \"sources\"}", "{\"type\": \"unpaired\"}"));
        BlockingQueue<String> frames = new LinkedBlockingQueue<>();
        CheckingListener l = new CheckingListener() {
            @Override public void onUnpairedEvent() { frames.add("unpaired-event"); }
        };
        client.openEvents(l, scheduler);
        assertEquals("connected", l.next());
        assertEquals("event:sources", l.next());
        assertEquals("unpaired-event", frames.poll(10, TimeUnit.SECONDS));
        assertNull(l.log.poll(1000, TimeUnit.MILLISECONDS));
    }

    private static CheckingListener drops() {
        return new CheckingListener() {
            @Override public void onDisconnected(boolean willRetry, boolean answered, boolean otherKey) {
                log.add("answered:" + answered + (otherKey ? ", other key" : ""));
            }
        };
    }

    @Test
    public void aRefusalIsNotAPcThatIsOff() throws Exception {
        server.enqueue(new MockResponse().setResponseCode(403).setBody("{\"error\": \"tls_required\"}"));
        CheckingListener l = drops();
        LinkEventStream s = client.openEvents(l, scheduler);
        assertEquals("answered:true", l.next());
        s.close();
    }

    @Test
    public void aPcThatIsOffDoesNotAnswer() throws Exception {
        server.shutdown();
        CheckingListener l = drops();
        LinkEventStream s = client.openEvents(l, scheduler);
        assertEquals("answered:false", l.next());
        s.close();
    }

    @Test
    public void aCleanCloseIsNoRefusalAndNoOtherKey() throws Exception {
        server.enqueue(new MockResponse().withWebSocketUpgrade(new WebSocketListener() {
            @Override
            public void onOpen(WebSocket webSocket, Response response) {
                webSocket.close(1000, null);
            }
        }));
        CheckingListener l = drops();
        LinkEventStream s = client.openEvents(l, scheduler);
        assertEquals("connected", l.next());
        assertEquals("answered:false", l.next());
        s.close();
    }

    @Test
    public void aStrangersKeyIsAnAnswer() throws Exception {
        MockWebServer other = new MockWebServer();
        other.useHttps(TestTls.serverSocketFactory(TestTls.identity("stranger")), false);
        other.start();
        // An address, as the app has: a name's refused ::1 would hide the TLS failure
        String url = "https://127.0.0.1:" + other.getPort() + "/";
        try {
            LinkClient pinned = new LinkClient(LinkTls.pinnedClient(LinkClient.defaultHttpClient(),
                    Collections.singleton(LinkJsonTest.hex64()), null), url, LinkJsonTest.hex64(), true);
            CheckingListener l = drops();
            LinkEventStream s = pinned.openEvents(l, scheduler);
            assertEquals("answered:true, other key", l.next());
            s.close();
        } finally {
            other.shutdown();
        }
    }

    @Test
    public void a401StaysThe401Path() throws Exception {
        server.enqueue(new MockResponse().setResponseCode(401)
                .setHeader("Content-Type", "application/json")
                .setBody("{\"error\": \"unauthorized\", \"message\": \"unknown token\"}"));
        CheckingListener l = new CheckingListener();
        client.openEvents(l, scheduler);
        assertEquals("check", l.next());
        assertNull(l.log.poll(1000, TimeUnit.MILLISECONDS));
    }
}

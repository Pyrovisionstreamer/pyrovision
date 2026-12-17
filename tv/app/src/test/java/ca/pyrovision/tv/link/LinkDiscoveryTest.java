package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.After;
import org.junit.Test;

import java.util.Collections;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;

import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;

public class LinkDiscoveryTest {
    private final BlockingQueue<Object> events = new LinkedBlockingQueue<>();
    private LinkDiscovery discovery;
    private MockWebServer server;

    private LinkDiscovery discovery() {
        return new LinkDiscovery(null, LinkClient.defaultHttpClient(), new LinkDiscovery.Listener() {
            @Override
            public void onFound(LinkDiscovery.Found host) {
                events.add(host);
            }

            @Override
            public void onUnreachable(LinkDiscovery.Unreachable u) {
                events.add(u);
            }
        }, Runnable::run);
    }

    private static int closedPort() throws Exception {
        MockWebServer closed = new MockWebServer();
        closed.start();
        int port = closed.getPort();
        closed.shutdown();
        return port;
    }

    @After
    public void tearDown() throws Exception {
        if (discovery != null) discovery.stop();
        if (server != null) server.shutdown();
    }

    @Test
    public void aBlockedPortIsReportedAndRetried() throws Exception {
        int port = closedPort();
        discovery = discovery();
        discovery.setKnownNames(Collections.singletonMap("127.0.0.1", "gaming-pc"));
        discovery.probe("127.0.0.1", port, "moonlight", null, null);
        Object e = events.poll(10, TimeUnit.SECONDS);
        assertTrue(e instanceof LinkDiscovery.Unreachable);
        LinkDiscovery.Unreachable u = (LinkDiscovery.Unreachable) e;
        assertEquals("gaming-pc", u.name);
        assertEquals(port, u.port);
        assertTrue(discovery.hasUnreachable());

        discovery.retryUnreachable();
        assertTrue(events.poll(10, TimeUnit.SECONDS) instanceof LinkDiscovery.Unreachable);

        server = new MockWebServer();
        server.enqueue(new MockResponse().setResponseCode(200).setHeader("Content-Type", "application/json")
                .setBody("{\"api\": 1, \"id\": \"abc\", \"name\": \"gaming-pc\", \"version\": \"0.1.0\"}"));
        server.start(port);
        discovery.retryUnreachable();
        e = events.poll(10, TimeUnit.SECONDS);
        assertTrue(e instanceof LinkDiscovery.Found);
        assertEquals("abc", ((LinkDiscovery.Found) e).id);
        assertFalse(discovery.hasUnreachable());
    }

    @Test
    public void mdnsNameAndIdAreKept() throws Exception {
        int port = closedPort();
        discovery = discovery();
        discovery.probe("127.0.0.1", port, "mdns", "gaming-pc", "abc");
        assertTrue(events.poll(10, TimeUnit.SECONDS) instanceof LinkDiscovery.Unreachable);
        discovery.probe("127.0.0.1", port, "moonlight", null, null);
        LinkDiscovery.Unreachable u = (LinkDiscovery.Unreachable) events.poll(10, TimeUnit.SECONDS);
        assertEquals("gaming-pc", u.name);
        assertEquals("abc", u.id);
        assertEquals("mdns", u.via);
    }
}

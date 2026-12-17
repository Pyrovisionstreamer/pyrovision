package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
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
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.Supplier;

import ca.pyrovision.tv.link.PairingSession.State;
import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;
import okhttp3.mockwebserver.RecordedRequest;

public class PairingSessionOnePairingTest {
    private static final String CERT = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n";

    private MockWebServer server;
    private LinkClient client;
    private ScheduledExecutorService scheduler;
    private final AtomicLong clock = new AtomicLong(1_000_000);
    private final BlockingQueue<State> transitions = new LinkedBlockingQueue<>();

    @Before
    public void setUp() throws Exception {
        server = new MockWebServer();
        server.start();
        client = new LinkClient(LinkClient.defaultHttpClient(), server.url("/").toString(), null);
        scheduler = Executors.newSingleThreadScheduledExecutor();
    }

    @After
    public void tearDown() throws Exception {
        scheduler.shutdownNow();
        server.shutdown();
    }

    private static MockResponse json(String body) {
        return new MockResponse().setResponseCode(200).setHeader("Content-Type", "application/json").setBody(body);
    }

    private PairingSession run(Supplier<String> cert) throws Exception {
        PairingSession s = new PairingSession(client, "dev-1", "TV", cert, scheduler, 10, clock::get,
                x -> transitions.add(x.state()));
        s.start();
        while (true) {
            State st = transitions.poll(10, TimeUnit.SECONDS);
            if (st == null) fail("no final state");
            if (st.isFinal()) return s;
        }
    }

    @Test
    public void sendsTheCertificateAndKeepsTheEngine() throws Exception {
        server.enqueue(json("{\"request_id\": \"r1\", \"code\": \"4821\", \"expires_in\": 300}"));
        JSONObject engine = new JSONObject().put("uniqueid", "A1B2").put("server_cert", CERT)
                .put("http_port", 47989).put("https_port", 47984);
        server.enqueue(json(new JSONObject().put("status", "approved").put("token", LinkJsonTest.hex64())
                .put("engine", engine).toString()));
        PairingSession s = run(() -> CERT);
        assertEquals(State.APPROVED, s.state());
        assertEquals("A1B2", s.engine().uniqueId);
        RecordedRequest req = server.takeRequest();
        JSONObject body = new JSONObject(req.getBody().readUtf8());
        assertEquals(CERT, body.getString("moonlight_cert"));
    }

    @Test
    public void aCertificateThatCannotBeReadStillPairsTheLink() throws Exception {
        server.enqueue(json("{\"request_id\": \"r1\", \"code\": \"4821\", \"expires_in\": 300}"));
        server.enqueue(json(new JSONObject().put("status", "approved").put("token", LinkJsonTest.hex64()).toString()));
        PairingSession s = run(() -> {
            throw new IllegalStateException("keystore broken");
        });
        assertEquals(State.APPROVED, s.state());
        assertNull(s.engine());
        JSONObject body = new JSONObject(server.takeRequest().getBody().readUtf8());
        assertFalse(body.has("moonlight_cert"));
    }
}

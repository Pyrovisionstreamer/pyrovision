package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.Executors;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicLong;

import ca.pyrovision.tv.link.PairingSession.State;
import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;
import okhttp3.mockwebserver.SocketPolicy;

public class PairingSessionTest {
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

    private static MockResponse json(int code, String body) {
        return new MockResponse().setResponseCode(code).setHeader("Content-Type", "application/json").setBody(body);
    }

    private static MockResponse ticket(int expiresIn) {
        return json(200, "{\"request_id\": \"r1\", \"code\": \"4821\", \"expires_in\": " + expiresIn + "}");
    }

    private PairingSession newSession() {
        return new PairingSession(client, "dev-1", "Living room Fire TV", scheduler, 10, clock::get,
                s -> transitions.add(s.state()));
    }

    private List<State> runToEnd(PairingSession s) throws InterruptedException {
        List<State> seen = new ArrayList<>();
        s.start();
        while (true) {
            State st = transitions.poll(10, TimeUnit.SECONDS);
            if (st == null) fail("no final state; saw " + seen);
            seen.add(st);
            if (st.isFinal()) return seen;
        }
    }

    @Test
    public void approvedAfterPending() throws Exception {
        server.enqueue(ticket(300));
        server.enqueue(json(200, "{\"status\": \"pending\"}"));
        server.enqueue(json(200, "{\"status\": \"pending\"}"));
        server.enqueue(json(200, "{\"status\": \"approved\", \"token\": \"" + LinkJsonTest.hex64() + "\"}"));
        PairingSession s = newSession();
        List<State> seen = runToEnd(s);
        assertEquals(List.of(State.REQUESTING, State.WAITING, State.APPROVED), seen);
        assertEquals("4821", s.code());
        assertEquals(LinkJsonTest.hex64(), s.token());
        assertEquals(4, server.getRequestCount());
        assertEquals("/v1/pair/request", server.takeRequest().getPath());
        assertEquals("/v1/pair/request/r1", server.takeRequest().getPath());
    }

    @Test
    public void denied() throws Exception {
        server.enqueue(ticket(300));
        server.enqueue(json(200, "{\"status\": \"denied\"}"));
        PairingSession s = newSession();
        assertEquals(State.DENIED, last(runToEnd(s)));
        assertNull(s.token());
    }

    @Test
    public void expiredByHost() throws Exception {
        server.enqueue(ticket(300));
        server.enqueue(json(200, "{\"status\": \"expired\"}"));
        assertEquals(State.EXPIRED, last(runToEnd(newSession())));
    }

    @Test
    public void anUnknownRequestIdWellBeforeTheDeadlineWasReplaced() throws Exception {
        server.enqueue(ticket(300));
        server.enqueue(json(404, "{\"error\": \"not_found\", \"message\": \"Unknown pairing request\"}"));
        PairingSession s = newSession();
        assertEquals(State.REPLACED, last(runToEnd(s)));
        assertTrue(State.REPLACED.isFinal());
        assertNull(transitions.poll(200, TimeUnit.MILLISECONDS));
        assertEquals(2, server.getRequestCount());
        assertEquals(0, s.secondsLeft());
    }

    @Test
    public void anUnknownRequestIdAtTheDeadlineExpired() throws Exception {
        server.enqueue(ticket(2));
        server.enqueue(json(404, "{\"error\": \"not_found\", \"message\": \"Unknown pairing request\"}"));
        assertEquals(List.of(State.REQUESTING, State.WAITING, State.EXPIRED), runToEnd(newSession()));
    }

    @Test
    public void pairingNamesAsTheHostTakesThem() throws Exception {
        assertEquals("Living room Fire TV", LinkJson.pairingName("Living room Fire TV"));
        assertEquals("Living room", LinkJson.pairingName("  Living room\t\n"));
        assertEquals("Livingroom", LinkJson.pairingName("Living‮room⁦"));
        assertEquals("ab", LinkJson.pairingName("a\u0000\u001b\u0085  b"));
        StringBuilder s = new StringBuilder();
        for (int i = 0; i < 70; i++) s.append("📺");
        String cut = LinkJson.pairingName(s.toString());
        assertEquals(64, cut.codePointCount(0, cut.length()));
        assertEquals(128, cut.length());
        StringBuilder sixtyFour = new StringBuilder();
        for (int i = 0; i < 64; i++) sixtyFour.append('x');
        assertEquals(sixtyFour.toString(), LinkJson.pairingName(sixtyFour + "yz"));
        assertEquals("a", LinkJson.pairingName("a" + " ".repeat(63) + "b"));
        assertNull(LinkJson.pairingName(" ‮\n "));
        assertNull(LinkJson.pairingName(null));
        assertEquals("Pyrovision TV",
                new org.json.JSONObject(LinkJson.pairRequestBody("dev-1", "\u0007")).getString("device_name"));
    }

    @Test
    public void theDeviceNameIsCutToWhatTheHostTakes() throws Exception {
        server.enqueue(ticket(300));
        server.enqueue(json(200, "{\"status\": \"denied\"}"));
        StringBuilder longName = new StringBuilder("  Living room ");
        while (longName.length() < 200) longName.append("📺");
        PairingSession s = new PairingSession(client, "dev-1", longName + "‮\n", scheduler, 10, clock::get,
                st -> transitions.add(st.state()));
        assertEquals(State.DENIED, last(runToEnd(s)));
        org.json.JSONObject body = new org.json.JSONObject(server.takeRequest().getBody().readUtf8());
        String sent = body.getString("device_name");
        assertEquals(LinkJson.MAX_DEVICE_NAME, sent.codePointCount(0, sent.length()));
        assertTrue(sent.startsWith("Living room 📺"));
        assertTrue(sent.endsWith("📺"));
    }

    @Test
    public void localDeadlineExpiresEvenIfHostKeepsSayingPending() throws Exception {
        server.enqueue(ticket(2));
        for (int i = 0; i < 1000; i++) server.enqueue(json(200, "{\"status\": \"pending\"}"));
        PairingSession s = newSession();
        s.start();
        assertEquals(State.REQUESTING, transitions.poll(5, TimeUnit.SECONDS));
        assertEquals(State.WAITING, transitions.poll(5, TimeUnit.SECONDS));
        assertEquals(2, s.secondsLeft());
        clock.addAndGet(2500);
        assertEquals(State.EXPIRED, transitions.poll(5, TimeUnit.SECONDS));
        assertEquals(0, s.secondsLeft());
    }

    @Test
    public void tooManyRequestsFails() throws Exception {
        server.enqueue(json(409, "{\"error\": \"conflict\", \"message\": \"too many pending requests\"}"));
        PairingSession s = newSession();
        assertEquals(List.of(State.REQUESTING, State.FAILED), runToEnd(s));
        assertEquals(PairingSession.Failure.BUSY, s.failure());
        assertNotNull(s.error());
    }

    @Test
    public void refusedRequestKeepsThePcsCode() throws Exception {
        server.enqueue(json(403, "{\"error\": \"forbidden\", \"message\": \"no\"}"));
        PairingSession s = newSession();
        assertEquals(List.of(State.REQUESTING, State.FAILED), runToEnd(s));
        assertEquals(PairingSession.Failure.REFUSED, s.failure());
        assertEquals("forbidden", s.failureCode());
    }

    @Test
    public void unreachableRequestFails() throws Exception {
        for (int i = 0; i < 3; i++) {
            server.enqueue(new MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AT_START));
        }
        PairingSession s = newSession();
        assertEquals(List.of(State.REQUESTING, State.FAILED), runToEnd(s));
        assertEquals(PairingSession.Failure.UNREACHABLE, s.failure());
        assertNull(s.failureCode());
    }

    @Test
    public void serverErrorOnRequestIsThePcsError() throws Exception {
        server.enqueue(json(500, "{\"error\": \"internal\", \"message\": \"oops\"}"));
        PairingSession s = newSession();
        assertEquals(List.of(State.REQUESTING, State.FAILED), runToEnd(s));
        assertEquals(PairingSession.Failure.PC_ERROR, s.failure());
        assertEquals("internal", s.failureCode());
        assertTrue(s.error().contains("HTTP 500"));
    }

    @Test
    public void requestFailureByStatus() {
        assertEquals(PairingSession.Failure.BUSY,
                PairingSession.requestFailure(new LinkException(409, "conflict", "busy")));
        assertEquals(PairingSession.Failure.REFUSED,
                PairingSession.requestFailure(new LinkException(401, "unauthorized", "no")));
        assertEquals(PairingSession.Failure.PC_ERROR,
                PairingSession.requestFailure(new LinkException(503, "unavailable", "down")));
        assertEquals(PairingSession.Failure.PC_ERROR,
                PairingSession.requestFailure(LinkException.badResponse("not JSON")));
    }

    @Test
    public void codeFallsBackToTheHttpStatus() {
        assertEquals("forbidden", PairingSession.codeOf(new LinkException(403, "forbidden", "no")));
        assertEquals("503", PairingSession.codeOf(new LinkException(503, null, "down")));
        assertEquals("502", PairingSession.codeOf(new LinkException(502, "", "down")));
    }

    @Test
    public void lostPollsFail() throws Exception {
        server.enqueue(ticket(300).setSocketPolicy(SocketPolicy.DISCONNECT_AT_END));
        for (int i = 0; i < 4 * PairingSession.MAX_CONSECUTIVE_POLL_ERRORS; i++) {
            server.enqueue(new MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AT_START));
        }
        PairingSession s = newSession();
        assertEquals(State.FAILED, last(runToEnd(s)));
        assertEquals(s.error(), PairingSession.Failure.LOST, s.failure());
        assertNull(s.failureCode());
    }

    @Test
    public void transientPollErrorsAreRetried() throws Exception {
        server.enqueue(ticket(300));
        server.enqueue(new MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AT_START));
        server.enqueue(json(500, "{\"error\": \"internal\", \"message\": \"oops\"}"));
        server.enqueue(json(200, "{\"status\": \"approved\", \"token\": \"t0k3n\"}"));
        PairingSession s = newSession();
        assertEquals(State.APPROVED, last(runToEnd(s)));
        assertEquals("t0k3n", s.token());
    }

    @Test
    public void tooManyPollErrorsFail() throws Exception {
        server.enqueue(ticket(300));
        for (int i = 0; i < PairingSession.MAX_CONSECUTIVE_POLL_ERRORS; i++) {
            server.enqueue(json(500, "{\"error\": \"internal\", \"message\": \"oops\"}"));
        }
        PairingSession s = newSession();
        assertEquals(State.FAILED, last(runToEnd(s)));
        assertEquals(1 + PairingSession.MAX_CONSECUTIVE_POLL_ERRORS, server.getRequestCount());
        assertEquals(PairingSession.Failure.PC_ERROR, s.failure());
        assertEquals("internal", s.failureCode());
    }

    @Test
    public void cancelStopsPolling() throws Exception {
        server.enqueue(ticket(300));
        for (int i = 0; i < 100; i++) server.enqueue(json(200, "{\"status\": \"pending\"}"));
        PairingSession s = newSession();
        s.start();
        assertEquals(State.REQUESTING, transitions.poll(5, TimeUnit.SECONDS));
        assertEquals(State.WAITING, transitions.poll(5, TimeUnit.SECONDS));
        s.cancel();
        assertEquals(State.CANCELLED, transitions.poll(5, TimeUnit.SECONDS));
        Thread.sleep(100);
        int count = server.getRequestCount();
        Thread.sleep(200);
        assertEquals(count, server.getRequestCount());
        assertEquals(State.CANCELLED, s.state());
    }

    @Test(expected = IllegalStateException.class)
    public void cannotStartTwice() {
        server.enqueue(ticket(300));
        PairingSession s = newSession();
        s.start();
        s.start();
    }

    private static State last(List<State> l) {
        return l.get(l.size() - 1);
    }
}

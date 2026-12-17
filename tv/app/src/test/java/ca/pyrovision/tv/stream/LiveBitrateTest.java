package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertTrue;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.Executor;

import okhttp3.OkHttpClient;
import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;
import okhttp3.mockwebserver.RecordedRequest;

public class LiveBitrateTest {
    private MockWebServer server;
    private LiveBitrate live;
    private final List<Runnable> queued = new ArrayList<>();
    private final Executor direct = Runnable::run;
    private final BitrateUnits units = BitrateUnits.forSession(false, 40000, 2);

    @Before
    public void setUp() throws Exception {
        server = new MockWebServer();
        server.start();
        live = new LiveBitrate(new LiveBitrate.HttpEndpoint(new OkHttpClient(), server.url("/"),
                "0123456789ABCDEF"), direct);
    }

    @After
    public void tearDown() throws Exception {
        server.shutdown();
    }

    private static String ok(int applied) {
        return "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"200\"><bitrate>"
                + applied + "</bitrate></root>";
    }

    private static String err(int code, String msg) {
        return "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"" + code
                + "\" status_message=\"" + msg + "\"><bitrate>0</bitrate></root>";
    }

    private static final String CAPS = "{\"supported\":false,\"version\":1,\"features\":[\"runtime_bitrate\"]}";

    private LiveBitrate.Result last;
    private int lastEnc;

    private void apply(int ask) {
        live.apply(ask, units, (a, enc, r) -> {
            last = r;
            lastEnc = enc;
        });
    }

    @Test
    public void capabilitiesWithRuntimeBitrateMeanUsableEvenWhenSupportedIsFalse() throws Exception {
        server.enqueue(new MockResponse().setBody(CAPS));
        live.checkCapabilities(null);
        assertEquals(LiveBitrate.Support.YES, live.support());
        assertTrue(live.usable());
        RecordedRequest r = server.takeRequest();
        assertEquals("/api/abr/capabilities", r.getRequestUrl().encodedPath());
        assertEquals("0123456789ABCDEF", r.getRequestUrl().queryParameter("uniqueid"));
    }

    @Test
    public void olderEngineWithoutTheEndpointFallsBack() {
        server.enqueue(new MockResponse().setResponseCode(404));
        live.checkCapabilities(null);
        assertEquals(LiveBitrate.Support.NO, live.support());
        assertFalse(live.usable());
    }

    @Test
    public void capabilitiesWithoutTheFeatureMeanNo() {
        server.enqueue(new MockResponse().setBody("{\"supported\":true,\"features\":[]}"));
        live.checkCapabilities(null);
        assertEquals(LiveBitrate.Support.NO, live.support());
    }

    @Test
    public void unauthorizedMeansNo() {
        server.enqueue(new MockResponse().setResponseCode(401));
        live.checkCapabilities(null);
        assertEquals(LiveBitrate.Support.NO, live.support());
    }

    @Test
    public void sendsTheEncoderRateNotTheWireAsk() throws Exception {
        server.enqueue(new MockResponse().setBody(CAPS));
        live.checkCapabilities(null);
        server.takeRequest();
        server.enqueue(new MockResponse().setBody(ok(30988)));
        apply(40000);
        RecordedRequest r = server.takeRequest();
        assertEquals("/bitrate", r.getRequestUrl().encodedPath());
        assertEquals("30988", r.getRequestUrl().queryParameter("bitrate"));
        assertEquals(LiveBitrate.Outcome.APPLIED, last.outcome);
        assertEquals(30988, last.appliedEncKbps);
        assertEquals(30988, lastEnc);
    }

    @Test
    public void aClampIsALimitWithTheAppliedRate() {
        server.enqueue(new MockResponse().setBody(ok(25000)));
        apply(40000);
        assertEquals(LiveBitrate.Outcome.LIMITED, last.outcome);
        assertEquals(25000, last.appliedEncKbps);
        assertEquals(0, live.failures());
    }

    @Test
    public void pacingRejectIsALimitNotAFailure() {
        server.enqueue(new MockResponse().setBody(err(400,
                "Requested bitrate cannot fit the configured video pacing ceiling with FEC and packet headers")));
        apply(100000);
        assertEquals(LiveBitrate.Outcome.LIMITED, last.outcome);
        assertEquals(0, last.appliedEncKbps);
        assertEquals(0, live.failures());
    }

    @Test
    public void threeFailuresInARowGiveUp() {
        server.enqueue(new MockResponse().setBody(CAPS));
        live.checkCapabilities(null);
        server.enqueue(new MockResponse().setBody(err(404, "No active session for this client")));
        apply(32000);
        assertEquals(LiveBitrate.Outcome.FAILED, last.outcome);
        assertEquals(404, last.status);
        assertTrue(live.usable());
        server.enqueue(new MockResponse().setBody(err(403, "Permission denied")));
        apply(32000);
        assertTrue(live.usable());
        server.enqueue(new MockResponse().setResponseCode(500));
        apply(32000);
        assertEquals(LiveBitrate.Outcome.FAILED, last.outcome);
        assertFalse(live.usable());
    }

    @Test
    public void aSuccessResetsTheFailureCount() {
        server.enqueue(new MockResponse().setBody(CAPS));
        live.checkCapabilities(null);
        server.enqueue(new MockResponse().setResponseCode(500));
        apply(32000);
        server.enqueue(new MockResponse().setResponseCode(500));
        apply(32000);
        server.enqueue(new MockResponse().setBody(ok(24588)));
        apply(32000);
        assertEquals(0, live.failures());
        assertTrue(live.usable());
    }

    @Test
    public void onlyOneCallInFlightAndTheNewestWaitingWins() {
        LiveBitrate q = new LiveBitrate(new LiveBitrate.Endpoint() {
            @Override public String capabilities() { return CAPS; }
            @Override public String setBitrate(int enc) { return ok(enc); }
        }, queued::add);
        List<Integer> applied = new ArrayList<>();
        q.apply(40000, units, (a, e, r) -> applied.add(a));
        q.apply(32000, units, (a, e, r) -> applied.add(a));
        q.apply(25500, units, (a, e, r) -> applied.add(a));
        assertEquals(1, queued.size());
        queued.remove(0).run();
        assertEquals(1, queued.size());
        queued.remove(0).run();
        assertEquals(0, queued.size());
        assertEquals(List.of(40000, 25500), applied);
    }

    @Test
    public void parsesEngineXml() {
        LiveBitrate.Result r = LiveBitrate.parseSetBitrate(ok(30988), 30988);
        assertEquals(LiveBitrate.Outcome.APPLIED, r.outcome);
        r = LiveBitrate.parseSetBitrate("<root>nonsense</root>", 1);
        assertEquals(LiveBitrate.Outcome.FAILED, r.outcome);
        r = LiveBitrate.parseSetBitrate(err(404, "No active session for this client"), 1);
        assertNotNull(r.message);
        assertEquals(404, r.status);
    }

    @Test
    public void seamlessCodecsComeFromTheEngine() throws Exception {
        server.enqueue(new MockResponse().setBody("{\"supported\":false,\"version\":1,\"features\":[\"runtime_bitrate\"],"
                + "\"seamless_runtime_bitrate\":[\"pyrowave\",\"h264\",\"hevc\",\"av1\"]}"));
        live.checkCapabilities(null);
        assertTrue(live.usable());
        assertTrue(live.seamless("av1"));
        assertTrue(live.seamless("hevc"));
        assertTrue(live.seamless("h264"));
        assertFalse(live.seamless(null));
    }

    @Test
    public void onlyPyroWaveIsSeamlessWhenTheEngineSaysSo() throws Exception {
        server.enqueue(new MockResponse().setBody("{\"supported\":false,\"version\":1,\"features\":[\"runtime_bitrate\"],"
                + "\"seamless_runtime_bitrate\":[\"pyrowave\"]}"));
        live.checkCapabilities(null);
        assertTrue(live.usable());
        assertTrue(live.seamless("pyrowave"));
        assertFalse(live.seamless("av1"));
        assertFalse(live.seamless("hevc"));
    }

    @Test
    public void olderEngineIsSeamlessOnlyForPyroWave() throws Exception {
        server.enqueue(new MockResponse().setBody(CAPS));
        live.checkCapabilities(null);
        assertTrue(live.usable());
        assertTrue(live.seamless("pyrowave"));
        assertFalse(live.seamless("av1"));
        assertFalse(live.seamless("hevc"));
        assertFalse(live.seamless("h264"));
    }

    @Test
    public void parseSeamlessToleratesJunk() {
        assertEquals(null, LiveBitrate.parseSeamless("not json"));
        assertEquals(null, LiveBitrate.parseSeamless(CAPS));
        assertEquals(0, LiveBitrate.parseSeamless("{\"seamless_runtime_bitrate\":[]}").size());
    }
}

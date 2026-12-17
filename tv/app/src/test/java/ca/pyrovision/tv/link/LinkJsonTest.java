package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.json.JSONObject;
import org.junit.Test;

import ca.pyrovision.tv.link.LinkModels.Event;
import ca.pyrovision.tv.link.LinkModels.Hello;
import ca.pyrovision.tv.link.LinkModels.PairPoll;
import ca.pyrovision.tv.link.LinkModels.PairTicket;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;
import ca.pyrovision.tv.link.LinkModels.Status;

public class LinkJsonTest {
    static final String STATUS_STREAMING = "{\n" +
            "  \"streaming\": true,\n" +
            "  \"engine\": {\"running\": true, \"version\": \"2026.914.233613-pyrovision.1\", \"state\": \"running\"},\n" +
            "  \"source\": {\"kind\": \"display\", \"id\": \"edid:GSM:LG ULTRAGEAR:000NTXX00000\"},\n" +
            "  \"session\": {\n" +
            "    \"client_name\": \"Living room Fire TV\",\n" +
            "    \"app\": \"Desktop\",\n" +
            "    \"width\": 1920, \"height\": 1080, \"fps\": 60,\n" +
            "    \"codec\": \"hevc\", \"bitrate_kbps\": 30988\n" +
            "  },\n" +
            "  \"latency_ms\": {\"host_avg\": 2.57, \"host_max\": 4.9},\n" +
            "  \"health\": \"good\"\n" +
            "}";

    static final String STATUS_IDLE = "{\"streaming\": false, \"engine\": {\"running\": true, \"version\": \"x\"}," +
            " \"source\": null, \"session\": null, \"latency_ms\": null, \"health\": \"unknown\"}";

    static final String SOURCES = "{\n" +
            "  \"displays\": [\n" +
            "    {\"id\": \"edid:GSM:LG ULTRAGEAR:000NTXX00000\", \"name\": \"Big LG\",\n" +
            "     \"connector\": \"DP-1\", \"width\": 2560, \"height\": 1440, \"refresh\": 165.0,\n" +
            "     \"active\": true, \"thumbnail\": \"/v1/thumbnails/display/edid%3AGSM%3ALG%20ULTRAGEAR%3A000NTXX00000\"}\n" +
            "  ],\n" +
            "  \"programs\": [\n" +
            "    {\"id\": \"win:0x55d1c2a0\", \"title\": \"Star Wars Episode I: Racer\", \"app\": \"steam_app_808910\",\n" +
            "     \"active\": false, \"thumbnail\": \"/v1/thumbnails/program/win%3A0x55d1c2a0\"}\n" +
            "  ],\n" +
            "  \"screen\": {\"width\": 1920, \"height\": 1080, \"refresh\": 120,\n" +
            "             \"presets\": [[1280, 720], [1920, 1080], [2560, 1440], [3840, 2160]]}\n" +
            "}";

    @Test
    public void parsesHello() throws Exception {
        Hello h = LinkJson.hello("{\"api\": 1, \"id\": \"5f0c-uuid\", \"name\": \"gaming-pc\", \"version\": \"0.1.0\"}");
        assertEquals(1, h.api);
        assertEquals("5f0c-uuid", h.id);
        assertEquals("gaming-pc", h.name);
        assertEquals("0.1.0", h.version);
    }

    @Test(expected = LinkException.class)
    public void helloWithoutIdIsRejected() throws Exception {
        LinkJson.hello("{\"api\": 1, \"name\": \"gaming-pc\"}");
    }

    @Test(expected = LinkException.class)
    public void garbageIsRejected() throws Exception {
        LinkJson.status("<html>not json</html>");
    }

    @Test
    public void parsesPairing() throws Exception {
        PairTicket t = LinkJson.pairTicket("{\"request_id\": \"b2f1\", \"code\": \"4821\", \"expires_in\": 300}");
        assertEquals("b2f1", t.requestId);
        assertEquals("4821", t.code);
        assertEquals(300, t.expiresInSec);

        assertEquals(PairPoll.PENDING, LinkJson.pairPoll("{\"status\": \"pending\"}").status);
        assertEquals(PairPoll.DENIED, LinkJson.pairPoll("{\"status\": \"denied\"}").status);
        assertEquals(PairPoll.EXPIRED, LinkJson.pairPoll("{\"status\": \"expired\"}").status);
        PairPoll ok = LinkJson.pairPoll("{\"status\": \"approved\", \"token\": \"" + hex64() + "\"}");
        assertEquals(PairPoll.APPROVED, ok.status);
        assertEquals(hex64(), ok.token);
    }

    @Test
    public void approvedWithoutTokenIsAnError() {
        try {
            LinkJson.pairPoll("{\"status\": \"approved\"}");
            fail();
        } catch (LinkException e) {
            assertEquals("bad_response", e.code);
        }
    }

    @Test
    public void parsesStreamingStatus() throws Exception {
        Status s = LinkJson.status(STATUS_STREAMING);
        assertTrue(s.streaming);
        assertTrue(s.engineRunning);
        assertEquals(Status.ENGINE_RUNNING, s.engineState);
        assertFalse(s.engineRestarting());
        assertEquals("2026.914.233613-pyrovision.1", s.engineVersion);
        assertEquals(new SourceRef("display", "edid:GSM:LG ULTRAGEAR:000NTXX00000"), s.source);
        assertTrue(s.source.isDisplay());
        assertEquals("Living room Fire TV", s.session.clientName);
        assertEquals("Desktop", s.session.app);
        assertEquals(1920, s.session.width);
        assertEquals(1080, s.session.height);
        assertEquals(60, s.session.fps);
        assertEquals("hevc", s.session.codec);
        assertEquals(30988, s.session.bitrateKbps);
        assertEquals(2.57, s.hostAvgMs, 1e-9);
        assertEquals(4.9, s.hostMaxMs, 1e-9);
        assertTrue(s.hasHostLatency());
        assertEquals(Status.HEALTH_GOOD, s.health);
    }

    @Test
    public void parsesTheEngineStateOfAV19Host() throws Exception {
        Status s = LinkJson.status("{\"streaming\": false, \"engine\": {\"running\": false, \"version\": null,"
                + " \"state\": \"restarting\"}, \"source\": null, \"session\": null, \"latency_ms\": null,"
                + " \"health\": \"unknown\", \"sessions\": []}");
        assertFalse(s.engineRunning);
        assertEquals(Status.ENGINE_RESTARTING, s.engineState);
        assertTrue(s.engineRestarting());
        assertNull(s.engineVersion);

        s = LinkJson.status("{\"streaming\": false, \"engine\": {\"running\": false, \"version\": null,"
                + " \"state\": \"unreachable\"}, \"health\": \"unknown\"}");
        assertFalse(s.engineRunning);
        assertEquals(Status.ENGINE_UNREACHABLE, s.engineState);
        assertFalse(s.engineRestarting());

        s = LinkJson.status("{\"streaming\": false, \"engine\": {\"running\": false, \"state\": \"stopped\"},"
                + " \"health\": \"unknown\"}");
        assertEquals(Status.ENGINE_STOPPED, s.engineState);
        assertFalse(s.engineRestarting());

        s = LinkJson.status("{\"streaming\": false, \"engine\": {\"running\": false, \"state\": \"updating\"}}");
        assertEquals("updating", s.engineState);
        assertFalse(s.engineRestarting());
    }

    @Test
    public void anUnreachableEnginesNullVersionIsUnknown() throws Exception {
        assertNull(LinkJson.status("{\"streaming\": false, \"engine\": {\"running\": false, \"version\": null,"
                + " \"state\": \"unreachable\"}}").engineVersion);
        assertNull(LinkJson.status("{\"streaming\": false, \"engine\": {\"running\": false, \"version\": \"\"}}")
                .engineVersion);
        assertNull(LinkJson.status("{\"streaming\": false, \"engine\": {\"running\": false}}").engineVersion);
        assertNull(LinkJson.status("{\"streaming\": false}").engineVersion);
        assertEquals("r17", LinkJson.status("{\"engine\": {\"running\": true, \"version\": \"r17\"}}").engineVersion);
    }

    @Test
    public void aV18HostHasNoEngineState() throws Exception {
        Status s = LinkJson.status(STATUS_IDLE);
        assertTrue(s.engineRunning);
        assertNull(s.engineState);
        assertFalse(s.engineRestarting());
        s = LinkJson.status("{\"streaming\": false}");
        assertFalse(s.engineRunning);
        assertNull(s.engineState);
        s = LinkJson.status("{\"streaming\": false, \"engine\": {\"running\": false, \"state\": null}}");
        assertNull(s.engineState);
        assertFalse(s.engineRestarting());
    }

    @Test
    public void parsesSessionsOfAV17Host() throws Exception {
        Status s = LinkJson.status("{\"streaming\": true, \"engine\": {\"running\": true}, \"source\": null,"
                + " \"session\": null, \"latency_ms\": {\"host_avg\": 2.57, \"host_max\": 4.9}, \"health\": \"good\","
                + " \"sessions\": [{\"client_name\": \"Living room Fire TV\", \"width\": 1920, \"height\": 1080,"
                + " \"fps\": 60, \"codec\": \"hevc\", \"bitrate_kbps\": 30988,"
                + " \"host_latency_ms\": {\"host_avg\": 2.57, \"host_max\": 4.9}, \"client\": null, \"you\": true},"
                + " {\"client_name\": \"Phone\", \"width\": 2560, \"height\": 1440, \"fps\": 60,"
                + " \"codec\": \"pyrowave\", \"bitrate_kbps\": 198732, \"host_latency_ms\": null, \"you\": false}]}");
        assertEquals(2, s.sessions.size());
        assertEquals(2, s.deviceCount());
        assertEquals("Living room Fire TV", s.own().clientName);
        assertEquals(2.57, s.own().hostAvgMs, 1e-9);
        assertEquals("pyrowave", s.sessions.get(1).codec);
        assertTrue(Double.isNaN(s.sessions.get(1).hostAvgMs));
        assertEquals(java.util.Collections.singletonList("Phone"), s.otherNames());
        Status old = LinkJson.status(STATUS_STREAMING);
        assertNull(old.sessions);
        assertNull(old.own());
        assertEquals(1, old.deviceCount());
    }

    @Test
    public void quitBodies() throws Exception {
        assertEquals("{}", LinkJson.quitBody(false));
        assertTrue(new JSONObject(LinkJson.quitBody(true)).getBoolean("all"));
        assertEquals("device", LinkJson.quitEnded("{\"ended\": \"device\"}"));
        assertEquals("none", LinkJson.quitEnded("{\"ended\": \"none\"}"));
        assertEquals("all", LinkJson.quitEnded("{}"));
        assertEquals("all", LinkJson.quitEnded(""));
    }

    @Test
    public void parsesIdleStatusWithNulls() throws Exception {
        Status s = LinkJson.status(STATUS_IDLE);
        assertFalse(s.streaming);
        assertNull(s.source);
        assertNull(s.session);
        assertFalse(s.hasHostLatency());
        assertEquals(Status.HEALTH_UNKNOWN, s.health);
    }

    @Test
    public void parsesSources() throws Exception {
        Sources s = LinkJson.sources(SOURCES);
        assertEquals(1, s.displays.size());
        LinkModels.Display d = s.displays.get(0);
        assertEquals("edid:GSM:LG ULTRAGEAR:000NTXX00000", d.id);
        assertEquals("Big LG", d.name);
        assertEquals("", d.model);
        assertEquals("DP-1", d.connector);
        assertEquals(2560, d.width);
        assertEquals(1440, d.height);
        assertEquals(165.0, d.refresh, 1e-9);
        assertTrue(d.active);
        assertEquals("/v1/thumbnails/display/edid%3AGSM%3ALG%20ULTRAGEAR%3A000NTXX00000", d.thumbnail);

        assertEquals(1, s.programs.size());
        LinkModels.Program p = s.programs.get(0);
        assertEquals("win:0x55d1c2a0", p.id);
        assertEquals("Star Wars Episode I: Racer", p.title);
        assertEquals("Star Wars Episode I: Racer", p.name);
        assertEquals("steam_app_808910", p.app);
        assertFalse(p.active);
        assertEquals(new SourceRef("program", "win:0x55d1c2a0"), p.ref());

        assertNotNull(s.screen);
        assertEquals(1920, s.screen.width);
        assertEquals(120.0, s.screen.refresh, 1e-9);
        assertEquals(4, s.screen.presets.size());
        assertEquals(3840, s.screen.presets.get(3)[0]);
        assertEquals(2160, s.screen.presets.get(3)[1]);

        assertEquals("Big LG", s.nameOf(d.ref()));
        assertEquals("Star Wars Episode I: Racer", s.nameOf(p.ref()));
        assertNull(s.nameOf(new SourceRef("program", "gone")));
    }

    static final String SOURCES_V110 = "{\n" +
            "  \"displays\": [\n" +
            "    {\"id\": \"edid:giga\", \"name\": \"Monitor 1\", \"connector\": \"DP-1\", \"width\": 2560,\n" +
            "     \"height\": 1440, \"refresh\": 59.94, \"active\": false},\n" +
            "    {\"id\": \"edid:lg\", \"name\": \"Monitor 2\", \"connector\": \"DP-2\", \"width\": 2560,\n" +
            "     \"height\": 1440, \"refresh\": 59.94, \"active\": false}\n" +
            "  ],\n" +
            "  \"programs\": [],\n" +
            "  \"screen\": {\"width\": 1920, \"height\": 1080, \"refresh\": 120,\n" +
            "             \"presets\": [[1280, 720], [1920, 1080], [2560, 1440], [3840, 2160]],\n" +
            "             \"active\": true, \"mode\": {\"width\": 2496, \"height\": 1664, \"refresh\": 240},\n" +
            "             \"policy\": \"match\"}\n" +
            "}";

    @Test
    public void parsesTheScreenFromV110() throws Exception {
        Sources s = LinkJson.sources(SOURCES_V110);
        assertTrue(s.offersScreen());
        assertTrue(s.screen.v110);
        assertTrue(s.screen.active);
        assertNotNull(s.screen.mode);
        assertEquals(2496, s.screen.mode.width);
        assertEquals(1664, s.screen.mode.height);
        assertEquals(240.0, s.screen.mode.refresh, 1e-9);
        assertEquals(LinkModels.Screen.POLICY_MATCH, s.screen.policy);
        assertEquals(1920, s.screen.width);
        assertEquals(120.0, s.screen.refresh, 1e-9);
        assertEquals(4, s.screen.presets.size());
        for (LinkModels.Display d : s.displays) assertFalse(d.active);
    }

    @Test
    public void theScreenOffAndEveryPolicy() throws Exception {
        for (String policy : new String[]{"match", "fixed", "monitor"}) {
            Sources s = LinkJson.sources("{\"displays\": [], \"screen\": {\"width\": 1920, \"height\": 1080,"
                    + " \"refresh\": 120, \"active\": false, \"mode\": null, \"policy\": \"" + policy + "\"}}");
            assertTrue(s.offersScreen());
            assertFalse(s.screen.active);
            assertNull(s.screen.mode);
            assertEquals(policy, s.screen.policy);
        }
        Sources s = LinkJson.sources("{\"screen\": {\"active\": true, \"policy\": \"mirror\","
                + " \"mode\": {\"width\": 0, \"height\": 1080, \"refresh\": 60}}}");
        assertTrue(s.offersScreen());
        assertNull(s.screen.policy);
        assertNull(s.screen.mode);
        assertTrue(LinkJson.sources("{\"screen\": {\"policy\": \"monitor\"}}").offersScreen());
    }

    @Test
    public void aV19HostHasNoScreenSource() throws Exception {
        Sources s = LinkJson.sources(SOURCES);
        assertFalse(s.offersScreen());
        assertFalse(s.screen.v110);
        assertFalse(s.screen.active);
        assertNull(s.screen.mode);
        assertNull(s.screen.policy);
        assertFalse(LinkJson.sources("{\"displays\": []}").offersScreen());
        assertFalse(Sources.empty().offersScreen());
    }

    @Test
    public void theScreenAsASource() throws Exception {
        Status st = LinkJson.status("{\"streaming\": true, \"engine\": {\"running\": true},"
                + " \"source\": {\"kind\": \"screen\"}}");
        assertEquals(SourceRef.screen(), st.source);
        assertTrue(st.source.isScreen());
        assertFalse(st.source.isDisplay());
        st = LinkJson.status("{\"streaming\": true, \"source\": {\"kind\": \"screen\", \"id\": \"PYRO-1\"}}");
        assertEquals(SourceRef.screen(), st.source);
        Event e = LinkJson.event("{\"type\": \"source_changed\", \"source\": {\"kind\": \"screen\", \"id\": null},"
                + " \"live\": true}");
        assertEquals(SourceRef.screen(), e.source);
        assertTrue(e.live);
        assertEquals(SourceRef.screen(), LinkJson.selectResult(200, "{\"source\": {\"kind\": \"screen\"}, \"devices\": 1}").source);
        JSONObject body = new JSONObject(LinkJson.selectBody(SourceRef.screen()));
        assertEquals("screen", body.getString("kind"));
        assertEquals(1, body.length());
        body = new JSONObject(LinkJson.selectBody(new SourceRef("display", "edid:lg")));
        assertEquals("edid:lg", body.getString("id"));
        LinkException refused = LinkJson.error(400, "{\"error\": \"bad_request\", \"message\": \"unknown kind\"}");
        assertTrue(refused.isBadRequest());
        assertFalse(LinkJson.error(404, "{}").isBadRequest());
    }

    @Test
    public void theScreenInItsDisplayFormIsTheScreen() throws Exception {
        Status st = LinkJson.status("{\"streaming\": true, \"engine\": {\"running\": true},"
                + " \"source\": {\"kind\": \"display\", \"id\": \"screen\"}}");
        assertEquals(SourceRef.screen(), st.source);
        assertTrue(st.source.isScreen());
        assertFalse(st.source.isDisplay());
        Event e = LinkJson.event("{\"type\": \"source_changed\", \"source\": {\"kind\": \"display\", \"id\": \"screen\"},"
                + " \"live\": true}");
        assertEquals(SourceRef.screen(), e.source);
        assertEquals(SourceRef.screen(),
                LinkJson.selectResult(200, "{\"source\": {\"kind\": \"display\", \"id\": \"screen\"}}").source);
        assertEquals("{\"kind\":\"screen\"}", LinkJson.selectBody(st.source));
        st = LinkJson.status("{\"streaming\": true, \"source\": {\"kind\": \"display\", \"id\": \"edid:lg\"}}");
        assertTrue(st.source.isDisplay());
        st = LinkJson.status("{\"streaming\": true, \"source\": {\"kind\": \"program\", \"id\": \"screen\"}}");
        assertEquals(new SourceRef("program", "screen"), st.source);
    }

    @Test
    public void clientDisplayBody() throws Exception {
        LinkModels.ClientDisplay d = new LinkModels.ClientDisplay();
        d.panelWidth = 3840;
        d.panelHeight = 2160;
        d.panelRefresh = 60.0;
        d.hdr = true;
        d.streamWidth = 1920;
        d.streamHeight = 1080;
        d.streamFps = 60;
        d.pcScreen = "match";
        JSONObject o = new JSONObject(LinkJson.clientDisplayBody(d));
        JSONObject panel = o.getJSONObject("panel");
        assertEquals(3840, panel.getInt("width"));
        assertEquals(2160, panel.getInt("height"));
        assertEquals(60.0, panel.getDouble("refresh"), 1e-9);
        assertTrue(o.getBoolean("hdr"));
        assertTrue(o.isNull("vrr"));
        JSONObject stream = o.getJSONObject("stream");
        assertEquals(1920, stream.getInt("width"));
        assertEquals(1080, stream.getInt("height"));
        assertEquals(60, stream.getInt("fps"));
        assertEquals("match", o.getString("pc_screen"));
        assertFalse(o.has("desktop"));
        assertTrue(LinkJson.status("{\"streaming\": false, \"engine_makes_screen\": true}").engineMakesScreen);
        assertFalse(LinkJson.status("{\"streaming\": false}").engineMakesScreen);
        d.desktop = "monitors";
        assertEquals("monitors", new JSONObject(LinkJson.clientDisplayBody(d)).getString("desktop"));
        o = new JSONObject(LinkJson.clientDisplayBody(new LinkModels.ClientDisplay()));
        assertTrue(o.isNull("panel"));
        assertTrue(o.isNull("hdr"));
        assertTrue(o.isNull("stream"));
        assertTrue(o.isNull("pc_screen"));
    }

    @Test
    public void parsesAppAndMonitorNamesFromV12() throws Exception {
        Sources s = LinkJson.sources("{\"displays\": [{\"id\": \"d1\", \"name\": \"Monitor 2\","
                + " \"model\": \"LG UltraGear\", \"connector\": \"DP-1\", \"width\": 2560, \"height\": 1440}],"
                + " \"programs\": [{\"id\": \"w1\", \"name\": \"Discord\","
                + " \"title\": \"#politics | Pub Light - Discord\", \"app\": \"discord\"}]}");
        LinkModels.Display d = s.displays.get(0);
        assertEquals("Monitor 2", d.name);
        assertEquals("LG UltraGear", d.model);
        LinkModels.Program p = s.programs.get(0);
        assertEquals("Discord", p.name);
        assertEquals("#politics | Pub Light - Discord", p.title);
        assertEquals("Discord", s.nameOf(p.ref()));
    }

    @Test
    public void sourcesToleratesMissingSectionsAndExtraFields() throws Exception {
        Sources s = LinkJson.sources("{\"displays\": [], \"future_field\": 3}");
        assertTrue(s.displays.isEmpty());
        assertTrue(s.programs.isEmpty());
        assertNull(s.screen);
    }

    @Test
    public void parsesEvents() {
        Event e = LinkJson.event("{\"type\": \"sources\"}");
        assertEquals(Event.TYPE_SOURCES, e.type);

        e = LinkJson.event("{\"type\": \"status\", \"status\": " + STATUS_STREAMING + "}");
        assertEquals(Event.TYPE_STATUS, e.type);
        assertEquals(2.57, e.status.hostAvgMs, 1e-9);

        e = LinkJson.event("{\"type\": \"source_changed\", \"source\": {\"kind\": \"program\", \"id\": \"win:1\"}, \"live\": true}");
        assertEquals(Event.TYPE_SOURCE_CHANGED, e.type);
        assertEquals(new SourceRef("program", "win:1"), e.source);
        assertTrue(e.live);

        e = LinkJson.event("{\"type\": \"source_changed\", \"source\": {\"kind\": \"display\", \"id\": \"d\"}, \"live\": false}");
        assertFalse(e.live);

        assertEquals(Event.TYPE_UNPAIRED, LinkJson.event("{\"type\": \"unpaired\"}").type);
        assertEquals("something_new", LinkJson.event("{\"type\": \"something_new\"}").type);
        assertNull(LinkJson.event("not json"));
    }

    @Test
    public void parsesErrors() {
        LinkException e = LinkJson.error(409, "{\"error\": \"no_session\", \"message\": \"nothing is streaming\"}");
        assertEquals(409, e.httpStatus);
        assertEquals("no_session", e.code);
        assertTrue(e.isNoSession());
        assertEquals("nothing is streaming", e.getMessage());

        e = LinkJson.error(401, "");
        assertEquals("unauthorized", e.code);
        assertTrue(e.isUnauthorized());

        e = LinkJson.error(502, "Bad Gateway");
        assertEquals("internal", e.code);
        assertEquals("Bad Gateway", e.getMessage());
    }

    @Test
    public void buildsRequestBodies() throws Exception {
        JSONObject o = new JSONObject(LinkJson.pairRequestBody("dev-1", "Living room \"Fire\" TV"));
        assertEquals("dev-1", o.getString("device_id"));
        assertEquals("Living room \"Fire\" TV", o.getString("device_name"));

        o = new JSONObject(LinkJson.selectBody(new SourceRef("display", "edid:A:B C:1")));
        assertEquals("display", o.getString("kind"));
        assertEquals("edid:A:B C:1", o.getString("id"));

        assertEquals("", new JSONObject(LinkJson.renameBody("")).getString("name"));
    }

    static final String STATUS_WITH_CLIENT = "{\"streaming\": true, \"engine\": {\"running\": true}," +
            " \"latency_ms\": {\"host_avg\": 2.57, \"host_max\": 4.9}," +
            " \"client\": {\"device_name\": \"Living room Fire TV\", \"network_ms\": 1.0," +
            " \"network_var_ms\": 0.5, \"decode_ms\": 2.7, \"frames_dropped_pct\": 0.0," +
            " \"bitrate_kbps\": 40000, \"later_field\": 1}, \"health\": \"good\"}";

    @Test
    public void parsesTheOptionalClientObject() throws Exception {
        Status s = LinkJson.status(STATUS_WITH_CLIENT);
        assertNotNull(s.client);
        assertEquals("Living room Fire TV", s.client.deviceName);
        assertEquals(1.0, s.client.networkMs, 1e-9);
        assertEquals(0.5, s.client.networkVarMs, 1e-9);
        assertEquals(2.7, s.client.decodeMs, 1e-9);
        assertEquals(0.0, s.client.framesDroppedPct, 1e-9);
        assertEquals(40000, s.client.bitrateKbps, 1e-9);

        assertNull(LinkJson.status(STATUS_STREAMING).client);
        assertNull(LinkJson.status(STATUS_IDLE).client);
        assertNull(LinkJson.status("{\"streaming\": true, \"client\": null}").client);

        Status partial = LinkJson.status("{\"streaming\": true, \"client\": {\"decode_ms\": 3.1, \"network_ms\": null}}");
        assertEquals(3.1, partial.client.decodeMs, 1e-9);
        assertTrue(Double.isNaN(partial.client.networkMs));
        assertNull(partial.client.deviceName);
    }

    @Test
    public void buildsV11RequestBodies() throws Exception {
        JSONObject o = new JSONObject(LinkJson.moonlightPinBody("0042", "Living room Fire TV"));
        assertEquals("0042", o.getString("pin"));
        assertEquals("Living room Fire TV", o.getString("name"));
        o = new JSONObject(LinkJson.moonlightPinBody("1234", null));
        assertFalse(o.has("name"));
        assertFalse(new JSONObject(LinkJson.moonlightPinBody("1234", "")).has("name"));

        o = new JSONObject(LinkJson.clientStatsBody(new LinkModels.ClientStats(1, 0.5, 2.7123, 0, 40000)));
        assertEquals(1.0, o.getDouble("network_ms"), 1e-9);
        assertEquals(0.5, o.getDouble("network_var_ms"), 1e-9);
        assertEquals(2.71, o.getDouble("decode_ms"), 1e-9);
        assertEquals(0.0, o.getDouble("frames_dropped_pct"), 1e-9);
        assertEquals(40000, o.getDouble("bitrate_kbps"), 1e-9);

        o = new JSONObject(LinkJson.clientStatsBody(new LinkModels.ClientStats(
                Double.NaN, Double.POSITIVE_INFINITY, Float.NaN, -1, Double.NaN)));
        assertTrue(o.isNull("network_ms"));
        assertTrue(o.isNull("network_var_ms"));
        assertTrue(o.isNull("decode_ms"));
        assertEquals(0.0, o.getDouble("frames_dropped_pct"), 1e-9);
        assertTrue(o.isNull("bitrate_kbps"));
        assertTrue(o.isNull("received_fps"));
        assertTrue(o.isNull("decoder"));
        assertTrue(o.isNull("wifi_rssi_dbm"));
        assertTrue(o.isNull("bitrate_control"));
    }

    @Test
    public void clientStatsV15() throws Exception {
        ca.pyrovision.tv.stream.PerfStats p = new ca.pyrovision.tv.stream.PerfStats(3, 1, 2.7f, 2.6f, 0f,
                59.9f, 59.8f, 1920, 1080, "OMX.amlogic.hevc.decoder.awesome2", 7);
        LinkModels.ClientStats s = p.toClientStats(44000, -52, "latency", 60f, "live");
        JSONObject o = new JSONObject(LinkJson.clientStatsBody(s));
        assertEquals(59.9, o.getDouble("received_fps"), 0.01);
        assertEquals(59.8, o.getDouble("rendered_fps"), 0.01);
        assertEquals("OMX.amlogic.hevc.decoder.awesome2", o.getString("decoder"));
        assertEquals(7, o.getInt("idr_count"));
        assertEquals(-52, o.getInt("wifi_rssi_dbm"));
        assertEquals("latency", o.getString("pacing"));
        assertEquals(60.0, o.getDouble("display_hz"), 1e-9);
        assertEquals("live", o.getString("bitrate_control"));
        assertEquals(44000, o.getDouble("bitrate_kbps"), 1e-9);

        p = new ca.pyrovision.tv.stream.PerfStats(3, 1, 2.7f, 2.6f, 0f, 60, 60, 1920, 1080, null);
        o = new JSONObject(LinkJson.clientStatsBody(p.toClientStats(0, Integer.MIN_VALUE, null, Float.NaN, "fixed")));
        assertTrue(o.isNull("wifi_rssi_dbm"));
        assertTrue(o.isNull("idr_count"));
        assertTrue(o.isNull("decoder"));
        assertTrue(o.isNull("display_hz"));

        JSONObject c = new JSONObject().put("device_name", "TV").put("wifi_rssi_dbm", -60)
                .put("decoder", "x").put("idr_count", 3).put("bitrate_control", "reconnect");
        LinkModels.ClientStats back = LinkJson.clientStats(c);
        assertEquals(-60, back.wifiRssiDbm, 1e-9);
        assertEquals("x", back.decoder);
        assertEquals(3, back.idrCount, 1e-9);
        assertEquals("reconnect", back.bitrateControl);
        assertTrue(Double.isNaN(back.receivedFps));
    }

    static String hex64() {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < 64; i++) sb.append("0123456789abcdef".charAt(i % 16));
        return sb.toString();
    }
}

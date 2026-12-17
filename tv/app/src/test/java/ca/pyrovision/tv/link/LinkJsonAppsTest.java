package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.junit.Test;

import ca.pyrovision.tv.link.LinkModels.App;
import ca.pyrovision.tv.link.LinkModels.Event;
import ca.pyrovision.tv.link.LinkModels.Launch;
import ca.pyrovision.tv.link.LinkModels.SelectResult;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;
import ca.pyrovision.tv.link.LinkModels.Status;

public class LinkJsonAppsTest {
    static final String SOURCES_V13 = "{\"displays\": [], \"programs\": ["
            + "{\"id\": \"win:0x9\", \"name\": \"Steam\", \"title\": \"Steam Big Picture\", \"app\": \"steam\", \"active\": true}],"
            + " \"apps\": ["
            + "{\"id\": \"app:7f3a\", \"name\": \"Steam Big Picture\", \"state\": \"running\", \"program\": \"win:0x9\","
            + "  \"icon\": \"/v1/thumbnails/app/app%3A7f3a\"},"
            + "{\"id\": \"app:0001\", \"name\": \"Firefox\", \"state\": \"stopped\", \"program\": null, \"icon\": null},"
            + "{\"id\": \"app:0002\"},"
            + "{\"name\": \"no id\"},"
            + "{\"id\": \"app:0003\", \"name\": \"Odd\", \"state\": \"exploding\", \"future\": 1}],"
            + " \"screen\": null}";

    @Test
    public void parsesApps() throws Exception {
        Sources s = LinkJson.sources(SOURCES_V13);
        assertEquals(4, s.apps.size());
        App a = s.apps.get(0);
        assertEquals("app:7f3a", a.id);
        assertEquals("Steam Big Picture", a.name);
        assertTrue(a.isRunning());
        assertEquals("win:0x9", a.program);
        assertEquals("/v1/thumbnails/app/app%3A7f3a", a.icon);
        assertEquals(new SourceRef("app", "app:7f3a"), a.ref());
        assertTrue(a.ref().isApp());
    }

    @Test
    public void missingAppFieldsFallBack() throws Exception {
        Sources s = LinkJson.sources(SOURCES_V13);
        App bare = s.apps.get(2);
        assertEquals("app:0002", bare.name);
        assertEquals(App.STOPPED, bare.state);
        assertNull(bare.program);
        assertNull(bare.icon);
        assertNull(s.apps.get(1).icon);
        assertEquals(App.STOPPED, s.apps.get(3).state);
    }

    @Test
    public void aV12HostHasNoApps() throws Exception {
        Sources s = LinkJson.sources("{\"displays\": [], \"programs\": []}");
        assertTrue(s.apps.isEmpty());
        assertTrue(Sources.empty().apps.isEmpty());
    }

    @Test
    public void namesOfApps() throws Exception {
        Sources s = LinkJson.sources(SOURCES_V13);
        assertEquals("Firefox", s.nameOf(new SourceRef("app", "app:0001")));
        assertNull(s.nameOf(new SourceRef("app", "app:gone")));
        assertEquals("Steam", s.nameOf(new SourceRef("program", "win:0x9")));
    }

    @Test
    public void anAppsWindowIsRememberedAsTheApp() throws Exception {
        Sources s = LinkJson.sources(SOURCES_V13);
        assertEquals(new SourceRef("app", "app:7f3a"), s.rememberable(new SourceRef("program", "win:0x9")));
        SourceRef other = new SourceRef("program", "win:0x77");
        assertEquals(other, s.rememberable(other));
        SourceRef display = new SourceRef("display", "d1");
        assertEquals(display, s.rememberable(display));
        assertNull(s.rememberable(null));
        assertEquals(other, Sources.empty().rememberable(other));
    }

    @Test
    public void parsesStatusLaunch() throws Exception {
        Status st = LinkJson.status("{\"streaming\": false, \"launch\": {\"app_id\": \"app:7f3a\","
                + " \"name\": \"Steam Big Picture\", \"state\": \"failed\","
                + " \"message\": \"Steam did not open a window within 60 s\", \"elapsed_s\": 60}}");
        assertNotNull(st.launch);
        assertEquals("app:7f3a", st.launch.appId);
        assertEquals(Launch.FAILED, st.launch.state);
        assertEquals("Steam did not open a window within 60 s", st.launch.message);
        assertEquals(60, st.launch.elapsedS);
        assertNull(LinkJson.status("{\"streaming\": false, \"launch\": null}").launch);
        assertNull(LinkJson.status("{\"streaming\": false}").launch);
        assertNull(LinkJson.status("{\"launch\": {\"state\": \"ready\"}}").launch);
    }

    @Test
    public void parsesLaunchEvent() {
        Event e = LinkJson.event("{\"type\": \"launch\", \"app_id\": \"app:7f3a\", \"state\": \"ready\", \"message\": null}");
        assertEquals(Event.TYPE_LAUNCH, e.type);
        assertNotNull(e.launch);
        assertEquals("app:7f3a", e.launch.appId);
        assertEquals(Launch.READY, e.launch.state);
        assertEquals("", e.launch.name);
        assertNull(e.launch.message);
    }

    @Test
    public void selectResults() throws Exception {
        SelectResult ok = LinkJson.selectResult(200, "{\"source\": {\"kind\": \"program\", \"id\": \"win:0x9\"}}");
        assertEquals(new SourceRef("program", "win:0x9"), ok.source);
        assertNull(ok.launch);
        SelectResult launching = LinkJson.selectResult(202, "{\"launch\": {\"app_id\": \"app:7f3a\","
                + " \"name\": \"Steam\", \"state\": \"starting\", \"message\": null, \"elapsed_s\": 0}}");
        assertTrue(launching.isLaunching());
        assertEquals(Launch.STARTING, launching.launch.state);
        try {
            LinkJson.selectResult(202, "{}");
            fail();
        } catch (LinkException expected) {
            assertEquals("bad_response", expected.code);
        }
    }

    @Test
    public void selectBodyForAnApp() throws Exception {
        org.json.JSONObject o = new org.json.JSONObject(LinkJson.selectBody(new SourceRef("app", "app:7f3a")));
        assertEquals("app", o.getString("kind"));
        assertEquals("app:7f3a", o.getString("id"));
        assertFalse(o.has("stream"));
    }

    @Test
    public void selectBodyCarriesTheStreamAboutToStart() throws Exception {
        org.json.JSONObject o = new org.json.JSONObject(LinkJson.selectBody(new SourceRef("program", "win:0x1"),
                new ca.pyrovision.tv.stream.StreamMode(2560, 1440, 120, 40000)));
        assertEquals("program", o.getString("kind"));
        assertEquals("win:0x1", o.getString("id"));
        org.json.JSONObject st = o.getJSONObject("stream");
        assertEquals(2560, st.getInt("width"));
        assertEquals(1440, st.getInt("height"));
        assertEquals(120, st.getInt("fps"));
        assertEquals(3, st.length());
        st = new org.json.JSONObject(LinkJson.selectBody(new SourceRef("app", "app:7f3a"),
                new ca.pyrovision.tv.stream.StreamMode(1920, 1080, 0, 0))).getJSONObject("stream");
        assertFalse(st.has("fps"));
        o = new org.json.JSONObject(LinkJson.selectBody(new SourceRef("app", "app:7f3a"),
                new ca.pyrovision.tv.stream.StreamMode(0, 1080, 60, 0)));
        assertFalse(o.has("stream"));
        o = new org.json.JSONObject(LinkJson.selectBody(SourceRef.screen(),
                new ca.pyrovision.tv.stream.StreamMode(1920, 1080, 60, 0)));
        assertFalse(o.has("id"));
        assertEquals(1080, o.getJSONObject("stream").getInt("height"));
    }
}

package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;

import org.json.JSONObject;
import org.junit.Test;

import ca.pyrovision.tv.link.LinkModels.EngineIdentity;
import ca.pyrovision.tv.link.LinkModels.PairPoll;

public class LinkJsonOnePairingTest {
    private static final String CERT = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n";

    private static String approved(String engineJson) throws Exception {
        JSONObject o = new JSONObject().put("status", "approved").put("token", LinkJsonTest.hex64());
        if (engineJson != null) o.put("engine", engineJson.equals("null") ? JSONObject.NULL : new JSONObject(engineJson));
        return o.toString();
    }

    private static String engine(String uniqueId, String cert, Object http, Object https) throws Exception {
        JSONObject e = new JSONObject();
        if (uniqueId != null) e.put("uniqueid", uniqueId);
        if (cert != null) e.put("server_cert", cert);
        if (http != null) e.put("http_port", http);
        if (https != null) e.put("https_port", https);
        return e.toString();
    }

    @Test
    public void approvedWithTheEngineIdentity() throws Exception {
        PairPoll ok = LinkJson.pairPoll(approved(engine("A1B2", CERT, 48989, 48984)));
        assertEquals(PairPoll.APPROVED, ok.status);
        assertEquals(LinkJsonTest.hex64(), ok.token);
        assertEquals("A1B2", ok.engine.uniqueId);
        assertEquals(CERT, ok.engine.serverCert);
        assertEquals(48989, ok.engine.httpPort);
        assertEquals(48984, ok.engine.httpsPort);
        EngineIdentity back = LinkJson.engineIdentity(LinkJson.engineIdentityJson(ok.engine));
        assertEquals(ok.engine.uniqueId, back.uniqueId);
        assertEquals(ok.engine.serverCert, back.serverCert);
        assertEquals(ok.engine.httpPort, back.httpPort);
        assertEquals(ok.engine.httpsPort, back.httpsPort);
    }

    @Test
    public void aMissingOrUnusableEngineMeansThePinRelay() throws Exception {
        assertNull(LinkJson.pairPoll(approved(null)).engine);
        assertNull(LinkJson.pairPoll(approved("null")).engine);
        assertNull(LinkJson.pairPoll(approved(engine("A", null, null, null))).engine);
        assertNull(LinkJson.pairPoll(approved(engine("  ", CERT, null, null))).engine);
        assertNull(LinkJson.pairPoll(approved(engine("A", "not a cert", null, null))).engine);
        String text = new JSONObject().put("status", "approved").put("token", LinkJsonTest.hex64())
                .put("engine", "nope").toString();
        assertNull(LinkJson.pairPoll(text).engine);
        assertNull(LinkJson.engineIdentity((String) null));
        assertNull(LinkJson.engineIdentity("not json"));
    }

    @Test
    public void portsDefaultWhenMissingOrOutOfRange() throws Exception {
        EngineIdentity e = LinkJson.pairPoll(approved(engine("A", CERT, null, null))).engine;
        assertEquals(EngineIdentity.DEFAULT_HTTP_PORT, e.httpPort);
        assertEquals(0, e.httpsPort);
        e = LinkJson.pairPoll(approved(engine("A", CERT, 0, 70000))).engine;
        assertEquals(EngineIdentity.DEFAULT_HTTP_PORT, e.httpPort);
        assertEquals(0, e.httpsPort);
    }

    @Test
    public void thePairRequestCarriesTheMoonlightCertificate() throws Exception {
        JSONObject o = new JSONObject(LinkJson.pairRequestBody("dev-1", "TV", CERT));
        assertEquals("dev-1", o.getString("device_id"));
        assertEquals("TV", o.getString("device_name"));
        assertEquals(CERT, o.getString("moonlight_cert"));
        assertFalse(new JSONObject(LinkJson.pairRequestBody("dev-1", "TV", null)).has("moonlight_cert"));
        assertFalse(new JSONObject(LinkJson.pairRequestBody("dev-1", "TV", " ")).has("moonlight_cert"));
        assertFalse(new JSONObject(LinkJson.pairRequestBody("dev-1", "TV")).has("moonlight_cert"));
    }
}

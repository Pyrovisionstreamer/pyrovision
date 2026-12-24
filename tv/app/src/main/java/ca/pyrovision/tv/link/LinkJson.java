package ca.pyrovision.tv.link;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

import ca.pyrovision.tv.link.LinkModels.App;
import ca.pyrovision.tv.link.LinkModels.ClientStats;
import ca.pyrovision.tv.link.LinkModels.Display;
import ca.pyrovision.tv.link.LinkModels.EngineIdentity;
import ca.pyrovision.tv.link.LinkModels.Event;
import ca.pyrovision.tv.link.LinkModels.Hello;
import ca.pyrovision.tv.link.LinkModels.Launch;
import ca.pyrovision.tv.link.LinkModels.PairNonce;
import ca.pyrovision.tv.link.LinkModels.PairPoll;
import ca.pyrovision.tv.link.LinkModels.PairTicket;
import ca.pyrovision.tv.link.LinkModels.Program;
import ca.pyrovision.tv.link.LinkModels.Screen;
import ca.pyrovision.tv.link.LinkModels.SelectResult;
import ca.pyrovision.tv.link.LinkModels.Session;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;
import ca.pyrovision.tv.link.LinkModels.Status;
import ca.pyrovision.tv.link.LinkModels.StreamSession;

public final class LinkJson {
    private LinkJson() {}

    private static JSONObject obj(String body) throws LinkException {
        try {
            return new JSONObject(body);
        } catch (JSONException e) {
            throw LinkException.badResponse("not a JSON object ("
                    + (body != null ? body.length() : 0) + " chars)");
        }
    }

    private static String reqString(JSONObject o, String key) throws LinkException {
        if (!o.has(key) || o.isNull(key)) {
            throw LinkException.badResponse("missing \"" + key + "\"");
        }
        return o.optString(key);
    }

    private static String optString(JSONObject o, String key) {
        return (o == null || o.isNull(key)) ? null : o.optString(key, null);
    }

    private static double optDouble(JSONObject o, String key) {
        if (o == null || !o.has(key) || o.isNull(key)) return Double.NaN;
        return o.optDouble(key, Double.NaN);
    }

    public static Hello hello(String body) throws LinkException {
        JSONObject o = obj(body);
        return new Hello(o.optInt("api", 0), reqString(o, "id"),
                o.optString("name", "PC"), o.optString("version", ""), o.optInt("minor", 0), o.optInt("tls", 0));
    }

    public static long[] time(String body, long t0, long t3) throws LinkException {
        JSONObject o = obj(body);
        if (!o.has("mono_ns_rx") || !o.has("mono_ns_tx")) {
            throw LinkException.badResponse("missing mono_ns_rx/mono_ns_tx");
        }
        long rx = o.optLong("mono_ns_rx", -1), tx = o.optLong("mono_ns_tx", -1);
        if (rx < 0 || tx < rx) throw LinkException.badResponse("bad host times " + rx + "/" + tx);
        return new long[] {t0, rx, tx, t3};
    }

    public static PairTicket pairTicket(String body) throws LinkException {
        JSONObject o = obj(body);
        return new PairTicket(reqString(o, "request_id"), reqString(o, "code"),
                o.optInt("expires_in", 300));
    }

    /** A v2 ticket: no code, a commit instead. A v1 answer here would let a relay pass its own code. */
    public static PairTicket pairTicketV2(String body) throws LinkException {
        JSONObject o = obj(body);
        // Exact types: optInt would read "2" or 2.9 as 2.
        if (!Integer.valueOf(2).equals(o.opt("pair"))) throw LinkException.badResponse("not a pairing v2 answer");
        String commit = reqString(o, "commit");
        if (!isHex64(commit)) throw LinkException.badResponse("bad commit");
        // The id becomes a URL path segment; ".." or "/" would change the path.
        Object id = o.opt("request_id");
        if (!(id instanceof String) || !((String) id).matches("[A-Za-z0-9_-]{1,64}")) {
            throw LinkException.badResponse("bad request_id");
        }
        Object expires = o.has("expires_in") ? o.opt("expires_in") : Integer.valueOf(300);
        if (!(expires instanceof Integer)) throw LinkException.badResponse("bad expires_in");
        return new PairTicket((String) id, null, (Integer) expires, 2, commit);
    }

    public static PairNonce pairNonce(String body) throws LinkException {
        String nh = reqString(obj(body), "nh");
        if (!isHex64(nh)) throw LinkException.badResponse("bad nh");
        return new PairNonce(nh);
    }

    public static String pairNonceBody(String ntHex) {
        try {
            return new JSONObject().put("nt", ntHex).toString();
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    public static String proveBody(String deviceId, String nonceHex) {
        try {
            return new JSONObject().put("device_id", deviceId).put("nonce", nonceHex).toString();
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    public static String proof(String body) throws LinkException {
        String proof = reqString(obj(body), "proof");
        if (!isHex64(proof)) throw LinkException.badResponse("bad proof");
        return proof;
    }

    /** link-api.md "Encrypted link": the new token is 64 lowercase hex. */
    public static String upgradeToken(String body) throws LinkException {
        String token = reqString(obj(body), "token");
        if (!isHex64(token)) throw LinkException.badResponse("bad token");
        return token;
    }

    static boolean isHex64(String s) {
        return s != null && s.matches("[0-9a-f]{64}");
    }

    public static PairPoll pairPoll(String body) throws LinkException {
        JSONObject o = obj(body);
        String status = reqString(o, "status");
        String token = optString(o, "token");
        if (PairPoll.APPROVED.equals(status) && (token == null || token.isEmpty())) {
            throw LinkException.badResponse("approved without a token");
        }
        return new PairPoll(status, token, engineIdentity(o.optJSONObject("engine")));
    }

    public static EngineIdentity engineIdentity(JSONObject e) {
        if (e == null) return null;
        String uniqueId = optString(e, "uniqueid");
        String cert = optString(e, "server_cert");
        if (uniqueId == null || uniqueId.trim().isEmpty()
                || cert == null || !cert.contains("-----BEGIN CERTIFICATE-----")) {
            return null;
        }
        int http = e.optInt("http_port", EngineIdentity.DEFAULT_HTTP_PORT);
        int https = e.optInt("https_port", 0);
        if (http <= 0 || http > 65535) http = EngineIdentity.DEFAULT_HTTP_PORT;
        if (https < 0 || https > 65535) https = 0;
        return new EngineIdentity(uniqueId.trim(), cert, http, https);
    }

    public static EngineIdentity engineIdentity(String json) {
        if (json == null) return null;
        try {
            return engineIdentity(new JSONObject(json));
        } catch (JSONException e) {
            return null;
        }
    }

    public static String engineIdentityJson(EngineIdentity e) {
        try {
            return new JSONObject().put("uniqueid", e.uniqueId).put("server_cert", e.serverCert)
                    .put("http_port", e.httpPort).put("https_port", e.httpsPort).toString();
        } catch (JSONException ex) {
            throw new IllegalStateException(ex);
        }
    }

    public static SourceRef sourceRef(JSONObject o) {
        if (o == null) return null;
        String kind = optString(o, "kind");
        if (LinkModels.KIND_SCREEN.equals(kind)) return SourceRef.screen();
        String id = optString(o, "id");
        if (kind == null || id == null) return null;
        if (LinkModels.KIND_DISPLAY.equals(kind) && LinkModels.SCREEN_ID.equals(id)) return SourceRef.screen();
        return new SourceRef(kind, id);
    }

    public static Display display(JSONObject o) throws LinkException {
        return new Display(reqString(o, "id"), o.optString("name", o.optString("id")),
                o.optString("model", ""), o.optString("connector", ""), o.optInt("width", 0), o.optInt("height", 0),
                o.optDouble("refresh", 0), o.optBoolean("active", false), optString(o, "thumbnail"));
    }

    public static Program program(JSONObject o) throws LinkException {
        String title = o.optString("title", "Program");
        return new Program(reqString(o, "id"), o.optString("name", title), title,
                o.optString("app", ""), o.optBoolean("active", false), optString(o, "thumbnail"));
    }

    public static App app(JSONObject o) throws LinkException {
        String id = reqString(o, "id");
        String name = optString(o, "name");
        String state = optString(o, "state");
        if (!App.RUNNING.equals(state) && !App.STARTING.equals(state)) state = App.STOPPED;
        return new App(id, name != null && !name.isEmpty() ? name : id, state,
                optString(o, "program"), optString(o, "icon"));
    }

    public static Launch launch(JSONObject o) {
        if (o == null) return null;
        String appId = optString(o, "app_id");
        if (appId == null || appId.isEmpty()) return null;
        String state = optString(o, "state");
        if (!Launch.READY.equals(state) && !Launch.FAILED.equals(state)) state = Launch.STARTING;
        String name = optString(o, "name");
        return new Launch(appId, name != null ? name : "", state, optString(o, "message"),
                Math.max(0, o.optLong("elapsed_s", 0)));
    }

    public static Sources sources(String body) throws LinkException {
        JSONObject o = obj(body);
        List<Display> displays = new ArrayList<>();
        List<Program> programs = new ArrayList<>();
        JSONArray d = o.optJSONArray("displays");
        if (d != null) {
            for (int i = 0; i < d.length(); i++) {
                JSONObject e = d.optJSONObject(i);
                if (e != null) displays.add(display(e));
            }
        }
        JSONArray p = o.optJSONArray("programs");
        if (p != null) {
            for (int i = 0; i < p.length(); i++) {
                JSONObject e = p.optJSONObject(i);
                if (e != null) programs.add(program(e));
            }
        }
        List<App> apps = new ArrayList<>();
        JSONArray a = o.optJSONArray("apps");
        if (a != null) {
            for (int i = 0; i < a.length(); i++) {
                JSONObject e = a.optJSONObject(i);
                if (e == null) continue;
                try {
                    apps.add(app(e));
                } catch (LinkException skip) {
                }
            }
        }
        Screen screen = null;
        JSONObject s = o.optJSONObject("screen");
        if (s != null) {
            List<int[]> presets = new ArrayList<>();
            JSONArray pr = s.optJSONArray("presets");
            if (pr != null) {
                for (int i = 0; i < pr.length(); i++) {
                    JSONArray wh = pr.optJSONArray(i);
                    if (wh != null && wh.length() >= 2) {
                        presets.add(new int[]{wh.optInt(0), wh.optInt(1)});
                    }
                }
            }
            boolean v110 = s.has("active") || s.has("policy");
            Screen.Mode mode = null;
            JSONObject m = s.optJSONObject("mode");
            if (m != null && m.optInt("width", 0) > 0 && m.optInt("height", 0) > 0) {
                mode = new Screen.Mode(m.optInt("width", 0), m.optInt("height", 0), m.optDouble("refresh", 0));
            }
            String policy = optString(s, "policy");
            if (!Screen.POLICY_MATCH.equals(policy) && !Screen.POLICY_FIXED.equals(policy)
                    && !Screen.POLICY_MONITOR.equals(policy)) {
                policy = null;
            }
            screen = new Screen(s.optInt("width", 0), s.optInt("height", 0),
                    s.optDouble("refresh", 0), presets, v110, s.optBoolean("active", false), mode, policy);
        }
        return new Sources(displays, programs, apps, screen);
    }

    static String engineVersion(JSONObject engine) {
        String v = optString(engine, "version");
        return v == null || v.isEmpty() ? null : v;
    }

    public static Status status(JSONObject o) {
        JSONObject engine = o.optJSONObject("engine");
        JSONObject sess = o.optJSONObject("session");
        Session session = null;
        if (sess != null) {
            session = new Session(sess.optString("client_name", ""), sess.optString("app", ""),
                    sess.optInt("width", 0), sess.optInt("height", 0), sess.optInt("fps", 0),
                    sess.optString("codec", ""), sess.optInt("bitrate_kbps", 0));
        }
        JSONObject lat = o.optJSONObject("latency_ms");
        Status st = new Status(o.optBoolean("streaming", false),
                engine != null && engine.optBoolean("running", false),
                engineVersion(engine),
                sourceRef(o.optJSONObject("source")),
                session,
                optDouble(lat, "host_avg"),
                optDouble(lat, "host_max"),
                o.optString("health", Status.HEALTH_UNKNOWN),
                clientStats(o.optJSONObject("client")),
                launch(o.optJSONObject("launch")));
        st.engineState = engine != null ? optString(engine, "state") : null;
        st.engineMakesScreen = o.optBoolean("engine_makes_screen", false);
        st.tvUpdate = tvUpdate(o.optJSONObject("update"));
        JSONArray sessions = o.optJSONArray("sessions");
        if (sessions != null) {
            List<StreamSession> list = new ArrayList<>();
            for (int i = 0; i < sessions.length(); i++) {
                JSONObject s = sessions.optJSONObject(i);
                if (s == null) continue;
                list.add(new StreamSession(s.optString("client_name", ""), s.optString("codec", ""),
                        s.optInt("width", 0), s.optInt("height", 0), s.optInt("bitrate_kbps", 0),
                        optDouble(s.optJSONObject("host_latency_ms"), "host_avg"),
                        s.optBoolean("you", false)));
            }
            st.sessions = list;
        }
        return st;
    }

    public static final int MAX_VERSION_CODE = 2_100_000_000;
    static final String RELEASE_OWNER = "Pyrovisionstreamer";

    public static boolean isOwnReleasePage(String kept) {
        okhttp3.HttpUrl u = kept != null ? okhttp3.HttpUrl.parse(kept) : null;
        if (u == null || !PAGE_HOST.equals(u.host())) return false;
        java.util.List<String> seg = u.pathSegments();
        return seg.size() >= 3 && RELEASE_OWNER.equalsIgnoreCase(seg.get(0)) && !seg.get(1).isEmpty()
                && "releases".equals(seg.get(2));
    }
    static final int MAX_NOTES = 2000;
    static final int MAX_VERSION_NAME = 64;
    static final int MAX_PAGE_URL = 2048;
    static final String PAGE_HOST = "github.com";

    public static String checkedPageUrl(String s) {
        if (s == null || s.isEmpty() || s.length() > 4 * MAX_PAGE_URL) return null;
        for (int i = 0; i < s.length(); ) {
            int cp = s.codePointAt(i);
            int type = Character.getType(cp);
            if (Character.isWhitespace(cp) || Character.isSpaceChar(cp) || Character.isISOControl(cp)
                    || type == Character.FORMAT || type == Character.CONTROL || cp == '\\') {
                return null;
            }
            i += Character.charCount(cp);
        }
        String scheme = "https://";
        if (!s.regionMatches(true, 0, scheme, 0, scheme.length())) return null;
        int end = s.length();
        for (char c : new char[] {'/', '?', '#'}) {
            int at = s.indexOf(c, scheme.length());
            if (at >= 0 && at < end) end = at;
        }
        String authority = s.substring(scheme.length(), end);
        if (authority.indexOf('@') >= 0 || authority.indexOf(':') >= 0) return null;
        okhttp3.HttpUrl parsed = okhttp3.HttpUrl.parse(s);
        if (parsed == null || !parsed.isHttps() || !PAGE_HOST.equals(parsed.host())
                || !parsed.username().isEmpty() || !parsed.password().isEmpty()
                || parsed.port() != 443) {
            return null;
        }
        String kept = parsed.toString();
        if (kept.length() > MAX_PAGE_URL) return null;
        for (int i = 0; i < kept.length(); i++) {
            char c = kept.charAt(i);
            if (c < 0x21 || c > 0x7E) return null;
        }
        return kept;
    }

    static String cutCodePoints(String s, int max) {
        if (s.codePointCount(0, s.length()) <= max) return s;
        return s.substring(0, s.offsetByCodePoints(0, max));
    }

    public static LinkModels.TvUpdate tvUpdate(JSONObject update) {
        JSONObject tv = update != null ? update.optJSONObject("tv") : null;
        if (tv == null) return null;
        Object vc = tv.opt("versionCode");
        if (!(vc instanceof Number)) return null;
        double code = ((Number) vc).doubleValue();
        if (code != Math.rint(code) || code < 1 || code > MAX_VERSION_CODE) return null;
        String url = checkedPageUrl(optString(tv, "page_url"));
        if (url == null || !isOwnReleasePage(url)) return null;
        String name = optString(tv, "versionName");
        name = name != null ? name.trim() : "";
        if (name.isEmpty()) name = String.valueOf((int) code);
        name = cutCodePoints(name, MAX_VERSION_NAME);
        String notes = optString(tv, "notes");
        notes = notes != null ? cutCodePoints(notes.trim(), MAX_NOTES) : "";
        return new LinkModels.TvUpdate((int) code, name, notes, url);
    }

    public static ClientStats clientStats(JSONObject c) {
        if (c == null) return null;
        ClientStats s = new ClientStats(optDouble(c, "network_ms"), optDouble(c, "network_var_ms"),
                optDouble(c, "decode_ms"), optDouble(c, "frames_dropped_pct"),
                optDouble(c, "bitrate_kbps"), optString(c, "device_name"));
        s.receivedFps = optDouble(c, "received_fps");
        s.renderedFps = optDouble(c, "rendered_fps");
        s.decoder = optString(c, "decoder");
        s.idrCount = optDouble(c, "idr_count");
        s.wifiRssiDbm = optDouble(c, "wifi_rssi_dbm");
        s.pacing = optString(c, "pacing");
        s.displayHz = optDouble(c, "display_hz");
        s.bitrateControl = optString(c, "bitrate_control");
        return s;
    }


    public static Status status(String body) throws LinkException {
        return status(obj(body));
    }

    public static SourceRef selectResult(String body) throws LinkException {
        SourceRef ref = sourceRef(obj(body).optJSONObject("source"));
        if (ref == null) throw LinkException.badResponse("missing \"source\"");
        return ref;
    }

    public static SelectResult selectResult(int httpStatus, String body) throws LinkException {
        JSONObject o = obj(body);
        Launch l = launch(o.optJSONObject("launch"));
        if (l != null) return new SelectResult(null, l);
        if (httpStatus == 202) throw LinkException.badResponse("202 without a \"launch\"");
        SourceRef ref = sourceRef(o.optJSONObject("source"));
        if (ref == null) throw LinkException.badResponse("missing \"source\"");
        return new SelectResult(ref, null);
    }

    public static Event event(String text) {
        JSONObject o;
        try {
            o = new JSONObject(text);
        } catch (JSONException e) {
            return null;
        }
        String type = o.optString("type", "");
        switch (type) {
            case Event.TYPE_STATUS: {
                JSONObject s = o.optJSONObject("status");
                return new Event(type, s != null ? status(s) : null, null, false);
            }
            case Event.TYPE_SOURCE_CHANGED:
                return new Event(type, null, sourceRef(o.optJSONObject("source")),
                        o.optBoolean("live", false));
            case Event.TYPE_LAUNCH:
                return new Event(type, null, null, false, launch(o));
            default:
                return new Event(type, null, null, false);
        }
    }

    public static LinkException error(int httpStatus, String body) {
        String code = null;
        String message = null;
        if (body != null && !body.isEmpty()) {
            try {
                JSONObject o = new JSONObject(body);
                code = optString(o, "error");
                message = optString(o, "message");
            } catch (JSONException ignored) {
                message = body.length() > 200 ? body.substring(0, 200) : body;
            }
        }
        if (code == null) {
            code = defaultCode(httpStatus);
        }
        return new LinkException(httpStatus, code, message != null ? message : ("HTTP " + httpStatus));
    }

    private static String defaultCode(int httpStatus) {
        switch (httpStatus) {
            case 400: return "bad_request";
            case 401: return "unauthorized";
            case 403: return "forbidden";
            case 404: return "not_found";
            case 409: return "conflict";
            default: return "internal";
        }
    }

    public static String pairRequestBody(String deviceId, String deviceName) {
        return pairRequestBody(deviceId, deviceName, null);
    }

    public static final int MAX_DEVICE_NAME = 64;
    static final String DEFAULT_DEVICE_NAME = "Pyrovision TV";

    static boolean unsafeNameChar(int cp) {
        return Character.isISOControl(cp) || cp >= 0x202A && cp <= 0x202E || cp >= 0x2066 && cp <= 0x2069
                || cp == 0x2028 || cp == 0x2029;
    }

    public static String pairingName(String name) {
        if (name == null) return null;
        StringBuilder kept = new StringBuilder(name.length());
        name.codePoints().filter(cp -> !unsafeNameChar(cp)).forEach(kept::appendCodePoint);
        String s = trimSpace(cutCodePoints(trimSpace(kept.toString()), MAX_DEVICE_NAME));
        return s.isEmpty() ? null : s;
    }

    static String trimSpace(String s) {
        int start = 0;
        int end = s.length();
        while (start < end) {
            int cp = s.codePointAt(start);
            if (!Character.isWhitespace(cp) && !Character.isSpaceChar(cp)) break;
            start += Character.charCount(cp);
        }
        while (end > start) {
            int cp = s.codePointBefore(end);
            if (!Character.isWhitespace(cp) && !Character.isSpaceChar(cp)) break;
            end -= Character.charCount(cp);
        }
        return s.substring(start, end);
    }

    public static String pairRequestBody(String deviceId, String deviceName, String moonlightCert) {
        String name = pairingName(deviceName);
        try {
            JSONObject o = new JSONObject().put("device_id", deviceId)
                    .put("device_name", name != null ? name : DEFAULT_DEVICE_NAME);
            if (moonlightCert != null && !moonlightCert.trim().isEmpty()) {
                o.put("moonlight_cert", moonlightCert);
            }
            return o.toString();
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    public static String selectBody(SourceRef ref) {
        return selectBody(ref, null);
    }

    public static String selectBody(SourceRef ref, ca.pyrovision.tv.stream.StreamMode stream) {
        try {
            JSONObject o = new JSONObject().put("kind", ref.kind);
            if (!ref.isScreen()) o.put("id", ref.id);
            if (stream != null && stream.width > 0 && stream.height > 0) {
                JSONObject st = new JSONObject().put("width", stream.width).put("height", stream.height);
                if (stream.fps > 0) st.put("fps", stream.fps);
                o.put("stream", st);
            }
            return o.toString();
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    public static String moonlightPinBody(String pin, String name) {
        try {
            JSONObject o = new JSONObject().put("pin", pin);
            if (name != null && !name.isEmpty()) o.put("name", name);
            return o.toString();
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    public static String clientStatsBody(ClientStats s) {
        try {
            return new JSONObject()
                    .put("network_ms", num(s.networkMs))
                    .put("network_var_ms", num(s.networkVarMs))
                    .put("decode_ms", num(s.decodeMs))
                    .put("frames_dropped_pct", num(s.framesDroppedPct))
                    .put("bitrate_kbps", num(s.bitrateKbps))
                    .put("received_fps", num(s.receivedFps))
                    .put("rendered_fps", num(s.renderedFps))
                    .put("decoder", str(s.decoder, 128))
                    .put("idr_count", Double.isNaN(s.idrCount) ? JSONObject.NULL : (Object) Math.round(s.idrCount))
                    .put("wifi_rssi_dbm", rssi(s.wifiRssiDbm))
                    .put("pacing", str(s.pacing, 32))
                    .put("display_hz", num(s.displayHz))
                    .put("bitrate_control", str(s.bitrateControl, 32))
                    .toString();
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    public static String clientDisplayBody(LinkModels.ClientDisplay d) {
        try {
            JSONObject o = new JSONObject();
            if (d.panelWidth > 0 && d.panelHeight > 0) {
                o.put("panel", new JSONObject().put("width", d.panelWidth).put("height", d.panelHeight)
                        .put("refresh", num(d.panelRefresh)));
            } else {
                o.put("panel", JSONObject.NULL);
            }
            o.put("hdr", d.hdr != null ? (Object) d.hdr : JSONObject.NULL);
            o.put("vrr", d.vrr != null ? (Object) d.vrr : JSONObject.NULL);
            if (d.streamWidth > 0 && d.streamHeight > 0) {
                o.put("stream", new JSONObject().put("width", d.streamWidth).put("height", d.streamHeight)
                        .put("fps", d.streamFps > 0 ? (Object) d.streamFps : JSONObject.NULL));
            } else {
                o.put("stream", JSONObject.NULL);
            }
            o.put("pc_screen", str(d.pcScreen, 16));
            if (d.desktop != null) o.put("desktop", str(d.desktop, 16));
            return o.toString();
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    public static String clientAppBody(int versionCode, String versionName, String kind) {
        try {
            JSONObject o = new JSONObject().put("versionCode", versionCode);
            if (versionName != null) {
                String n = versionName.replaceAll("\\p{Cc}", "").trim();
                if (!n.isEmpty()) o.put("versionName", cutCodePoints(n, MAX_VERSION_NAME));
            }
            if (kind != null) o.put("kind", kind);
            return o.toString();
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    private static Object str(String s, int max) {
        if (s == null || s.isEmpty()) return JSONObject.NULL;
        return s.length() <= max ? s : s.substring(0, max);
    }

    private static Object rssi(double v) {
        if (Double.isNaN(v) || v < -127 || v > 0) return JSONObject.NULL;
        return Math.round(v);
    }

    private static Object num(double v) {

        if (Double.isNaN(v) || Double.isInfinite(v)) return JSONObject.NULL;
        return Math.max(0, Math.round(v * 100) / 100.0);
    }

    public static String focusBody(boolean next) {
        return next ? "{\"window\":\"next\"}" : "{\"window\":\"current\"}";
    }

    public static LinkModels.FocusResult focusResult(String body) throws LinkException {
        if (body == null || body.trim().isEmpty()) return new LinkModels.FocusResult("", -1);
        JSONObject o = obj(body);
        String focused = optString(o, "focused");
        int windows = o.isNull("windows") ? -1 : o.optInt("windows", -1);
        return new LinkModels.FocusResult(focused, windows);
    }

    public static String quitBody(boolean all) {
        return all ? "{\"all\":true}" : "{}";
    }

    public static String quitEnded(String body) throws LinkException {
        if (body == null || body.trim().isEmpty()) return "all";
        String ended = optString(obj(body), "ended");
        return ended != null ? ended : "all";
    }

    public static String renameBody(String name) {
        try {
            return new JSONObject().put("name", name).toString();
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }
}

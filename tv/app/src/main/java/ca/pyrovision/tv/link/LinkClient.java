package ca.pyrovision.tv.link;

import java.io.IOException;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;

import ca.pyrovision.tv.link.LinkModels.ClientStats;
import ca.pyrovision.tv.link.LinkModels.Display;
import ca.pyrovision.tv.link.LinkModels.Hello;
import ca.pyrovision.tv.link.LinkModels.PairNonce;
import ca.pyrovision.tv.link.LinkModels.PairPoll;
import ca.pyrovision.tv.link.LinkModels.PairTicket;
import ca.pyrovision.tv.link.LinkModels.SelectResult;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;
import ca.pyrovision.tv.link.LinkModels.Status;
import okhttp3.HttpUrl;
import okhttp3.MediaType;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.RequestBody;
import okhttp3.Response;
import okhttp3.ResponseBody;

public class LinkClient {
    public static final int DEFAULT_PORT = 47970;
    private static final MediaType JSON = MediaType.get("application/json; charset=utf-8");
    static final int MOONLIGHT_PIN_TIMEOUT_S = 40;
    static final long MAX_JSON_BYTES = 2L << 20;
    static final long MAX_IMAGE_BYTES = 8L << 20;
    static final int CALL_TIMEOUT_S = 20;
    static final int SELECT_TIMEOUT_S = 10;

    private final OkHttpClient http;
    private final HttpUrl base;
    private final String token;
    private final boolean pinned;
    private volatile boolean retired;

    public LinkClient(OkHttpClient http, String baseUrl, String token) {
        this(http, baseUrl, token, false);
    }

    /** pinned: the TV holds this Host's key, so nothing goes out on plain http (design §7). */
    public LinkClient(OkHttpClient http, String baseUrl, String token, boolean pinned) {
        HttpUrl parsed = HttpUrl.parse(baseUrl);
        if (parsed == null) {
            throw new IllegalArgumentException("Bad link URL: " + baseUrl);
        }
        this.http = http;
        this.base = parsed;
        this.token = token;
        this.pinned = pinned;
    }

    public static OkHttpClient defaultHttpClient() {
        return new OkHttpClient.Builder()
                .connectTimeout(3, TimeUnit.SECONDS)
                .readTimeout(5, TimeUnit.SECONDS)
                .writeTimeout(5, TimeUnit.SECONDS)
                .callTimeout(CALL_TIMEOUT_S, TimeUnit.SECONDS)
                .pingInterval(15, TimeUnit.SECONDS)
                .followRedirects(false)
                .followSslRedirects(false)
                .build();
    }

    public static String baseUrlFor(String address, int port) {
        return baseUrlFor(address, port, false);
    }

    public static String baseUrlFor(String address, int port, boolean tls) {
        String host = address.contains(":") && !address.startsWith("[") ? "[" + address + "]" : address;
        return (tls ? "https://" : "http://") + host + ":" + port;
    }

    public String baseUrl() {
        String s = base.toString();
        return s.endsWith("/") ? s.substring(0, s.length() - 1) : s;
    }

    public String token() {
        return token;
    }

    public boolean isPinned() {
        return pinned;
    }

    /** After the move: calls still queued on this plain client must not send the old token over http. */
    void retire() {
        retired = true;
    }

    okhttp3.Interceptor retiredGate() {
        return chain -> {
            if (retired && !chain.request().isHttps() && chain.request().header("Authorization") != null) {
                throw LinkTls.plainRefused();
            }
            return chain.proceed(chain.request());
        };
    }

    public LinkClient withToken(String newToken) {
        return new LinkClient(http, base.toString(), newToken, pinned);
    }

    HttpUrl url(String path) {
        HttpUrl.Builder b = base.newBuilder();
        for (String seg : path.split("/")) {
            if (!seg.isEmpty()) b.addPathSegment(seg);
        }
        return b.build();
    }

    public String resolve(String relativePath) {
        HttpUrl u = sameOrigin(relativePath);
        return u != null ? u.toString() : null;
    }

    HttpUrl sameOrigin(String relativePath) {
        if (relativePath == null || relativePath.isEmpty() || relativePath.length() > 2048) return null;
        for (int i = 0; i < relativePath.length(); i++) {
            char c = relativePath.charAt(i);
            if (c <= 0x20 || c >= 0x7F || c == '\\') return null;
        }
        if (relativePath.startsWith("//")) return null;
        int colon = relativePath.indexOf(':');
        int slash = relativePath.indexOf('/');
        if (colon >= 0 && (slash < 0 || colon < slash)) return null;
        HttpUrl u = base.resolve(relativePath);
        if (u == null || !u.scheme().equals(base.scheme()) || !u.host().equals(base.host())
                || u.port() != base.port() || !u.username().isEmpty() || !u.password().isEmpty()) {
            return null;
        }
        return u;
    }

    private Request.Builder req(HttpUrl url, boolean auth) throws LinkException {
        if ((pinned || retired && auth) && !url.isHttps()) throw LinkTls.plainRefused();
        return builder(url, auth);
    }

    private Request.Builder builder(HttpUrl url, boolean auth) {
        Request.Builder b = new Request.Builder().url(url).header("Accept", "application/json");
        if (auth && token != null) {
            b.header("Authorization", "Bearer " + token);
        }
        return b;
    }

    static byte[] readCapped(ResponseBody body, long max) throws IOException {
        if (body == null) return new byte[0];
        okio.BufferedSource src = body.source();
        okio.Buffer buf = new okio.Buffer();
        while (src.read(buf, 8192) != -1) {
            if (buf.size() > max) {
                throw LinkException.badResponse("reply larger than " + max + " bytes");
            }
        }
        return buf.readByteArray();
    }

    static String text(ResponseBody body) throws IOException {
        return new String(readCapped(body, MAX_JSON_BYTES), java.nio.charset.StandardCharsets.UTF_8);
    }

    static String errorText(ResponseBody body) {
        try {
            return text(body);
        } catch (IOException e) {
            return "";
        }
    }

    private Response call(OkHttpClient c, Request request) throws IOException {
        String where = request.url().host() + ":" + request.url().port();
        Response r;
        try {
            r = c.newCall(request).execute();
        } catch (IOException e) {
            throw pinned ? LinkTls.classify(e, where) : e;
        }
        if (pinned) LinkTls.handshakeOk(where);
        return r;
    }

    private String execute(Request request) throws IOException {
        try (Response resp = call(http, request)) {
            ResponseBody body = resp.body();
            if (!resp.isSuccessful()) {
                String text = errorText(body);
                LinkException e = LinkJson.error(resp.code(), text);
                String retry = resp.header("Retry-After");
                if (retry != null) {
                    try {
                        e.retryAfterSec = Integer.parseInt(retry.trim());
                    } catch (NumberFormatException ignored) {
                    }
                }
                throw e;
            }
            return text(body);
        }
    }

    public Hello hello() throws IOException {
        return LinkJson.hello(execute(req(url("v1/hello"), false).get().build()));
    }

    public PairTicket requestPairing(String deviceId, String deviceName) throws IOException {
        return requestPairing(deviceId, deviceName, null);
    }

    public PairTicket requestPairing(String deviceId, String deviceName, String moonlightCert) throws IOException {
        RequestBody body = RequestBody.create(LinkJson.pairRequestBody(deviceId, deviceName, moonlightCert), JSON);
        return LinkJson.pairTicket(execute(req(url("v1/pair/request"), false).post(body).build()));
    }

    /** Pairing v2 (design §5): only on a first-contact TLS client, which presents the TV's certificate. */
    public PairTicket requestPairingV2(String deviceId, String deviceName, String moonlightCert) throws IOException {
        RequestBody body = RequestBody.create(LinkJson.pairRequestBody(deviceId, deviceName, moonlightCert), JSON);
        return LinkJson.pairTicketV2(execute(req(url("v1/pair/request"), false).post(body).build()));
    }

    public PairNonce pairNonce(String requestId, String ntHex) throws IOException {
        HttpUrl u = url("v1/pair/request").newBuilder().addPathSegment(requestId).addPathSegment("nonce").build();
        RequestBody body = RequestBody.create(LinkJson.pairNonceBody(ntHex), JSON);
        return LinkJson.pairNonce(execute(req(u, false).post(body).build()));
    }

    /** Design §6 fallback: no token; the Host keys the proof with the token's hash. */
    public String prove(String deviceId, String nonceHex) throws IOException {
        RequestBody body = RequestBody.create(LinkJson.proveBody(deviceId, nonceHex), JSON);
        return LinkJson.proof(execute(req(url("v1/link/prove"), false).post(body).build()));
    }

    /** Trades this client's token for a new one; only on a pinned client. */
    public String upgrade() throws IOException {
        if (!pinned) throw LinkTls.plainRefused();
        RequestBody body = RequestBody.create("{}", JSON);
        return LinkJson.upgradeToken(execute(req(url("v1/link/upgrade"), true).post(body).build()));
    }

    public PairPoll pollPairing(String requestId) throws IOException {
        HttpUrl u = url("v1/pair/request").newBuilder().addPathSegment(requestId).build();
        return LinkJson.pairPoll(execute(req(u, false).get().build()));
    }

    public Status status() throws IOException {
        return LinkJson.status(execute(req(url("v1/status"), true).get().build()));
    }

    public Sources sources() throws IOException {
        return LinkJson.sources(execute(req(url("v1/sources"), true).get().build()));
    }

    public SelectResult select(SourceRef ref) throws IOException {
        return select(ref, null);
    }

    public SelectResult select(SourceRef ref, ca.pyrovision.tv.stream.StreamMode stream) throws IOException {
        RequestBody body = RequestBody.create(LinkJson.selectBody(ref, stream), JSON);
        OkHttpClient slow = http.newBuilder().readTimeout(SELECT_TIMEOUT_S, TimeUnit.SECONDS).build();
        Request r = req(url("v1/sources/select"), true).post(body).build();
        try (Response resp = call(slow, r)) {
            ResponseBody b = resp.body();
            if (!resp.isSuccessful()) throw LinkJson.error(resp.code(), errorText(b));
            return LinkJson.selectResult(resp.code(), text(b));
        }
    }

    public Display renameDisplay(String displayId, String name) throws IOException {
        HttpUrl u = url("v1/displays").newBuilder().addPathSegment(displayId).addPathSegment("name").build();
        RequestBody body = RequestBody.create(LinkJson.renameBody(name), JSON);
        try {
            return LinkJson.display(new org.json.JSONObject(execute(req(u, true).put(body).build())));
        } catch (org.json.JSONException e) {
            throw LinkException.badResponse(e.getMessage());
        }
    }

    public void quit() throws IOException {
        quit(false);
    }

    public LinkModels.FocusResult focusWindow(boolean next) throws IOException {
        RequestBody body = RequestBody.create(LinkJson.focusBody(next), JSON);
        return LinkJson.focusResult(execute(req(url("v1/session/focus"), true).post(body).build()));
    }

    public void quit(boolean all) throws IOException {
        RequestBody body = RequestBody.create(LinkJson.quitBody(all), JSON);
        String ended = LinkJson.quitEnded(execute(req(url("v1/session/quit"), true).post(body).build()));
        if ("none".equals(ended)) {
            throw new LinkException(409, "conflict", "Couldn't find a stream from this device to end.");
        }
    }

    public void moonlightPin(String pin, String name) throws IOException {
        RequestBody body = RequestBody.create(LinkJson.moonlightPinBody(pin, name), JSON);
        OkHttpClient slow = http.newBuilder()
                .readTimeout(MOONLIGHT_PIN_TIMEOUT_S, TimeUnit.SECONDS)
                .callTimeout(MOONLIGHT_PIN_TIMEOUT_S + 5, TimeUnit.SECONDS)
                .build();
        Request r = req(url("v1/moonlight/pin"), true).post(body).build();
        try (Response resp = call(slow, r)) {
            ResponseBody b = resp.body();
            if (!resp.isSuccessful()) throw LinkJson.error(resp.code(), errorText(b));
            text(b);
        }
    }

    public long[] time() throws IOException {
        Request r = req(url("v1/time"), true).get().build();
        long t0 = System.nanoTime();
        String text = execute(r);
        long t3 = System.nanoTime();
        return LinkJson.time(text, t0, t3);
    }

    public void clientStats(ClientStats stats) throws IOException {
        RequestBody body = RequestBody.create(LinkJson.clientStatsBody(stats), JSON);
        execute(req(url("v1/client/stats"), true).post(body).build());
    }

    public void networkTest(String json) throws IOException {
        RequestBody body = RequestBody.create(json, JSON);
        execute(req(url("v1/client/network"), true).post(body).build());
    }

    public void clientDisplay(LinkModels.ClientDisplay d) throws IOException {
        RequestBody body = RequestBody.create(LinkJson.clientDisplayBody(d), JSON);
        execute(req(url("v1/client/display"), true).post(body).build());
    }

    public void clientApp(int versionCode, String versionName, String kind) throws IOException {
        RequestBody body = RequestBody.create(LinkJson.clientAppBody(versionCode, versionName, kind), JSON);
        execute(req(url("v1/client/app"), true).post(body).build());
    }

    public byte[] thumbnail(String relativePath) throws IOException {
        HttpUrl u = sameOrigin(relativePath);
        if (u == null) return null;
        try (Response resp = call(http, req(u, true).header("Accept", "image/jpeg, image/png").get().build())) {
            if (resp.code() == 404) return null;
            ResponseBody body = resp.body();
            if (!resp.isSuccessful()) throw LinkJson.error(resp.code(), errorText(body));
            return body != null ? readCapped(body, MAX_IMAGE_BYTES) : null;
        }
    }

    public LinkEventStream openEvents(LinkEventStream.Listener listener, ScheduledExecutorService scheduler) {
        OkHttpClient.Builder b = http.newBuilder();
        // The request carries the token, so the refusal sits in the chain, before any I/O.
        if (pinned) b.addInterceptor(LinkTls.HTTPS_ONLY);
        b.addInterceptor(retiredGate());
        OkHttpClient events = b.addInterceptor(new EventSocketCap()).build();
        LinkEventStream s = new LinkEventStream(events, eventsRequest(), listener, scheduler);
        s.start();
        return s;
    }

    Request eventsRequest() {
        HttpUrl u = url("v1/events");
        return builder(u, true).build();
    }
}

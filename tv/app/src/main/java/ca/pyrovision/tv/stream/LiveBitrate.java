package ca.pyrovision.tv.stream;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.FileNotFoundException;
import java.io.IOException;
import java.util.UUID;
import java.util.concurrent.Executor;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import okhttp3.HttpUrl;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.ResponseBody;

public final class LiveBitrate {
    public static final int MAX_FAILURES = 3;

    public interface Endpoint {
        String capabilities() throws IOException;

        String setBitrate(int encKbps) throws IOException;
    }

    public enum Outcome { APPLIED, LIMITED, FAILED }

    public static final class Result {
        public final Outcome outcome;
        public final int appliedEncKbps;
        public final int status;
        public final String message;

        Result(Outcome outcome, int appliedEncKbps, int status, String message) {
            this.outcome = outcome;
            this.appliedEncKbps = appliedEncKbps;
            this.status = status;
            this.message = message;
        }

        @Override
        public String toString() {
            return outcome + " " + appliedEncKbps + " (" + status + (message != null ? " " + message : "") + ")";
        }
    }

    public interface Callback {
        void onResult(int askKbps, int encKbps, Result r);
    }

    public enum Support { UNKNOWN, YES, NO }

    private final Endpoint endpoint;
    private final Executor executor;
    private volatile Support support = Support.UNKNOWN;
    private volatile int failures;
    private final Object lock = new Object();
    private boolean busy;
    private Runnable waiting;

    public LiveBitrate(Endpoint endpoint, Executor executor) {
        this.endpoint = endpoint;
        this.executor = executor;
    }

    public Support support() { return support; }

    public int failures() { return failures; }

    public boolean usable() {
        return support == Support.YES && failures < MAX_FAILURES;
    }

    public void checkCapabilities(Runnable done) {
        executor.execute(() -> {
            support = probe();
            if (done != null) done.run();
        });
    }

    public boolean seamless(String codec) {
        if ("pyrowave".equals(codec)) return true;
        java.util.Set<String> s = seamlessCodecs;
        return codec != null && s != null && s.contains(codec);
    }

    private volatile java.util.Set<String> seamlessCodecs;

    private Support probe() {
        try {
            String body = endpoint.capabilities();
            seamlessCodecs = parseSeamless(body);
            return parseCapabilities(body) ? Support.YES : Support.NO;
        } catch (FileNotFoundException e) {
            return Support.NO;
        } catch (IOException | RuntimeException e) {
            return Support.NO;
        }
    }

    public void apply(int askKbps, BitrateUnits units, Callback cb) {
        final int enc = units.liveKbps(askKbps);
        Runnable job = () -> {
            Result r;
            try {
                r = parseSetBitrate(endpoint.setBitrate(enc), enc);
            } catch (IOException | RuntimeException e) {
                r = new Result(Outcome.FAILED, 0, -1, String.valueOf(e.getMessage()));
            }
            failures = r.outcome == Outcome.FAILED ? failures + 1 : 0;
            cb.onResult(askKbps, enc, r);
            Runnable next;
            synchronized (lock) {
                next = waiting;
                waiting = null;
                if (next == null) busy = false;
            }
            if (next != null) executor.execute(next);
        };
        synchronized (lock) {
            if (busy) {
                waiting = job;
                return;
            }
            busy = true;
        }
        executor.execute(job);
    }

    static boolean parseCapabilities(String body) {
        try {
            JSONArray f = new JSONObject(body).optJSONArray("features");
            if (f == null) return false;
            for (int i = 0; i < f.length(); i++) {
                if ("runtime_bitrate".equals(f.optString(i))) return true;
            }
            return false;
        } catch (Exception e) {
            return false;
        }
    }

    static java.util.Set<String> parseSeamless(String body) {
        try {
            JSONArray a = new JSONObject(body).optJSONArray("seamless_runtime_bitrate");
            if (a == null) return null;
            java.util.Set<String> out = new java.util.HashSet<>();
            for (int i = 0; i < a.length(); i++) {
                String c = a.optString(i, null);
                if (c != null) out.add(c);
            }
            return out;
        } catch (Exception e) {
            return null;
        }
    }

    private static final Pattern STATUS = Pattern.compile("status_code\\s*=\\s*\"(-?\\d+)\"");
    private static final Pattern MESSAGE = Pattern.compile("status_message\\s*=\\s*\"([^\"]*)\"");
    private static final Pattern BITRATE = Pattern.compile("<bitrate>\\s*(\\d+)\\s*</bitrate>");

    static Result parseSetBitrate(String xml, int requestedEnc) {
        if (xml == null) return new Result(Outcome.FAILED, 0, -1, "empty");
        Matcher s = STATUS.matcher(xml);
        if (!s.find()) return new Result(Outcome.FAILED, 0, -1, "no status");
        int status = Integer.parseInt(s.group(1));
        Matcher m = MESSAGE.matcher(xml);
        String msg = m.find() ? m.group(1) : null;
        Matcher b = BITRATE.matcher(xml);
        int applied = b.find() ? Integer.parseInt(b.group(1)) : 0;
        if (status == 200 && applied > 0) {
            return new Result(applied < requestedEnc ? Outcome.LIMITED : Outcome.APPLIED, applied, status, msg);
        }
        if (status == 400) return new Result(Outcome.LIMITED, 0, status, msg);
        return new Result(Outcome.FAILED, 0, status, msg);
    }

    public static final class HttpEndpoint implements Endpoint {
        private final OkHttpClient client;
        private final HttpUrl base;
        private final String uniqueId;

        public HttpEndpoint(OkHttpClient client, HttpUrl base, String uniqueId) {
            this.client = client;
            this.base = base;
            this.uniqueId = uniqueId;
        }

        HttpUrl url(String path, String bitrate) {
            HttpUrl.Builder b = base.newBuilder().addPathSegments(path);
            if (bitrate != null) b.addQueryParameter("bitrate", bitrate);
            return b.addQueryParameter("uniqueid", uniqueId)
                    .addQueryParameter("uuid", UUID.randomUUID().toString())
                    .build();
        }

        private String get(HttpUrl url) throws IOException {
            try (Response r = client.newCall(new Request.Builder().url(url).get().build()).execute()) {
                ResponseBody body = r.body();
                if (r.code() == 404) throw new FileNotFoundException(url.encodedPath());
                if (!r.isSuccessful()) throw new IOException("HTTP " + r.code());
                return body != null ? body.string() : "";
            }
        }

        @Override
        public String capabilities() throws IOException {
            return get(url("api/abr/capabilities", null));
        }

        @Override
        public String setBitrate(int encKbps) throws IOException {
            return get(url("bitrate", Integer.toString(encKbps)));
        }
    }
}

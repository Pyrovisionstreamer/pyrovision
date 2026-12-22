package ca.pyrovision.tv.link;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Objects;

public final class LinkModels {
    private LinkModels() {}

    public static final String KIND_DISPLAY = "display";
    public static final String KIND_PROGRAM = "program";
    public static final String KIND_APP = "app";
    public static final String KIND_SCREEN = "screen";
    public static final String SCREEN_ID = "screen";

    public static final class Hello {
        public final int api;
        public final String id;
        public final String name;
        public final String version;
        /** The host's link minor (v1.N); 0 from a v1.14 or older host, which does not send it. */
        public final int minor;
        /** 1 when the Host offers TLS and pairing v2; an unauthenticated hint that a pinned TV ignores. */
        public final int tls;

        public Hello(int api, String id, String name, String version, int minor) {
            this(api, id, name, version, minor, 0);
        }

        public Hello(int api, String id, String name, String version, int minor, int tls) {
            this.api = api;
            this.id = id;
            this.name = name;
            this.version = version;
            this.minor = minor;
            this.tls = tls;
        }

        /** link-api v1.16: any tls >= 1 means TLS on this port; pairing and the move-over read it the same way. */
        public boolean offersTls() {
            return tls >= 1;
        }
    }

    public static final class PairTicket {
        public final String requestId;
        public final String code;
        public final int expiresInSec;
        /** 2 for pairing v2, which sends commit instead of code; 1 otherwise. */
        public final int pair;
        public final String commit;

        public PairTicket(String requestId, String code, int expiresInSec) {
            this(requestId, code, expiresInSec, 1, null);
        }

        public PairTicket(String requestId, String code, int expiresInSec, int pair, String commit) {
            this.requestId = requestId;
            this.code = code;
            this.expiresInSec = expiresInSec;
            this.pair = pair;
            this.commit = commit;
        }
    }

    /** The Host's nonce, revealed after the TV sent its own (pairing v2). */
    public static final class PairNonce {
        public final String nh;

        public PairNonce(String nh) {
            this.nh = nh;
        }
    }

    public static final class PairPoll {
        public static final String PENDING = "pending";
        public static final String APPROVED = "approved";
        public static final String DENIED = "denied";
        public static final String EXPIRED = "expired";

        public final String status;
        public final String token;
        public final EngineIdentity engine;

        public PairPoll(String status, String token) {
            this(status, token, null);
        }

        public PairPoll(String status, String token, EngineIdentity engine) {
            this.status = status;
            this.token = token;
            this.engine = engine;
        }
    }

    public static final class EngineIdentity {
        public static final int DEFAULT_HTTP_PORT = 47989;

        public final String uniqueId;
        public final String serverCert;
        public final int httpPort;
        public final int httpsPort;

        public EngineIdentity(String uniqueId, String serverCert, int httpPort, int httpsPort) {
            this.uniqueId = uniqueId;
            this.serverCert = serverCert;
            this.httpPort = httpPort;
            this.httpsPort = httpsPort;
        }
    }

    public static final class SourceRef {
        public final String kind;
        public final String id;

        public SourceRef(String kind, String id) {
            this.kind = kind;
            this.id = id;
        }

        public boolean isDisplay() {
            return KIND_DISPLAY.equals(kind);
        }

        public boolean isApp() {
            return KIND_APP.equals(kind);
        }

        public boolean isScreen() {
            return KIND_SCREEN.equals(kind);
        }

        public static SourceRef screen() {
            return new SourceRef(KIND_SCREEN, SCREEN_ID);
        }

        @Override
        public boolean equals(Object o) {
            if (!(o instanceof SourceRef)) return false;
            SourceRef that = (SourceRef) o;
            return Objects.equals(kind, that.kind) && Objects.equals(id, that.id);
        }

        @Override
        public int hashCode() {
            return Objects.hash(kind, id);
        }

        @Override
        public String toString() {
            return kind + ":" + id;
        }
    }

    public static final class Display {
        public final String id;
        public final String name;
        public final String model;
        public final String connector;
        public final int width;
        public final int height;
        public final double refresh;
        public final boolean active;
        public final String thumbnail;

        public Display(String id, String name, String model, String connector, int width, int height,
                       double refresh, boolean active, String thumbnail) {
            this.id = id;
            this.name = name;
            this.model = model;
            this.connector = connector;
            this.width = width;
            this.height = height;
            this.refresh = refresh;
            this.active = active;
            this.thumbnail = thumbnail;
        }

        public SourceRef ref() {
            return new SourceRef(KIND_DISPLAY, id);
        }
    }

    public static final class Program {
        public final String id;
        public final String name;
        public final String title;
        public final String app;
        public final boolean active;
        public final String thumbnail;

        public Program(String id, String name, String title, String app, boolean active, String thumbnail) {
            this.id = id;
            this.name = name;
            this.title = title;
            this.app = app;
            this.active = active;
            this.thumbnail = thumbnail;
        }

        public SourceRef ref() {
            return new SourceRef(KIND_PROGRAM, id);
        }
    }

    public static final class App {
        public static final String STOPPED = "stopped";
        public static final String STARTING = "starting";
        public static final String RUNNING = "running";

        public final String id;
        public final String name;
        public final String state;
        public final String program;
        public final String icon;

        public App(String id, String name, String state, String program, String icon) {
            this.id = id;
            this.name = name;
            this.state = state;
            this.program = program;
            this.icon = icon;
        }

        public boolean isRunning() {
            return RUNNING.equals(state);
        }

        public boolean isStarting() {
            return STARTING.equals(state);
        }

        public SourceRef ref() {
            return new SourceRef(KIND_APP, id);
        }
    }

    public static final class Screen {
        public static final String POLICY_MATCH = "match";
        public static final String POLICY_FIXED = "fixed";
        public static final String POLICY_MONITOR = "monitor";

        public final int width;
        public final int height;
        public final double refresh;
        public final List<int[]> presets;
        public final boolean v110;
        public final boolean active;
        public final Mode mode;
        public final String policy;

        public Screen(int width, int height, double refresh, List<int[]> presets) {
            this(width, height, refresh, presets, false, false, null, null);
        }

        public Screen(int width, int height, double refresh, List<int[]> presets, boolean v110,
                      boolean active, Mode mode, String policy) {
            this.width = width;
            this.height = height;
            this.refresh = refresh;
            this.presets = Collections.unmodifiableList(new ArrayList<>(presets));
            this.v110 = v110;
            this.active = active;
            this.mode = mode;
            this.policy = policy;
        }

        public static final class Mode {
            public final int width;
            public final int height;
            public final double refresh;

            public Mode(int width, int height, double refresh) {
                this.width = width;
                this.height = height;
                this.refresh = refresh;
            }
        }
    }

    public static final class ClientDisplay {
        public int panelWidth, panelHeight;
        public double panelRefresh = Double.NaN;
        public Boolean hdr;
        public Boolean vrr;
        public int streamWidth, streamHeight, streamFps;
        public String pcScreen;
        public String desktop;
    }

    public static final class Sources {
        public final List<Display> displays;
        public final List<Program> programs;
        public final List<App> apps;
        public final Screen screen;

        public Sources(List<Display> displays, List<Program> programs, Screen screen) {
            this(displays, programs, new ArrayList<>(), screen);
        }

        public Sources(List<Display> displays, List<Program> programs, List<App> apps, Screen screen) {
            this.displays = Collections.unmodifiableList(new ArrayList<>(displays));
            this.programs = Collections.unmodifiableList(new ArrayList<>(programs));
            this.apps = Collections.unmodifiableList(new ArrayList<>(apps));
            this.screen = screen;
        }

        public boolean offersScreen() {
            return screen != null && screen.v110;
        }

        public static Sources empty() {
            return new Sources(new ArrayList<>(), new ArrayList<>(), new ArrayList<>(), null);
        }

        public App app(String id) {
            for (App a : apps) if (a.id.equals(id)) return a;
            return null;
        }

        public SourceRef rememberable(SourceRef live) {
            if (live == null || !KIND_PROGRAM.equals(live.kind)) return live;
            for (App a : apps) if (live.id.equals(a.program)) return a.ref();
            return live;
        }

        public String nameOf(SourceRef ref) {
            if (ref == null) return null;
            if (ref.isDisplay()) {
                for (Display d : displays) if (d.id.equals(ref.id)) return d.name;
            } else if (ref.isApp()) {
                App a = app(ref.id);
                return a != null ? a.name : null;
            } else {
                for (Program p : programs) if (p.id.equals(ref.id)) return p.name;
                for (App a : apps) if (ref.id.equals(a.program)) return a.name;
            }
            return null;
        }
    }

    public static final class Launch {
        public static final String STARTING = "starting";
        public static final String READY = "ready";
        public static final String FAILED = "failed";

        public final String appId;
        public final String name;
        public final String state;
        public final String message;
        public final long elapsedS;

        public Launch(String appId, String name, String state, String message, long elapsedS) {
            this.appId = appId;
            this.name = name;
            this.state = state;
            this.message = message;
            this.elapsedS = elapsedS;
        }
    }

    public static final class SelectResult {
        public final SourceRef source;
        public final Launch launch;

        public SelectResult(SourceRef source, Launch launch) {
            this.source = source;
            this.launch = launch;
        }

        public boolean isLaunching() {
            return launch != null;
        }
    }

    public static final class Session {
        public final String clientName;
        public final String app;
        public final int width;
        public final int height;
        public final int fps;
        public final String codec;
        public final int bitrateKbps;

        public Session(String clientName, String app, int width, int height, int fps,
                       String codec, int bitrateKbps) {
            this.clientName = clientName;
            this.app = app;
            this.width = width;
            this.height = height;
            this.fps = fps;
            this.codec = codec;
            this.bitrateKbps = bitrateKbps;
        }
    }

    public static final class StreamSession {
        public final String clientName;
        public final String codec;
        public final int width;
        public final int height;
        public final int bitrateKbps;
        public final double hostAvgMs;
        public final boolean you;

        public StreamSession(String clientName, String codec, int width, int height, int bitrateKbps,
                             double hostAvgMs, boolean you) {
            this.clientName = clientName;
            this.codec = codec;
            this.width = width;
            this.height = height;
            this.bitrateKbps = bitrateKbps;
            this.hostAvgMs = hostAvgMs;
            this.you = you;
        }
    }

    public static final class Status {
        public static final String HEALTH_GOOD = "good";
        public static final String HEALTH_FAIR = "fair";
        public static final String HEALTH_POOR = "poor";
        public static final String HEALTH_UNKNOWN = "unknown";

        public static final String ENGINE_RUNNING = "running";
        public static final String ENGINE_RESTARTING = "restarting";
        public static final String ENGINE_STOPPED = "stopped";
        public static final String ENGINE_UNREACHABLE = "unreachable";

        public final boolean streaming;
        public final boolean engineRunning;
        public final String engineVersion;
        public String engineState;
        public final SourceRef source;
        public final Session session;
        public final double hostAvgMs;
        public final double hostMaxMs;
        public final String health;
        public final ClientStats client;
        public final Launch launch;
        public List<StreamSession> sessions;
        public boolean engineMakesScreen;
        public TvUpdate tvUpdate;

        public Status(boolean streaming, boolean engineRunning, String engineVersion,
                      SourceRef source, Session session, double hostAvgMs, double hostMaxMs,
                      String health) {
            this(streaming, engineRunning, engineVersion, source, session, hostAvgMs, hostMaxMs, health, null);
        }

        public Status(boolean streaming, boolean engineRunning, String engineVersion,
                      SourceRef source, Session session, double hostAvgMs, double hostMaxMs,
                      String health, ClientStats client) {
            this(streaming, engineRunning, engineVersion, source, session, hostAvgMs, hostMaxMs, health, client, null);
        }

        public Status(boolean streaming, boolean engineRunning, String engineVersion,
                      SourceRef source, Session session, double hostAvgMs, double hostMaxMs,
                      String health, ClientStats client, Launch launch) {
            this.launch = launch;
            this.client = client;
            this.streaming = streaming;
            this.engineRunning = engineRunning;
            this.engineVersion = engineVersion;
            this.source = source;
            this.session = session;
            this.hostAvgMs = hostAvgMs;
            this.hostMaxMs = hostMaxMs;
            this.health = health;
        }

        public boolean hasHostLatency() {
            return !Double.isNaN(hostAvgMs);
        }

        public boolean engineRestarting() {
            return ENGINE_RESTARTING.equals(engineState);
        }

        public int deviceCount() {
            if (!streaming) return 0;
            if (sessions == null) return session != null ? 1 : 0;
            return sessions.size();
        }

        public StreamSession own() {
            if (sessions == null) return null;
            for (StreamSession s : sessions) {
                if (s.you) return s;
            }
            return null;
        }

        public List<String> otherNames() {
            List<String> names = new ArrayList<>();
            if (sessions == null) return names;
            for (StreamSession s : sessions) {
                if (!s.you) names.add(s.clientName);
            }
            return names;
        }
    }

    public static final class TvUpdate {
        public final int versionCode;
        public final String versionName;
        public final String notes;
        public final String pageUrl;

        public TvUpdate(int versionCode, String versionName, String notes, String pageUrl) {
            this.versionCode = versionCode;
            this.versionName = versionName;
            this.notes = notes;
            this.pageUrl = pageUrl;
        }
    }

    public static final class ClientStats {
        public final double networkMs;
        public final double networkVarMs;
        public final double decodeMs;
        public final double framesDroppedPct;
        public final double bitrateKbps;
        public final String deviceName;
        public double receivedFps = Double.NaN;
        public double renderedFps = Double.NaN;
        public String decoder;
        public double idrCount = Double.NaN;
        public double wifiRssiDbm = Double.NaN;
        public String pacing;
        public double displayHz = Double.NaN;
        public String bitrateControl;

        public ClientStats(double networkMs, double networkVarMs, double decodeMs,
                           double framesDroppedPct, double bitrateKbps) {
            this(networkMs, networkVarMs, decodeMs, framesDroppedPct, bitrateKbps, null);
        }

        public ClientStats(double networkMs, double networkVarMs, double decodeMs,
                           double framesDroppedPct, double bitrateKbps, String deviceName) {
            this.networkMs = networkMs;
            this.networkVarMs = networkVarMs;
            this.decodeMs = decodeMs;
            this.framesDroppedPct = framesDroppedPct;
            this.bitrateKbps = bitrateKbps;
            this.deviceName = deviceName;
        }
    }

    public static class FocusResult {
        public final String focused;
        public final int windows;

        public FocusResult(String focused, int windows) {
            this.focused = focused != null ? focused : "";
            this.windows = windows;
        }
    }

    public static class Event {
        public static final String TYPE_SOURCES = "sources";
        public static final String TYPE_STATUS = "status";
        public static final String TYPE_SOURCE_CHANGED = "source_changed";
        public static final String TYPE_UNPAIRED = "unpaired";
        public static final String TYPE_LAUNCH = "launch";

        public final String type;
        public final Status status;
        public final SourceRef source;
        public final boolean live;
        public final Launch launch;

        public Event(String type, Status status, SourceRef source, boolean live) {
            this(type, status, source, live, null);
        }

        public Event(String type, Status status, SourceRef source, boolean live, Launch launch) {
            this.type = type;
            this.status = status;
            this.source = source;
            this.live = live;
            this.launch = launch;
        }
    }
}

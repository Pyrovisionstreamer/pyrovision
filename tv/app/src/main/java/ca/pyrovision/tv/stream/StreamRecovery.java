package ca.pyrovision.tv.stream;

import android.view.KeyEvent;

import java.util.Locale;

import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;
import ca.pyrovision.tv.link.EngineState;
import ca.pyrovision.tv.pyrowave.PyroModes;

public final class StreamRecovery {
    private StreamRecovery() {}

    public static final String PREF_KEY = "pyro_auto_reconnect";
    public static final boolean PREF_DEFAULT = true;

    public static final long WINDOW_MS = 10_000;
    static final long[] CHECK_AT_MS = {500, 1_500, 3_000, 5_000, 7_500};
    public static final int MAX_TRIES = CHECK_AT_MS.length;
    public static final long CHECK_CONNECT_MS = 1_000;
    public static final long MIN_CHECK_MS = 500;
    public static final int MAX_RESTARTS = 2;
    public static final long STABLE_MS = 30_000;

    static final int EPIPE = 32;
    static final int EADDRNOTAVAIL = 99;
    static final int ENETDOWN = 100;
    static final int ENETUNREACH = 101;
    static final int ENETRESET = 102;
    static final int ECONNABORTED = 103;
    static final int ECONNRESET = 104;
    static final int ENOTCONN = 107;
    static final int ETIMEDOUT = 110;
    static final int ECONNREFUSED = 111;
    static final int EHOSTDOWN = 112;
    static final int EHOSTUNREACH = 113;

    static final int[] SOCKET_ERRORS = {EPIPE, EADDRNOTAVAIL, ENETDOWN, ENETUNREACH, ENETRESET,
            ECONNABORTED, ECONNRESET, ENOTCONN, ETIMEDOUT, ECONNREFUSED, EHOSTDOWN, EHOSTUNREACH};

    public enum End {
        PC_ENDED,
        OUT_OF_MEMORY,
        DECODER,
        NO_START,
        PC_ERROR,
        LOST
    }

    public static End classify(int code) {
        switch (code) {
            case MoonBridge.ML_ERROR_GRACEFUL_TERMINATION:
                return End.PC_ENDED;
            case GpuMemory.TERMINATED:
                return End.OUT_OF_MEMORY;
            case DecoderRecovery.CLIENT_ERROR_DECODER:
                return End.DECODER;
            case MoonBridge.ML_ERROR_NO_VIDEO_TRAFFIC:
            case MoonBridge.ML_ERROR_NO_VIDEO_FRAME:
            case MoonBridge.ML_ERROR_UNEXPECTED_EARLY_TERMINATION:
                return End.NO_START;
            default:
                return lostConnection(code) ? End.LOST : End.PC_ERROR;
        }
    }

    public static boolean lostConnection(int code) {
        return code == StreamEnd.LOST_CONNECTION || socketError(code);
    }

    static boolean socketError(int code) {
        for (int e : SOCKET_ERRORS) {
            if (e == code) return true;
        }
        return false;
    }

    public static boolean transientStart(String stage, int portFlags, int errorCode) {
        int http = MoonBridge.ML_PORT_FLAG_TCP_47984 | MoonBridge.ML_PORT_FLAG_TCP_47989;
        if (portFlags == http && errorCode == 0) return true;
        if (portFlags == 0 || stage == null || stage.toLowerCase(Locale.ROOT).contains("video")) return false;
        return errorCode == StreamEnd.LOST_CONNECTION || socketError(errorCode);
    }

    public static final class Situation {
        public boolean enabled;
        public boolean userEnding;
        public boolean away;
        public boolean streamed;
        public boolean otherRestart;
        public boolean outOfMemory;
        public boolean unpaired;
        public boolean engineDown;
    }

    public enum Verdict {
        RECONNECT,
        NOT_LOST,
        OFF,
        OTHER_RESTART,
        USER_ENDED,
        AWAY,
        OUT_OF_MEMORY,
        NEVER_STREAMED,
        UNPAIRED,
        SPENT
    }

    public static Verdict afterLoss(int code, Situation s, Series series, long now) {
        if (!lostConnection(code)) return Verdict.NOT_LOST;
        return guard(s, series, now);
    }

    public static Verdict afterStartFailure(boolean transientFailure, Situation s, Series series, long now) {
        if (!transientFailure) return Verdict.NOT_LOST;
        return guard(s, series, now);
    }

    private static Verdict guard(Situation s, Series series, long now) {
        if (!s.enabled) return Verdict.OFF;
        if (s.otherRestart) return Verdict.OTHER_RESTART;
        if (s.userEnding) return Verdict.USER_ENDED;
        if (s.away) return Verdict.AWAY;
        if (s.outOfMemory) return Verdict.OUT_OF_MEMORY;
        if (!s.streamed) return Verdict.NEVER_STREAMED;
        if (s.unpaired) return Verdict.UNPAIRED;
        if (series == null || series.nextWait(now) < 0) return Verdict.SPENT;
        return Verdict.RECONNECT;
    }

    public static final class Series {
        public final long since;
        public final int tries;
        public final int restarts;

        public Series(long since, int tries, int restarts) {
            this.since = since;
            this.tries = Math.max(0, tries);
            this.restarts = Math.max(0, restarts);
        }

        public static Series begin(long now) {
            return new Series(now, 0, 0);
        }

        public static Series onLoss(Series carried, long connectedAt, long now) {
            if (carried != null && (connectedAt < 0 || now - connectedAt < STABLE_MS)) return carried;
            return begin(now);
        }

        public long nextWait(long now) {
            if (tries >= MAX_TRIES || now < since) return -1;
            long start = Math.max(now, since + CHECK_AT_MS[tries]);
            return start <= since + WINDOW_MS - MIN_CHECK_MS ? start - now : -1;
        }

        public long checkBudgetMs(long now) {
            return Math.max(0, since + WINDOW_MS - now);
        }

        public long checkConnectMs(long now) {
            return Math.max(1, Math.min(CHECK_CONNECT_MS, checkBudgetMs(now)));
        }

        public Series tried() {
            return new Series(since, tries + 1, restarts);
        }

        public boolean mayRestart() {
            return restarts < MAX_RESTARTS;
        }

        public Series restarted() {
            return new Series(since, tries, restarts + 1);
        }

        @Override
        public String toString() {
            return "try " + tries + "/" + MAX_TRIES + ", restart " + restarts + "/" + MAX_RESTARTS;
        }
    }

    public enum Probe {
        UNREACHABLE,
        READY,
        NOT_RUNNING,
        OTHER_APP,
        NOT_PAIRED,
        REFUSED,
        ENGINE_DOWN
    }

    public static Probe probe(boolean paired, int currentApp, int appId) {
        if (!paired) return Probe.NOT_PAIRED;
        if (currentApp <= 0) return Probe.NOT_RUNNING;
        return currentApp == appId ? Probe.READY : Probe.OTHER_APP;
    }

    public static Probe refused(int httpStatus) {
        return httpStatus == 401 || httpStatus == 403 ? Probe.NOT_PAIRED : Probe.REFUSED;
    }

    public enum Next {
        RESTART,
        WAIT,
        GIVE_UP,
        PC_ENDED,
        UNPAIRED,
        REFUSED
    }

    public static Next afterProbe(Probe p, Series s, long now) {
        switch (p) {
            case READY:
                return s.mayRestart() ? Next.RESTART : Next.GIVE_UP;
            case NOT_RUNNING:
            case OTHER_APP:
            case ENGINE_DOWN:
                return Next.PC_ENDED;
            case NOT_PAIRED:
                return Next.UNPAIRED;
            case REFUSED:
                return Next.REFUSED;
            default:
                return s.nextWait(now) >= 0 ? Next.WAIT : Next.GIVE_UP;
        }
    }

    public static final String RUNNING_GAME_UUID = "9a1c5a25-58fe-40e0-b9aa-7d3f00000007";

    public static final class Hidden {
        public final int id;
        public final String title;

        public Hidden(int id, String title) {
            this.id = id;
            this.title = title;
        }

        @Override
        public String toString() {
            return "\"" + title + "\" (" + id + ")";
        }
    }

    public static Hidden hiddenRunning(java.util.List<String> uuids, java.util.List<Integer> ids,
                                       java.util.List<String> titles) {
        if (uuids == null || ids == null || titles == null) return null;
        for (int i = 0; i < uuids.size() && i < ids.size() && i < titles.size(); i++) {
            if (RUNNING_GAME_UUID.equalsIgnoreCase(uuids.get(i)) && titles.get(i) != null) {
                return new Hidden(ids.get(i), plainTitle(titles.get(i)));
            }
        }
        return null;
    }

    public static int hiddenId(int appId) {
        final int mask = 0x7fffffff;
        int source = appId & mask;
        int c = (source ^ 0x40000000) & mask;
        while (c == 0 || c == source || reservedId(c)) {
            c = c == mask ? 1 : c + 1;
        }
        return c;
    }

    private static boolean reservedId(int id) {
        return (id >= 2147483501 && id <= 2147483507) || id == 2147483511 || id == 2147483514
                || id == 2147483515 || id == 2147483516 || (id >= 2147483601 && id <= 2147483606);
    }

    static boolean isOurs(Hidden hidden, int appId, String appName) {
        if (hidden == null) return false;
        if (hidden.id == hiddenId(appId) || hidden.id == appId) return true;
        boolean noAppId = hidden.id <= 0 || hidden.id == 2147483507;
        return noAppId && appName != null && plainTitle(appName).equals(hidden.title);
    }

    static String plainTitle(String title) {
        return title.replaceFirst("^[\\s\\u200B\\u200C]+", "");
    }

    public static Hidden hiddenRunning(java.util.List<ca.pyrovision.tv.core.nvstream.http.NvApp> apps)
            throws java.io.IOException {
        if (apps.size() == 1 && apps.get(0).getUuid().isEmpty() && apps.get(0).getAppId() == 114514) {
            throw new java.io.IOException("the PC doesn't let this device list its applications");
        }
        java.util.List<String> uuids = new java.util.ArrayList<>(), titles = new java.util.ArrayList<>();
        java.util.List<Integer> ids = new java.util.ArrayList<>();
        for (ca.pyrovision.tv.core.nvstream.http.NvApp a : apps) {
            uuids.add(a.getUuid());
            ids.add(a.getAppId());
            titles.add(a.getAppName());
        }
        return hiddenRunning(uuids, ids, titles);
    }

    public static Probe probe(boolean paired, int currentApp, int appId, Hidden hidden, String appName) {
        Probe p = probe(paired, currentApp, appId);
        if (p != Probe.NOT_RUNNING || hidden == null) return p;
        return isOurs(hidden, appId, appName) ? Probe.READY : Probe.OTHER_APP;
    }

    public static boolean recoveryStart(int runningApp, int appId, Hidden hidden, String appName) {
        if (runningApp == appId) return true;
        return runningApp <= 0 && probe(true, runningApp, appId, hidden, appName) == Probe.READY;
    }

    public static boolean cardAtOnce(boolean wouldRecover, boolean networkLost) {
        return wouldRecover && networkLost;
    }

    public static final String MARKER_QUERY = "&pyrovision_reconnect=1";

    public static String markerQuery(boolean reconnect, String verb) {
        return reconnect && "resume".equals(verb) ? MARKER_QUERY : "";
    }

    public static final int RESUME_ENDED_STATUS = 423;
    public static final String RESUME_ENDED_MESSAGE = "The PC ended this device's stream. Start it again to reconnect.";
    public static final int RESUME_NO_APP_STATUS = 503;
    public static final String RESUME_NO_APP_MESSAGE = "No running app to resume";

    public enum ResumeRefusal {
        ENDED_BY_PC,
        APP_CLOSED,
        OTHER
    }

    public static ResumeRefusal resumeRefusal(int status, String message) {
        if (status == RESUME_ENDED_STATUS) return ResumeRefusal.ENDED_BY_PC;
        if (status == RESUME_NO_APP_STATUS && message != null && message.startsWith(RESUME_NO_APP_MESSAGE)) {
            return ResumeRefusal.APP_CLOSED;
        }
        return ResumeRefusal.OTHER;
    }

    public static boolean askHostFirst(boolean wouldRecover, long msSinceAlive) {
        return !wouldRecover || msSinceAlive <= StreamEnd.ALIVE_MS;
    }

    public static boolean trustHostEnd(EngineState engine, boolean wouldRecover) {
        return !(wouldRecover && engine == EngineState.UNREACHABLE);
    }

    public enum Key {
        PASS,
        CONSUME,
        LEAVE
    }

    public static Key key(boolean recovering, int keyCode, int action) {
        if (!recovering) return Key.PASS;
        switch (keyCode) {
            case KeyEvent.KEYCODE_BACK:
            case KeyEvent.KEYCODE_BUTTON_B:
            case KeyEvent.KEYCODE_ESCAPE:
                return action == KeyEvent.ACTION_UP ? Key.LEAVE : Key.CONSUME;
            default:
                return Key.PASS;
        }
    }

    public static int resumeKbps(boolean auto, int currentKbps) {
        return auto && currentKbps > 0 ? Math.min(currentKbps, PyroModes.ENGINE_MAX_KBPS) : 0;
    }

    public static String codeText(int code) {
        return Math.abs((long) code) > 1000 ? Integer.toHexString(code) : Integer.toString(code);
    }
}

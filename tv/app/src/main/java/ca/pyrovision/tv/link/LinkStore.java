package ca.pyrovision.tv.link;

import ca.pyrovision.tv.core.LimeLog;

import android.content.Context;
import android.content.SharedPreferences;

import java.util.UUID;

import ca.pyrovision.tv.link.LinkModels.SourceRef;

public class LinkStore {
    private static final String FILE = "pyrovision_link";

    private static final String DEVICE_ID = "device_id";
    private static final String HOST_ID = "host_id";
    private static final String HOST_NAME = "host_name";
    private static final String HOST_ADDRESS = "host_address";
    private static final String HOST_PORT = "host_port";
    private static final String TOKEN = "token";
    private static final String MOONLIGHT_UUID = "moonlight_uuid";
    private static final String PENDING_ENGINE = "pending_engine";
    private static final String LAST_KIND = "last_source_kind";
    private static final String LAST_ID = "last_source_id";
    private static final String LAST_NAME = "last_source_name";
    private static final String LAST_TOTAL = "last_latency_total";
    private static final String LAST_HOST = "last_latency_host";
    private static final String LAST_NET = "last_latency_net";
    private static final String LAST_DECODE = "last_latency_decode";
    private static final String LAST_RES = "last_session_res";
    private static final String LAST_TRANSPORT = "last_session_transport";
    private static final String LAST_MODE = "last_stream_mode";
    private static final String PAD_KEYS_GAMES = "pad_keys_games";
    private static final String GAME_MODE_HINT = "game_mode_hint_shown";
    private static final String PICTURE_TIP = "picture_tip_shown";
    private static final String BITRATE_MODE = "bitrate_mode";

    public static final int BITRATE_AUTO = 0;

    private static final String[] PER_PC = {LAST_KIND, LAST_ID, LAST_NAME, LAST_TOTAL, LAST_HOST,
            LAST_NET, LAST_DECODE, LAST_RES, LAST_TRANSPORT, LAST_MODE, PAD_KEYS_GAMES};

    private final SharedPreferences prefs;

    public LinkStore(Context context) {
        this(context.getApplicationContext().getSharedPreferences(FILE, Context.MODE_PRIVATE));
    }

    LinkStore(SharedPreferences prefs) {
        this.prefs = prefs;
        dropUnkeyedLastStream();
    }

    static String perPc(String key, String hostId) {
        return hostId == null || hostId.isEmpty() ? key : key + "@" + hostId;
    }

    private String pc(String key) {
        return perPc(key, hostId());
    }

    private void dropUnkeyedLastStream() {
        String id = hostId();
        if (id == null || id.isEmpty() || !prefs.contains(LAST_TOTAL) && !prefs.contains(LAST_KIND)) return;
        SharedPreferences.Editor e = prefs.edit();
        for (String k : PER_PC) e.remove(k);
        e.apply();
    }

    public synchronized String deviceId() {
        String id = prefs.getString(DEVICE_ID, null);
        if (id == null) {
            id = UUID.randomUUID().toString();
            prefs.edit().putString(DEVICE_ID, id).apply();
        }
        return id;
    }

    public boolean isPaired() {
        return prefs.getString(TOKEN, null) != null && prefs.getString(HOST_ADDRESS, null) != null;
    }

    public String token() { return prefs.getString(TOKEN, null); }
    public String hostId() { return prefs.getString(HOST_ID, null); }
    public String hostName() { return prefs.getString(HOST_NAME, "PC"); }
    public String hostAddress() { return prefs.getString(HOST_ADDRESS, null); }
    public int hostPort() { return prefs.getInt(HOST_PORT, LinkClient.DEFAULT_PORT); }

    public String baseUrl() {
        String addr = hostAddress();
        return addr == null ? null : LinkClient.baseUrlFor(addr, hostPort());
    }

    public boolean savePairing(String hostId, String hostName, String address, int port, String token) {
        boolean ok = prefs.edit()
                .putString(HOST_ID, hostId)
                .putString(HOST_NAME, hostName)
                .putString(HOST_ADDRESS, address)
                .putInt(HOST_PORT, port)
                .putString(TOKEN, token)
                .remove(MOONLIGHT_UUID)
                .remove(PENDING_ENGINE)
                .commit();
        ca.pyrovision.tv.stream.NetBinding.pcMoved(address);
        if (!ok) {
            LimeLog.warning("Pyrovision: the pairing with Pyrovision Host couldn't be written to the disk");
        }
        return ok;
    }

    public boolean savePendingEngine(String uniqueId, String identityJson) {
        boolean ok = prefs.edit().putString(MOONLIGHT_UUID, uniqueId).putString(PENDING_ENGINE, identityJson).commit();
        if (!ok) {
            LimeLog.warning("Pyrovision: the engine identity from the pairing couldn't be written to the disk");
        }
        return ok;
    }

    public String pendingEngine() { return prefs.getString(PENDING_ENGINE, null); }

    public void clearPendingEngine() {
        prefs.edit().remove(PENDING_ENGINE).apply();
    }

    public void setHostId(String id) {
        String old = hostId();
        if (id == null || id.isEmpty() || old != null && !old.isEmpty()) return;
        SharedPreferences.Editor e = prefs.edit().putString(HOST_ID, id);
        java.util.Map<String, ?> all = prefs.getAll();
        for (String k : PER_PC) {
            Object v = all.get(k);
            if (v == null) continue;
            String keyed = perPc(k, id);
            if (v instanceof String) e.putString(keyed, (String) v);
            else if (v instanceof Float) e.putFloat(keyed, (Float) v);
            else if (v instanceof Integer) e.putInt(keyed, (Integer) v);
            e.remove(k);
        }
        if (!e.commit()) {
            LimeLog.warning("Pyrovision: the Host's id couldn't be written to the disk");
        }
    }

    public void updateAddress(String address, int port) {
        prefs.edit().putString(HOST_ADDRESS, address).putInt(HOST_PORT, port).apply();
        ca.pyrovision.tv.stream.NetBinding.pcMoved(address);
    }

    public void updateHostName(String name) {
        prefs.edit().putString(HOST_NAME, name).apply();
    }

    public void forget() {
        SharedPreferences.Editor e = prefs.edit();
        for (String k : PER_PC) e.remove(pc(k));
        e.remove(HOST_ID).remove(HOST_NAME).remove(HOST_ADDRESS).remove(HOST_PORT)
                .remove(TOKEN).remove(MOONLIGHT_UUID).remove(PENDING_ENGINE)
                .apply();
    }

    public String moonlightUuid() { return prefs.getString(MOONLIGHT_UUID, null); }

    public void setMoonlightUuid(String uuid) {
        prefs.edit().putString(MOONLIGHT_UUID, uuid).apply();
    }

    public SourceRef lastSource() {
        String kind = prefs.getString(pc(LAST_KIND), null);
        String id = prefs.getString(pc(LAST_ID), null);
        return kind != null && id != null ? new SourceRef(kind, id) : null;
    }

    public String lastSourceName() { return prefs.getString(pc(LAST_NAME), null); }

    public void setLastSource(SourceRef ref, String name) {
        prefs.edit().putString(pc(LAST_KIND), ref.kind).putString(pc(LAST_ID), ref.id)
                .putString(pc(LAST_NAME), name).apply();
    }

    public void clearLastSource() {
        prefs.edit().remove(pc(LAST_KIND)).remove(pc(LAST_ID)).remove(pc(LAST_NAME)).apply();
    }

    public void setLastLatency(float total, float host, float net, float decode, String resolution,
                               String transport) {
        prefs.edit().putFloat(pc(LAST_TOTAL), total).putFloat(pc(LAST_HOST), host)
                .putFloat(pc(LAST_NET), net).putFloat(pc(LAST_DECODE), decode)
                .putString(pc(LAST_RES), resolution).putString(pc(LAST_TRANSPORT), transport).apply();
    }

    public float lastTotal() { return prefs.getFloat(pc(LAST_TOTAL), Float.NaN); }
    public float lastHost() { return prefs.getFloat(pc(LAST_HOST), Float.NaN); }
    public float lastNet() { return prefs.getFloat(pc(LAST_NET), Float.NaN); }
    public float lastDecode() { return prefs.getFloat(pc(LAST_DECODE), Float.NaN); }
    public String lastResolution() { return prefs.getString(pc(LAST_RES), null); }
    public String lastTransport() { return prefs.getString(pc(LAST_TRANSPORT), null); }

    public void setLastMode(ca.pyrovision.tv.stream.StreamMode mode) {
        prefs.edit().putString(pc(LAST_MODE), mode.encode()).apply();
    }

    public ca.pyrovision.tv.stream.StreamMode lastMode() {
        return ca.pyrovision.tv.stream.StreamMode.parse(prefs.getString(pc(LAST_MODE), null));
    }

    public ca.pyrovision.tv.stream.StreamMode selectHint(LinkModels.Status status) {
        return status != null && status.streaming ? null : lastMode();
    }

    public String padKeysGames() { return prefs.getString(pc(PAD_KEYS_GAMES), null); }

    public void setPadKeysGames(String encoded) {
        prefs.edit().putString(pc(PAD_KEYS_GAMES), encoded).apply();
    }

    public boolean gameModeHintShown() { return prefs.getBoolean(GAME_MODE_HINT, false); }

    public void setGameModeHintShown() {
        prefs.edit().putBoolean(GAME_MODE_HINT, true).apply();
    }

    public boolean pictureTipShown() { return prefs.getBoolean(PICTURE_TIP, false); }

    public void setPictureTipShown() {
        prefs.edit().putBoolean(PICTURE_TIP, true).apply();
    }

    public int bitrateMode() { return prefs.getInt(BITRATE_MODE, BITRATE_AUTO); }

    public void setBitrateMode(int kbpsOrAuto) {
        prefs.edit().putInt(BITRATE_MODE, kbpsOrAuto).apply();
    }
}

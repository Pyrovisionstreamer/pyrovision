package ca.pyrovision.tv.link;

import ca.pyrovision.tv.core.LimeLog;

import android.content.Context;
import android.content.SharedPreferences;

import java.util.Collections;
import java.util.LinkedHashSet;
import java.util.Set;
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
    private static final String PREVIOUS_TOKEN = "previous_token";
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
    private static final String HOST_SPKI = "host_spki";
    private static final String LINK_SECURITY = "link_security";
    private static final String SECURITY_TLS = "tls1";
    // Engine patch 0261 takes up to 8 link keys from the Host; the pin holds any of them.
    static final int MAX_PINS = 8;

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
        return addr == null ? null : LinkClient.baseUrlFor(addr, hostPort(), isPinned());
    }

    /** SHA-256 hex of each pinned Host key; empty when the link is plain or the stored pin is broken. */
    public Set<String> hostSpki() {
        String v = prefs.getString(HOST_SPKI, null);
        if (v == null || !SECURITY_TLS.equals(prefs.getString(LINK_SECURITY, null))) return Collections.emptySet();
        Set<String> out = new LinkedHashSet<>();
        for (String s : v.split(",")) {
            if (!isKeyHash(s)) return Collections.emptySet();
            out.add(s);
        }
        return out.size() > MAX_PINS ? Collections.<String>emptySet() : Collections.unmodifiableSet(out);
    }

    /** Pinned when either pin key is stored: a half-written pin is pinned and broken, never plain. */
    public boolean isPinned() {
        return prefs.getString(LINK_SECURITY, null) != null || prefs.getString(HOST_SPKI, null) != null;
    }

    private static boolean isKeyHash(String s) {
        return s != null && s.matches("[0-9a-f]{64}");
    }

    /** A v1 (plain) pairing would drop the pin, so a pinned TV refuses it until the PC is forgotten. */
    public void requirePlainPairingAllowed() throws LinkException {
        if (isPinned()) throw LinkTls.plainPairingRefused();
    }

    /**
     * "Pair again" forgets first only when nothing is pinned. A pinned pairing stays until a v2 pairing
     * replaces it or the user picks Forget, so a rogue that prompts Pair again can't get a v1 pairing.
     */
    public boolean pairAgainForgetsFirst() {
        return !isPinned();
    }

    /** At most two keys, so a later Host can announce its next key before it switches (§3.3). */
    public void setHostSpki(Set<String> spkiHex) {
        // Unpinning with the token kept would send it on plain http; forget() is the only way out.
        if (spkiHex == null || spkiHex.isEmpty()) throw new IllegalArgumentException("no pinned key");
        SharedPreferences.Editor e = prefs.edit();
        pin(e, spkiHex);
        if (!e.commit()) {
            LimeLog.warning("Pyrovision: the Host's link key couldn't be written to the disk");
        }
    }

    private static void pin(SharedPreferences.Editor e, Set<String> spkiHex) {
        if (spkiHex == null || spkiHex.isEmpty()) {
            e.remove(HOST_SPKI).remove(LINK_SECURITY);
            return;
        }
        if (spkiHex.size() > MAX_PINS) throw new IllegalArgumentException("more than " + MAX_PINS + " pinned keys");
        for (String s : spkiHex) {
            if (!isKeyHash(s)) throw new IllegalArgumentException("not a key hash: " + s);
        }
        e.putString(HOST_SPKI, String.join(",", spkiHex)).putString(LINK_SECURITY, SECURITY_TLS);
    }

    /** A plain pairing; callers check requirePlainPairingAllowed first, as it never replaces a pin. */
    public boolean savePairing(String hostId, String hostName, String address, int port, String token) {
        if (isPinned()) throw new IllegalStateException("a plain pairing would drop the pin");
        return savePairing(hostId, hostName, address, port, token, null);
    }

    /** Writes the token and the pin in one commit. A pin is replaced, never cleared: forget() does that. */
    public boolean savePairing(String hostId, String hostName, String address, int port, String token,
                               Set<String> spkiHex) {
        if ((spkiHex == null || spkiHex.isEmpty()) && isPinned()) {
            throw new IllegalStateException("a pairing without a key would drop the pin");
        }
        SharedPreferences.Editor e = prefs.edit()
                .putString(HOST_ID, hostId)
                .putString(HOST_NAME, hostName)
                .putString(HOST_ADDRESS, address)
                .putInt(HOST_PORT, port)
                .putString(TOKEN, token)
                .remove(PREVIOUS_TOKEN)
                .remove(MOONLIGHT_UUID)
                .remove(PENDING_ENGINE);
        // Bare keys belong to an earlier PC without an id; a pinned Pair again doesn't forget() first.
        String oldId = hostId();
        if (oldId == null || oldId.isEmpty()) {
            for (String k : PER_PC) e.remove(k);
        }
        pin(e, spkiHex);
        boolean ok = e.commit();
        ca.pyrovision.tv.stream.NetBinding.pcMoved(address);
        if (!ok) {
            LimeLog.warning("Pyrovision: the pairing with Pyrovision Host couldn't be written to the disk");
        }
        return ok;
    }

    /**
     * Design §6: the move to the pinned link keeps the pairing and its Moonlight entry, so only the
     * token and the pin change, in one commit. False when the pairing changed or got a pin meanwhile.
     */
    public synchronized boolean pinWithToken(String oldToken, String newToken, Set<String> spkiHex) {
        if (spkiHex == null || spkiHex.isEmpty()) throw new IllegalArgumentException("no pinned key");
        SharedPreferences.Editor e = prefs.edit().putString(TOKEN, newToken).putString(PREVIOUS_TOKEN, oldToken);
        pin(e, spkiHex); // throws on a bad set before anything is written
        if (!isPaired() || isPinned() || oldToken == null || !oldToken.equals(token()) || newToken == null) {
            return false;
        }
        if (!e.commit()) {
            LimeLog.warning("Pyrovision: the encrypted link couldn't be written to the disk");
            return false;
        }
        return true;
    }

    /** The plain-era token, kept from the move until the new token's first use (design §6). */
    public String previousToken() { return prefs.getString(PREVIOUS_TOKEN, null); }

    /** The old token upgraded again: the new token replaces {@code current}; the old one stays. */
    public synchronized boolean replaceToken(String current, String next) {
        if (!isPinned() || previousToken() == null || current == null || !current.equals(token()) || next == null) {
            return false;
        }
        if (!prefs.edit().putString(TOKEN, next).commit()) {
            LimeLog.warning("Pyrovision: the new link token couldn't be written to the disk");
            return false;
        }
        return true;
    }

    /** The token in use worked, so the Host has dropped the old one too. */
    public synchronized void dropPreviousToken(String current) {
        if (current == null || !current.equals(token()) || previousToken() == null) return;
        prefs.edit().remove(PREVIOUS_TOKEN).apply();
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
                .remove(TOKEN).remove(PREVIOUS_TOKEN).remove(MOONLIGHT_UUID).remove(PENDING_ENGINE)
                .remove(HOST_SPKI).remove(LINK_SECURITY)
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

    /**
     * Saves a pick made while {@code running} runs; true when it needs a reconnect. A rate only
     * PyroWave takes stays saved while HEVC runs Auto, so picking what runs can still change it.
     */
    public boolean pickBitrate(int kbpsOrAuto, int running) {
        if (kbpsOrAuto != bitrateMode()) setBitrateMode(kbpsOrAuto);
        return kbpsOrAuto != running;
    }
}

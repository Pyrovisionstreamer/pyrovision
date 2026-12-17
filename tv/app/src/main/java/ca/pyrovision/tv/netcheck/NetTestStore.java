package ca.pyrovision.tv.netcheck;

import org.json.JSONException;
import org.json.JSONObject;

import ca.pyrovision.tv.settings.Prefs;

public final class NetTestStore {
    public static final String FILE = "pyro_nettest";
    public static final long MAX_AGE_MS = 30L * 24 * 3600 * 1000;
    static final long RETRY_AFTER_MS = 10 * 60 * 1000;
    static final String LAST_KEY = "last";

    public static final class Entry {
        public final NetTest.Result result;
        public final String network, iface, host;
        public final String band;

        Entry(NetTest.Result result, String network, String iface, String host, String band) {
            this.result = result;
            this.network = network;
            this.iface = iface;
            this.host = host;
            this.band = band;
        }
    }

    private final Prefs prefs;

    public NetTestStore(Prefs prefs) {
        this.prefs = prefs;
    }

    static String resultKey(String key) {
        return "r|" + (key == null ? "?" : key);
    }

    static String noticeKey(String key) {
        return "n|" + (key == null ? "?" : key);
    }

    static String attemptKey(String key) {
        return "a|" + (key == null ? "?" : key);
    }

    public Entry get(String key) {
        String v = prefs.getString(resultKey(key), null);
        if (v == null) return null;
        try {
            JSONObject o = new JSONObject(v);
            NetTest.Result r = NetTest.fromJson(o);
            return r == null ? null : new Entry(r, o.optString("network", null), o.optString("iface", null),
                    o.optString("host", null), o.optString("band", null));
        } catch (JSONException e) {
            return null;
        }
    }

    public void put(String key, NetTest.Result r, String network, String iface, String host) {
        put(key, r, network, iface, host, null);
    }

    public void put(String key, NetTest.Result r, String network, String iface, String host, String band) {
        if (r == null) return;
        try {
            JSONObject o = NetTest.toJson(r);
            prefs.putString(LAST_KEY, o.toString());
            if (network != null) o.put("network", network);
            if (iface != null) o.put("iface", iface);
            if (host != null) o.put("host", host);
            if (band != null) o.put("band", band);
            prefs.putString(resultKey(key), o.toString());
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
        prefs.remove(attemptKey(key));
        if (NetTest.verdict(r) == NetTest.Verdict.FINE) prefs.remove(noticeKey(key));
    }

    public NetTest.Result usable(String key, String network, String iface, String host, long nowMs) {
        Entry e = get(key);
        if (e == null || !fresh(e, nowMs)) return null;
        if (e.result.transport == NetTest.Transport.ETHERNET && !sameLink(e, network, iface, host)) return null;
        return e.result;
    }

    private static boolean fresh(Entry e, long nowMs) {
        long age = nowMs - e.result.testedAtMs;
        return age >= 0 && age <= MAX_AGE_MS;
    }

    private static boolean sameLink(Entry e, String network, String iface, String host) {
        return eq(network, e.network) && eq(iface, e.iface) && eq(host, e.host);
    }

    public boolean due(String key, String network, String iface, String host, long nowMs) {
        String a = prefs.getString(attemptKey(key), null);
        if (a != null) {
            int comma = a.lastIndexOf(',');
            try {
                long at = Long.parseLong(a.substring(comma + 1));
                if (eq(a.substring(0, Math.max(0, comma)), network) && nowMs - at >= 0 && nowMs - at < RETRY_AFTER_MS) {
                    return false;
                }
            } catch (RuntimeException ignored) {
            }
        }
        Entry e = get(key);
        return e == null || !fresh(e, nowMs) || !sameLink(e, network, iface, host);
    }

    public boolean sameLinkAs(String key, String network, String iface, String host) {
        Entry e = get(key);
        return e == null || e.result.transport != NetTest.Transport.ETHERNET || sameLink(e, network, iface, host);
    }

    public long lastAttemptMs(String key) {
        long last = -1;
        Entry e = get(key);
        if (e != null) last = e.result.testedAtMs;
        String a = prefs.getString(attemptKey(key), null);
        if (a != null) {
            try {
                last = Math.max(last, Long.parseLong(a.substring(a.lastIndexOf(',') + 1)));
            } catch (RuntimeException ignored) {
            }
        }
        return last;
    }

    public void attempted(String key, String network, long nowMs) {
        prefs.putString(attemptKey(key), (network == null ? "" : network) + "," + nowMs);
    }

    public String lastReport() {
        return prefs.getString(LAST_KEY, null);
    }

    public NetTest.Verdict noticeDue(String key) {
        Entry e = get(key);
        if (e == null) return null;
        NetTest.Verdict v = NetTest.verdict(e.result);
        if (v == NetTest.Verdict.FINE) return null;
        return v.wire.equals(prefs.getString(noticeKey(key), null)) ? null : v;
    }

    public void noticeShown(String key, NetTest.Verdict v) {
        if (v != null && v != NetTest.Verdict.FINE) prefs.putString(noticeKey(key), v.wire);
    }

    public int move(String from, String to) {
        return ca.pyrovision.tv.stream.NetworkKey.moveString(prefs, resultKey(from), resultKey(to))
                + ca.pyrovision.tv.stream.NetworkKey.moveString(prefs, noticeKey(from), noticeKey(to))
                + ca.pyrovision.tv.stream.NetworkKey.moveString(prefs, attemptKey(from), attemptKey(to));
    }

    private static boolean eq(String a, String b) {
        return a == null ? b == null : a.equals(b);
    }
}

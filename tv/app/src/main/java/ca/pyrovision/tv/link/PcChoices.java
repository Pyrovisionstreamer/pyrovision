package ca.pyrovision.tv.link;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Locale;

public final class PcChoices {
    private final List<LinkDiscovery.Found> rows = new ArrayList<>();

    public List<LinkDiscovery.Found> rows() {
        return Collections.unmodifiableList(rows);
    }

    public boolean isEmpty() {
        return rows.isEmpty();
    }

    public int size() {
        return rows.size();
    }

    public boolean add(LinkDiscovery.Found f) {
        int byAddress = -1;
        int byId = -1;
        for (int i = 0; i < rows.size(); i++) {
            LinkDiscovery.Found r = rows.get(i);
            if (byAddress < 0 && r.port == f.port && sameAddress(r.address, f.address)) byAddress = i;
            if (byId < 0 && r.id != null && r.id.equals(f.id)) byId = i;
        }
        if (byAddress >= 0) {
            if (same(rows.get(byAddress), f)) return false;
            rows.set(byAddress, f);
            if (byId >= 0 && byId != byAddress) rows.remove(byId);
            return true;
        }
        if (byId >= 0) {
            LinkDiscovery.Found r = rows.get(byId);
            if (isIpv4(r.address) && !isIpv4(f.address)) return false;
            rows.set(byId, f);
            return true;
        }
        rows.add(f);
        return true;
    }

    public static boolean answersFor(LinkDiscovery.Found f, LinkDiscovery.Unreachable u) {
        if (f == null || u == null) return false;
        if (f.port == u.port && sameAddress(f.address, u.address)) return true;
        return u.id != null && u.id.equals(f.id);
    }

    public static boolean answersForAny(LinkDiscovery.Found f, Iterable<LinkDiscovery.Unreachable> retried) {
        for (LinkDiscovery.Unreachable u : retried) {
            if (answersFor(f, u)) return true;
        }
        return false;
    }

    static boolean sameAddress(String a, String b) {
        return a != null && b != null && key(a).equals(key(b));
    }

    private static String key(String a) {
        String s = a.trim().toLowerCase(Locale.ROOT);
        if (s.startsWith("[") && s.endsWith("]")) s = s.substring(1, s.length() - 1);
        int pct = s.indexOf('%');
        return pct >= 0 ? s.substring(0, pct) : s;
    }

    static boolean isIpv4(String a) {
        return a != null && a.indexOf(':') < 0;
    }

    private static boolean same(LinkDiscovery.Found a, LinkDiscovery.Found b) {
        return eq(a.id, b.id) && eq(a.name, b.name) && eq(a.address, b.address) && a.port == b.port;
    }

    private static boolean eq(String a, String b) {
        return a == null ? b == null : a.equals(b);
    }
}

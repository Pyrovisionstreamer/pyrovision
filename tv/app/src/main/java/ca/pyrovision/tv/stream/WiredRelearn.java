package ca.pyrovision.tv.stream;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;

public final class WiredRelearn {
    private WiredRelearn() {}

    public static final String DONE = "netbind_relearn_v1";

    public static boolean stale(String name, Object value) {
        if (name == null || DONE.equals(name)) return false;
        if ("last".equals(name)) {
            return value instanceof String && ((String) value).contains("\"transport\":\"ethernet\"");
        }
        String n = name.replaceFirst("^[a-z]+\\.", "");
        return ("|" + n + "|").contains("|eth|");
    }

    public static List<String> staleNames(Map<String, ?> all) {
        List<String> out = new ArrayList<>();
        if (all == null) return out;
        for (Map.Entry<String, ?> e : all.entrySet()) {
            if (stale(e.getKey(), e.getValue())) out.add(e.getKey());
        }
        return out;
    }
}

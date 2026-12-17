package ca.pyrovision.tv.settings;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

public final class MapPrefs implements Prefs {
    public final Map<String, Object> map = new HashMap<>();
    public final List<String> writes = new ArrayList<>();

    @Override public boolean contains(String key) { return map.containsKey(key); }

    @Override public String getString(String key, String def) {
        Object v = map.get(key);
        return v == null ? def : (String) v;
    }

    @Override public int getInt(String key, int def) {
        Object v = map.get(key);
        return v == null ? def : (Integer) v;
    }

    @Override public boolean getBoolean(String key, boolean def) {
        Object v = map.get(key);
        return v == null ? def : (Boolean) v;
    }

    @Override public void putString(String key, String value) { writes.add(key); map.put(key, value); }
    @Override public void putInt(String key, int value) { writes.add(key); map.put(key, value); }
    @Override public void putBoolean(String key, boolean value) { writes.add(key); map.put(key, value); }
    @Override public void remove(String key) { writes.add("-" + key); map.remove(key); }
}

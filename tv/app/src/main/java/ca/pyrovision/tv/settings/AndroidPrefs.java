package ca.pyrovision.tv.settings;

import android.content.SharedPreferences;

public final class AndroidPrefs implements Prefs {
    private final SharedPreferences p;

    public AndroidPrefs(SharedPreferences p) {
        this.p = p;
    }

    @Override public boolean contains(String key) { return p.contains(key); }
    @Override public String getString(String key, String def) { return p.getString(key, def); }
    @Override public int getInt(String key, int def) { return p.getInt(key, def); }
    @Override public boolean getBoolean(String key, boolean def) { return p.getBoolean(key, def); }
    @Override public void putString(String key, String value) { p.edit().putString(key, value).apply(); }
    @Override public void putInt(String key, int value) { p.edit().putInt(key, value).apply(); }
    @Override public void putBoolean(String key, boolean value) { p.edit().putBoolean(key, value).apply(); }
    @Override public void remove(String key) { p.edit().remove(key).apply(); }
}

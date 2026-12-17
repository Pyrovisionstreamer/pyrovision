package ca.pyrovision.tv.settings;

public interface Prefs {
    boolean contains(String key);

    String getString(String key, String def);

    int getInt(String key, int def);

    boolean getBoolean(String key, boolean def);

    void putString(String key, String value);

    void putInt(String key, int value);

    void putBoolean(String key, boolean value);

    void remove(String key);
}

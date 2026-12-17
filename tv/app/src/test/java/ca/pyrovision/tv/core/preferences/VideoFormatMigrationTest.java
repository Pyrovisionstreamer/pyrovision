package ca.pyrovision.tv.core.preferences;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;
import org.w3c.dom.Element;
import org.w3c.dom.NodeList;

import java.io.File;
import java.util.ArrayList;
import java.util.List;

import javax.xml.parsers.DocumentBuilderFactory;

import ca.pyrovision.tv.pyrowave.CodecPlanner;
import ca.pyrovision.tv.settings.Caps;
import ca.pyrovision.tv.settings.Setting;
import ca.pyrovision.tv.settings.SettingsCatalog;

public class VideoFormatMigrationTest {
    @Test
    public void aStoredH264ChoiceBecomesAuto() {
        assertEquals("auto", PreferenceConfiguration.videoFormatAfterMigration("neverh265"));
        assertEquals(CodecPlanner.PREF_H264, PreferenceConfiguration.LEGACY_H264_VIDEO_FORMAT);
        assertTrue(CodecPlanner.auto(PreferenceConfiguration.videoFormatAfterMigration("neverh265")));
    }

    @Test
    public void readingPreferencesStoresTheMigratedValue() {
        MapSharedPreferences sp = new MapSharedPreferences();
        sp.map.put("video_format", "neverh265");
        assertEquals(PreferenceConfiguration.FormatOption.AUTO, PreferenceConfiguration.videoFormatValue(sp));
        assertEquals("auto", sp.map.get("video_format"));
        assertEquals(1, sp.writes);
        assertEquals(PreferenceConfiguration.FormatOption.AUTO, PreferenceConfiguration.videoFormatValue(sp));
        assertEquals(1, sp.writes);
        assertEquals(Boolean.TRUE, sp.map.get(PreferenceConfiguration.AUTO_MIGRATED_PREF_STRING));
        MapSharedPreferences av1 = new MapSharedPreferences();
        av1.map.put("video_format", "forceav1");
        assertEquals(PreferenceConfiguration.FormatOption.FORCE_AV1, PreferenceConfiguration.videoFormatValue(av1));
        assertEquals("forceav1", av1.map.get("video_format"));
        assertEquals(1, av1.writes);
        assertEquals(PreferenceConfiguration.FormatOption.FORCE_AV1, PreferenceConfiguration.videoFormatValue(av1));
        assertEquals(1, av1.writes);
        MapSharedPreferences fresh = new MapSharedPreferences();
        assertEquals(PreferenceConfiguration.FormatOption.AUTO, PreferenceConfiguration.videoFormatValue(fresh));
        assertEquals(Boolean.TRUE, fresh.map.get(PreferenceConfiguration.AUTO_MIGRATED_PREF_STRING));
        assertFalse(fresh.map.containsKey("video_format"));
    }

    @Test
    public void existingInstallsMoveFromHevcToAutomaticOnce() {
        MapSharedPreferences sp = new MapSharedPreferences();
        sp.map.put("video_format", "forceh265");
        assertEquals(PreferenceConfiguration.FormatOption.AUTO, PreferenceConfiguration.videoFormatValue(sp));
        assertEquals("auto", sp.map.get("video_format"));
        assertEquals(Boolean.TRUE, sp.map.get(PreferenceConfiguration.AUTO_MIGRATED_PREF_STRING));
        assertEquals(1, sp.writes);
        assertEquals(PreferenceConfiguration.FormatOption.AUTO, PreferenceConfiguration.videoFormatValue(sp));
        assertEquals(1, sp.writes);
        sp.map.put("video_format", "forceh265");
        for (int i = 0; i < 3; i++) {
            assertEquals(PreferenceConfiguration.FormatOption.FORCE_HEVC, PreferenceConfiguration.videoFormatValue(sp));
        }
        assertEquals("forceh265", sp.map.get("video_format"));
        assertEquals(1, sp.writes);
        assertEquals("auto", PreferenceConfiguration.videoFormatAfterMigration("forceh265", false));
        assertEquals("forceh265", PreferenceConfiguration.videoFormatAfterMigration("forceh265", true));
        assertEquals("auto", PreferenceConfiguration.videoFormatAfterMigration("neverh265", true));
        assertEquals("forceav1", PreferenceConfiguration.videoFormatAfterMigration("forceav1", false));
        assertEquals("pyrowave", PreferenceConfiguration.videoFormatAfterMigration("pyrowave", false));
        assertNull(PreferenceConfiguration.videoFormatAfterMigration(null, false));
    }

    @Test
    public void h264IsMigratedEvenAfterTheMove() {
        MapSharedPreferences sp = new MapSharedPreferences();
        sp.map.put("video_format", "neverh265");
        sp.map.put(PreferenceConfiguration.AUTO_MIGRATED_PREF_STRING, true);
        assertEquals(PreferenceConfiguration.FormatOption.AUTO, PreferenceConfiguration.videoFormatValue(sp));
        assertEquals("auto", sp.map.get("video_format"));
        assertEquals(1, sp.writes);
    }

    @Test
    public void freshInstallsDefaultToAutomatic() throws Exception {
        assertEquals("auto", PreferenceConfiguration.effectiveDefaults().get("video_format"));
        NodeList lists = DocumentBuilderFactory.newInstance().newDocumentBuilder()
                .parse(new File("src/main/res/xml/preferences.xml")).getElementsByTagName("ListPreference");
        String def = null;
        for (int i = 0; i < lists.getLength(); i++) {
            Element e = (Element) lists.item(i);
            if ("video_format".equals(e.getAttribute("android:key"))) def = e.getAttribute("android:defaultValue");
        }
        assertEquals("auto", def);
    }

    static final class MapSharedPreferences implements android.content.SharedPreferences {
        final java.util.Map<String, Object> map = new java.util.HashMap<>();
        int writes;

        @Override public java.util.Map<String, ?> getAll() { return map; }
        @Override public String getString(String k, String d) { return map.containsKey(k) ? (String) map.get(k) : d; }
        @Override public java.util.Set<String> getStringSet(String k, java.util.Set<String> d) { return d; }
        @Override public int getInt(String k, int d) { return map.containsKey(k) ? (Integer) map.get(k) : d; }
        @Override public long getLong(String k, long d) { return d; }
        @Override public float getFloat(String k, float d) { return d; }
        @Override public boolean getBoolean(String k, boolean d) { return map.containsKey(k) ? (Boolean) map.get(k) : d; }
        @Override public boolean contains(String k) { return map.containsKey(k); }
        @Override public void registerOnSharedPreferenceChangeListener(OnSharedPreferenceChangeListener l) { }
        @Override public void unregisterOnSharedPreferenceChangeListener(OnSharedPreferenceChangeListener l) { }

        @Override public Editor edit() {
            final java.util.Map<String, Object> pending = new java.util.HashMap<>();
            return new Editor() {
                @Override public Editor putString(String k, String v) { pending.put(k, v); return this; }
                @Override public Editor putStringSet(String k, java.util.Set<String> v) { pending.put(k, v); return this; }
                @Override public Editor putInt(String k, int v) { pending.put(k, v); return this; }
                @Override public Editor putLong(String k, long v) { pending.put(k, v); return this; }
                @Override public Editor putFloat(String k, float v) { pending.put(k, v); return this; }
                @Override public Editor putBoolean(String k, boolean v) { pending.put(k, v); return this; }
                @Override public Editor remove(String k) { pending.put(k, null); return this; }
                @Override public Editor clear() { map.clear(); return this; }
                @Override public boolean commit() { apply(); return true; }
                @Override public void apply() {
                    for (java.util.Map.Entry<String, Object> e : pending.entrySet()) {
                        if (e.getValue() == null) map.remove(e.getKey());
                        else map.put(e.getKey(), e.getValue());
                    }
                    writes++;
                }
            };
        }
    }

    @Test
    public void everyOtherValueIsKept() {
        for (String v : new String[]{"auto", "forceh265", "forceav1", "pyrowave", "garbage", ""}) {
            assertEquals(v, PreferenceConfiguration.videoFormatAfterMigration(v));
        }
        assertNull(PreferenceConfiguration.videoFormatAfterMigration(null));
    }

    @Test
    public void settingsNeverOfferH264() {
        Caps fire = Caps.fireTv();
        Caps phone = Caps.everything();
        phone.pyrowave = true;
        Caps old = Caps.fireTv();
        old.storedVideoFormat = "neverh265";
        for (Caps c : new Caps[]{fire, Caps.everything(), phone, old}) {
            Setting codec = SettingsCatalog.find(SettingsCatalog.build(c), "video_format");
            assertNull(codec.choice("neverh265"));
            for (Setting.Choice ch : codec.choices) assertFalse(ch.value, ch.value.contains("h264"));
            assertTrue(codec.choice("auto") != null && codec.choice("forceh265") != null);
        }
    }

    @Test
    public void theOldListPreferenceHasNoH264Either() throws Exception {
        assertFalse(stringArray("video_format_values").contains("neverh265"));
    }

    static List<String> stringArray(String name) throws Exception {
        NodeList arrays = DocumentBuilderFactory.newInstance().newDocumentBuilder()
                .parse(new File("src/main/res/values/arrays.xml")).getElementsByTagName("string-array");
        for (int i = 0; i < arrays.getLength(); i++) {
            Element a = (Element) arrays.item(i);
            if (!a.getAttribute("name").equals(name)) continue;
            List<String> out = new ArrayList<>();
            NodeList items = a.getElementsByTagName("item");
            for (int j = 0; j < items.getLength(); j++) out.add(items.item(j).getTextContent().trim());
            return out;
        }
        throw new AssertionError("no " + name + " in arrays.xml");
    }
}

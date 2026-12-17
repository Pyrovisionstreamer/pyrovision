package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import android.content.SharedPreferences;

import org.junit.Test;

import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;

import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Status;

public class LinkStoreTest {
    static final class MemPrefs implements SharedPreferences {
        final Map<String, Object> map = new HashMap<>();

        @Override public Map<String, ?> getAll() { return new HashMap<>(map); }
        @Override public String getString(String k, String d) { return map.containsKey(k) ? (String) map.get(k) : d; }
        @SuppressWarnings("unchecked")
        @Override public Set<String> getStringSet(String k, Set<String> d) { return map.containsKey(k) ? (Set<String>) map.get(k) : d; }
        @Override public int getInt(String k, int d) { return map.containsKey(k) ? (Integer) map.get(k) : d; }
        @Override public long getLong(String k, long d) { return map.containsKey(k) ? (Long) map.get(k) : d; }
        @Override public float getFloat(String k, float d) { return map.containsKey(k) ? (Float) map.get(k) : d; }
        @Override public boolean getBoolean(String k, boolean d) { return map.containsKey(k) ? (Boolean) map.get(k) : d; }
        @Override public boolean contains(String k) { return map.containsKey(k); }
        @Override public void registerOnSharedPreferenceChangeListener(OnSharedPreferenceChangeListener l) {}
        @Override public void unregisterOnSharedPreferenceChangeListener(OnSharedPreferenceChangeListener l) {}

        @Override public Editor edit() {
            return new Editor() {
                final Map<String, Object> puts = new HashMap<>();
                final Set<String> removes = new HashSet<>();
                boolean clear;

                @Override public Editor putString(String k, String v) { puts.put(k, v); return this; }
                @Override public Editor putStringSet(String k, Set<String> v) { puts.put(k, v); return this; }
                @Override public Editor putInt(String k, int v) { puts.put(k, v); return this; }
                @Override public Editor putLong(String k, long v) { puts.put(k, v); return this; }
                @Override public Editor putFloat(String k, float v) { puts.put(k, v); return this; }
                @Override public Editor putBoolean(String k, boolean v) { puts.put(k, v); return this; }
                @Override public Editor remove(String k) { removes.add(k); return this; }
                @Override public Editor clear() { clear = true; return this; }
                @Override public boolean commit() { apply(); return true; }

                @Override public void apply() {
                    if (clear) map.clear();
                    for (String k : removes) map.remove(k);
                    for (Map.Entry<String, Object> e : puts.entrySet()) {
                        if (e.getValue() == null) map.remove(e.getKey());
                        else map.put(e.getKey(), e.getValue());
                    }
                }
            };
        }
    }

    private static void pair(LinkStore s, String id, String name) {
        s.savePairing(id, name, "192.0.2." + Math.abs(id.hashCode() % 200), 47970, "token-" + id);
    }

    @Test
    public void lastStreamIsPerPc() {
        LinkStore s = new LinkStore(new MemPrefs());
        pair(s, "host-desktop", "desktop");
        s.setLastLatency(79f, 3f, 70f, 6f, "1080p", "wifi");
        s.setLastSource(new SourceRef("display", "edid:LG"), "LG UltraGear");
        assertEquals(79f, s.lastTotal(), 0f);

        pair(s, "host-vm", "UBUNTUVM");
        assertTrue(Float.isNaN(s.lastTotal()));
        assertTrue(Float.isNaN(s.lastHost()));
        assertNull(s.lastTransport());
        assertNull(s.lastResolution());
        assertNull(s.lastSource());
        assertNull(s.lastSourceName());

        s.setLastLatency(12f, 2f, 4f, 6f, "1080p", "ethernet");
        assertEquals(12f, s.lastTotal(), 0f);

        pair(s, "host-desktop", "desktop");
        assertEquals(79f, s.lastTotal(), 0f);
        assertEquals("wifi", s.lastTransport());
        assertEquals(new SourceRef("display", "edid:LG"), s.lastSource());
        assertEquals("LG UltraGear", s.lastSourceName());
    }

    @Test
    public void aPairingWithoutAnIdGetsOneAndKeepsItsLastStream() {
        LinkStore s = new LinkStore(new MemPrefs());
        s.savePairing(null, "desktop", "192.0.2.9", 47970, "t");
        s.setLastLatency(42f, 3f, 30f, 9f, "1080p", "wifi");
        s.setHostId("host-desktop");
        assertEquals("host-desktop", s.hostId());
        assertEquals(42f, s.lastTotal(), 0f);
        assertEquals("wifi", s.lastTransport());
        s.setHostId("host-other");
        assertEquals("host-desktop", s.hostId());
    }

    @Test
    public void forgetDropsThatPcsLastStreamOnly() {
        MemPrefs p = new MemPrefs();
        LinkStore s = new LinkStore(p);
        pair(s, "host-a", "a");
        s.setLastLatency(10f, 1f, 2f, 3f, "1080p", "wifi");
        pair(s, "host-b", "b");
        s.setLastLatency(20f, 1f, 2f, 3f, "1080p", "wifi");
        s.forget();
        assertFalse(s.isPaired());
        pair(s, "host-b", "b");
        assertTrue(Float.isNaN(s.lastTotal()));
        pair(s, "host-a", "a");
        assertEquals(10f, s.lastTotal(), 0f);
    }

    @Test
    public void theSelectHintIsTheLastStartModeOnlyWhenNothingStreams() {
        LinkStore s = new LinkStore(new MemPrefs());
        pair(s, "host-a", "a");
        Status idle = new Status(false, true, null, null, null, Double.NaN, Double.NaN, Status.HEALTH_UNKNOWN);
        Status streaming = new Status(true, true, null, null, null, Double.NaN, Double.NaN, Status.HEALTH_UNKNOWN);
        assertNull(s.selectHint(null));
        assertNull(s.selectHint(idle));
        s.setLastMode(new ca.pyrovision.tv.stream.StreamMode(3840, 2160, 60, 40000));
        for (Status st : new Status[] {null, idle}) {
            ca.pyrovision.tv.stream.StreamMode m = s.selectHint(st);
            assertEquals(3840, m.width);
            assertEquals(2160, m.height);
            assertEquals(60, m.fps);
        }
        assertNull(s.selectHint(streaming));
        pair(s, "host-b", "b");
        assertNull(s.selectHint(idle));
    }

    @Test
    public void padKeysGamesArePerPcKeptForTheIdAndForgotten() {
        LinkStore s = new LinkStore(new MemPrefs());
        s.savePairing(null, "desktop", "192.0.2.9", 47970, "t");
        assertNull(s.padKeysGames());
        s.setPadKeysGames("app:steam:1\nprog:editor");
        s.setHostId("host-a");
        assertEquals("app:steam:1\nprog:editor", s.padKeysGames());
        pair(s, "host-b", "b");
        assertNull(s.padKeysGames());
        pair(s, "host-a", "a");
        assertEquals("app:steam:1\nprog:editor", s.padKeysGames());
        s.forget();
        pair(s, "host-a", "a");
        assertNull(s.padKeysGames());
    }

    @Test
    public void unkeyedValuesFromAnOlderVersionAreDropped() {
        MemPrefs p = new MemPrefs();
        p.map.put("host_id", "host-vm");
        p.map.put("host_address", "192.0.2.9");
        p.map.put("token", "t");
        p.map.put("last_latency_total", 79f);
        p.map.put("last_session_transport", "wifi");
        p.map.put("last_source_kind", "display");
        p.map.put("last_source_id", "edid:LG");
        p.map.put("last_source_name", "LG UltraGear");
        LinkStore s = new LinkStore(p);
        assertTrue(Float.isNaN(s.lastTotal()));
        assertNull(s.lastSource());
        assertFalse(p.map.containsKey("last_latency_total"));
        assertFalse(p.map.containsKey("last_source_name"));
        assertTrue(s.isPaired());
    }

    @Test
    public void withAnEmptyHostIdTheBareKeysAreLiveAndKept() {
        MemPrefs p = new MemPrefs();
        p.map.put("host_id", "");
        p.map.put("host_address", "192.0.2.9");
        p.map.put("token", "t");
        p.map.put("last_latency_total", 12f);
        LinkStore s = new LinkStore(p);
        assertEquals(12f, s.lastTotal(), 0f);
        s = new LinkStore(p);
        assertEquals(12f, s.lastTotal(), 0f);
        assertTrue(p.map.containsKey("last_latency_total"));
    }

    @Test
    public void keyNamesTheHost() {
        assertEquals("last_latency_total@abc", LinkStore.perPc("last_latency_total", "abc"));
        assertEquals("last_latency_total", LinkStore.perPc("last_latency_total", null));
        assertEquals("last_latency_total", LinkStore.perPc("last_latency_total", ""));
    }
}

package ca.pyrovision.tv.pyrowave;

import static org.junit.Assert.assertEquals;

import java.util.HashMap;
import java.util.Map;

import org.junit.Test;

import ca.pyrovision.tv.settings.Prefs;

public class BurstPacingTest {
    @Test
    public void theDockSessionLowersThePace() {
        assertEquals(240, BurstPacing.next(0, 7200, 32));
    }

    @Test
    public void stillLossyStepsDownToTheFloor() {
        assertEquals(160, BurstPacing.next(240, 7200, 30));
        assertEquals(160, BurstPacing.next(160, 7200, 30));
    }

    @Test
    public void aCleanSessionKeepsThePace() {
        assertEquals(0, BurstPacing.next(0, 36_000, 2));
        assertEquals(240, BurstPacing.next(240, 7200, 1));
    }

    @Test
    public void aLongCleanSessionRelaxesAStep() {
        assertEquals(360, BurstPacing.next(240, 36_000, 3));
        assertEquals(0, BurstPacing.next(360, 36_000, 0));
    }

    @Test
    public void tooFewFramesChangeNothing() {
        assertEquals(0, BurstPacing.next(0, 1000, 500));
    }

    @Test
    public void counterAddsPerSecondStats() {
        BurstPacing.Counter c = new BurstPacing.Counter();
        for (int i = 0; i < 60; i++) c.add(60, 0.5);
        c.add(Double.NaN, 50);
        assertEquals(3600, c.frames());
        assertEquals(18, c.partialFrames());
    }

    @Test
    public void memoryIsPerNetwork() {
        Map<String, String> m = new HashMap<>();
        BurstPacing.Memory mem = new BurstPacing.Memory(new MapPrefs(m));
        assertEquals(0, mem.get("eth"));
        mem.put("eth", 240);
        assertEquals(240, mem.get("eth"));
        assertEquals(0, mem.get("wifi@192.0.2.1"));
    }

    @Test
    public void aLearnedPaceCapsTheMaximum() {
        CodecPlanner.Inputs in = new CodecPlanner.Inputs();
        in.preference = CodecPlanner.PREF_AUTO;
        in.capable = true;
        in.ethernet = true;
        in.width = 1920;
        in.height = 1080;
        in.fps = 60;
        in.learnedPaceMbps = 160;
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertEquals(160, p.paceMbps);
        assertEquals(128_000, p.maxKbps);
    }

    private static final class MapPrefs implements Prefs {
        private final Map<String, String> m;

        MapPrefs(Map<String, String> m) {
            this.m = m;
        }

        @Override public boolean contains(String key) { return m.containsKey(key); }
        @Override public String getString(String key, String def) { return m.getOrDefault(key, def); }
        @Override public int getInt(String key, int def) { return def; }
        @Override public boolean getBoolean(String key, boolean def) { return def; }
        @Override public void putString(String key, String value) { m.put(key, value); }
        @Override public void putInt(String key, int value) { m.put(key, Integer.toString(value)); }
        @Override public void putBoolean(String key, boolean value) { m.put(key, Boolean.toString(value)); }
        @Override public void remove(String key) { m.remove(key); }
    }
}

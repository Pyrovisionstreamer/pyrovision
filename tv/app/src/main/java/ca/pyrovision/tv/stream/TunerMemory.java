package ca.pyrovision.tv.stream;

import ca.pyrovision.tv.settings.Prefs;

public final class TunerMemory {
    public static final String FILE = "pyro_tuner";

    public static final class Entry {
        public final int lastGoodKbps;
        public final int ceilingKbps;
        public final long probeWaitMs;

        public Entry(int lastGoodKbps, int ceilingKbps, long probeWaitMs) {
            this.lastGoodKbps = lastGoodKbps;
            this.ceilingKbps = ceilingKbps;
            this.probeWaitMs = probeWaitMs;
        }

        static final Entry EMPTY = new Entry(0, 0, 0);
    }

    private final Prefs prefs;

    public TunerMemory(Prefs prefs) {
        this.prefs = prefs;
    }

    static String key(String network, String codec) {
        return "t|" + (network == null ? "?" : network) + "|" + codec;
    }

    public Entry get(String network, String codec) {
        String v = prefs.getString(key(network, codec), null);
        if (v == null) return Entry.EMPTY;
        String[] p = v.split(",");
        try {
            return new Entry(Integer.parseInt(p[0]), Integer.parseInt(p[1]), Long.parseLong(p[2]));
        } catch (RuntimeException e) {
            return Entry.EMPTY;
        }
    }

    public void put(String network, String codec, Entry e) {
        prefs.putString(key(network, codec), e.lastGoodKbps + "," + e.ceilingKbps + "," + e.probeWaitMs);
    }

    static java.util.Set<String> codecs() {
        java.util.Set<String> out = new java.util.LinkedHashSet<>();
        for (BitrateTuner.Profile p : new BitrateTuner.Profile[]{BitrateTuner.Profile.HEVC, BitrateTuner.Profile.H264,
                BitrateTuner.Profile.AV1, BitrateTuner.Profile.PYROWAVE}) {
            out.add(p.codec);
        }
        for (ca.pyrovision.tv.pyrowave.PyroModes.Tier t : ca.pyrovision.tv.pyrowave.PyroModes.Tier.values()) {
            out.add(t.codecKey);
        }
        return out;
    }

    public int move(String from, String to) {
        int n = 0;
        for (String codec : codecs()) n += NetworkKey.moveString(prefs, key(from, codec), key(to, codec));
        return n;
    }

    public void save(String network, BitrateTuner t) {
        save(network, t, null);
    }

    public void save(String network, BitrateTuner t, String codec) {
        if (codec == null) codec = t.profile().codec;
        Entry old = get(network, codec);
        put(network, codec, new Entry(lastGood(old.lastGoodKbps, t), t.ceilingKbps(), t.probeWaitMs()));
    }

    static int lastGood(int oldKbps, BitrateTuner t) {
        int kbps = t.lastGoodKbps();
        if (kbps <= 0) return oldKbps;
        if (oldKbps > 0 && t.changes() == 0
                && kbps >= BitrateTuner.startKbps(t.profile(), oldKbps, 0, t.maxKbps())) {
            return Math.max(oldKbps, kbps);
        }
        return kbps;
    }
}

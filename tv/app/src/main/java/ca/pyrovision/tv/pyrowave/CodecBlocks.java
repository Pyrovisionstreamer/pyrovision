package ca.pyrovision.tv.pyrowave;

import ca.pyrovision.tv.settings.Prefs;

public final class CodecBlocks {
    public static final long BLOCK_MS = 24L * 60 * 60 * 1000;

    private final Prefs prefs;

    public CodecBlocks(Prefs prefs) {
        this.prefs = prefs;
    }

    static String key(String network) {
        return "pwblock|" + (network == null ? "?" : network);
    }

    public static String pc(String pcUuid) {
        return "pc|" + (pcUuid == null ? "?" : pcUuid);
    }

    public static String storedKey(String scope) {
        return key(scope);
    }

    public static String until(long nowMs) {
        return Long.toString(nowMs + BLOCK_MS);
    }

    static String key(String network, PyroModes.Tier tier) {
        return tier == null || tier == PyroModes.Tier.P1080 ? key(network)
                : key(network) + "|" + tier.width + "x" + tier.height;
    }

    public boolean blocked(String network, long nowMs) {
        return blocked(network, PyroModes.Tier.P1080, nowMs);
    }

    public boolean blocked(String network, PyroModes.Tier tier, long nowMs) {
        String k = key(network, tier);
        String v = prefs.getString(k, null);
        if (v == null) return false;
        try {
            long until = Long.parseLong(v);
            if (nowMs < until && until - nowMs <= BLOCK_MS) return true;
        } catch (NumberFormatException ignored) {
        }
        prefs.remove(k);
        return false;
    }

    public PyroModes.Blocks tiers(String network, long nowMs) {
        return tier -> tier != PyroModes.Tier.P1080 && blocked(network, tier, nowMs);
    }

    public void block(String network, long nowMs) {
        block(network, PyroModes.Tier.P1080, nowMs);
    }

    public void block(String network, PyroModes.Tier tier, long nowMs) {
        prefs.putString(key(network, tier), Long.toString(nowMs + BLOCK_MS));
    }

    public int move(String from, String to) {
        int n = 0;
        for (PyroModes.Tier t : PyroModes.Tier.values()) {
            n += ca.pyrovision.tv.stream.NetworkKey.moveString(prefs, key(from, t), key(to, t));
        }
        return n;
    }

    public void unblock(String network) {
        prefs.remove(key(network));
    }
}

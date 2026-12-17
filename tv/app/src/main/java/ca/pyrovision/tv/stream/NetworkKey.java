package ca.pyrovision.tv.stream;

import android.content.Context;

import java.util.List;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.link.LinkStore;
import ca.pyrovision.tv.netcheck.NetTestStore;
import ca.pyrovision.tv.pyrowave.BurstPacing;
import ca.pyrovision.tv.pyrowave.CodecBlocks;
import ca.pyrovision.tv.settings.AndroidPrefs;
import ca.pyrovision.tv.settings.Prefs;

public final class NetworkKey {
    private NetworkKey() {}

    public static String of(String transport, String pcUuid, String address) {
        return part(transport) + "|" + part(pcUuid) + "|" + part(address);
    }

    private static String part(String s) {
        return s == null || s.isEmpty() ? "?" : s.replace('|', '_');
    }

    public static String link(String key, String iface) {
        return key + "|" + part(iface);
    }

    public static String transport(boolean wifi, boolean eth, boolean vpn, boolean cellular) {
        if (vpn) return "vpn";
        if (eth && !wifi) return "eth";
        if (wifi) return "wifi";
        return cellular ? "cell" : "other";
    }

    public static String transportOf(String key) {
        if (key == null || key.isEmpty()) return null;
        int bar = key.indexOf('|');
        return bar < 0 ? key : key.substring(0, bar);
    }

    public static int legName(String transport) {
        if ("wifi".equals(transport)) return R.string.pyro_net_wifi;
        if ("eth".equals(transport)) return R.string.pyro_net_ethernet;
        return R.string.pyro_net_other;
    }

    public static boolean remote(boolean vpn, boolean cellular, String address, List<String> onLink) {
        if (vpn || cellular) return true;
        if (literal(address) == null || onLink == null || onLink.isEmpty()) return false;
        return !onLink(address, onLink);
    }

    public static boolean migrationSafe(String pcUuid, String address, String linkUuid, String linkAddress,
                                        boolean vpn, List<String> onLink) {
        if (vpn || pcUuid == null || address == null) return false;
        if (!pcUuid.equals(linkUuid) || !address.equals(linkAddress)) return false;
        byte[] a = literal(address);
        return a != null && isPrivate(a) && onLink != null && onLink(address, onLink);
    }

    public static int move(String oldKey, String key, String linkKey, Prefs tuner, Prefs pacing, Prefs netTest) {
        return move(oldKey, key, linkKey, tuner, pacing, netTest, null);
    }

    public static int move(String oldKey, String key, String linkKey, Prefs tuner, Prefs pacing, Prefs netTest,
                           Prefs modes) {
        if (oldKey == null || oldKey.equals(key)) return 0;
        return new TunerMemory(tuner).move(oldKey, key)
                + new CodecBlocks(tuner).move(oldKey, linkKey)
                + new BurstPacing.Memory(pacing).move(oldKey, linkKey)
                + new NetTestStore(netTest).move(oldKey, key)
                + (modes != null ? new LinkModes.Store(modes).move(oldKey, key) : 0);
    }

    public static int moveString(Prefs prefs, String from, String to) {
        String v = prefs.getString(from, null);
        if (v == null) return 0;
        if (!prefs.contains(to)) prefs.putString(to, v);
        prefs.remove(from);
        return 1;
    }

    public static String forPc(Context context, NetworkState net, String pcUuid, String address) {
        String key = net.key(pcUuid, address);
        LinkStore link = new LinkStore(context);
        if (migrationSafe(pcUuid, address, link.moonlightUuid(), link.hostAddress(), net.vpn, net.onLink)) {
            int moved = move(net.localName, key, link(key, net.iface), prefs(context, TunerMemory.FILE),
                    prefs(context, BurstPacing.FILE), prefs(context, NetTestStore.FILE), prefs(context, LinkModes.Store.FILE));
            if (moved > 0) LimeLog.info("Pyrovision: moved " + moved + " learned values from " + net.localName + " to " + key);
        }
        return key;
    }

    private static Prefs prefs(Context context, String file) {
        return new AndroidPrefs(context.getSharedPreferences(file, Context.MODE_PRIVATE));
    }

    public static boolean onLink(String address, List<String> prefixes) {
        byte[] a = literal(address);
        if (a == null || prefixes == null) return false;
        for (String p : prefixes) {
            int slash = p == null ? -1 : p.indexOf('/');
            if (slash < 0) continue;
            byte[] net = literal(p.substring(0, slash));
            int len;
            try {
                len = Integer.parseInt(p.substring(slash + 1).trim());
            } catch (NumberFormatException e) {
                continue;
            }
            if (net != null && net.length == a.length && len >= 0 && len <= a.length * 8 && samePrefix(a, net, len)) {
                return true;
            }
        }
        return false;
    }

    private static boolean samePrefix(byte[] a, byte[] b, int bits) {
        for (int i = 0; i < bits; i++) {
            int mask = 0x80 >> (i % 8);
            if ((a[i / 8] & mask) != (b[i / 8] & mask)) return false;
        }
        return true;
    }

    static boolean isPrivate(byte[] a) {
        if (a.length == 4) {
            int b0 = a[0] & 0xff, b1 = a[1] & 0xff;
            return b0 == 10 || (b0 == 172 && b1 >= 16 && b1 <= 31) || (b0 == 192 && b1 == 168)
                    || (b0 == 169 && b1 == 254);
        }
        int b0 = a[0] & 0xff, b1 = a[1] & 0xff;
        return (b0 & 0xfe) == 0xfc || (b0 == 0xfe && (b1 & 0xc0) == 0x80);
    }

    public static byte[] literal(String address) {
        if (address == null) return null;
        String s = address.trim();
        if (s.startsWith("[") && s.endsWith("]")) s = s.substring(1, s.length() - 1);
        int scope = s.indexOf('%');
        if (scope >= 0) s = s.substring(0, scope);
        return s.indexOf(':') >= 0 ? ipv6(s) : ipv4(s);
    }

    private static byte[] ipv4(String s) {
        String[] p = s.split("\\.", -1);
        if (p.length != 4) return null;
        byte[] out = new byte[4];
        for (int i = 0; i < 4; i++) {
            if (p[i].isEmpty() || p[i].length() > 3) return null;
            int v = 0;
            for (char c : p[i].toCharArray()) {
                if (c < '0' || c > '9') return null;
                v = v * 10 + (c - '0');
            }
            if (v > 255) return null;
            out[i] = (byte) v;
        }
        return out;
    }

    private static byte[] ipv6(String s) {
        int gap = s.indexOf("::");
        if (gap >= 0 && s.indexOf("::", gap + 1) >= 0) return null;
        int[] head = groups(gap >= 0 ? s.substring(0, gap) : s);
        int[] tail = gap >= 0 ? groups(s.substring(gap + 2)) : new int[0];
        if (head == null || tail == null) return null;
        int n = head.length + tail.length;
        if (gap >= 0 ? n > 7 : n != 8) return null;
        byte[] out = new byte[16];
        for (int i = 0; i < head.length; i++) put(out, i, head[i]);
        for (int i = 0; i < tail.length; i++) put(out, 8 - tail.length + i, tail[i]);
        return out;
    }

    private static void put(byte[] out, int group, int v) {
        out[group * 2] = (byte) (v >> 8);
        out[group * 2 + 1] = (byte) v;
    }

    private static int[] groups(String s) {
        if (s.isEmpty()) return new int[0];
        String[] p = s.split(":", -1);
        boolean v4 = p[p.length - 1].indexOf('.') >= 0;
        int[] out = new int[p.length + (v4 ? 1 : 0)];
        for (int i = 0; i < p.length; i++) {
            if (v4 && i == p.length - 1) {
                byte[] b = ipv4(p[i]);
                if (b == null) return null;
                out[i] = ((b[0] & 0xff) << 8) | (b[1] & 0xff);
                out[i + 1] = ((b[2] & 0xff) << 8) | (b[3] & 0xff);
                continue;
            }
            if (p[i].isEmpty() || p[i].length() > 4) return null;
            int v = 0;
            for (char c : p[i].toCharArray()) {
                int d = Character.digit(c, 16);
                if (d < 0) return null;
                v = v * 16 + d;
            }
            out[i] = v;
        }
        return out;
    }
}

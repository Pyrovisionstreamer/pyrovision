package ca.pyrovision.tv.stream;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

public final class NetChoice {
    private NetChoice() {}

    public static final class Net {
        public final String id;
        public final boolean wifi, ethernet, vpn, cellular, validated;
        public final String iface;
        public final List<String> onLink;

        public Net(String id, boolean wifi, boolean ethernet, boolean vpn, boolean cellular, boolean validated,
                   String iface, List<String> onLink) {
            this.id = id;
            this.wifi = wifi;
            this.ethernet = ethernet;
            this.vpn = vpn;
            this.cellular = cellular;
            this.validated = validated;
            this.iface = iface;
            this.onLink = onLink != null ? Collections.unmodifiableList(new ArrayList<>(onLink)) : Collections.emptyList();
        }

        boolean wired() {
            return ethernet && !vpn && !wifi && !cellular;
        }

        public String describe() {
            return label(wifi, ethernet, vpn, cellular) + " " + (iface != null ? iface : "?") + " (net " + id + ")";
        }

        @Override
        public String toString() {
            return describe();
        }
    }

    public static final class Decision {
        public final Net bind;
        public final String reason;
        public final boolean urgent;

        Decision(Net bind, String reason) {
            this(bind, reason, false);
        }

        Decision(Net bind, String reason, boolean urgent) {
            this.bind = bind;
            this.reason = reason;
            this.urgent = urgent;
        }

        public String bindId() {
            return bind != null ? bind.id : null;
        }

        @Override
        public String toString() {
            return (bind != null ? "bind " + bind.describe() : "unbound") + ": " + reason;
        }
    }

    public static Decision choose(List<Net> nets, String defaultId, String pcAddress, String currentId) {
        if (nets == null || nets.isEmpty()) return new Decision(null, "no network");
        Net dflt = null;
        for (Net n : nets) {
            if (n.id.equals(defaultId)) dflt = n;
        }
        if (dflt == null) return new Decision(null, "no default network");
        if (dflt.vpn) return new Decision(null, "the default network is a VPN", true);
        Net wired = null;
        for (Net n : nets) {
            if (n.id.equals(currentId) && n.wired()) wired = n;
        }
        boolean kept = wired != null;
        if (wired == null && dflt.wired() && dflt.validated) wired = dflt;
        if (wired == null) {
            for (Net n : nets) {
                if (n.wired() && n.validated) {
                    wired = n;
                    break;
                }
            }
        }
        if (wired == null) return new Decision(null, "no validated wired network");
        boolean other = false;
        boolean pcElsewhere = false;
        boolean sharedLink = false;
        for (Net n : nets) {
            if (n == wired || n.vpn) continue;
            other = true;
            if (pcAddress != null && NetworkKey.onLink(pcAddress, n.onLink)) pcElsewhere = true;
            if (overlap(wired.onLink, n.onLink)) sharedLink = true;
        }
        if (pcAddress != null && !NetworkKey.onLink(pcAddress, wired.onLink) && pcElsewhere) {
            return new Decision(null, "the PC " + pcAddress + " is on another network's link, not "
                    + (wired.iface != null ? wired.iface : "the wired one"));
        }
        if (kept) return new Decision(wired, "kept while it is up");
        if (!other) return new Decision(null, "the only network");
        if (pcAddress == null && !sharedLink) {
            return new Decision(null, "no PC known and " + (wired.iface != null ? wired.iface : "the wired network")
                    + " shares no link with another network");
        }
        return new Decision(wired, wired == dflt ? "the default network, wired" : "validated wired, preferred to the default");
    }

    static boolean overlap(List<String> a, List<String> b) {
        return contains(a, b) || contains(b, a);
    }

    private static boolean contains(List<String> outer, List<String> inner) {
        for (String p : inner) {
            int slash = p == null ? -1 : p.indexOf('/');
            if (slash <= 0) continue;
            String address = p.substring(0, slash);
            if (linkLocal(address)) continue;
            if (NetworkKey.onLink(address, outer)) return true;
        }
        return false;
    }

    private static boolean linkLocal(String address) {
        byte[] a = NetworkKey.literal(address);
        if (a == null) return false;
        if (a.length == 4) return (a[0] & 0xff) == 169 && (a[1] & 0xff) == 254;
        return (a[0] & 0xff) == 0xfe && (a[1] & 0xc0) == 0x80;
    }

    public static Net owner(List<Net> nets, List<List<String>> addresses, String localAddress) {
        if (nets == null || addresses == null || localAddress == null) return null;
        for (int i = 0; i < nets.size() && i < addresses.size(); i++) {
            List<String> a = addresses.get(i);
            if (a != null && a.contains(localAddress)) return nets.get(i);
        }
        return null;
    }

    public static String label(boolean wifi, boolean ethernet, boolean vpn, boolean cellular) {
        if (vpn) return "VPN";
        if (ethernet && !wifi) return "Ethernet";
        if (wifi) return "Wi-Fi";
        if (cellular) return "cellular";
        return "other";
    }
}

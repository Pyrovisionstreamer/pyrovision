package ca.pyrovision.tv.stream;

import java.io.BufferedReader;
import java.io.FileReader;

import ca.pyrovision.tv.netcheck.NetTest;

public final class LinkAnnouncement {
    public static final int MAX_MBPS = 400000;

    private LinkAnnouncement() {
    }

    public static int linkMbps(boolean wired, int adapterMbps, int measuredMbps) {
        if (!wired) return 0;
        int link = 0;
        if (adapterMbps > 0) link = adapterMbps;
        if (measuredMbps > 0) link = link > 0 ? Math.min(link, measuredMbps) : measuredMbps;
        return Math.min(link, MAX_MBPS);
    }

    public static final int ROUTE_NONE = 0;
    public static final int ROUTE_WIRED = 1;
    public static final int ROUTE_WIFI = 2;
    public static final int ROUTE_MOBILE = 3;
    public static final int ROUTE_OTHER = 4;
    private static final String[] MEDIUM_WIRE = {"", "wired", "wifi", "mobile", "other"};

    public static final class Route {
        public final int medium;
        public final int estimateMbps;
        public final int radioMbps;
        public final int lostAtMbps;

        Route(int medium, int estimateMbps, int radioMbps, int lostAtMbps) {
            this.medium = medium;
            this.estimateMbps = estimateMbps;
            this.radioMbps = radioMbps;
            this.lostAtMbps = lostAtMbps;
        }

        public String wire() {
            return MEDIUM_WIRE[medium] + "," + estimateMbps + "," + radioMbps + "," + lostAtMbps;
        }

        @Override
        public String toString() {
            return wire();
        }
    }

    public static int medium(boolean wifi, boolean ethernet, boolean vpn, boolean cellular) {
        if (wifi) return ROUTE_WIFI;
        if (cellular) return ROUTE_MOBILE;
        if (ethernet && !vpn) return ROUTE_WIRED;
        return ROUTE_OTHER;
    }

    public static final long WIRELESS_ESTIMATE_MAX_AGE_MS = 7L * 24 * 3600 * 1000;

    public static Route route(boolean wifi, boolean ethernet, boolean vpn, boolean cellular, int wiredLinkMbps,
                              NetTest.Result tested, String testedBand, String band, long nowMs, int radioMbps) {
        int medium = medium(wifi, ethernet, vpn, cellular);
        int estimate = 0, lostAt = 0;
        if (medium == ROUTE_WIRED) {
            estimate = wiredLinkMbps;
        } else if (wirelessEstimateUsable(medium, wifi, ethernet, vpn, tested, testedBand, band, nowMs)) {
            estimate = tested.linkMbps;
            if (!tested.atLeast && !tested.hostLimited && !tested.steps.isEmpty()) {
                lostAt = tested.steps.get(tested.steps.size() - 1).offeredMbps;
            }
        }
        int radio = medium == ROUTE_WIFI ? radioMbps : 0;
        return new Route(medium, bounded(estimate), bounded(radio), estimate > 0 ? bounded(lostAt) : 0);
    }

    static boolean wirelessEstimateUsable(int medium, boolean wifi, boolean ethernet, boolean vpn, NetTest.Result tested,
                                          String testedBand, String band, long nowMs) {
        if (tested == null || tested.transport != NetTest.transport(wifi, ethernet && !vpn)) return false;
        long age = nowMs - tested.testedAtMs;
        if (age < 0 || age > WIRELESS_ESTIMATE_MAX_AGE_MS) return false;
        return medium != ROUTE_WIFI || (band != null && band.equals(testedBand));
    }

    private static int bounded(int mbps) {
        return Math.max(0, Math.min(mbps, MAX_MBPS));
    }

    public static boolean testBeforeStream(boolean wired, int adapterMbps, boolean testDue, boolean triedAlready) {
        return wired && adapterMbps <= 0 && testDue && !triedAlready;
    }

    public static int parseSpeed(String text) {
        if (text == null) return 0;
        try {
            int mbps = Integer.parseInt(text.trim());
            return mbps > 0 ? mbps : 0;
        } catch (NumberFormatException e) {
            return 0;
        }
    }

    public static int adapterMbps(String iface) {
        if (iface == null || iface.isEmpty() || iface.contains("/") || iface.startsWith(".")) return 0;
        try (BufferedReader r = new BufferedReader(new FileReader("/sys/class/net/" + iface + "/speed"))) {
            return parseSpeed(r.readLine());
        } catch (Exception | LinkageError e) {
            return 0;
        }
    }
}

package ca.pyrovision.tv.stream;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.RouteInfo;
import android.net.wifi.WifiInfo;
import android.net.wifi.WifiManager;
import android.os.Build;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

import ca.pyrovision.tv.core.LimeLog;

public final class NetworkState {
    public final boolean wifi;
    public final boolean ethernet;
    public final boolean vpn, cellular;
    public final int linkSpeedMbps;
    public final int rxLinkSpeedMbps;
    public final String wifiBand;
    public final int rssiDbm;
    public final String localName;
    public final String transport;
    public final List<String> onLink;
    public final String network, iface;
    public final boolean bound;
    public final String egress;
    public final boolean moved;
    public final String egressNetwork;

    NetworkState(boolean wifi, boolean ethernet, boolean vpn, boolean cellular, int linkSpeedMbps, int rxLinkSpeedMbps,
                 String wifiBand, int rssiDbm, String localName, List<String> onLink, String network, String iface,
                 boolean bound, String egress, boolean moved, String egressNetwork) {
        this.wifi = wifi;
        this.ethernet = ethernet;
        this.vpn = vpn;
        this.cellular = cellular;
        this.linkSpeedMbps = linkSpeedMbps;
        this.rxLinkSpeedMbps = rxLinkSpeedMbps;
        this.wifiBand = wifiBand;
        this.rssiDbm = rssiDbm;
        this.localName = localName;
        this.transport = NetworkKey.transport(wifi, ethernet, vpn, cellular);
        this.onLink = Collections.unmodifiableList(onLink);
        this.network = network;
        this.iface = iface;
        this.bound = bound;
        this.egress = egress;
        this.moved = moved;
        this.egressNetwork = egressNetwork;
    }

    public String label() {
        return NetChoice.label(wifi, ethernet, vpn, cellular);
    }

    public String streamingLine(String pcAddress) {
        return "Pyrovision: streaming over " + label() + " (" + (bound ? "bound " : "unbound ") + iface
                + (egress != null ? ", from " + egress : "") + " to " + pcAddress
                + (moved ? "; Android's network is another one: its traffic to the PC leaves here" : "") + ")";
    }

    public String key(String pcUuid, String address) {
        return NetworkKey.of(transport, pcUuid, address);
    }

    public String linkKey(String pcUuid, String address) {
        return NetworkKey.link(key(pcUuid, address), iface);
    }

    public boolean remote(String address) {
        return NetworkKey.remote(vpn, cellular, address, onLink);
    }

    private static volatile String lastMoved;

    public static NetworkState read(Context context) {
        String pc = null;
        try {
            pc = new ca.pyrovision.tv.link.LinkStore(context).hostAddress();
        } catch (RuntimeException ignored) {
        }
        return read(context, pc);
    }

    public static NetworkState read(Context context, String pcAddress) {
        boolean wifi = false, eth = false, vpn = false, cell = false;
        int speed = 0, rxSpeed = 0, rssi = Integer.MIN_VALUE;
        String band = null;
        String ssid = null, gateway = null, network = null, iface = null, egress = null, egressNet = null;
        boolean bound = false, moved = false;
        List<String> onLink = new ArrayList<>();
        try {
            ConnectivityManager cm = (ConnectivityManager) context.getSystemService(Context.CONNECTIVITY_SERVICE);
            Network n = NetBinding.inUse(cm);
            NetBinding.Egress out = NetBinding.egress(cm, pcAddress);
            if (out != null) {
                egress = out.localAddress;
                if (out.network != null) egressNet = out.network.toString();
                if (out.network != null && n != null && !out.network.equals(n)
                        && lan(cm.getNetworkCapabilities(n)) && lan(cm.getNetworkCapabilities(out.network))) {
                    String line = "Pyrovision: traffic to " + pcAddress + " leaves from " + egress + " (net "
                            + out.network + "), not over the app's network (net " + n + "): reporting that one";
                    if (!line.equals(lastMoved)) LimeLog.warning(line);
                    lastMoved = line;
                    n = out.network;
                    moved = true;
                }
            }
            bound = NetBinding.isBound(cm, n);
            NetworkCapabilities caps = n != null ? cm.getNetworkCapabilities(n) : null;
            wifi = caps != null && caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI);
            eth = caps != null && caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET);
            vpn = caps != null && caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN);
            cell = caps != null && caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR);
            if (wifi) {
                WifiManager wm = (WifiManager) context.getApplicationContext().getSystemService(Context.WIFI_SERVICE);
                @SuppressWarnings("deprecation")
                WifiInfo info = wm.getConnectionInfo();
                if (info != null) {
                    speed = info.getLinkSpeed();
                    rssi = info.getRssi();
                    ssid = info.getSSID();
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) rxSpeed = info.getRxLinkSpeedMbps();
                    if (rxSpeed <= 0) rxSpeed = speed;
                    band = bandOf(info.getFrequency());
                }
            }
            LinkProperties lp = n != null ? cm.getLinkProperties(n) : null;
            if (n != null) network = n.toString();
            if (lp != null) {
                iface = lp.getInterfaceName();
                for (RouteInfo r : lp.getRoutes()) {
                    if (gateway == null && r.isDefaultRoute() && r.getGateway() != null) {
                        gateway = r.getGateway().getHostAddress();
                    }
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && r.getType() != RouteInfo.RTN_UNICAST) {
                        continue;
                    }
                    if (!r.hasGateway() && r.getDestination() != null) onLink.add(r.getDestination().toString());
                }
            }
        } catch (Exception e) {
            LimeLog.warning("Pyrovision: network check failed: " + e);
        }
        return new NetworkState(wifi, eth, vpn, cell, speed, Math.max(0, rxSpeed), band, rssi,
                localName(wifi, eth, ssid, gateway), onLink, network, iface, bound, egress, moved, egressNet);
    }

    private static boolean lan(NetworkCapabilities caps) {
        return caps != null && !caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
                && caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                && !caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)
                && (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                || caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET));
    }

    public static String bandOf(int mhz) {
        if (mhz >= 2400 && mhz < 2500) return "2.4";
        if (mhz >= 4900 && mhz < 5925) return "5";
        if (mhz >= 5925 && mhz <= 7125) return "6";
        return null;
    }

    public static String localName(boolean wifi, boolean eth, String ssid, String gateway) {
        if (eth && !wifi) return "eth";
        if (!wifi) return "other";
        if (ssid != null) {
            String s = ssid.startsWith("\"") && ssid.endsWith("\"") && ssid.length() >= 2
                    ? ssid.substring(1, ssid.length() - 1) : ssid;
            if (!s.isEmpty() && !"<unknown ssid>".equals(s) && !"0x".equals(s)) return "wifi:" + s;
        }
        return gateway != null ? "wifi@" + gateway : "wifi";
    }
}

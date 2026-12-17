package ca.pyrovision.tv.stream;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.RouteInfo;
import android.os.Build;

import java.net.DatagramSocket;
import java.net.InetAddress;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;

import ca.pyrovision.tv.core.LimeLog;

public final class NetBinding {
    private NetBinding() {}

    private static final Object LOCK = new Object();
    private static volatile ConnectivityManager cm;
    private static Context appContext;
    private static volatile String pcAddress;
    private static String lastLogged;
    private static final Map<String, Boolean> validated = new HashMap<>();
    private static final ExecutorService worker = Executors.newSingleThreadExecutor(r -> {
        Thread t = new Thread(r, "pyro-netbind");
        t.setDaemon(true);
        return t;
    });
    private static final ExecutorService probe = Executors.newSingleThreadExecutor(r -> {
        Thread t = new Thread(r, "pyro-egress");
        t.setDaemon(true);
        return t;
    });
    private static Runnable onRebound;
    private static final Map<String, Long> lostAtById = new HashMap<>();
    private static final java.util.Set<Object> pins = new java.util.HashSet<>();

    public static void start(Context context, String linkedPc, Runnable rebound) {
        synchronized (LOCK) {
            if (cm != null) return;
            cm = (ConnectivityManager) context.getApplicationContext().getSystemService(Context.CONNECTIVITY_SERVICE);
            if (cm == null) return;
            onRebound = rebound;
            appContext = context.getApplicationContext();
        }
        hint(linkedPc);
        applyNow("start", true, null);
        try {
            NetworkRequest all = new NetworkRequest.Builder()
                    .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                    .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                    .build();
            cm.registerNetworkCallback(all, new ConnectivityManager.NetworkCallback() {
                @Override
                public void onAvailable(Network network) {
                    later("network up " + network);
                }

                @Override
                public void onLost(Network network) {
                    markLost(network);
                    lost(network);
                }

                @Override
                public void onCapabilitiesChanged(Network network, NetworkCapabilities caps) {
                    boolean v = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED);
                    Boolean was;
                    synchronized (validated) {
                        was = validated.put(network.toString(), v);
                    }
                    if (was == null || was != v) later((v ? "validated " : "not validated ") + network);
                }

                @Override
                public void onLinkPropertiesChanged(Network network, LinkProperties lp) {
                    later("routes of " + network);
                }
            });
            cm.registerDefaultNetworkCallback(new ConnectivityManager.NetworkCallback() {
                @Override
                public void onAvailable(Network network) {
                    later("default network " + network);
                }

                @Override
                public void onLost(Network network) {
                    lost(network);
                }
            });
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: network binding: no callbacks: " + e);
        }
    }

    private static void hint(String address) {
        if (address != null && isNumeric(address)) pcAddress = address;
    }

    public static void pcMoved(String address) {
        if (address == null || !isNumeric(address)) return;
        hint(address);
        if (cm != null) later("the PC moved to " + address);
    }

    public static void apply(Context context, String address) {
        if (cm == null) {
            return;
        }
        applyNow("check", true, address != null && isNumeric(address) ? address : null);
    }

    public static Object pin() {
        Object pin = new Object();
        synchronized (LOCK) {
            pins.add(pin);
        }
        return pin;
    }

    public static void unpin(Object pin) {
        if (pin == null) return;
        boolean last;
        synchronized (LOCK) {
            last = pins.remove(pin) && pins.isEmpty();
        }
        if (last) later("stream ended");
    }

    public static Network inUse(ConnectivityManager connectivity) {
        if (connectivity == null) return null;
        Network b = connectivity.getBoundNetworkForProcess();
        return b != null ? b : connectivity.getActiveNetwork();
    }

    public static long lostAt(String netId) {
        if (netId == null) return -1;
        synchronized (lostAtById) {
            Long t = lostAtById.get(netId);
            return t != null ? t : -1;
        }
    }

    private static void markLost(Network network) {
        long now = android.os.SystemClock.elapsedRealtime();
        synchronized (lostAtById) {
            lostAtById.values().removeIf(t -> now - t > 10 * StreamEnd.NET_LOST_MS);
            lostAtById.put(network.toString(), now);
        }
    }

    public static boolean isBound(ConnectivityManager connectivity, Network n) {
        return connectivity != null && n != null && n.equals(connectivity.getBoundNetworkForProcess());
    }

    private static void later(String why) {
        try {
            worker.execute(() -> applyNow(why, false, null));
        } catch (java.util.concurrent.RejectedExecutionException ignored) {
        }
    }

    private static void lost(Network network) {
        ConnectivityManager c = cm;
        if (c == null) return;
        synchronized (validated) {
            validated.remove(network.toString());
        }
        synchronized (LOCK) {
            if (network.equals(c.getBoundNetworkForProcess())) {
                c.bindProcessToNetwork(null);
                log("Pyrovision: network binding: unbound: the bound network " + network + " was lost");
                lastLogged = null;
                rebound();
            }
        }
        later("network lost " + network);
    }

    private static void applyNow(String why, boolean explicit, String forPc) {
        ConnectivityManager c = cm;
        if (c == null) return;
        String pc = forPc != null ? forPc : pcAddress;
        synchronized (LOCK) {
            try {
                Snapshot s = snapshot(c);
                Network current = c.getBoundNetworkForProcess();
                NetChoice.Decision d = NetChoice.choose(s.nets, s.defaultId, pc,
                        current != null ? current.toString() : null);
                Network target = d.bind != null ? s.byId.get(d.bind.id) : null;
                if (current != null && !s.byId.containsKey(current.toString()) && target == null) {
                    if (lostAt(current.toString()) < 0) markLost(current);
                    c.bindProcessToNetwork(null);
                    log("Pyrovision: network binding: unbound: the bound network " + current + " is gone (" + why + ")");
                    lastLogged = null;
                    rebound();
                    current = null;
                }
                String line = "Pyrovision: network binding: " + d + "; up: " + s.nets;
                if (!Objects.equals(target, current) && !explicit && !pins.isEmpty() && !d.urgent) {
                    String wait = line + " — waits for the stream's end";
                    if (!wait.equals(lastLogged)) log(wait + " (" + why + ")");
                    lastLogged = wait;
                } else if (!Objects.equals(target, current)) {
                    Boolean wipe = current == null && target != null
                            ? relearnCheck(c, target, d.bind.id.equals(s.defaultId), pc) : null;
                    boolean ok = c.bindProcessToNetwork(target);
                    if (ok && wipe != null) relearnSettle(wipe, target);
                    String out = line + (ok ? "" : " — FAILED, Android routes as before");
                    if (!out.equals(lastLogged)) log(out + " (" + why + ")");
                    lastLogged = out;
                    if (ok) rebound();
                } else if (!line.equals(lastLogged)) {
                    log(line + " (" + why + ", no change)");
                    lastLogged = line;
                }
            } catch (RuntimeException e) {
                LimeLog.warning("Pyrovision: network binding: check failed (" + why + "): " + e);
            }
        }
    }

    private static String relearnSeen;

    private static Boolean relearnCheck(ConnectivityManager c, Network target, boolean targetIsDefault, String pc) {
        Context ctx = appContext;
        if (ctx == null) return null;
        try {
            if (ctx.getSharedPreferences(TunerMemory.FILE, Context.MODE_PRIVATE).getBoolean(WiredRelearn.DONE, false)) {
                return null;
            }
            Egress out = targetIsDefault ? egress(c, pc) : null;
            boolean wipe = out != null && out.network != null && !out.network.equals(target);
            relearnSeen = wipe ? "traffic to " + pc + " left from " + out.localAddress + " (net " + out.network + ")" : null;
            return wipe;
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: network binding: relearn check failed: " + e);
            return false;
        }
    }

    private static void relearnSettle(boolean wipe, Network target) {
        Context ctx = appContext;
        if (ctx == null) return;
        try {
            android.content.SharedPreferences tuner = ctx.getSharedPreferences(TunerMemory.FILE, Context.MODE_PRIVATE);
            if (wipe) {
                int removed = 0;
                for (String file : new String[]{TunerMemory.FILE, ca.pyrovision.tv.pyrowave.BurstPacing.FILE,
                        ca.pyrovision.tv.netcheck.NetTestStore.FILE, LinkModes.Store.FILE}) {
                    android.content.SharedPreferences p = ctx.getSharedPreferences(file, Context.MODE_PRIVATE);
                    List<String> stale = WiredRelearn.staleNames(p.getAll());
                    if (stale.isEmpty()) continue;
                    android.content.SharedPreferences.Editor e = p.edit();
                    for (String k : stale) e.remove(k);
                    e.apply();
                    removed += stale.size();
                }
                log("Pyrovision: network binding: " + relearnSeen + ", not net " + target + ": forgot " + removed
                        + " values learned under wired keys, to learn them again");
            }
            tuner.edit().putBoolean(WiredRelearn.DONE, true).apply();
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: network binding: relearn failed: " + e);
        }
    }

    private static void rebound() {
        Runnable r = onRebound;
        if (r == null) return;
        try {
            r.run();
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: network binding: after a change: " + e);
        }
    }

    private static void log(String line) {
        LimeLog.info(line);
    }

    static final class Snapshot {
        final List<NetChoice.Net> nets = new ArrayList<>();
        final List<List<String>> addresses = new ArrayList<>();
        final Map<String, Network> byId = new HashMap<>();
        String defaultId;
    }

    @SuppressWarnings("deprecation")
    static Snapshot snapshot(ConnectivityManager c) {
        Snapshot s = new Snapshot();
        Network active = c.getActiveNetwork();
        s.defaultId = active != null ? active.toString() : null;
        for (Network n : c.getAllNetworks()) {
            NetworkCapabilities caps = c.getNetworkCapabilities(n);
            if (caps == null) continue;
            LinkProperties lp = c.getLinkProperties(n);
            List<String> onLink = new ArrayList<>();
            List<String> addrs = new ArrayList<>();
            String iface = null;
            if (lp != null) {
                iface = lp.getInterfaceName();
                for (RouteInfo r : lp.getRoutes()) {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && r.getType() != RouteInfo.RTN_UNICAST) {
                        continue;
                    }
                    if (!r.hasGateway() && r.getDestination() != null && r.getDestination().getPrefixLength() > 0) {
                        onLink.add(r.getDestination().toString());
                    }
                }
                for (LinkAddress la : lp.getLinkAddresses()) {
                    if (la.getAddress() != null) addrs.add(plain(la.getAddress().getHostAddress()));
                }
            }
            s.nets.add(new NetChoice.Net(n.toString(),
                    caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI),
                    caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET),
                    caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
                            || !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN),
                    caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR),
                    caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED),
                    iface, onLink));
            s.addresses.add(addrs);
            s.byId.put(n.toString(), n);
        }
        return s;
    }

    public static Egress egress(ConnectivityManager c, String host) {
        if (c == null || host == null || !isNumeric(host)) return null;
        try {
            Future<String> f = probe.submit(() -> {
                try (DatagramSocket s = new DatagramSocket()) {
                    s.connect(InetAddress.getByName(host), 9);
                    InetAddress local = s.getLocalAddress();
                    return local != null && !local.isAnyLocalAddress() ? plain(local.getHostAddress()) : null;
                }
            });
            String local;
            try {
                local = f.get(300, TimeUnit.MILLISECONDS);
            } catch (java.util.concurrent.TimeoutException e) {
                f.cancel(true);
                return null;
            }
            if (local == null) return null;
            Snapshot s = snapshot(c);
            NetChoice.Net owner = NetChoice.owner(s.nets, s.addresses, local);
            return new Egress(local, owner != null ? s.byId.get(owner.id) : null);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return null;
        } catch (Exception e) {
            return null;
        }
    }

    public static final class Egress {
        public final String localAddress;
        public final Network network;

        Egress(String localAddress, Network network) {
            this.localAddress = localAddress;
            this.network = network;
        }
    }

    static boolean isNumeric(String address) {
        return NetworkKey.literal(address) != null;
    }

    static String plain(String address) {
        if (address == null) return null;
        int pct = address.indexOf('%');
        return pct >= 0 ? address.substring(0, pct) : address;
    }
}

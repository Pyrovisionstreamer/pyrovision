package ca.pyrovision.tv.link;

import android.content.Context;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;

import ca.pyrovision.tv.core.LimeLog;

import java.net.Inet4Address;
import java.net.InetAddress;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collection;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;

import okhttp3.OkHttpClient;

public class LinkDiscovery {
    public static final String SERVICE_TYPE = "_pyrovision._tcp";

    public static final class Found {
        public final String id;
        public final String name;
        public final String address;
        public final int port;
        public final String via;
        /** mDNS TXT tls=1: an unauthenticated hint for an unpinned TV; a pinned TV never reads it. */
        public final boolean tls;

        public Found(String id, String name, String address, int port, String via) {
            this(id, name, address, port, via, false);
        }

        public Found(String id, String name, String address, int port, String via, boolean tls) {
            this.id = id;
            this.name = name;
            this.address = address;
            this.port = port;
            this.via = via;
            this.tls = tls;
        }
    }

    public static final class Unreachable {
        public final String address;
        public final int port;
        public final String name;
        public final String id;
        public final String via;
        public final String why;

        Unreachable(String address, int port, String name, String id, String via, String why) {
            this.address = address;
            this.port = port;
            this.name = name;
            this.id = id;
            this.via = via;
            this.why = why;
        }

        String key() {
            return address + ":" + port;
        }
    }

    public interface Listener {
        void onFound(Found host);

        default void onUnreachable(Unreachable u) {}
    }

    private final NsdManager nsd;
    private final OkHttpClient http;
    private final Listener listener;
    private final Executor main;
    private final ExecutorService probes = Executors.newFixedThreadPool(3);

    private final Object lock = new Object();
    private final Set<String> reported = new HashSet<>();
    private final Set<String> probed = new HashSet<>();
    private final Map<String, Unreachable> unreachable = new LinkedHashMap<>();
    private final Map<String, String> knownNames = new HashMap<>();
    private final JmdnsBrowser jmdns;
    private final ScheduledExecutorService timers = Executors.newSingleThreadScheduledExecutor(r -> {
        Thread t = new Thread(r, "pyro-mdns-timer");
        t.setDaemon(true);
        return t;
    });
    private final ResolveQueue<NsdServiceInfo> resolves = new ResolveQueue<>(new NsdResolver(),
            (r, ms) -> {
                try {
                    timers.schedule(r, ms, TimeUnit.MILLISECONDS);
                } catch (java.util.concurrent.RejectedExecutionException ignored) {
                }
            });
    private NsdManager.DiscoveryListener discoveryListener;
    private boolean stopped;

    public LinkDiscovery(Context context, OkHttpClient http, Listener listener) {
        this(context, platformMdns(Build.VERSION.SDK_INT), http, listener, new Handler(Looper.getMainLooper())::post);
    }

    private LinkDiscovery(Context context, boolean platformMdns, OkHttpClient http, Listener listener, Executor main) {
        this.nsd = platformMdns
                ? (NsdManager) context.getApplicationContext().getSystemService(Context.NSD_SERVICE) : null;
        this.http = http;
        this.listener = listener;
        this.main = main;
        this.jmdns = platformMdns ? null : new JmdnsBrowser(context,
                (service, address, port, txtName, txtId, txtTls) -> probe(address,
                        port > 0 ? port : LinkClient.DEFAULT_PORT, "mdns", txtName, txtId, txtTls));
    }

    LinkDiscovery(NsdManager nsd, OkHttpClient http, Listener listener, Executor main) {
        this.nsd = nsd;
        this.http = http;
        this.listener = listener;
        this.main = main;
        this.jmdns = null;
    }

    static boolean platformMdns(int sdkInt) {
        return sdkInt >= 34;
    }

    public void start(Collection<String> fallbackAddresses) {
        synchronized (lock) {
            if (discoveryListener != null || stopped) return;
            discoveryListener = new Browser();
        }
        if (nsd != null) {
            try {
                nsd.discoverServices(SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, discoveryListener);
            } catch (RuntimeException e) {
                LimeLog.warning("Pyrovision: mDNS discovery failed to start: " + e);
            }
        } else if (jmdns != null) {
            jmdns.start();
        }
        probeAll(fallbackAddresses);
    }

    public void probeAll(Collection<String> addresses) {
        probeAll(addresses, "moonlight");
    }

    public void probeAll(Collection<String> addresses, String via) {
        if (addresses == null) return;
        for (String a : addresses) {
            probe(a, LinkClient.DEFAULT_PORT, via, null, null);
        }
    }

    public void probeManual(String address, int port) {
        probe(address, port, "manual", null, null);
    }

    public void setKnownNames(Map<String, String> namesByAddress) {
        synchronized (lock) {
            knownNames.putAll(namesByAddress);
        }
    }

    public void retryUnreachable() {
        List<Unreachable> again;
        synchronized (lock) {
            again = new ArrayList<>(unreachable.values());
        }
        for (Unreachable u : again) {
            probe(u.address, u.port, u.via, u.name, u.id);
        }
    }

    public boolean hasUnreachable() {
        synchronized (lock) {
            return !unreachable.isEmpty();
        }
    }

    public void stop() {
        NsdManager.DiscoveryListener l;
        synchronized (lock) {
            stopped = true;
            l = discoveryListener;
            discoveryListener = null;
        }
        resolves.stop();
        timers.shutdownNow();
        if (jmdns != null) jmdns.stop();
        if (l != null && nsd != null) {
            try {
                nsd.stopServiceDiscovery(l);
            } catch (RuntimeException ignored) {
            }
        }
        probes.shutdownNow();
    }

    void probe(final String address, final int port, final String via, final String name, final String id) {
        probe(address, port, via, name, id, false);
    }

    void probe(final String address, final int port, final String via, final String name, final String id,
               final boolean tlsHint) {
        if (address == null) return;
        final String key = address + ":" + port;
        synchronized (lock) {
            if (stopped || !probed.add(key)) return;
        }
        try {
            probes.execute(() -> {
                LinkModels.Hello hello = null;
                Exception failure = null;
                try {
                    hello = new LinkClient(http, LinkClient.baseUrlFor(address, port), null).hello();
                } catch (Exception e) {
                    failure = e;
                }
                synchronized (lock) {
                    probed.remove(key);
                    if (hello != null) unreachable.remove(key);
                }
                if (hello != null) {
                    if (hello.api >= 1) report(new Found(hello.id, hello.name, address, port, via, tlsHint));
                } else {
                    unreachable(new Unreachable(address, port, name, id, via, failure.getMessage()));
                }
            });
        } catch (java.util.concurrent.RejectedExecutionException ignored) {
        }
    }

    private void unreachable(Unreachable u) {
        Unreachable reported;
        synchronized (lock) {
            if (stopped) return;
            Unreachable before = unreachable.get(u.key());
            if (before == null) {
                LimeLog.info("Pyrovision: no link at " + u.key() + " (" + u.why + ")");
            }
            String name = u.name != null ? u.name
                    : before != null && before.name != null ? before.name : knownNames.get(u.address);
            String id = u.id != null ? u.id : before != null ? before.id : null;
            String via = before != null && "mdns".equals(before.via) ? before.via : u.via;
            reported = new Unreachable(u.address, u.port, name, id, via, u.why);
            unreachable.put(u.key(), reported);
        }
        main.execute(() -> {
            synchronized (lock) {
                if (stopped) return;
            }
            listener.onUnreachable(reported);
        });
    }

    private void report(Found f) {
        synchronized (lock) {
            if (stopped || !reported.add(f.id + "@" + f.address + ":" + f.port)) return;
        }
        main.execute(() -> {
            synchronized (lock) {
                if (stopped) return;
            }
            listener.onFound(f);
        });
    }

    private void enqueueResolve(NsdServiceInfo info) {
        synchronized (lock) {
            if (stopped) return;
        }
        resolves.add(info);
    }

    private final class NsdResolver implements ResolveQueue.Resolver<NsdServiceInfo> {
        @Override
        @SuppressWarnings("deprecation")
        public void resolve(NsdServiceInfo next, ResolveQueue.Attempt<NsdServiceInfo> attempt) {
            NsdManager.ResolveListener l = new NsdManager.ResolveListener() {
                @Override
                public void onResolveFailed(NsdServiceInfo serviceInfo, int errorCode) {
                    LimeLog.warning("Pyrovision: resolve failed for " + serviceInfo.getServiceName() + ": " + errorCode);
                    if (errorCode == NsdManager.FAILURE_ALREADY_ACTIVE) attempt.busy();
                    else attempt.done();
                }

                @Override
                public void onServiceResolved(NsdServiceInfo serviceInfo) {
                    InetAddress host = serviceInfo.getHost();
                    String txtId = txt(serviceInfo.getAttributes(), "id");
                    String txtName = txt(serviceInfo.getAttributes(), "name");
                    boolean txtTls = "1".equals(txt(serviceInfo.getAttributes(), "tls"));
                    if (txtName == null || txtName.isEmpty()) txtName = serviceInfo.getServiceName();
                    LimeLog.info("Pyrovision: resolved " + serviceInfo.getServiceName() + " id=" + txtId
                            + " at " + host + ":" + serviceInfo.getPort());
                    if (host != null) {
                        String addr = host.getHostAddress();
                        if (!(host instanceof Inet4Address) && addr != null && addr.contains("%")) {
                            addr = addr.substring(0, addr.indexOf('%'));
                        }
                        probe(addr, serviceInfo.getPort() > 0 ? serviceInfo.getPort() : LinkClient.DEFAULT_PORT,
                                "mdns", txtName, txtId, txtTls);
                    }
                    attempt.done();
                }
            };
            attempt.handle = l;
            try {
                nsd.resolveService(next, l);
            } catch (RuntimeException e) {
                LimeLog.warning("Pyrovision: resolve threw " + e);
                attempt.done();
            }
        }

        @Override
        public void cancel(ResolveQueue.Attempt<NsdServiceInfo> attempt) {
            LimeLog.info("Pyrovision: no answer resolving " + attempt.item.getServiceName() + ", going on");
            if (Build.VERSION.SDK_INT >= 34 && attempt.handle instanceof NsdManager.ResolveListener) {
                try {
                    nsd.stopServiceResolution((NsdManager.ResolveListener) attempt.handle);
                } catch (RuntimeException ignored) {
                }
            }
        }
    }

    private static String txt(Map<String, byte[]> attrs, String key) {
        if (attrs == null) return null;
        byte[] v = attrs.get(key);
        return v == null ? null : new String(v, StandardCharsets.UTF_8);
    }

    private class Browser implements NsdManager.DiscoveryListener {
        @Override
        public void onStartDiscoveryFailed(String serviceType, int errorCode) {
            LimeLog.warning("Pyrovision: mDNS start failed: " + errorCode);
        }

        @Override
        public void onStopDiscoveryFailed(String serviceType, int errorCode) {
        }

        @Override
        public void onDiscoveryStarted(String serviceType) {
            LimeLog.info("Pyrovision: browsing " + serviceType);
        }

        @Override
        public void onDiscoveryStopped(String serviceType) {
        }

        @Override
        public void onServiceFound(NsdServiceInfo serviceInfo) {
            enqueueResolve(serviceInfo);
        }

        @Override
        public void onServiceLost(NsdServiceInfo serviceInfo) {
        }
    }
}

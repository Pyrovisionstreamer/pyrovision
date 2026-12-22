package ca.pyrovision.tv.link;

import android.content.Context;
import android.net.wifi.WifiManager;

import ca.pyrovision.tv.core.LimeLog;

import java.io.IOException;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

import javax.jmdns.JmDNS;
import javax.jmdns.ServiceEvent;
import javax.jmdns.ServiceInfo;
import javax.jmdns.ServiceListener;

final class JmdnsBrowser {
    static final String SERVICE_TYPE = LinkDiscovery.SERVICE_TYPE + ".local.";
    static final long RESOLVE_MS = 3000;

    interface Callback {
        void resolved(String serviceName, String address, int port, String txtName, String txtId, boolean txtTls);
    }

    private final WifiManager.MulticastLock multicastLock;
    private final Callback callback;
    private final List<JmDNS> instances = new ArrayList<>();
    private boolean stopped;

    JmdnsBrowser(Context context, Callback callback) {
        WifiManager wifi = (WifiManager) context.getApplicationContext().getSystemService(Context.WIFI_SERVICE);
        WifiManager.MulticastLock lock = null;
        if (wifi != null) {
            lock = wifi.createMulticastLock("Pyrovision link mDNS");
            lock.setReferenceCounted(false);
        }
        this.multicastLock = lock;
        this.callback = callback;
    }

    void start() {
        if (multicastLock != null) multicastLock.acquire();
        new Thread(() -> {
            for (InetAddress a : interfaceAddresses()) {
                synchronized (this) {
                    if (stopped) return;
                }
                JmDNS dns;
                try {
                    dns = JmDNS.create(a, "pyrovision-tv");
                } catch (IOException | RuntimeException e) {
                    LimeLog.warning("Pyrovision: mDNS on " + a.getHostAddress() + " failed to start: " + e);
                    continue;
                }
                boolean keep;
                synchronized (this) {
                    keep = !stopped;
                    if (keep) instances.add(dns);
                }
                if (!keep) {
                    close(Collections.singletonList(dns));
                    return;
                }
                LimeLog.info("Pyrovision: browsing " + SERVICE_TYPE + " on " + a.getHostAddress());
                try {
                    dns.addServiceListener(SERVICE_TYPE, listener);
                } catch (RuntimeException e) {
                    LimeLog.warning("Pyrovision: mDNS browse on " + a.getHostAddress() + " failed: " + e);
                }
            }
        }, "pyro-mdns").start();
    }

    void stop() {
        List<JmDNS> open;
        synchronized (this) {
            if (stopped) return;
            stopped = true;
            open = new ArrayList<>(instances);
            instances.clear();
        }
        if (multicastLock != null && multicastLock.isHeld()) multicastLock.release();
        if (!open.isEmpty()) new Thread(() -> close(open), "pyro-mdns-close").start();
    }

    private void close(List<JmDNS> open) {
        for (JmDNS dns : open) {
            try {
                dns.removeServiceListener(SERVICE_TYPE, listener);
                dns.close();
            } catch (IOException | RuntimeException ignored) {
            }
        }
    }

    private synchronized boolean stopped() {
        return stopped;
    }

    private final ServiceListener listener = new ServiceListener() {
        @Override
        public void serviceAdded(ServiceEvent event) {
            if (stopped()) return;
            event.getDNS().requestServiceInfo(event.getType(), event.getName(), RESOLVE_MS);
        }

        @Override
        public void serviceRemoved(ServiceEvent event) {
        }

        @Override
        public void serviceResolved(ServiceEvent event) {
            if (stopped()) return;
            ServiceInfo info = event.getInfo();
            if (info == null) return;
            String id = info.getPropertyString("id");
            String name = info.getPropertyString("name");
            if (name == null || name.isEmpty()) name = info.getName();
            boolean tls = "1".equals(info.getPropertyString("tls"));
            for (Inet4Address a : info.getInet4Addresses()) {
                LimeLog.info("Pyrovision: resolved " + info.getName() + " id=" + id + " at " + a.getHostAddress()
                        + ":" + info.getPort());
                callback.resolved(info.getName(), a.getHostAddress(), info.getPort(), name, id, tls);
            }
        }
    };

    private static List<InetAddress> interfaceAddresses() {
        List<InetAddress> out = new ArrayList<>();
        try {
            for (NetworkInterface ni : Collections.list(NetworkInterface.getNetworkInterfaces())) {
                try {
                    if (!ni.isUp() || ni.isLoopback()) continue;
                } catch (IOException e) {
                    continue;
                }
                for (InetAddress a : Collections.list(ni.getInetAddresses())) {
                    if (a instanceof Inet4Address && !a.isLoopbackAddress()) out.add(a);
                }
            }
        } catch (IOException | RuntimeException e) {
            LimeLog.warning("Pyrovision: no network interfaces for mDNS: " + e);
        }
        return out;
    }
}

package ca.pyrovision.tv.netcheck;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;

import java.io.IOException;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.binding.PlatformBinding;
import ca.pyrovision.tv.core.computers.ComputerDatabaseManager;
import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;
import ca.pyrovision.tv.core.nvstream.http.NvHTTP;
import ca.pyrovision.tv.link.LinkManager;
import ca.pyrovision.tv.link.LinkStore;
import ca.pyrovision.tv.settings.AndroidPrefs;
import ca.pyrovision.tv.settings.SettingsLogic;
import ca.pyrovision.tv.stream.NetworkKey;
import ca.pyrovision.tv.stream.NetworkState;

public final class NetTestRunner {
    public enum Failure {
        NO_PC,
        BUSY,
        UNSUPPORTED,
        NO_DATA,
        FAILED,
        CANCELLED
    }

    public static final class Done {
        public final NetTest.Result result;
        public final Failure failure;
        public final String message;
        public final String networkKey;

        Done(NetTest.Result result, Failure failure, String message, String networkKey) {
            this.result = result;
            this.failure = failure;
            this.message = message;
            this.networkKey = networkKey;
        }
    }

    public interface Listener {
        void onStep(int mbps, int index);

        void onDone(Done done);
    }

    private static NetTestRunner current;

    private final Context app;
    private final boolean automatic;
    private final Listener listener;
    private final Handler main = new Handler(Looper.getMainLooper());
    private volatile UdpProbe probe;
    private volatile boolean cancelled;
    private Thread thread;

    private NetTestRunner(Context app, boolean automatic, Listener listener) {
        this.app = app;
        this.automatic = automatic;
        this.listener = listener;
    }

    public static boolean running() {
        return current != null;
    }

    public static NetTestRunner start(Context context, ComputerDetails pc, boolean automatic, Listener listener) {
        if (current != null) return null;
        NetTestRunner r = new NetTestRunner(context.getApplicationContext(), automatic, listener);
        current = r;
        r.thread = new Thread(() -> r.run(pc), "pyro-nettest");
        r.thread.start();
        return r;
    }

    public void cancel() {
        cancelled = true;
        UdpProbe p = probe;
        if (p != null) p.cancel();
        if (thread != null) thread.interrupt();
    }

    public static void cancelRunning() {
        if (current != null) current.cancel();
    }

    public static NetTestStore store(Context context) {
        return new NetTestStore(new AndroidPrefs(context.getSharedPreferences(NetTestStore.FILE, Context.MODE_PRIVATE)));
    }

    public static SettingsLogic.Text text(Context context) {
        return new SettingsLogic.Text() {
            @Override
            public String get(int id) {
                return context.getString(id);
            }

            @Override
            public String format(int id, Object... args) {
                return context.getString(id, args);
            }
        };
    }

    private void run(ComputerDetails given) {
        LinkStore link = new LinkStore(app);
        ca.pyrovision.tv.stream.NetBinding.apply(app, link.hostAddress());
        NetworkState net = NetworkState.read(app, link.hostAddress());
        NetTest.Transport transport = NetTest.transport(net.wifi, net.ethernet);
        NetTestStore store = store(app);
        long now = System.currentTimeMillis();
        NetTest.Result result = null;
        Failure failure = null;
        String message = null;
        StringBuilder log = new StringBuilder();
        String key = net.key(link.moonlightUuid(), link.hostAddress());
        try {
            ComputerDetails pc = given != null ? given : linkedPc(link);
            if (pc != null) {
                String at = addressOf(pc, link.hostAddress()).address;
                if (at != null && !at.equals(link.hostAddress())) {
                    ca.pyrovision.tv.stream.NetBinding.apply(app, at);
                    net = NetworkState.read(app, at);
                    transport = NetTest.transport(net.wifi, net.ethernet);
                }
                key = networkKey(app, net, pc, link.hostAddress());
            }
            if (pc == null || pc.serverCert == null) {
                failure = Failure.NO_PC;
            } else {
                NvHTTP http = new NvHTTP(addressOf(pc, link.hostAddress()), pc.httpsPort, "0123456789ABCDEF",
                        pc.serverCert, PlatformBinding.getCryptoProvider(app));
                if (cancelled) throw new InterruptedException();
                probe = http.udpProbe();
                try {
                    Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_DISPLAY);
                } catch (RuntimeException ignored) {
                }
                result = NetTest.run(transport, probe::probe,
                        (mbps, index) -> main.post(() -> listener.onStep(mbps, index)), now, log);
                if (result == null) failure = Failure.NO_DATA;
                else {
                    store.put(key, result, net.network, net.iface, pc.uuid, net.wifiBand);
                    ca.pyrovision.tv.stream.LinkModes.Store modes = new ca.pyrovision.tv.stream.LinkModes.Store(
                            new ca.pyrovision.tv.settings.AndroidPrefs(
                                    app.getSharedPreferences(ca.pyrovision.tv.stream.LinkModes.Store.FILE, Context.MODE_PRIVATE)));
                    modes.tested(key, ca.pyrovision.tv.stream.LinkAnnouncement.adapterMbps(net.iface));
                    boolean fresh = modes.onNetworkTest(key, ca.pyrovision.tv.stream.LinkModes.testLinkMbps(
                                    result.transport == NetTest.Transport.ETHERNET, result.atLeast, result.linkMbps));
                    if (fresh) log.append(" new recommended mode for ").append(result.linkMbps).append(" Mbps");
                }
            }
        } catch (InterruptedException e) {
            failure = Failure.CANCELLED;
        } catch (UdpProbe.BusyException e) {
            failure = Failure.BUSY;
            message = e.getMessage();
        } catch (UdpProbe.UnsupportedException e) {
            failure = Failure.UNSUPPORTED;
            message = e.getMessage();
        } catch (IOException | RuntimeException e) {
            failure = cancelled ? Failure.CANCELLED : Failure.FAILED;
            message = e.getMessage() != null ? e.getMessage() : e.toString();
        }
        if (failure != null && failure != Failure.CANCELLED && automatic) {
            store.attempted(key, net.network, now);
        }
        LimeLog.info("Pyrovision: network test on " + key + " (" + transport.wire + ", " + net.iface
                + (net.bound ? " bound" : " unbound") + (net.egress != null ? " from " + net.egress : "") + "): "
                + (result != null ? result.toString() : failure + (message != null ? " " + message : ""))
                + (log.length() > 0 ? " [" + log + "]" : ""));
        if (result != null) LinkManager.get(app).sendLastNetworkTest();
        final Done done = new Done(result, failure, message, key);
        main.post(() -> {
            if (current == this) current = null;
            listener.onDone(done);
        });
    }

    public static String networkKey(Context context, NetworkState net, ComputerDetails pc, String linkAddress) {
        return NetworkKey.forPc(context, net, pc.uuid, addressOf(pc, linkAddress).address);
    }

    public static ComputerDetails linkedPc(Context context, LinkStore link) {
        return new NetTestRunner(context.getApplicationContext(), false, null).linkedPc(link);
    }

    private ComputerDetails linkedPc(LinkStore link) {
        String uuid = link.moonlightUuid();
        if (uuid == null) return null;
        ComputerDatabaseManager db = new ComputerDatabaseManager(app);
        try {
            return db.getComputerByUUID(uuid);
        } finally {
            db.close();
        }
    }

    static ComputerDetails.AddressTuple addressOf(ComputerDetails pc, String linkAddress) {
        if (pc.activeAddress != null) return pc.activeAddress;
        int port = NvHTTP.DEFAULT_HTTP_PORT;
        for (ComputerDetails.AddressTuple t : new ComputerDetails.AddressTuple[]{
                pc.localAddress, pc.manualAddress, pc.remoteAddress, pc.ipv6Address}) {
            if (t == null || t.address == null) continue;
            if (linkAddress == null || t.address.equals(linkAddress)) return t;
            if (t.port > 0) port = t.port;
        }
        return new ComputerDetails.AddressTuple(linkAddress, port);
    }
}

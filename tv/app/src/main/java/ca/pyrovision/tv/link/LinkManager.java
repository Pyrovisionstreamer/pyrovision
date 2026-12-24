package ca.pyrovision.tv.link;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.os.Handler;
import android.os.Looper;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.LimeLog;

import java.util.Collections;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;

import ca.pyrovision.tv.link.LinkModels.ClientStats;
import ca.pyrovision.tv.link.LinkModels.Display;
import ca.pyrovision.tv.link.LinkModels.Event;
import ca.pyrovision.tv.link.LinkModels.SelectResult;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;
import ca.pyrovision.tv.link.LinkModels.Status;
import okhttp3.OkHttpClient;

public final class LinkManager {
    public enum State { UNPAIRED, CONNECTING, ONLINE, OFFLINE }

    public interface Listener {
        default void onLinkState(State state) {}
        default void onStatus(Status status) {}
        default void onSources(Sources sources) {}
        default void onSourceChanged(SourceRef source, boolean live) {}
        default void onLaunchChanged(LaunchTracker launch) {}
        default boolean onPairAgain() {
            return false;
        }
    }

    public interface Callback<T> {
        void onResult(T result);
        default void onError(Exception e) {}
    }

    private static LinkManager instance;

    public static synchronized LinkManager get(Context context) {
        if (instance == null) {
            instance = new LinkManager(context.getApplicationContext());
        }
        return instance;
    }

    private final Context context;
    private final LinkStore store;
    private final OkHttpClient http = LinkClient.defaultHttpClient();
    // Loaded at the first pinned handshake, off the UI thread.
    private final javax.net.ssl.X509KeyManager clientKey = LinkTls.lazyKey(() -> {
        javax.net.ssl.KeyManager[] k = clientKeys();
        return k == null ? null : (javax.net.ssl.X509KeyManager) k[0];
    });
    private final ScheduledExecutorService worker = Executors.newSingleThreadScheduledExecutor(
            r -> new Thread(r, "pyro-link"));
    private final ExecutorService thumbs = Executors.newFixedThreadPool(2, r -> new Thread(r, "pyro-thumbs"));
    private final Handler main = new Handler(Looper.getMainLooper());
    private final List<Listener> listeners = new CopyOnWriteArrayList<>();

    private LinkClient client;
    private LinkEventStream events;
    private LinkDiscovery rediscovery;
    private State state = State.UNPAIRED;
    private Status lastStatus;
    private long lastStatusAt = -1;
    private Sources lastSources = Sources.empty();
    private boolean sourcesKnown;
    private boolean refused;
    private boolean otherKey;
    private int failedConnects;
    private final LaunchTracker launches = new LaunchTracker();
    private volatile boolean statsUnsupported;
    private volatile boolean networkTestUnsupported;
    private volatile boolean clientDisplayUnsupported;
    private final WindowFocus windowFocus = new WindowFocus();
    private final java.util.concurrent.atomic.AtomicBoolean statsInFlight =
            new java.util.concurrent.atomic.AtomicBoolean();
    private final ClientAppReport appReport = new ClientAppReport(
            ca.pyrovision.tv.BuildConfig.VERSION_CODE, ca.pyrovision.tv.BuildConfig.VERSION_NAME,
            this::deviceKind, worker);

    private LinkManager(Context context) {
        this.context = context;
        this.store = new LinkStore(context);
        this.move = new LinkMove(store, moveHost(), clientKey, migrator, main::post,
                android.os.SystemClock::elapsedRealtime);
        LinkTls.useTexts(context::getString);
        rebuildClient();
    }

    public LinkStore store() { return store; }
    public OkHttpClient http() { return http; }
    public boolean isPaired() { return store.isPaired(); }
    public State state() { return state; }
    public Status lastStatus() { return lastStatus; }
    public long lastStatusAt() { return lastStatusAt; }
    public Sources lastSources() { return lastSources; }
    /** False until this PC has sent its list; {@link #lastSources} is empty then too. */
    public boolean sourcesKnown() { return sourcesKnown; }
    /** Offline, but the PC answered: it refused this device, or its key isn't the paired one. */
    public boolean refused() { return refused; }
    /** Offline because the PC's key isn't the paired one. */
    public boolean otherKey() { return otherKey; }
    public LaunchTracker launches() { return launches; }
    public LinkClient client() { return client; }

    private void rebuildClient() {
        client = LinkTls.clientFor(http, store, clientKey);
        statsUnsupported = false;
        networkTestUnsupported = false;
        clientDisplayUnsupported = false;
        windowFocus.reset();
        sourcesKnown = false;
        refused = false;
        otherKey = false;
        state = client == null ? State.UNPAIRED : State.CONNECTING;
    }

    public void addListener(Listener l) {
        listeners.add(l);
        l.onLinkState(state);
        if (lastStatus != null) l.onStatus(lastStatus);
        l.onSources(lastSources);
        if (listeners.size() == 1) {
            connect();
        }
    }

    public void removeListener(Listener l) {
        listeners.remove(l);
        if (listeners.isEmpty()) {
            disconnect();
        }
    }

    private void setState(State s) {
        setState(s, false);
    }

    private void setState(State s, boolean refused) {
        setState(s, refused, false);
    }

    private void setState(State s, boolean refused, boolean otherKey) {
        if (state == s && this.refused == refused && this.otherKey == otherKey) return;
        state = s;
        this.refused = refused;
        this.otherKey = otherKey;
        for (Listener l : listeners) l.onLinkState(s);
    }

    private void connect() {
        if (client == null || events != null) return;
        setState(State.CONNECTING);
        final LinkClient c = client;
        events = c.openEvents(new LinkEventStream.Listener() {
            @Override
            public void onConnected() {
                main.post(() -> {
                    if (c != client) return;
                    failedConnects = 0;
                    move.used(c);
                    setState(State.ONLINE);
                    refresh();
                    sendLastNetworkTest();
                    sendClientApp(c);
                    migrate();
                });
            }

            @Override
            public void onEvent(Event e) {
                main.post(() -> {
                    if (c != client) return;
                    handleEvent(e);
                });
            }

            @Override
            public void onDisconnected(boolean willRetry, boolean answered, boolean otherKey) {
                main.post(() -> {
                    if (c != client) return;
                    setState(State.OFFLINE, answered, otherKey);
                    failedConnects++;
                    if (failedConnects >= 2) {
                        startRediscovery();
                    }
                });
            }

            @Override
            public void onOversizedMessage(int times) {
                if (times == 1 || times % 20 == 0) {
                    LimeLog.warning("Pyrovision: the Host sent an event over "
                            + EventSocketCap.MAX_MESSAGE_BYTES / 1024 + " KiB (" + times
                            + " drops in a row): the TV drops the link and reconnects, waiting up to "
                            + LinkEventStream.backoffFor(Integer.MAX_VALUE) / 1000
                            + " s between tries, until the Host sends smaller events");
                }
            }

            @Override
            public void onUnpaired() {
                main.post(() -> onUnauthorized(c, "/v1/events"));
            }

            @Override
            public void onUnpairedEvent() {
                main.post(() -> checkUnpairedEvent(c));
            }

            @Override
            public void onRejected() {
                main.post(() -> onUnauthorized(c, "/v1/events"));
            }
        }, worker);
        refresh();
        migrate();
    }

    private void disconnect() {
        closeEvents();
        stopRediscovery();
    }

    private void checkUnpairedEvent(LinkClient c) {
        if (c != client) return;
        long now = android.os.SystemClock.elapsedRealtime();
        if (unpairedEventLoggedAt < 0 || now - unpairedEventLoggedAt >= 10 * 60_000L) {
            unpairedEventLoggedAt = now;
            ca.pyrovision.tv.Diagnostics.note(context, "link: an unpaired event on /v1/events from "
                    + store.hostAddress() + "; asking the Host");
        }
        closeEvents();
        worker.execute(() -> {
            boolean refused = false;
            try {
                c.status();
            } catch (LinkException e) {
                refused = e.isUnauthorized();
            } catch (Exception e) {
            }
            final boolean unauthorized = refused;
            main.post(() -> {
                if (c != client) return;
                if (unauthorized) {
                    onUnauthorized(c, "/v1/status after an unpaired event");
                } else {
                    main.postDelayed(() -> {
                        if (c == client && events == null && !listeners.isEmpty()) connect();
                    }, UNPAIRED_EVENT_RECONNECT_MS);
                }
            });
        });
    }

    private static final long UNPAIRED_EVENT_RECONNECT_MS = 5_000;
    private long unpairedEventLoggedAt = -1;

    public static void onProcessNetworkChanged() {
        final LinkManager m;
        synchronized (LinkManager.class) {
            m = instance;
        }
        if (m == null) return;
        try {
            m.worker.execute(() -> m.http.connectionPool().evictAll());
        } catch (java.util.concurrent.RejectedExecutionException ignored) {
        }
    }

    private void closeEvents() {
        if (events != null) {
            events.close();
            events = null;
        }
    }

    private void handleEvent(Event e) {
        switch (e.type) {
            case Event.TYPE_STATUS:
                if (e.status != null) deliverStatus(e.status);
                break;
            case Event.TYPE_SOURCES:
                refreshSources();
                break;
            case Event.TYPE_LAUNCH:
                if (launches.onLaunch(e.launch)) notifyLaunch();
                refreshSources();
                break;
            case Event.TYPE_SOURCE_CHANGED:
                for (Listener l : listeners) l.onSourceChanged(e.source, e.live);
                refreshSources();
                break;
            default:
                break;
        }
    }

    private void deliverStatus(Status s) {
        resetRejection();
        stopRediscovery();
        backfillHostId();
        lastStatus = s;
        lastStatusAt = android.os.SystemClock.elapsedRealtime();
        for (Listener l : listeners) l.onStatus(s);
        if (launches.onLaunch(s.launch)) notifyLaunch();
    }

    private void notifyLaunch() {
        for (Listener l : listeners) l.onLaunchChanged(launches);
    }

    public void clearLaunch() {
        if (launches.phase() == LaunchTracker.Phase.IDLE) return;
        launches.clear();
        notifyLaunch();
    }

    public void refresh() {
        final LinkClient c = client;
        if (c == null) return;
        worker.execute(() -> {
            try {
                Status s = c.status();
                main.post(() -> {
                    if (c != client) return;
                    move.used(c);
                    setState(State.ONLINE);
                    deliverStatus(s);
                });
            } catch (LinkException e) {
                if (e.isUnauthorized()) {
                    main.post(() -> onUnauthorized(c, "/v1/status"));
                } else if (e.isTlsRequired()) {
                    main.post(() -> onTlsRequired(c));
                } else if (LinkTls.isLinkTlsFailure(e)) {
                    // The code only: the cause chain can carry certificate details.
                    LimeLog.warning("Pyrovision: status failed on the pinned link: " + e.code);
                    main.post(() -> {
                        if (c == client && state == State.CONNECTING) {
                            setState(State.OFFLINE, true, LinkTls.isOtherKey(e));
                        }
                    });
                }
            } catch (Exception e) {
                LimeLog.info("Pyrovision: status failed: " + e.getMessage());
                main.post(() -> {
                    if (c == client && state == State.CONNECTING) {
                        setState(State.OFFLINE, e instanceof javax.net.ssl.SSLException);
                    }
                });
            }
        });
        refreshSources();
    }

    public void refreshSources() {
        final LinkClient c = client;
        if (c == null) return;
        worker.execute(() -> {
            try {
                Sources s = c.sources();
                main.post(() -> {
                    if (c != client) return;
                    lastSources = s;
                    sourcesKnown = true;
                    for (Listener l : listeners) l.onSources(s);
                });
            } catch (Exception e) {
                LimeLog.info("Pyrovision: sources failed: " + e.getMessage());
            }
        });
    }

    private <T> void run(Callback<T> cb, LinkCall<T> call) {
        final LinkClient c = client;
        if (c == null) {
            if (cb != null) main.post(() -> cb.onError(new LinkException(401, "unauthorized", context.getString(R.string.pyro_link_not_paired))));
            return;
        }
        worker.execute(() -> {
            try {
                T result = call.run(c);
                if (cb != null) main.post(() -> cb.onResult(result));
            } catch (Exception e) {
                if (e instanceof LinkException && ((LinkException) e).isUnauthorized()) {
                    main.post(() -> onUnauthorized(c, "/v1 (an action)"));
                } else if (e instanceof LinkException && ((LinkException) e).isTlsRequired()) {
                    main.post(() -> onTlsRequired(c));
                }
                if (cb != null) main.post(() -> cb.onError(e));
            }
        });
    }

    private interface LinkCall<T> {
        T run(LinkClient c) throws Exception;
    }

    public void select(SourceRef ref, Callback<SelectResult> cb) {
        select(ref, null, cb);
    }

    public void select(SourceRef ref, ca.pyrovision.tv.stream.StreamMode stream, Callback<SelectResult> cb) {
        select(ref, stream, () -> true, cb);
    }

    public void select(SourceRef ref, ca.pyrovision.tv.stream.StreamMode stream,
                       java.util.function.BooleanSupplier wanted, Callback<SelectResult> cb) {
        run(new Callback<SelectResult>() {
            @Override
            public void onResult(SelectResult r) {
                if (cb != null) cb.onResult(r);
            }

            @Override
            public void onError(Exception e) {
                if (cb != null) cb.onError(e);
            }
        }, c -> {
            if (!wanted.getAsBoolean()) throw new java.util.concurrent.CancellationException();
            return c.select(ref, stream);
        });
    }

    public void selectApp(String appId, String name, Callback<SelectResult> cb) {
        selectApp(appId, name, null, cb);
    }

    public void selectApp(String appId, String name, ca.pyrovision.tv.stream.StreamMode stream,
                          Callback<SelectResult> cb) {
        launches.begin(appId, name);
        notifyLaunch();
        select(new SourceRef(LinkModels.KIND_APP, appId), stream, new Callback<SelectResult>() {
            @Override
            public void onResult(SelectResult r) {
                if (launches.onSelected(appId, r)) notifyLaunch();
                if (r.isLaunching()) refresh();
                if (cb != null) cb.onResult(r);
            }

            @Override
            public void onError(Exception e) {
                if (launches.onSelectFailed(appId, e, state == State.ONLINE)) notifyLaunch();
                if (cb != null) cb.onError(e);
            }
        });
    }

    public void rename(String displayId, String name, Callback<Display> cb) {
        run(cb, c -> {
            Display d = c.renameDisplay(displayId, name);
            refreshSources();
            return d;
        });
    }

    public void quit(Callback<Void> cb) {
        quit(false, cb);
    }

    public void quit(boolean all, Callback<Void> cb) {
        run(cb, c -> {
            c.quit(all);
            return null;
        });
    }

    public boolean windowFocusSupported() {
        return windowFocus.supported();
    }

    public void focusWindow(boolean next, Callback<LinkModels.FocusResult> cb) {
        final int sentAt = windowFocus.generation();
        run(cb, c -> {
            try {
                return c.focusWindow(next);
            } catch (LinkException e) {
                if (e.isNotFound()) {
                    LimeLog.info("Pyrovision: host has no /v1/session/focus (v1.12 or Windows host)");
                    windowFocus.notFound(sentAt);
                }
                throw e;
            }
        });
    }

    public void sendClientStats(ClientStats stats) {
        final LinkClient c = client;
        if (c == null || statsUnsupported || !statsInFlight.compareAndSet(false, true)) return;
        try {
            worker.execute(() -> {
                try {
                    c.clientStats(stats);
                } catch (LinkException e) {
                    if (e.isNotFound()) {
                        LimeLog.info("Pyrovision: host has no /v1/client/stats (v1 host)");
                        statsUnsupported = true;
                    } else if (e.isUnauthorized()) {
                        main.post(() -> onUnauthorized(c, "/v1/client/stats"));
                    }
                } catch (Exception e) {
                } finally {
                    statsInFlight.set(false);
                }
            });
        } catch (java.util.concurrent.RejectedExecutionException e) {
            statsInFlight.set(false);
        }
    }

    public void sendLastNetworkTest() {
        final LinkClient c = client;
        if (c == null || networkTestUnsupported) return;
        try {
            worker.execute(() -> {
                String json = new ca.pyrovision.tv.netcheck.NetTestStore(new ca.pyrovision.tv.settings.AndroidPrefs(
                        context.getSharedPreferences(ca.pyrovision.tv.netcheck.NetTestStore.FILE, Context.MODE_PRIVATE)))
                        .lastReport();
                if (json == null) return;
                try {
                    c.networkTest(json);
                } catch (LinkException e) {
                    if (e.isNotFound()) {
                        LimeLog.info("Pyrovision: host has no /v1/client/network (v1.7 host)");
                        networkTestUnsupported = true;
                    } else if (e.isUnauthorized()) {
                        main.post(() -> onUnauthorized(c, "/v1/client/network"));
                    }
                } catch (Exception e) {
                }
            });
        } catch (java.util.concurrent.RejectedExecutionException ignored) {
        }
    }

    private String deviceKind() {
        return DeviceKind.of(context);
    }

    private void sendClientApp(LinkClient c) {
        appReport.onLinkUp(c,
                () -> main.post(() -> { if (c == client) refresh(); }),
                () -> main.post(() -> onUnauthorized(c, "/v1/client/app")));
    }

    public void sendClientDisplay(LinkModels.ClientDisplay d) {
        final LinkClient c = client;
        if (c == null || clientDisplayUnsupported || d == null) return;
        try {
            worker.execute(() -> {
                try {
                    c.clientDisplay(d);
                } catch (LinkException e) {
                    if (e.isNotFound()) {
                        LimeLog.info("Pyrovision: host has no /v1/client/display (v1.9 host)");
                        clientDisplayUnsupported = true;
                    } else if (e.isUnauthorized()) {
                        main.post(() -> onUnauthorized(c, "/v1/client/display"));
                    } else {
                        LimeLog.info("Pyrovision: /v1/client/display: " + e.getMessage());
                    }
                } catch (Exception e) {
                }
            });
        } catch (java.util.concurrent.RejectedExecutionException ignored) {
        }
    }

    public void moonlightPin(String pin, String name, Callback<Void> cb) {
        final LinkClient c = client;
        if (c == null) {
            main.post(() -> cb.onError(new LinkException(401, "unauthorized", context.getString(R.string.pyro_link_not_paired))));
            return;
        }
        Thread t = new Thread(() -> {
            try {
                c.moonlightPin(pin, name);
                main.post(() -> cb.onResult(null));
            } catch (Exception e) {
                main.post(() -> cb.onError(e));
            }
        }, "pyro-moonlight-pin");
        t.setDaemon(true);
        t.start();
    }

    public void thumbnail(String path, Callback<Bitmap> cb) {
        final LinkClient c = client;
        if (c == null || path == null) return;
        try {
            thumbs.execute(() -> {
                try {
                    byte[] jpeg = c.thumbnail(path);
                    Bitmap b = jpeg != null ? decodeBounded(jpeg) : null;
                    main.post(() -> cb.onResult(b));
                } catch (OutOfMemoryError e) {
                    main.post(() -> cb.onResult(null));
                } catch (Exception e) {
                    main.post(() -> cb.onError(e));
                }
            });
        } catch (java.util.concurrent.RejectedExecutionException ignored) {
        }
    }

    private static Bitmap decodeBounded(byte[] data) {
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(data, 0, data.length, bounds);
        int sample = LinkImages.sampleSize(bounds.outWidth, bounds.outHeight,
                LinkImages.MAX_WIDTH, LinkImages.MAX_HEIGHT);
        if (sample == 0) return null;
        BitmapFactory.Options opts = new BitmapFactory.Options();
        opts.inSampleSize = sample;
        return BitmapFactory.decodeByteArray(data, 0, data.length, opts);
    }

    public LinkClient anonymousClient(String address, int port) {
        return new LinkClient(http, LinkClient.baseUrlFor(address, port), null);
    }

    public ScheduledExecutorService worker() {
        return worker;
    }

    public void completePairing(LinkDiscovery.Found host, String token) throws LinkException {
        completePairing(host, token, null);
    }

    /** Saves a v1 pairing; throws plain_pairing_refused, with the live link and the pin untouched, on a pinned TV. */
    public void completePairing(LinkDiscovery.Found host, String token, LinkModels.EngineIdentity engine)
            throws LinkException {
        try {
            store.requirePlainPairingAllowed();
        } catch (LinkException e) {
            LimeLog.warning("Pyrovision: refused a plain pairing with " + host.name + ": this TV holds a link pin");
            throw e;
        }
        save(host, token, engine, null);
    }

    /** Saves a v2 pairing with the Host key it saw; replaces any earlier pairing and pin. */
    public void completePairing(LinkDiscovery.Found host, String token, LinkModels.EngineIdentity engine,
                                String hostSpki) {
        if (hostSpki == null) throw new IllegalArgumentException("a v2 pairing has a Host key");
        save(host, token, engine, java.util.Collections.singleton(hostSpki));
    }

    /** The TLS side of a pairing v2 attempt at this address. */
    public PairingSession.FirstContact firstContact(String address, int port) {
        return PairingSession.firstContact(http, clientKey, address, port);
    }

    private void save(LinkDiscovery.Found host, String token, LinkModels.EngineIdentity engine,
                      java.util.Set<String> spki) {
        disconnect();
        boolean saved = store.savePairing(host.id, host.name, host.address, host.port, token, spki);
        // The tracker may hold a launch on the PC paired before; a pinned Pair again skips forget().
        clearLaunch();
        if (engine != null) {
            saved &= store.savePendingEngine(engine.uniqueId, LinkJson.engineIdentityJson(engine));
        }
        if (!saved) {
            ca.pyrovision.tv.Diagnostics.note(context, "the pairing with " + host.name
                    + " couldn't be written to the disk; it lasts until the app stops");
        }
        resetRejection();
        lastStatus = null;
        lastSources = Sources.empty();
        appReport.reset();
        rebuildClient();
        setState(State.CONNECTING);
        if (!listeners.isEmpty()) connect();
    }

    private long rejectedSince = -1;
    private long rejectedSinceWall;
    private final OtherHostWatch otherHost = new OtherHostWatch();
    private boolean checkingRejection;
    private String lastKeepLog;
    private long lastKeepLogAt = -1;
    private long pairAgainLoggedAt = -1;
    private int keepsSinceLog;
    private boolean backfillingHostId;

    private void resetRejection() {
        rejectedSince = -1;
        otherHost.reset(android.os.SystemClock.elapsedRealtime());
        hostMove.reset();
        pairAgainMoved = false;
        lastKeepLog = null;
        lastKeepLogAt = -1;
        pairAgainLoggedAt = -1;
        keepsSinceLog = 0;
    }

    public boolean pairAgainPending() {
        return otherHost.pending();
    }

    public void pairAgainShown() {
        otherHost.shown();
    }

    private void onUnauthorized(LinkClient c, String path) {
        if (c != client || checkingRejection) return;
        // A moved TV whose new token lapsed unused: the old one still works (design §6).
        if (move.recover(c, () -> checkRejection(c, path), () -> waitForHost(c))) return;
        checkRejection(c, path);
    }

    private void checkRejection(LinkClient c, String path) {
        if (c != client || checkingRejection) return;
        checkingRejection = true;
        worker.execute(() -> {
            String id = null;
            int retryAfter = -1;
            String helloFailure = null;
            try {
                id = c.hello().id;
            } catch (LinkException e) {
                retryAfter = e.retryAfterSec;
                helloFailure = "HTTP " + e.httpStatus + (e.code != null ? " " + e.code : "");
            } catch (Exception e) {
                helloFailure = e.getClass().getSimpleName() + ": " + e.getMessage();
            }
            final String helloId = id;
            final int retryAfterSec = retryAfter;
            final String noAnswer = helloFailure;
            main.post(() -> {
                checkingRejection = false;
                if (c != client) return;
                judgeRejection(c, path, helloId, retryAfterSec, noAnswer);
            });
        });
    }

    /** The Host couldn't answer the upgrade with the old token: keep both tokens and look again later. */
    private void waitForHost(LinkClient c) {
        if (c != client) return;
        closeEvents();
        setState(State.OFFLINE, true);
        main.postDelayed(() -> {
            if (c != client) return;
            refresh();
            if (events == null && !listeners.isEmpty()) connect();
        }, LinkRejection.CONFIRM_MS);
    }

    /** Design §7: the Host already holds this TV on the encrypted link, so move now; never forget. */
    private void onTlsRequired(LinkClient c) {
        if (c != client) return;
        LimeLog.info("Pyrovision: the Host wants the encrypted link (403 tls_required)");
        move.migrate(true);
    }

    private void judgeRejection(LinkClient c, String path, String helloId, int retryAfterSec, String noAnswer) {
        long now = android.os.SystemClock.elapsedRealtime();
        long wall = System.currentTimeMillis();
        String paired = store.hostId();
        boolean noStoredId = paired == null || paired.isEmpty();
        if (helloId != null && !noStoredId && !paired.equals(helloId)) {
            otherHost.sighting(helloId, now);
        }
        long sinceOther = otherHost.sinceOther(helloId, now);
        long searching = otherHost.searchedMs(now);
        LinkRejection.Verdict v = LinkRejection.judge(paired, helloId,
                rejectedSince < 0 ? -1 : now - rejectedSince, sinceOther, searching);
        String what = "HTTP 401 on " + path + " from " + store.hostAddress() + "; stored host id "
                + (noStoredId ? "(none)" : paired) + ", /v1/hello id "
                + (helloId != null ? helloId : "no answer (" + noAnswer + ")");
        switch (v) {
            case FORGET:
                logForget((noStoredId ? "empty-id rule" : "401 confirmed") + ": " + what
                        + "; first refusal " + iso(rejectedSinceWall) + ", confirmed " + iso(wall));
                unpairLocally();
                break;
            case CHECK_AGAIN:
                if (rejectedSince < 0) {
                    rejectedSince = now;
                    rejectedSinceWall = wall;
                }
                ca.pyrovision.tv.Diagnostics.note(context, "link: " + what + ": CHECK_AGAIN in "
                        + LinkRejection.CONFIRM_MS / 1000 + " s (first refusal " + iso(rejectedSinceWall) + ")");
                closeEvents();
                setState(State.OFFLINE, true);
                main.postDelayed(() -> {
                    if (c != client) return;
                    refresh();
                    if (events == null && !listeners.isEmpty()) connect();
                }, LinkRejection.CONFIRM_MS);
                break;
            default: {
                rejectedSince = -1;
                long next = LinkRejection.nextCheckMs(retryAfterSec);
                logKeep(what, v, sinceOther, searching, next, now);
                closeEvents();
                setState(State.OFFLINE, true);
                if (!listeners.isEmpty()) startRediscovery();
                main.postDelayed(() -> {
                    if (c == client && events == null && !listeners.isEmpty()) connect();
                }, next);
                if (otherHost.offer(v)) {
                    if (pairAgainLoggedAt < 0 || now - pairAgainLoggedAt >= 10 * 60_000L) {
                        pairAgainLoggedAt = now;
                        ca.pyrovision.tv.Diagnostics.note(context, "link: suggesting Pair again: " + what
                                + "; another Host for " + sinceOther / 1000 + " s, searched for "
                                + searching / 1000 + " s in all");
                    }
                    pairAgainMoved = false;
                    boolean shown = false;
                    for (Listener l : listeners) shown |= l.onPairAgain();
                    if (shown) {
                        otherHost.shown();
                    } else {
                        otherHost.queue();
                    }
                }
                break;
            }
        }
    }

    private void logKeep(String what, LinkRejection.Verdict v, long sinceOther, long searching, long next, long now) {
        String key = v + " " + (otherHost.id() != null ? otherHost.id() : "-") + " " + what.substring(what.indexOf("/v1/hello"));
        keepsSinceLog++;
        if (key.equals(lastKeepLog) && lastKeepLogAt >= 0 && now - lastKeepLogAt < 10 * 60_000L) {
            return;
        }
        ca.pyrovision.tv.Diagnostics.note(context, "link: " + what + ": " + v
                + (sinceOther >= 0 ? " (another Host for " + sinceOther / 1000 + " s)" : "")
                + ", searched for " + searching / 1000 + " s in all"
                + "; looking again in " + next / 1000 + " s"
                + (keepsSinceLog > 1 ? "; " + keepsSinceLog + " checks since the last line" : ""));
        lastKeepLog = key;
        lastKeepLogAt = now;
        keepsSinceLog = 0;
    }

    private static String iso(long wallMs) {
        if (wallMs <= 0) return "-";
        java.text.SimpleDateFormat f = new java.text.SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss'Z'", java.util.Locale.ROOT);
        f.setTimeZone(java.util.TimeZone.getTimeZone("UTC"));
        return f.format(new java.util.Date(wallMs));
    }

    private void backfillHostId() {
        String id = store.hostId();
        final LinkClient c = client;
        if (c == null || backfillingHostId || id != null && !id.isEmpty()) return;
        backfillingHostId = true;
        worker.execute(() -> {
            String helloId = null;
            try {
                helloId = c.hello().id;
            } catch (Exception e) {
                LimeLog.info("Pyrovision: hello for the host id: " + e.getMessage());
            }
            final String got = helloId;
            main.post(() -> {
                backfillingHostId = false;
                String now = store.hostId();
                if (c != client || got == null || got.isEmpty() || now != null && !now.isEmpty()) return;
                store.setHostId(got);
                ca.pyrovision.tv.Diagnostics.note(context, "link: stored the Host's id " + got + " from /v1/hello");
            });
        });
    }

    private void logForget(String why) {
        ca.pyrovision.tv.Diagnostics.note(context, "link: forgetting Pyrovision Host " + store.hostName() + " ("
                + store.hostId() + ") at " + store.hostAddress() + ": " + why);
    }

    public void forgetByUser(String reason) {
        logForget(reason);
        unpairLocally();
    }

    public void unpairLocally() {
        LimeLog.warning("Pyrovision: forgetting Pyrovision Host " + store.hostId() + " at " + store.hostAddress());
        resetRejection();
        disconnect();
        store.forget();
        appReport.reset();
        launches.clear();
        client = null;
        lastStatus = null;
        lastSources = Sources.empty();
        sourcesKnown = false;
        setState(State.UNPAIRED);
        for (Listener l : listeners) l.onSources(lastSources);
    }

    private void startRediscovery() {
        if (rediscovery != null || client == null) return;
        final String wantedId = store.hostId();
        if (wantedId == null || wantedId.isEmpty()) return;
        otherHost.searchStarted(android.os.SystemClock.elapsedRealtime());
        LimeLog.info("Pyrovision: looking for host " + wantedId + " at a new address");
        rediscovery = new LinkDiscovery(context, http, found -> {
            if (!wantedId.equals(found.id)) return;
            String oldUrl = store.baseUrl();
            if (LinkClient.baseUrlFor(found.address, found.port, store.isPinned()).equals(oldUrl)) {
                otherHost.pairedHostFound(android.os.SystemClock.elapsedRealtime());
                stopRediscovery();
                return;
            }
            checkMove(found, 0);
        });
        rediscovery.start(Collections.emptyList());
    }

    private final ExecutorService proofs = Executors.newSingleThreadExecutor(r -> new Thread(r, "pyro-link-proof"));
    private final HostMove hostMove = new HostMove();
    private final java.util.Set<String> moveLogged = new java.util.HashSet<>();
    private boolean pairAgainMoved;

    private void checkMove(LinkDiscovery.Found found, int tries) {
        final LinkClient c = client;
        final LinkDiscovery search = rediscovery;
        if (c == null || search == null) return;
        final String uuid = store.moonlightUuid();
        final String oldAddress = store.hostAddress();
        final int oldPort = store.hostPort();
        final java.util.Set<String> pins = store.isPinned() ? store.hostSpki() : null;
        try {
            proofs.execute(() -> {
                HostMove.Proof p = pins != null
                        ? HostMove.provePinned(found.address, found.port, oldAddress, oldPort,
                                LinkTls.addressProbe(LinkTls.pinnedOrRefusing(http, pins, clientKey)))
                        : HostMove.prove(found.address, oldAddress, readPin(uuid, oldAddress),
                        (address, port, cert) -> PinnedEngine.check(address, port, cert, clientKeys(), PinnedEngine.TIMEOUT_MS));
                main.post(() -> onMoveProof(c, search, found, p, tries));
            });
        } catch (java.util.concurrent.RejectedExecutionException ignored) {
        }
    }

    private void onMoveProof(LinkClient c, LinkDiscovery search, LinkDiscovery.Found found, HostMove.Proof p, int tries) {
        if (c != client || search != rediscovery) return;
        long now = android.os.SystemClock.elapsedRealtime();
        String where = found.address + ":" + found.port;
        if (hostMove.onProof(p, now)) {
            otherHost.pairedHostFound(now);
            ca.pyrovision.tv.Diagnostics.note(context, "link: Pyrovision Host " + found.id + " moved to " + where
                    + (store.isPinned() ? "; it showed the pinned link key there"
                    : "; its streaming engine answered there as paired"));
            store.updateAddress(found.address, found.port);
            store.updateHostName(found.name);
            disconnect();
            rebuildClient();
            if (!listeners.isEmpty()) connect();
            return;
        }
        if (moveLogged.add(where + " " + p)) {
            ca.pyrovision.tv.Diagnostics.note(context, "link: " + where + " answers with the Host's id " + found.id
                    + " but " + (p == HostMove.Proof.NO_PIN ? "this TV has no paired stream entry to check it with"
                    : p == HostMove.Proof.OTHER_CERTIFICATE ? "its streaming engine isn't the paired one"
                    : p == HostMove.Proof.NOT_PINNED_KEY ? "it doesn't answer over TLS with the pinned link key"
                    : p == HostMove.Proof.STILL_AT_OLD_ADDRESS ? "the paired streaming engine still answers at the"
                            + " old address " + store.hostAddress() + ", so the PC hasn't moved"
                    : "its streaming engine doesn't answer (yet)") + "; not moving there");
        }
        if (hostMove.suggestPairAgain(now) && otherHost.offer(LinkRejection.Verdict.PAIR_AGAIN)) {
            pairAgainMoved = true;
            boolean shown = false;
            for (Listener l : listeners) shown |= l.onPairAgain();
            if (shown) {
                otherHost.shown();
            } else {
                otherHost.queue();
            }
        }
        main.postDelayed(() -> {
            if (c == client && search == rediscovery) checkMove(found, tries + 1);
        }, HostMove.retryMs(p, tries + 1));
    }

    public boolean pairAgainMoved() {
        return pairAgainMoved;
    }

    private HostMove.Pin readPin(String uuid, String linkAddress) {
        ca.pyrovision.tv.core.nvstream.http.ComputerDetails d = pairedEngine(uuid, linkAddress);
        return d != null ? new HostMove.Pin(d.serverCert, d.httpsPort) : null;
    }

    /** The stream entry paired with this PC's engine: by the linked uuid, else by the link's address. */
    private ca.pyrovision.tv.core.nvstream.http.ComputerDetails pairedEngine(String uuid, String linkAddress) {
        try {
            ca.pyrovision.tv.core.computers.ComputerDatabaseManager db =
                    new ca.pyrovision.tv.core.computers.ComputerDatabaseManager(context);
            try {
                ca.pyrovision.tv.core.nvstream.http.ComputerDetails byAddress = null;
                for (ca.pyrovision.tv.core.nvstream.http.ComputerDetails d : db.getAllComputers()) {
                    if (d.serverCert == null) continue;
                    if (uuid != null && uuid.equals(d.uuid)) return d;
                    if (byAddress == null && linkAddress != null
                            && ca.pyrovision.tv.PyroStream.addressesOf(d).contains(linkAddress)) {
                        byAddress = d;
                    }
                }
                return byAddress;
            } finally {
                db.close();
            }
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: couldn't read the PC entries: " + e);
            return null;
        }
    }

    private final ExecutorService migrator = Executors.newSingleThreadExecutor(r -> new Thread(r, "pyro-link-migrate"));
    private final LinkMove move;

    /** Design §6: a TV paired over plain http moves to the pinned link without pairing again. */
    private void migrate() {
        move.migrate(false);
    }

    private LinkMove.Host moveHost() {
        return new LinkMove.Host() {
            @Override
            public LinkClient client() {
                return client;
            }

            @Override
            public LinkMigration newMigration() {
                return new LinkMigration(http, store.deviceId(),
                        LinkClient.baseUrlFor(store.hostAddress(), store.hostPort(), true));
            }

            @Override
            public LinkMigration.EngineChannel engineChannel() {
                final String uuid = store.moonlightUuid();
                final String address = store.hostAddress();
                return () -> engineLinkIdentity(uuid, address);
            }

            @Override
            public void moved() {
                ca.pyrovision.tv.Diagnostics.note(context, "link: on the encrypted link with " + store.hostName());
                disconnect();
                rebuildClient();
                if (!listeners.isEmpty()) connect();
            }

            @Override
            public void unauthorized(LinkClient c) {
                onUnauthorized(c, "/v1/status after the move");
            }
        };
    }

    /** Only from the paired stream entry: its pinned HTTPS is what vouches for the keys. */
    private java.util.List<String> engineLinkIdentity(String uuid, String address) throws java.io.IOException {
        ca.pyrovision.tv.core.nvstream.http.ComputerDetails d = pairedEngine(uuid, address);
        if (d == null || address == null) return Collections.emptyList();
        // A stored entry has no active address; the engine runs at the link's address, as for readPin.
        HostMove.Pin pin = new HostMove.Pin(d.serverCert, d.httpsPort);
        return new ca.pyrovision.tv.core.nvstream.http.NvHTTP(
                new ca.pyrovision.tv.core.nvstream.http.ComputerDetails.AddressTuple(address,
                        ca.pyrovision.tv.core.nvstream.http.NvHTTP.DEFAULT_HTTP_PORT), pin.httpsPort,
                null, d.serverCert, ca.pyrovision.tv.core.binding.PlatformBinding.getCryptoProvider(context))
                .getLinkIdentity();
    }

    private javax.net.ssl.KeyManager[] clientKeys() {
        try {
            ca.pyrovision.tv.core.nvstream.http.LimelightCryptoProvider cp =
                    ca.pyrovision.tv.core.binding.PlatformBinding.getCryptoProvider(context);
            return PinnedEngine.clientKey(cp.getClientCertificate(), cp.getClientPrivateKey());
        } catch (RuntimeException e) {
            return null;
        }
    }

    private void stopRediscovery() {
        if (rediscovery != null) {
            rediscovery.stop();
            rediscovery = null;
            moveLogged.clear();
            otherHost.searchStopped(android.os.SystemClock.elapsedRealtime());
        }
    }
}

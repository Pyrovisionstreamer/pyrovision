package ca.pyrovision.tv.link;

import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.Supplier;

import ca.pyrovision.tv.core.LimeLog;

public final class ClientAppReport {
    private final int versionCode;
    private final String versionName;
    private final Supplier<String> kind;
    private final Executor executor;

    private final Object lock = new Object();
    private LinkClient inFlight;
    private Send next;
    private int generation;
    private boolean unsupported;

    private static final class Send {
        final LinkClient client;
        final Runnable onSent;
        final Runnable onUnauthorized;
        final int generation;

        Send(LinkClient client, Runnable onSent, Runnable onUnauthorized, int generation) {
            this.client = client;
            this.onSent = onSent;
            this.onUnauthorized = onUnauthorized;
            this.generation = generation;
        }
    }

    public ClientAppReport(int versionCode, String versionName, Supplier<String> kind, Executor executor) {
        this.versionCode = versionCode;
        this.versionName = versionName;
        this.kind = kind;
        this.executor = executor;
    }

    public boolean onLinkUp(LinkClient c, Runnable onSent, Runnable onUnauthorized) {
        if (c == null) return false;
        Send s;
        synchronized (lock) {
            if (unsupported) return false;
            s = new Send(c, onSent, onUnauthorized, generation);
            if (inFlight != null) {
                if (inFlight == c) return false;
                next = s;
                return true;
            }
            inFlight = c;
        }
        return dispatch(s);
    }

    private boolean dispatch(Send s) {
        try {
            executor.execute(() -> send(s));
            return true;
        } catch (RejectedExecutionException e) {
            synchronized (lock) {
                inFlight = null;
                next = null;
            }
            return false;
        }
    }

    private void send(Send s) {
        try {
            synchronized (lock) {
                if (s.generation != generation) return;
            }
            s.client.clientApp(versionCode, versionName, kind.get());
            if (s.onSent != null) s.onSent.run();
        } catch (LinkException e) {
            if (e.isNotFound()) {
                synchronized (lock) {
                    if (s.generation == generation) {
                        LimeLog.info("Pyrovision: host has no /v1/client/app (v1.11 host)");
                        unsupported = true;
                    }
                }
            } else if (e.isUnauthorized()) {
                if (s.onUnauthorized != null) s.onUnauthorized.run();
            } else {
                LimeLog.info("Pyrovision: /v1/client/app: " + e.getMessage());
            }
        } catch (Exception e) {
        } finally {
            Send queued;
            synchronized (lock) {
                inFlight = null;
                queued = unsupported ? null : next;
                next = null;
                if (queued != null) inFlight = queued.client;
            }
            if (queued != null) dispatch(queued);
        }
    }

    public void reset() {
        synchronized (lock) {
            generation++;
            unsupported = false;
            next = null;
        }
    }

    public boolean unsupported() {
        synchronized (lock) {
            return unsupported;
        }
    }
}

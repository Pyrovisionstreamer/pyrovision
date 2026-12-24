package ca.pyrovision.tv.link;

import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;

import javax.net.ssl.SSLException;

import ca.pyrovision.tv.link.LinkModels.Event;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.WebSocket;
import okhttp3.WebSocketListener;

public class LinkEventStream {
    public interface Listener {
        void onConnected();
        void onEvent(Event event);
        default void onDisconnected(boolean willRetry) {}

        /** answered: the PC was reached, but it refused the link. */
        default void onDisconnected(boolean willRetry, boolean answered) {
            onDisconnected(willRetry);
        }

        /** otherKey: the PC's key isn't the pinned one. */
        default void onDisconnected(boolean willRetry, boolean answered, boolean otherKey) {
            onDisconnected(willRetry, answered);
        }

        void onUnpaired();

        default void onRejected() {
            onUnpaired();
        }

        default void onUnpairedEvent() {
            onRejected();
        }

        default void onOversizedMessage(int times) {}
    }

    static final long[] BACKOFF_MS = {1000, 2000, 4000, 8000, 15000};

    private final OkHttpClient http;
    private final Request request;
    private final Listener listener;
    private final ScheduledExecutorService scheduler;

    private final Object lock = new Object();
    private WebSocket socket;
    private ScheduledFuture<?> pendingReconnect;
    private int attempt;
    private int oversizedDrops;
    private boolean closed;
    private long generation;

    LinkEventStream(OkHttpClient http, Request request, Listener listener, ScheduledExecutorService scheduler) {
        this.http = http;
        this.request = request;
        this.listener = listener;
        this.scheduler = scheduler;
    }

    void start() {
        connect();
    }

    public boolean isClosed() {
        synchronized (lock) {
            return closed;
        }
    }

    public int attempt() {
        synchronized (lock) {
            return attempt;
        }
    }

    public void close() {
        synchronized (lock) {
            if (closed) return;
            closed = true;
            if (pendingReconnect != null) pendingReconnect.cancel(false);
            if (socket != null) socket.close(1000, "bye");
            socket = null;
        }
    }

    static long backoffFor(int attempt) {
        return BACKOFF_MS[Math.min(attempt, BACKOFF_MS.length - 1)];
    }

    private void connect() {
        final long gen;
        synchronized (lock) {
            if (closed) return;
            gen = ++generation;
            final java.util.concurrent.atomic.AtomicBoolean tooLong = new java.util.concurrent.atomic.AtomicBoolean();
            final java.util.concurrent.atomic.AtomicBoolean opened = new java.util.concurrent.atomic.AtomicBoolean();
            socket = http.newWebSocket(request, new WebSocketListener() {
                @Override
                public void onOpen(WebSocket webSocket, Response response) {
                    synchronized (lock) {
                        if (gen != generation || closed) return;
                        opened.set(true);
                        if (oversizedDrops == 0) attempt = 0;
                    }
                    listener.onConnected();
                }

                @Override
                public void onMessage(WebSocket webSocket, String text) {
                    synchronized (lock) {
                        if (gen != generation || closed) return;
                    }
                    if (utf8Over(text, EventSocketCap.MAX_MESSAGE_BYTES)) {
                        tooLong.set(true);
                        webSocket.cancel();
                        return;
                    }
                    Event e;
                    try {
                        e = LinkJson.event(text);
                    } catch (OutOfMemoryError oom) {
                        webSocket.cancel();
                        return;
                    }
                    if (e == null) return;
                    synchronized (lock) {
                        if (oversizedDrops > 0) {
                            oversizedDrops = 0;
                            attempt = 0;
                        }
                    }
                    if (Event.TYPE_UNPAIRED.equals(e.type)) {
                        stop(Stop.UNPAIRED_EVENT);
                        return;
                    }
                    listener.onEvent(e);
                }

                @Override
                public void onClosing(WebSocket webSocket, int code, String reason) {
                    webSocket.close(1000, null);
                }

                @Override
                public void onClosed(WebSocket webSocket, int code, String reason) {
                    dropped(gen, false, opened.get(), false, false);
                }

                @Override
                public void onFailure(WebSocket webSocket, Throwable t, Response response) {
                    if (response != null && response.code() == 401) {
                        stop(Stop.REJECTED);
                        return;
                    }
                    boolean answered = !opened.get() && (response != null || t instanceof SSLException);
                    dropped(gen, tooLong.get() || t instanceof EventSocketCap.OversizedMessage, opened.get(), answered,
                            LinkTls.isOtherKey(t));
                }
            });
        }
    }

    private enum Stop { REJECTED, UNPAIRED_EVENT }

    private void stop(Stop why) {
        synchronized (lock) {
            if (closed) return;
            closed = true;
            if (pendingReconnect != null) pendingReconnect.cancel(false);
            if (socket != null) socket.cancel();
            socket = null;
        }
        if (why == Stop.REJECTED) {
            listener.onRejected();
        } else {
            listener.onUnpairedEvent();
        }
    }

    static boolean utf8Over(String text, long max) {
        int n = text.length();
        if (n > max) return true;
        if ((long) n * 3 <= max) return false;
        long bytes = 0;
        for (int i = 0; i < n; i++) {
            char c = text.charAt(i);
            if (c < 0x80) {
                bytes += 1;
            } else if (c < 0x800) {
                bytes += 2;
            } else if (Character.isHighSurrogate(c) && i + 1 < n && Character.isLowSurrogate(text.charAt(i + 1))) {
                bytes += 4;
                i++;
            } else {
                bytes += 3;
            }
            if (bytes > max) return true;
        }
        return false;
    }

    private void dropped(long gen, boolean oversized, boolean opened, boolean answered,
                         boolean otherKey) {
        long delay;
        int times;
        synchronized (lock) {
            if (gen != generation || closed) return;
            socket = null;
            if (!oversized && opened && oversizedDrops > 0) attempt = 0;
            oversizedDrops = oversized ? oversizedDrops + 1 : 0;
            times = oversizedDrops;
            delay = backoffFor(attempt);
            attempt++;
            pendingReconnect = scheduler.schedule(this::connect, delay, TimeUnit.MILLISECONDS);
        }
        if (times > 0) listener.onOversizedMessage(times);
        listener.onDisconnected(true, answered, otherKey);
    }
}

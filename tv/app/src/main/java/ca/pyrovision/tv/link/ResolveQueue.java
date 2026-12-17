package ca.pyrovision.tv.link;

import java.util.ArrayDeque;

final class ResolveQueue<T> {
    static final long TIMEOUT_MS = 5000;
    static final long BUSY_RETRY_MS = 1000;
    static final int MAX_TRIES = 8;

    interface Resolver<T> {
        void resolve(T item, Attempt<T> attempt);

        void cancel(Attempt<T> attempt);
    }

    interface Timer {
        void schedule(Runnable r, long delayMs);
    }

    static final class Attempt<T> {
        final T item;
        final int tries;
        private final ResolveQueue<T> queue;
        private boolean over;
        volatile Object handle;

        Attempt(ResolveQueue<T> queue, T item, int tries) {
            this.queue = queue;
            this.item = item;
            this.tries = tries;
        }

        void done() {
            queue.end(this, false);
        }

        void busy() {
            queue.end(this, true);
        }
    }

    private final Resolver<T> resolver;
    private final Timer timer;
    private final ArrayDeque<Attempt<T>> waiting = new ArrayDeque<>();
    private Attempt<T> current;
    private boolean waitingForRetry;
    private boolean stopped;

    ResolveQueue(Resolver<T> resolver, Timer timer) {
        this.resolver = resolver;
        this.timer = timer;
    }

    void add(T item) {
        synchronized (this) {
            if (stopped) return;
            waiting.add(new Attempt<>(this, item, 1));
        }
        next();
    }

    void stop() {
        Attempt<T> running;
        synchronized (this) {
            stopped = true;
            waiting.clear();
            running = current;
            current = null;
            if (running != null) {
                if (running.over) running = null;
                else running.over = true;
            }
        }
        if (running != null) resolver.cancel(running);
    }

    synchronized boolean busyNow() {
        return current != null;
    }

    private void next() {
        final Attempt<T> a;
        synchronized (this) {
            if (stopped || current != null || waitingForRetry || waiting.isEmpty()) return;
            a = waiting.poll();
            current = a;
        }
        timer.schedule(() -> timeOut(a), TIMEOUT_MS);
        resolver.resolve(a.item, a);
    }

    private void timeOut(Attempt<T> a) {
        synchronized (this) {
            if (a.over) return;
            a.over = true;
            if (current == a) current = null;
        }
        resolver.cancel(a);
        next();
    }

    private void end(Attempt<T> a, boolean busy) {
        boolean again;
        synchronized (this) {
            if (a.over) return;
            a.over = true;
            if (current == a) current = null;
            again = busy && !stopped && a.tries < MAX_TRIES;
            if (again) {
                waiting.addFirst(new Attempt<>(this, a.item, a.tries + 1));
                waitingForRetry = true;
            }
        }
        if (again) {
            timer.schedule(() -> {
                synchronized (this) {
                    waitingForRetry = false;
                }
                next();
            }, BUSY_RETRY_MS);
            return;
        }
        next();
    }
}

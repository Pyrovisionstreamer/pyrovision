package ca.pyrovision.tv.stream;

import java.util.concurrent.Semaphore;

public final class ConnectionPermit {
    private final Semaphore allowed;
    private boolean held;
    private boolean stopped;

    public ConnectionPermit(Semaphore allowed) {
        this.allowed = allowed;
    }

    public void acquire() throws InterruptedException {
        allowed.acquire();
        synchronized (this) {
            held = true;
        }
    }

    public synchronized boolean mayStart() {
        if (!stopped) return true;
        giveBack();
        return false;
    }

    public boolean stop(Runnable interrupt, Object bridgeLock, Runnable stopSession) {
        synchronized (this) {
            stopped = true;
            if (!held) return false;
            interrupt.run();
        }
        boolean stoppedSession = false;
        synchronized (bridgeLock) {
            if (held()) {
                stopSession.run();
                stoppedSession = true;
            }
        }
        giveBack();
        return stoppedSession;
    }

    public synchronized boolean held() {
        return held;
    }

    public synchronized void giveBack() {
        if (!held) return;
        held = false;
        allowed.release();
    }
}

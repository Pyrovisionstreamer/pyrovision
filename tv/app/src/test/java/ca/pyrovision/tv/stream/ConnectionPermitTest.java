package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Semaphore;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

public class ConnectionPermitTest {
    private final Semaphore allowed = new Semaphore(1);
    private final Object bridge = new Object();
    private final AtomicInteger interrupts = new AtomicInteger();
    private final AtomicInteger sessionStops = new AtomicInteger();

    private boolean stop(ConnectionPermit p) {
        return p.stop(interrupts::incrementAndGet, bridge, sessionStops::incrementAndGet);
    }

    private boolean bridgeSection(ConnectionPermit p, boolean ok) {
        synchronized (bridge) {
            if (!p.mayStart()) return false;
            if (!ok) p.giveBack();
            return ok;
        }
    }

    @Test
    public void aStartedConnectionHoldsThePermitUntilItsStop() throws Exception {
        ConnectionPermit p = new ConnectionPermit(allowed);
        p.acquire();
        assertTrue(bridgeSection(p, true));
        assertEquals(0, allowed.availablePermits());
        assertTrue(stop(p));
        assertEquals(1, interrupts.get());
        assertEquals(1, sessionStops.get());
        assertEquals(1, allowed.availablePermits());
    }

    @Test
    public void aSecondStopGivesNothingBackAndTouchesNothing() throws Exception {
        ConnectionPermit p = new ConnectionPermit(allowed);
        p.acquire();
        assertTrue(bridgeSection(p, true));
        stop(p);
        assertFalse(stop(p));
        assertEquals(1, interrupts.get());
        assertEquals(1, sessionStops.get());
        assertEquals(1, allowed.availablePermits());
    }

    @Test
    public void aStopAfterAFailedStartGivesNothingBack() throws Exception {
        ConnectionPermit p = new ConnectionPermit(allowed);
        p.acquire();
        assertFalse(bridgeSection(p, false));
        assertEquals(1, allowed.availablePermits());
        assertFalse(stop(p));
        assertEquals(0, interrupts.get());
        assertEquals(0, sessionStops.get());
        assertEquals(1, allowed.availablePermits());
    }

    @Test
    public void aStopBeforeTheStartTookThePermitKeepsItFromConnecting() throws Exception {
        ConnectionPermit p = new ConnectionPermit(allowed);
        assertFalse(stop(p));
        assertEquals(0, interrupts.get());
        assertEquals(0, sessionStops.get());
        assertEquals(1, allowed.availablePermits());
        p.acquire();
        assertFalse(bridgeSection(p, true));
        assertFalse(p.held());
        assertEquals(1, allowed.availablePermits());
    }

    @Test
    public void aStopBetweenTheStartsAcquireAndItsBridgeSection() throws Exception {
        ConnectionPermit p = new ConnectionPermit(allowed);
        p.acquire();
        assertTrue(stop(p));
        assertEquals(1, allowed.availablePermits());
        assertFalse(bridgeSection(p, true));
        assertEquals(1, allowed.availablePermits());
    }

    @Test
    public void aStopWaitsForAStartInProgressThenStopsWhatItStarted() throws Exception {
        ConnectionPermit p = new ConnectionPermit(allowed);
        p.acquire();
        CountDownLatch inStart = new CountDownLatch(1);
        CountDownLatch finish = new CountDownLatch(1);
        Thread start = new Thread(() -> {
            synchronized (bridge) {
                if (!p.mayStart()) return;
                inStart.countDown();
                await(finish);
            }
        });
        start.start();
        assertTrue(inStart.await(5, TimeUnit.SECONDS));
        Thread stopper = new Thread(() -> stop(p));
        stopper.start();
        waitFor(() -> interrupts.get() == 1);
        assertEquals(0, sessionStops.get());
        assertEquals(0, allowed.availablePermits());
        finish.countDown();
        stopper.join(5000);
        start.join(5000);
        assertEquals(1, sessionStops.get());
        assertEquals(1, allowed.availablePermits());
    }

    @Test
    public void aStartThatFailsUnderAWaitingStopGivesThePermitBackOnce() throws Exception {
        ConnectionPermit p = new ConnectionPermit(allowed);
        p.acquire();
        CountDownLatch inStart = new CountDownLatch(1);
        CountDownLatch fail = new CountDownLatch(1);
        Thread start = new Thread(() -> {
            synchronized (bridge) {
                if (!p.mayStart()) return;
                inStart.countDown();
                await(fail);
                p.giveBack();
            }
        });
        start.start();
        assertTrue(inStart.await(5, TimeUnit.SECONDS));
        Thread stopper = new Thread(() -> stop(p));
        stopper.start();
        waitFor(() -> interrupts.get() == 1);
        fail.countDown();
        stopper.join(5000);
        start.join(5000);
        assertEquals(0, sessionStops.get());
        assertEquals(1, allowed.availablePermits());
    }

    @Test
    public void theNextStreamStartsOnlyAfterThisOnesStop() throws Exception {
        ConnectionPermit first = new ConnectionPermit(allowed);
        first.acquire();
        assertTrue(bridgeSection(first, true));

        ConnectionPermit second = new ConnectionPermit(allowed);
        CountDownLatch connected = new CountDownLatch(1);
        Thread t = new Thread(() -> {
            try {
                second.acquire();
                if (bridgeSection(second, true)) connected.countDown();
            } catch (InterruptedException ignored) {
            }
        });
        t.start();
        assertFalse(connected.await(100, TimeUnit.MILLISECONDS));
        assertTrue(stop(first));
        assertTrue(connected.await(5, TimeUnit.SECONDS));
        t.join(5000);
        assertEquals(0, allowed.availablePermits());
        assertTrue(stop(second));
        assertEquals(1, allowed.availablePermits());
    }

    @Test
    public void anEarlyStopOfAWaitingStartLeavesTheRunningSessionAlone() throws Exception {
        ConnectionPermit running = new ConnectionPermit(allowed);
        running.acquire();
        assertTrue(bridgeSection(running, true));

        ConnectionPermit waiting = new ConnectionPermit(allowed);
        CountDownLatch done = new CountDownLatch(1);
        AtomicInteger connected = new AtomicInteger();
        Thread t = new Thread(() -> {
            try {
                waiting.acquire();
                if (bridgeSection(waiting, true)) connected.incrementAndGet();
            } catch (InterruptedException ignored) {
            }
            done.countDown();
        });
        t.start();
        assertFalse(stop(waiting));
        assertEquals(0, interrupts.get());
        assertEquals(0, sessionStops.get());
        assertEquals(0, allowed.availablePermits());
        assertTrue(stop(running));
        assertTrue(done.await(5, TimeUnit.SECONDS));
        assertEquals(0, connected.get());
        assertEquals(1, sessionStops.get());
        assertEquals(1, allowed.availablePermits());
    }

    private static void await(CountDownLatch l) {
        try {
            l.await(5, TimeUnit.SECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }

    private static void waitFor(java.util.function.BooleanSupplier c) throws InterruptedException {
        long end = System.nanoTime() + TimeUnit.SECONDS.toNanos(5);
        while (!c.getAsBoolean()) {
            if (System.nanoTime() > end) throw new AssertionError("timed out");
            Thread.sleep(1);
        }
    }
}

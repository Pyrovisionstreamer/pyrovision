package ca.pyrovision.tv.stream;

import org.junit.Test;

import java.util.concurrent.atomic.AtomicInteger;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class DecoderRecoveryTest {
    private static final int INPUT = 0x1, RENDER = 0x2, CHOREOGRAPHER = 0x4;
    private static final int ALL = INPUT | RENDER | CHOREOGRAPHER;

    @Test
    public void aWaitingThreadWaitsOnlyForTheRecoveryItQuiescedFor() {
        assertTrue(DecoderRecovery.keepWaiting(true, RENDER | CHOREOGRAPHER, RENDER));
        assertFalse(DecoderRecovery.keepWaiting(true, 0, RENDER));
        assertFalse(DecoderRecovery.keepWaiting(true, INPUT, RENDER));
        assertFalse(DecoderRecovery.keepWaiting(false, RENDER | CHOREOGRAPHER, RENDER));
    }

    private static final class Recovery {
        final Object monitor = new Object();
        final AtomicInteger due = new AtomicInteger();
        final boolean newRule;
        int flags;
        int recoveries;

        Recovery(boolean newRule) {
            this.newRule = newRule;
            flags = CHOREOGRAPHER;
        }

        void quiesce(int flag) throws InterruptedException {
            if (due.get() == 0) return;
            synchronized (monitor) {
                flags |= flag;
                if (flags == ALL) {
                    recoveries++;
                    due.set(0);
                    flags = CHOREOGRAPHER;
                    monitor.notifyAll();
                    return;
                }
                while (newRule ? DecoderRecovery.keepWaiting(due.get() != 0, flags, flag) : due.get() != 0) {
                    monitor.wait(1000);
                }
            }
        }
    }

    private static boolean renderThreadHangs(boolean newRule) throws Exception {
        Recovery r = new Recovery(newRule);
        r.due.set(1);
        Thread render = new Thread(() -> {
            try {
                r.quiesce(RENDER);
            } catch (InterruptedException ignored) {
            }
        });
        render.setDaemon(true);
        render.start();
        long deadline = System.nanoTime() + 10_000_000_000L;
        while (render.getState() != Thread.State.TIMED_WAITING && System.nanoTime() < deadline) Thread.sleep(1);
        assertEquals(Thread.State.TIMED_WAITING, render.getState());
        synchronized (r.monitor) {
            r.quiesce(INPUT);
            assertEquals(1, r.recoveries);
            r.due.set(1);
        }
        render.join(3000);
        boolean hung = render.isAlive();
        render.interrupt();
        return hung;
    }

    @Test
    public void upstreamsWaitHangsAfterARecoveryThatFailsAgain() throws Exception {
        assertTrue(renderThreadHangs(false));
    }

    @Test
    public void theWaitLeavesOnceItsRecoveryIsDone() throws Exception {
        assertFalse(renderThreadHangs(true));
    }

    @Test
    public void attemptsRefillOnlyAfterAMinuteOfGoodDecoding() {
        assertTrue(DecoderRecovery.refill(600, 60_000));
        assertTrue(DecoderRecovery.refill(100_000, 3_600_000));
        assertFalse(DecoderRecovery.refill(1200, 5_000));
        assertFalse(DecoderRecovery.refill(660, 11_000));
        assertFalse(DecoderRecovery.refill(10, 600_000));
    }

    @Test
    public void aDecoderThatKeepsRecoveringCountsAsACrashOnce() {
        for (int n = 1; n < DecoderRecovery.CRASH_AFTER; n++) assertFalse(DecoderRecovery.reportsCrash(n));
        assertTrue(DecoderRecovery.reportsCrash(DecoderRecovery.CRASH_AFTER));
        assertFalse(DecoderRecovery.reportsCrash(DecoderRecovery.CRASH_AFTER + 1));
    }

    @Test
    public void inputBufferGrowsToTwiceOrTheFrame() {
        assertEquals(2 * 1_048_576, DecoderRecovery.grownInputSize(1_500_000, 1_048_576, 0));
        assertEquals(3_000_000, DecoderRecovery.grownInputSize(3_000_000, 1_048_576, 0));
        assertEquals(0, DecoderRecovery.grownInputSize(1_048_576, 1_048_576, 0));
        assertEquals(0, DecoderRecovery.grownInputSize(1_500_000, 1_048_576, 2_097_152));
        assertEquals(4_194_304, DecoderRecovery.grownInputSize(2_500_000, 2_097_152, 2_097_152));
        assertEquals(0, DecoderRecovery.grownInputSize(Integer.MAX_VALUE + 1L, 1_048_576, 0));
        assertEquals(DecoderRecovery.MAX_INPUT_BYTES,
                DecoderRecovery.grownInputSize(DecoderRecovery.MAX_INPUT_BYTES - 1, 60 * 1024 * 1024, 0));
    }

    @Test
    public void theDecoderCodeIsNoHostCode() {
        assertTrue(DecoderRecovery.CLIENT_ERROR_DECODER < -104);
        assertEquals(-107, DecoderRecovery.CLIENT_ERROR_DECODER);
    }
}

package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;

public class ResolveQueueTest {
    private static final class ManualTimer implements ResolveQueue.Timer {
        final List<Runnable> due = new ArrayList<>();
        final List<Long> delays = new ArrayList<>();

        @Override
        public void schedule(Runnable r, long delayMs) {
            due.add(r);
            delays.add(delayMs);
        }

        void runAll() {
            List<Runnable> now = new ArrayList<>(due);
            due.clear();
            delays.clear();
            for (Runnable r : now) r.run();
        }
    }

    private static final class FakeResolver implements ResolveQueue.Resolver<String> {
        final List<String> started = new ArrayList<>();
        final List<String> cancelled = new ArrayList<>();
        final List<String> reported = new ArrayList<>();
        final List<ResolveQueue.Attempt<String>> pending = new ArrayList<>();
        boolean busyOnce;

        @Override
        public void resolve(String item, ResolveQueue.Attempt<String> attempt) {
            started.add(item);
            if (busyOnce) {
                busyOnce = false;
                attempt.busy();
                return;
            }
            if (item.equals("ubuntuvm")) {
                pending.add(attempt);
                return;
            }
            reported.add(item);
            attempt.done();
        }

        @Override
        public void cancel(ResolveQueue.Attempt<String> attempt) {
            cancelled.add(attempt.item);
        }
    }

    @Test
    public void aServiceThatNeverResolvesDoesNotHideTheNextPc() {
        ManualTimer timer = new ManualTimer();
        FakeResolver resolver = new FakeResolver();
        ResolveQueue<String> q = new ResolveQueue<>(resolver, timer);
        q.add("ubuntuvm");
        q.add("desktop");
        assertEquals(List.of("ubuntuvm"), resolver.started);
        assertTrue(resolver.reported.isEmpty());
        assertEquals(Long.valueOf(ResolveQueue.TIMEOUT_MS), timer.delays.get(0));
        timer.runAll();
        assertEquals(List.of("ubuntuvm"), resolver.cancelled);
        assertEquals(List.of("desktop"), resolver.reported);
        assertFalse(q.busyNow());
    }

    @Test
    public void anAnswerAfterTheTimeLimitChangesNothing() {
        ManualTimer timer = new ManualTimer();
        FakeResolver resolver = new FakeResolver();
        ResolveQueue<String> q = new ResolveQueue<>(resolver, timer);
        q.add("ubuntuvm");
        timer.runAll();
        q.add("ubuntuvm");
        ResolveQueue.Attempt<String> first = resolver.pending.get(0);
        first.done();
        assertTrue(q.busyNow());
        assertEquals(2, resolver.started.size());
    }

    @Test
    public void aBusyResolverIsAskedAgainLater() {
        ManualTimer timer = new ManualTimer();
        FakeResolver resolver = new FakeResolver();
        resolver.busyOnce = true;
        ResolveQueue<String> q = new ResolveQueue<>(resolver, timer);
        q.add("desktop");
        assertTrue(resolver.reported.isEmpty());
        assertTrue(timer.delays.contains(ResolveQueue.BUSY_RETRY_MS));
        timer.runAll();
        assertEquals(List.of("desktop"), resolver.reported);
    }

    @Test
    public void aBusyResolverIsNotAskedForEver() {
        ManualTimer timer = new ManualTimer();
        int[] tries = {0};
        ResolveQueue<String> q = new ResolveQueue<>(new ResolveQueue.Resolver<String>() {
            @Override
            public void resolve(String item, ResolveQueue.Attempt<String> attempt) {
                tries[0]++;
                attempt.busy();
            }

            @Override
            public void cancel(ResolveQueue.Attempt<String> attempt) {
            }
        }, timer);
        q.add("desktop");
        for (int i = 0; i < 10; i++) timer.runAll();
        assertEquals(ResolveQueue.MAX_TRIES, tries[0]);
    }

    @Test
    public void aBusyResolverOutlastingAnotherSearchsTimeLimitIsStillResolved() {
        ManualTimer timer = new ManualTimer();
        int busyFor = (int) (ResolveQueue.TIMEOUT_MS / ResolveQueue.BUSY_RETRY_MS);
        int[] calls = {0};
        List<String> reported = new ArrayList<>();
        ResolveQueue<String> q = new ResolveQueue<>(new ResolveQueue.Resolver<String>() {
            @Override
            public void resolve(String item, ResolveQueue.Attempt<String> attempt) {
                if (calls[0]++ < busyFor) {
                    attempt.busy();
                } else {
                    reported.add(item);
                    attempt.done();
                }
            }

            @Override
            public void cancel(ResolveQueue.Attempt<String> attempt) {
            }
        }, timer);
        q.add("desktop");
        q.add("other");
        for (int i = 0; i < 20; i++) timer.runAll();
        assertEquals(List.of("desktop", "other"), reported);
    }

    @Test
    public void stopCancelsTheResolveStillRunning() {
        ManualTimer timer = new ManualTimer();
        FakeResolver resolver = new FakeResolver();
        ResolveQueue<String> q = new ResolveQueue<>(resolver, timer);
        q.add("ubuntuvm");
        q.stop();
        assertEquals(List.of("ubuntuvm"), resolver.cancelled);
        timer.runAll();
        assertEquals(List.of("ubuntuvm"), resolver.cancelled);
    }

    @Test
    public void nothingStartsAfterStop() {
        ManualTimer timer = new ManualTimer();
        FakeResolver resolver = new FakeResolver();
        ResolveQueue<String> q = new ResolveQueue<>(resolver, timer);
        q.add("ubuntuvm");
        q.add("desktop");
        q.stop();
        timer.runAll();
        assertEquals(List.of("ubuntuvm"), resolver.started);
    }

    @Test
    public void platformMdnsOnlyFromAndroid14() {
        assertFalse(LinkDiscovery.platformMdns(30));
        assertFalse(LinkDiscovery.platformMdns(33));
        assertTrue(LinkDiscovery.platformMdns(34));
        assertTrue(LinkDiscovery.platformMdns(36));
    }
}

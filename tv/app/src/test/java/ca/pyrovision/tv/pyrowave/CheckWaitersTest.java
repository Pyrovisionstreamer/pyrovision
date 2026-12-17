package ca.pyrovision.tv.pyrowave;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;

public class CheckWaitersTest {
    @Test
    public void aPressDuringACheckAttachesAndGetsItsVerdict() {
        CheckWaiters<String> w = new CheckWaiters<>();
        assertFalse(w.attach("x"));
        int run = w.start("home");
        assertTrue(w.live());
        assertTrue(w.attach("settings"));
        assertEquals(List.of("home", "settings"), w.end(run));
        assertFalse(w.live());
        assertTrue(w.end(run).isEmpty());
    }

    @Test
    public void aStaleChecksMessagesAreNotTheNewOnes() {
        CheckWaiters<String> w = new CheckWaiters<>();
        int first = w.start("a");
        assertEquals(List.of("a"), w.end(first));
        int second = w.start("b");
        assertFalse(w.current(first));
        assertTrue(w.end(first).isEmpty());
        assertTrue(w.live());
        assertEquals(List.of("b"), w.end(second));
    }

    @Test
    public void everyWaiterIsCalledExactlyOnceInEverySequence() {
        int sequences = 0;
        int[] events = new int[7];
        for (int depth = 0; depth <= events.length; depth++) {
            int total = (int) Math.pow(4, depth);
            for (int n = 0; n < total; n++) {
                int x = n;
                for (int i = 0; i < depth; i++) {
                    events[i] = x % 4;
                    x /= 4;
                }
                run(events, depth);
                sequences++;
            }
        }
        assertEquals((int) ((Math.pow(4, 8) - 1) / 3), sequences);
    }

    private static void run(int[] events, int depth) {
        CheckWaiters<Integer> w = new CheckWaiters<>();
        List<Integer> calls = new ArrayList<>();
        List<Integer> runs = new ArrayList<>();
        int callbacks = 0;
        int live = -1;
        for (int i = 0; i < depth; i++) {
            switch (events[i]) {
                case 0: {
                    int cb = callbacks++;
                    if (!w.attach(cb)) {
                        live = w.start(cb);
                        runs.add(live);
                    }
                    break;
                }
                case 1:
                case 3:
                    if (live >= 0) calls.addAll(w.end(live));
                    break;
                default:
                    for (int r : runs) {
                        if (r != live) calls.addAll(w.end(r));
                    }
                    break;
            }
            for (int cb = 0; cb < callbacks; cb++) {
                int c = cb;
                assertTrue("called twice", calls.stream().filter(v -> v == c).count() <= 1);
            }
        }
        if (live >= 0) calls.addAll(w.end(live));
        for (int cb = 0; cb < callbacks; cb++) {
            int c = cb;
            assertEquals("callback " + cb + " of " + java.util.Arrays.toString(events), 1,
                    calls.stream().filter(v -> v == c).count());
        }
    }
}

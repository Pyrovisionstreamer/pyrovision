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

    @Test
    public void onlyAChosenPyroWaveWaitsForItsCheck() {
        ProbeStore s = new ProbeStore(new ca.pyrovision.tv.settings.MapPrefs());
        assertTrue(PyroProbe.launchWaits("pyrowave", -1, s.get("k")));
        assertFalse(PyroProbe.launchWaits("auto", -1, s.get("k")));
        assertFalse(PyroProbe.launchWaits("forceh265", -1, s.get("k")));
        assertFalse("the PC has no PyroWave", PyroProbe.launchWaits("pyrowave", 1, s.get("k")));
        s.record("k", false, "no Vulkan 1.3", null);
        assertFalse(PyroProbe.launchWaits("pyrowave", -1, s.get("k")));
        String start = ca.pyrovision.tv.ui.Res.body("java/ca/pyrovision/tv/PyroStream.java", "public static Start start(");
        assertTrue(start.contains("PyroProbe.beforeLaunch(activity, start::pending, open)"));
    }

    @Test
    public void aLaunchStartsOnceAtTheVerdictOrTheLimit() {
        int[] starts = {0};
        ProbeStore s = new ProbeStore(new ca.pyrovision.tv.settings.MapPrefs());
        ProbeStore.Verdict open = s.get("k");
        s.record("k", true, null, null);
        ProbeStore.Verdict pass = s.get("k");
        List<java.util.function.Consumer<ProbeStore.Verdict>> checks = new ArrayList<>();
        Runnable[] limit = new Runnable[1];
        PyroProbe.firstOf(checks::add, r -> limit[0] = r, () -> true, () -> starts[0]++);
        assertEquals("waits", 0, starts[0]);
        limit[0].run();
        checks.get(0).accept(open);
        assertEquals(1, starts[0]);
        assertEquals("no new check while streaming", 1, checks.size());
        checks.clear();
        PyroProbe.firstOf(checks::add, r -> limit[0] = r, () -> true, () -> starts[0]++);
        checks.get(0).accept(open);
        assertEquals("one more try", 1, starts[0]);
        checks.get(1).accept(open);
        assertEquals(2, starts[0]);
        assertEquals(2, checks.size());
        limit[0] = null;
        PyroProbe.firstOf(c -> c.accept(pass), r -> limit[0] = r, () -> true, () -> starts[0]++);
        assertEquals("known at once", 3, starts[0]);
        assertEquals(null, limit[0]);
    }

    @Test
    public void aLateResultAfterACancelNeitherStartsNorChecksAgain() {
        ProbeStore s = new ProbeStore(new ca.pyrovision.tv.settings.MapPrefs());
        boolean[] wanted = {true};
        int[] starts = {0};
        List<java.util.function.Consumer<ProbeStore.Verdict>> checks = new ArrayList<>();
        Runnable[] limit = new Runnable[1];
        PyroProbe.firstOf(checks::add, r -> limit[0] = r, () -> wanted[0], () -> starts[0]++);
        wanted[0] = false;
        checks.get(0).accept(s.get("k"));
        s.record("k", true, null, null);
        checks.get(0).accept(s.get("k"));
        limit[0].run();
        assertEquals(0, starts[0]);
        assertEquals(1, checks.size());
    }
}

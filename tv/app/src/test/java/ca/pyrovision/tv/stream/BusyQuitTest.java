package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Iterator;
import java.util.List;

public class BusyQuitTest {
    private final List<Long> slept = new ArrayList<>();
    private final BusyQuit.Sleeper sleeper = slept::add;

    private static BusyQuit.CurrentGame answers(Integer... games) {
        Iterator<Integer> it = Arrays.asList(games).iterator();
        return () -> {
            Integer g = it.hasNext() ? it.next() : Integer.valueOf(881448767);
            if (g == null) throw new java.io.IOException("no answer");
            return g;
        };
    }

    private long total() {
        long t = 0;
        for (long s : slept) t += s;
        return t;
    }

    @Test
    public void theOtherQuitAlreadyEndedTheApp() {
        assertTrue(BusyQuit.appEnded(answers(0), sleeper));
        assertTrue(slept.isEmpty());
    }

    @Test
    public void theAppEndsWhileTheOtherQuitStopsItsStreams() {
        assertTrue(BusyQuit.appEnded(answers(881448767, 881448767, 0), sleeper));
        assertEquals(Arrays.asList(250L, 250L), slept);
    }

    @Test
    public void aFailedServerinfoIsAskedAgain() {
        assertTrue(BusyQuit.appEnded(answers(null, 0), sleeper));
    }

    @Test
    public void anAppStillRunningAfterTheWaitsKeepsThe503() {
        assertFalse(BusyQuit.appEnded(answers(), sleeper));
        assertEquals(BusyQuit.WAITS_MS.length - 1, slept.size());
        assertEquals(5000, total());
    }

    @Test
    public void anInterruptStopsAsking() {
        BusyQuit.Sleeper interrupted = ms -> { throw new InterruptedException(); };
        assertFalse(BusyQuit.appEnded(answers(881448767, 0), interrupted));
        assertTrue(Thread.interrupted());
    }
}

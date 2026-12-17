package ca.pyrovision.tv.stream;

import static ca.pyrovision.tv.link.EngineState.RESTARTING;
import static ca.pyrovision.tv.link.EngineState.RUNNING;
import static ca.pyrovision.tv.link.EngineState.STOPPED;
import static ca.pyrovision.tv.link.EngineState.UNKNOWN;
import static ca.pyrovision.tv.link.EngineState.UNREACHABLE;
import static ca.pyrovision.tv.stream.EngineDownWatch.Verdict.CONFIRM_LATER;
import static ca.pyrovision.tv.stream.EngineDownWatch.Verdict.NONE;
import static ca.pyrovision.tv.stream.EngineDownWatch.Verdict.SAY;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class EngineDownWatchTest {
    private static final long END = 100_000;

    private static EngineDownWatch armed() {
        EngineDownWatch w = new EngineDownWatch();
        w.arm(END);
        return w;
    }

    @Test
    public void aStoppedEngineThatStaysStoppedIsSaidOnce() {
        EngineDownWatch w = armed();
        assertEquals(CONFIRM_LATER, w.onState(STOPPED, END + 1_000));
        assertEquals(NONE, w.onState(STOPPED, END + 2_500));
        assertEquals(SAY, w.onState(STOPPED, END + 4_000));
        assertFalse(w.armed());
        assertEquals(NONE, w.onState(STOPPED, END + 8_000));
    }

    @Test
    public void unreachableIsConfirmedTheSameWay() {
        EngineDownWatch w = armed();
        assertEquals(CONFIRM_LATER, w.onState(UNREACHABLE, END + 500));
        assertEquals(SAY, w.onState(UNREACHABLE, END + 3_600));
    }

    @Test
    public void oneDownReadingIsNotEnough() {
        EngineDownWatch w = armed();
        assertEquals(CONFIRM_LATER, w.onState(STOPPED, END + 2_000));
        assertEquals(NONE, w.onState(RUNNING, END + 4_000));
        assertEquals(CONFIRM_LATER, w.onState(STOPPED, END + 8_000));
        assertEquals(NONE, w.onState(RUNNING, END + 11_500));
        assertTrue(w.armed());
    }

    @Test
    public void runningBetweenTwoDownReadingsMeansNoWord() {
        EngineDownWatch w = armed();
        assertEquals(CONFIRM_LATER, w.onState(UNREACHABLE, END + 1_000));
        assertEquals(NONE, w.onState(RUNNING, END + 2_000));
        assertEquals(CONFIRM_LATER, w.onState(UNREACHABLE, END + 4_500));
        assertEquals(NONE, w.onState(UNREACHABLE, END + 6_000));
        assertEquals(SAY, w.onState(UNREACHABLE, END + 7_500));
    }

    @Test
    public void restartingEndsTheWatch() {
        EngineDownWatch w = armed();
        assertEquals(CONFIRM_LATER, w.onState(UNREACHABLE, END + 1_000));
        assertEquals(NONE, w.onState(RESTARTING, END + 1_500));
        assertFalse(w.armed());
    }

    @Test
    public void aStoppingEngineThatStillAnswersIsNotMissed() {
        EngineDownWatch w = armed();
        assertEquals(NONE, w.onState(RUNNING, END + 300));
        assertEquals(NONE, w.onState(RUNNING, END + 4_000));
        assertTrue(w.armed());
        assertEquals(CONFIRM_LATER, w.onState(STOPPED, END + 8_000));
        assertEquals(SAY, w.onState(STOPPED, END + 11_500));
    }

    @Test
    public void runningAloneEndsTheWatchOnlyWithTheWindow() {
        EngineDownWatch w = armed();
        assertEquals(NONE, w.onState(RUNNING, END + StreamEnd.WATCH_MS));
        assertTrue(w.armed());
        assertEquals(NONE, w.onState(RUNNING, END + StreamEnd.WATCH_MS + 1));
        assertFalse(w.armed());
    }

    @Test
    public void readingsFromBeforeTheEndDontCount() {
        EngineDownWatch w = armed();
        assertEquals(NONE, w.onState(RUNNING, END - 5_000));
        assertEquals(NONE, w.onState(STOPPED, END - 1));
        assertTrue(w.armed());
    }

    @Test
    public void noStatusChangesNothing() {
        EngineDownWatch w = armed();
        assertEquals(NONE, w.onState(UNKNOWN, END + 1_000));
        assertTrue(w.armed());
    }

    @Test
    public void aFirstDownReadingAfterTheWindowIsNotConnectedWithTheEnd() {
        EngineDownWatch w = armed();
        assertEquals(NONE, w.onState(STOPPED, END + StreamEnd.WATCH_MS + 1));
        assertFalse(w.armed());
    }

    @Test
    public void theConfirmationMayComeJustAfterTheWindow() {
        EngineDownWatch w = armed();
        assertEquals(CONFIRM_LATER, w.onState(STOPPED, END + 13_000));
        assertEquals(SAY, w.onState(STOPPED, END + 16_500));
    }

    @Test
    public void aConfirmationExactlyTwiceTheConfirmTimeAfterTheFirstDownReadingCounts() {
        EngineDownWatch w = armed();
        assertEquals(CONFIRM_LATER, w.onState(STOPPED, END + 13_000));
        assertEquals(SAY, w.onState(STOPPED, END + 13_000 + 2 * EngineDownWatch.CONFIRM_MS));
    }

    @Test
    public void aConfirmationFarTooLateSaysNothing() {
        EngineDownWatch w = armed();
        assertEquals(CONFIRM_LATER, w.onState(STOPPED, END + 13_000));
        assertEquals(NONE, w.onState(STOPPED, END + 13_000 + 2 * EngineDownWatch.CONFIRM_MS + 1));
        assertFalse(w.armed());
    }

    @Test
    public void watchingEndsWithTheWindowEvenWithoutReadings() {
        EngineDownWatch w = armed();
        assertTrue(w.watching(END + StreamEnd.WATCH_MS));
        assertFalse(w.watching(END + StreamEnd.WATCH_MS + 1));
        w.arm(END);
        w.onState(STOPPED, END + 14_000);
        assertTrue(w.watching(END + 14_000 + 2 * EngineDownWatch.CONFIRM_MS));
        assertFalse(new EngineDownWatch().watching(END));
    }

    @Test
    public void notArmedSaysNothing() {
        EngineDownWatch w = new EngineDownWatch();
        assertEquals(NONE, w.onState(STOPPED, 1_000));
        assertEquals(NONE, w.onState(STOPPED, 5_000));
    }
}

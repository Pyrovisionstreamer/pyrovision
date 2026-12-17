package ca.pyrovision.tv.link;

import org.junit.Test;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class OtherHostWatchTest {
    private static final String PAIRED = "host-paired";
    private static final String OTHER = "host-other";
    private static final long MIN = 60_000;

    private static int run(OtherHostWatch w, long presentMin, long awayMin, long totalMin, long[] firstOfferAt) {
        int offers = 0;
        long t = 0;
        while (t < totalMin * MIN) {
            w.searchStarted(t);
            long end = t + presentMin * MIN;
            for (; t < end; t += 30_000) {
                w.sighting(OTHER, t);
                LinkRejection.Verdict v = LinkRejection.judge(PAIRED, OTHER, -1, w.sinceOther(OTHER, t), w.searchedMs(t));
                if (w.offer(v)) {
                    offers++;
                    if (firstOfferAt != null && firstOfferAt[0] < 0) firstOfferAt[0] = t;
                    w.shown();
                }
            }
            w.searchStopped(t);
            t += awayMin * MIN;
        }
        return offers;
    }

    @Test
    public void pausesDontStartTheSeriesAgainAndThePromptComesOnce() {
        OtherHostWatch w = new OtherHostWatch();
        long[] at = {-1};
        assertEquals(1, run(w, 3, 2, 60, at));
        assertEquals(16 * MIN, at[0]);
    }

    @Test
    public void shortVisitsStillGetThere() {
        OtherHostWatch w = new OtherHostWatch();
        long[] at = {-1};
        assertEquals(1, run(w, 1, 4, 120, at));
        assertEquals(50 * MIN, at[0]);
    }

    @Test
    public void longStaysAwayDontEndTheSeries() {
        long[] at = {-1};
        assertEquals(1, run(new OtherHostWatch(), 3, 21, 240, at));
        assertEquals(73 * MIN, at[0]);
        at[0] = -1;
        assertEquals(1, run(new OtherHostWatch(), 5, 25, 240, at));
        assertEquals(60 * MIN, at[0]);
        at[0] = -1;
        assertEquals(1, run(new OtherHostWatch(), 9, 600, 1300, at));
        assertEquals(610 * MIN, at[0]);
    }

    @Test
    public void timeAwayIsNotSearchTime() {
        OtherHostWatch w = new OtherHostWatch();
        w.sighting(OTHER, 0);
        w.searchStarted(0);
        w.searchStopped(2 * MIN);
        w.searchStarted(17 * MIN);
        w.sighting(OTHER, 17 * MIN);
        assertEquals(2 * MIN, w.searchedMs(17 * MIN));
        assertEquals(3 * MIN, w.searchedMs(18 * MIN));
        assertEquals(18 * MIN, w.sinceOther(OTHER, 18 * MIN));
        assertEquals(LinkRejection.Verdict.KEEP,
                LinkRejection.judge(PAIRED, OTHER, -1, w.sinceOther(OTHER, 18 * MIN), w.searchedMs(18 * MIN)));
    }

    @Test
    public void aLongGapStartsTheSeriesAndTheSearchCountAgain() {
        OtherHostWatch w = new OtherHostWatch();
        w.searchStarted(0);
        w.sighting(OTHER, 0);
        w.searchStopped(9 * MIN);
        w.sighting(OTHER, 9 * MIN);
        long morning = 9 * MIN + OtherHostWatch.GAP_MS + 1;
        w.searchStarted(morning);
        w.sighting(OTHER, morning);
        assertEquals(0, w.sinceOther(OTHER, morning));
        assertEquals(0, w.searchedMs(morning));
        assertEquals(5 * MIN, w.searchedMs(morning + 5 * MIN));
    }

    @Test
    public void searchBeforeTheFirstSightingDoesntCount() {
        OtherHostWatch w = new OtherHostWatch();
        w.searchStarted(0);
        w.sighting(OTHER, 30 * MIN);
        assertEquals(0, w.searchedMs(30 * MIN));
        assertEquals(MIN, w.searchedMs(31 * MIN));
    }

    @Test
    public void aNewIdStartsItsOwnTimeButTheSearchGoesOn() {
        OtherHostWatch w = new OtherHostWatch();
        w.searchStarted(0);
        w.sighting(OTHER, 0);
        w.sighting("host-third", 6 * MIN);
        assertEquals(-1, w.sinceOther(OTHER, 6 * MIN));
        assertEquals(0, w.sinceOther("host-third", 6 * MIN));
        assertEquals(6 * MIN, w.searchedMs(6 * MIN));
        assertEquals("host-third", w.id());
    }

    @Test
    public void findingThePairedHostDropsAWaitingSuggestion() {
        OtherHostWatch w = new OtherHostWatch();
        w.queue();
        assertTrue(w.pending());
        w.pairedHostFound(0);
        assertFalse(w.pending());
    }

    @Test
    public void findingThePairedHostEndsTheSeries() {
        OtherHostWatch w = new OtherHostWatch();
        w.searchStarted(0);
        w.sighting(OTHER, 0);
        w.pairedHostFound(8 * MIN);
        assertEquals(null, w.id());
        assertEquals(-1, w.sinceOther(OTHER, 8 * MIN));
        assertEquals(0, w.searchedMs(8 * MIN));
        w.sighting(OTHER, 9 * MIN);
        assertEquals(0, w.searchedMs(9 * MIN));
    }

    @Test
    public void pendingUntilAScreenShowsIt() {
        OtherHostWatch w = new OtherHostWatch();
        assertFalse(w.offer(LinkRejection.Verdict.KEEP));
        assertTrue(w.offer(LinkRejection.Verdict.PAIR_AGAIN));
        assertFalse(w.pending());
        w.queue();
        assertTrue(w.pending());
        assertTrue(w.offer(LinkRejection.Verdict.PAIR_AGAIN));
        w.shown();
        assertFalse(w.pending());
        assertFalse(w.offer(LinkRejection.Verdict.PAIR_AGAIN));
        w.reset(0);
        assertTrue(w.offer(LinkRejection.Verdict.PAIR_AGAIN));
    }
}

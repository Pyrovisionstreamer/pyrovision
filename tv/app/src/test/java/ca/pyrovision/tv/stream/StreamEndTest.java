package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Before;
import org.junit.Test;

public class StreamEndTest {
    @Before
    public void clear() {
        StreamEnd.takeRecent(Long.MAX_VALUE);
    }

    @Test
    public void recentOncePerEnd() {
        StreamEnd.endedByPc(10_000);
        assertTrue(StreamEnd.takeRecent(11_000));
        assertFalse(StreamEnd.takeRecent(11_500));
    }

    @Test
    public void theLastMomentOfTheWindowCounts() {
        StreamEnd.endedByPc(10_000);
        assertTrue(StreamEnd.takeRecent(10_000 + StreamEnd.WATCH_MS));
    }

    @Test
    public void tooLateIsNotConnectedWithTheEnd() {
        StreamEnd.endedByPc(10_000);
        assertFalse(StreamEnd.takeRecent(10_000 + StreamEnd.WATCH_MS + 1));
        assertFalse(StreamEnd.takeRecent(11_000));
    }

    @Test
    public void aClockBeforeTheEndIsNotRecent() {
        StreamEnd.endedByPc(10_000);
        assertFalse(StreamEnd.takeRecent(9_000));
    }

    @Test
    public void nothingEnded() {
        assertFalse(StreamEnd.takeRecent(5_000));
    }
}

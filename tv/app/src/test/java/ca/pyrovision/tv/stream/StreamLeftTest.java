package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Before;
import org.junit.Test;

public class StreamLeftTest {
    private static final int DESKTOP = 881448767;

    @Before
    public void clear() {
        StreamLeft.clear();
    }

    @Test
    public void theAppThisTvLeft() {
        StreamLeft.left(DESKTOP, 1_000);
        assertTrue(StreamLeft.leftHere(DESKTOP, 2_000));
        assertFalse(StreamLeft.leftHere(12345, 2_000));
        assertFalse(StreamLeft.leftHere(0, 2_000));
    }

    @Test
    public void nothingLeft() {
        assertFalse(StreamLeft.leftHere(DESKTOP, 2_000));
        StreamLeft.left(0, 1_000);
        assertFalse(StreamLeft.leftHere(DESKTOP, 2_000));
    }

    @Test
    public void tooOld() {
        StreamLeft.left(DESKTOP, 1_000);
        assertTrue(StreamLeft.leftHere(DESKTOP, 1_000 + StreamLeft.MAX_AGE_MS));
        assertFalse(StreamLeft.leftHere(DESKTOP, 1_000 + StreamLeft.MAX_AGE_MS + 1));
    }

    @Test
    public void forgottenOnceAPollAfterTheLeaveShowsNoAppOrAnother() {
        StreamLeft.left(DESKTOP, 1_000);
        StreamLeft.observe(0, 500, false, -1);
        assertTrue(StreamLeft.leftHere(DESKTOP, 2_000));
        StreamLeft.observe(0, 3_000, false, -1);
        assertFalse(StreamLeft.leftHere(DESKTOP, 4_000));

        StreamLeft.left(DESKTOP, 10_000);
        StreamLeft.observe(DESKTOP, 11_000, false, -1);
        assertTrue(StreamLeft.leftHere(DESKTOP, 11_000));
        StreamLeft.observe(777, 12_000, false, -1);
        assertFalse(StreamLeft.leftHere(777, 12_000));
        assertFalse(StreamLeft.leftHere(DESKTOP, 12_000));
    }

    @Test
    public void forgottenOnceAStreamIsLiveAfterTheLeave() {
        StreamLeft.left(DESKTOP, 1_000);
        StreamLeft.observe(DESKTOP, 2_000, true, 2_000);
        assertTrue(StreamLeft.leftHere(DESKTOP, 2_000));
        StreamLeft.observe(DESKTOP, 7_000, true, 1_000 + StreamLeft.LIVE_GRACE_MS);
        assertFalse(StreamLeft.leftHere(DESKTOP, 7_000));
    }

    @Test
    public void theQuitEndsOnlyTheAppThisTvLeft() {
        StreamLeft.left(DESKTOP, 1_000);
        assertEquals(StreamLeft.Check.OURS, StreamLeft.check(DESKTOP, 2_000));
        assertEquals(StreamLeft.Check.OTHER, StreamLeft.check(4242, 2_000));
        assertEquals(StreamLeft.Check.GONE, StreamLeft.check(0, 2_000));
        StreamLeft.clear();
        assertEquals(StreamLeft.Check.OTHER, StreamLeft.check(DESKTOP, 2_000));
    }

    @Test
    public void aFailedQuitKeepsTheLeaveSoItCanBeTriedAgain() {
        StreamLeft.Check G = StreamLeft.Check.GONE, O = StreamLeft.Check.OURS, X = StreamLeft.Check.OTHER;
        assertEquals(StreamLeft.QuitResult.ENDED, StreamLeft.result(O, false, true));
        assertEquals(StreamLeft.QuitResult.GONE, StreamLeft.result(G, null, null));
        assertEquals(StreamLeft.QuitResult.NOT_OURS, StreamLeft.result(X, null, null));
        assertEquals(StreamLeft.QuitResult.NOT_OURS, StreamLeft.result(O, true, null));
        assertEquals(StreamLeft.QuitResult.FAILED, StreamLeft.result(O, null, null));
        assertEquals(StreamLeft.QuitResult.FAILED, StreamLeft.result(O, false, null));
        assertEquals(StreamLeft.QuitResult.FAILED, StreamLeft.result(O, false, false));
        assertFalse(StreamLeft.QuitResult.FAILED.forget);
        assertTrue(StreamLeft.QuitResult.ENDED.forget);
        assertTrue(StreamLeft.QuitResult.GONE.forget);
        assertTrue(StreamLeft.QuitResult.NOT_OURS.forget);
    }
}

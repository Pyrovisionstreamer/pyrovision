package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class BoundedAudioWriteTest {
    private static final class FakeClock implements BoundedAudioWrite.Clock {
        long now;

        @Override
        public long nowMs() {
            return now;
        }

        @Override
        public void sleepMs(long ms) {
            now += ms;
        }
    }

    @Test
    public void drainingOutputTakesEverything() {
        FakeClock clock = new FakeClock();
        BoundedAudioWrite w = new BoundedAudioWrite((d, off, len) -> len, clock, 50);
        assertEquals(BoundedAudioWrite.Result.WRITTEN, w.write(new short[960]));
        assertEquals(0, clock.now);
        assertFalse(w.isStalled());
    }

    @Test
    public void slowOutputIsWaitedFor() {
        FakeClock clock = new FakeClock();
        BoundedAudioWrite w = new BoundedAudioWrite((d, off, len) -> Math.min(len, 100), clock, 50);
        assertEquals(BoundedAudioWrite.Result.WRITTEN, w.write(new short[480]));
        assertTrue(clock.now <= 10);
    }

    @Test
    public void stalledOutputDropsAfterTheLimitInsteadOfBlocking() {
        FakeClock clock = new FakeClock();
        BoundedAudioWrite w = new BoundedAudioWrite((d, off, len) -> 0, clock, 50);
        assertEquals(BoundedAudioWrite.Result.DROPPED, w.write(new short[960]));
        assertTrue(clock.now >= 50 && clock.now <= 52);
        assertTrue(w.isStalled());
    }

    @Test
    public void recoversWhenTheOutputDrainsAgain() {
        FakeClock clock = new FakeClock();
        boolean[] draining = {false};
        BoundedAudioWrite w = new BoundedAudioWrite((d, off, len) -> draining[0] ? len : 0, clock, 50);
        w.write(new short[960]);
        assertTrue(w.isStalled());
        draining[0] = true;
        assertEquals(BoundedAudioWrite.Result.WRITTEN, w.write(new short[960]));
        assertFalse(w.isStalled());
    }

    @Test
    public void errorsAreReported() {
        BoundedAudioWrite w = new BoundedAudioWrite((d, off, len) -> -6, new FakeClock(), 50);
        assertEquals(BoundedAudioWrite.Result.ERROR, w.write(new short[960]));
    }
}

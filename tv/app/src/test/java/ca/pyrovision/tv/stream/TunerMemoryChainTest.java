package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Before;
import org.junit.Test;

import ca.pyrovision.tv.settings.MapPrefs;
import ca.pyrovision.tv.stream.BitrateTuner.Action;
import ca.pyrovision.tv.stream.BitrateTuner.Decision;
import ca.pyrovision.tv.stream.BitrateTuner.Profile;
import ca.pyrovision.tv.stream.BitrateTuner.Sample;

public class TunerMemoryChainTest {
    private static final Sample GOOD = new Sample(2, 1, 0);
    private static final Sample HIGH_RTT = new Sample(9, 3, 0);
    private static final String NET = "wifi@pc";
    private static final int DEFAULT_START = 40000;
    private static final int MAX = 150000;

    private TunerMemory memory;
    private long now;
    private BitrateTuner t;

    @Before
    public void setUp() {
        memory = new TunerMemory(new MapPrefs());
        now = 1_000_000;
    }

    private TunerMemory.Entry stored() {
        return memory.get(NET, Profile.HEVC.codec);
    }

    private int learnedStart() {
        return BitrateTuner.startKbps(Profile.HEVC, stored().lastGoodKbps, DEFAULT_START, MAX);
    }

    private BitrateTuner start(int startKbps, boolean probing) {
        TunerMemory.Entry e = stored();
        t = new BitrateTuner(Profile.HEVC, startKbps, e.ceilingKbps, e.probeWaitMs, MAX, probing, now);
        t.streamStarted(now);
        return t;
    }

    private Decision feed(Sample s, int n, boolean live) {
        for (int i = 0; i < n; i++) {
            now += 1000;
            Decision d = t.onSample(now, s);
            if (d.action != Action.NONE) {
                if (live) t.changeApplied(now);
                return d;
            }
        }
        return Decision.NONE;
    }

    private void cleanSessionWithoutProbing(int seconds) {
        start(learnedStart(), false);
        assertEquals(Action.NONE, feed(GOOD, seconds, true).action);
        memory.save(NET, t);
    }

    private int sessionWithLiveStep() {
        int from = learnedStart();
        start(from, false);
        feed(GOOD, 10, true);
        Decision d = feed(HIGH_RTT, 10, true);
        assertEquals(Action.DOWN, d.action);
        assertTrue(d.askKbps < from);
        assertEquals(Action.NONE, feed(GOOD, 90, true).action);
        assertEquals(d.askKbps, t.lastGoodKbps());
        memory.save(NET, t);
        return d.askKbps;
    }

    @Test
    public void cleanSessionsWithoutProbingDoNotDecay() {
        cleanSessionWithoutProbing(120);
        assertEquals(40000, stored().lastGoodKbps);
        for (int i = 0; i < 20; i++) {
            cleanSessionWithoutProbing(120);
            assertEquals("session " + i, 40000, stored().lastGoodKbps);
            assertEquals("session " + i, 36000, learnedStart());
        }
    }

    @Test
    public void saveIsTheSameWhenRepeatedInASession() {
        cleanSessionWithoutProbing(120);
        start(learnedStart(), false);
        feed(GOOD, 120, true);
        for (int i = 0; i < 3; i++) memory.save(NET, t);
        assertEquals(40000, stored().lastGoodKbps);
    }

    @Test
    public void aSessionShorterThanAMinuteKeepsTheStoredAsk() {
        cleanSessionWithoutProbing(120);
        cleanSessionWithoutProbing(40);
        assertEquals(40000, stored().lastGoodKbps);
    }

    @Test
    public void aLiveStepDownStillLowersIt() {
        cleanSessionWithoutProbing(120);
        int stepped = sessionWithLiveStep();
        assertEquals(29000, stepped);
        assertEquals(29000, stored().lastGoodKbps);
        for (int i = 0; i < 10; i++) cleanSessionWithoutProbing(120);
        assertEquals(29000, stored().lastGoodKbps);
    }

    @Test
    public void theReconnectAfterAStepLowersIt() {
        cleanSessionWithoutProbing(120);
        start(learnedStart(), false);
        feed(GOOD, 10, false);
        Decision d = feed(HIGH_RTT, 10, false);
        assertEquals(Action.DOWN, d.action);
        memory.save(NET, t);
        assertEquals(40000, stored().lastGoodKbps);
        start(d.askKbps, false);
        t.holdOff(now, SessionSettings.RECONNECT_HOLD_OFF_MS);
        assertEquals(Action.NONE, feed(GOOD, 120, false).action);
        memory.save(NET, t);
        assertEquals(d.askKbps, stored().lastGoodKbps);
        start(d.askKbps, false);
        feed(GOOD, 120, false);
        memory.save(NET, t);
        assertEquals(d.askKbps, stored().lastGoodKbps);
    }

    @Test
    public void aMenuReconnectAtTheSameAskDoesNotDecay() {
        cleanSessionWithoutProbing(120);
        for (int i = 0; i < 10; i++) {
            start(learnedStart(), false);
            feed(GOOD, 120, false);
            memory.save(NET, t);
        }
        assertEquals(40000, stored().lastGoodKbps);
    }

    @Test
    public void aSeamlessSessionThatRaisesSavesAsBefore() {
        cleanSessionWithoutProbing(120);
        start(learnedStart(), true);
        Decision d = feed(GOOD, 60, true);
        assertEquals(Action.PROBE, d.action);
        assertEquals(40000, d.askKbps);
        assertEquals(Action.NONE, feed(GOOD, 120, true).action);
        memory.save(NET, t);
        assertEquals(t.lastGoodKbps(), stored().lastGoodKbps);
        assertEquals(40000, stored().lastGoodKbps);
    }

    @Test
    public void aSeamlessSessionWithAStepSavesItsLastGoodAsBefore() {
        cleanSessionWithoutProbing(120);
        start(learnedStart(), true);
        feed(GOOD, 10, true);
        assertEquals(Action.DOWN, feed(HIGH_RTT, 10, true).action);
        for (int i = 0; i < 400; i++) feed(GOOD, 1, true);
        assertTrue(t.lastGoodKbps() > 0);
        int expected = t.lastGoodKbps();
        memory.save(NET, t);
        assertEquals(expected, stored().lastGoodKbps);
    }

    @Test
    public void aMix() {
        cleanSessionWithoutProbing(120);
        for (int i = 0; i < 5; i++) cleanSessionWithoutProbing(120);
        assertEquals(40000, stored().lastGoodKbps);
        sessionWithLiveStep();
        assertEquals(29000, stored().lastGoodKbps);
        for (int i = 0; i < 5; i++) cleanSessionWithoutProbing(120);
        assertEquals(29000, stored().lastGoodKbps);
        sessionWithLiveStep();
        assertEquals(21000, stored().lastGoodKbps);
        cleanSessionWithoutProbing(40);
        assertEquals(21000, stored().lastGoodKbps);
        for (int i = 0; i < 5; i++) cleanSessionWithoutProbing(120);
        assertEquals(21000, stored().lastGoodKbps);
    }

    @Test
    public void theNegotiatedCodecKeyHoldsToo() {
        memory.put(NET, "hevc", new TunerMemory.Entry(40000, 40000, 0));
        for (int i = 0; i < 5; i++) {
            t = new BitrateTuner(Profile.AV1, BitrateTuner.startKbps(Profile.AV1,
                    memory.get(NET, "hevc").lastGoodKbps, DEFAULT_START, MAX), 40000, 0, MAX, false, now);
            t.streamStarted(now);
            feed(GOOD, 120, true);
            memory.save(NET, t, "hevc");
        }
        assertEquals(40000, memory.get(NET, "hevc").lastGoodKbps);
        assertEquals(0, memory.get(NET, "av1").lastGoodKbps);
    }
}

package ca.pyrovision.tv.stream;

import org.junit.Test;

import java.util.Arrays;
import java.util.Collections;
import java.util.List;

import ca.pyrovision.tv.link.EngineState;

import static ca.pyrovision.tv.stream.StreamRecovery.Next;
import static ca.pyrovision.tv.stream.StreamRecovery.Probe;
import static ca.pyrovision.tv.stream.StreamRecovery.ResumeRefusal;
import static ca.pyrovision.tv.stream.StreamRecovery.Series;
import static ca.pyrovision.tv.stream.StreamRecovery.Situation;
import static ca.pyrovision.tv.stream.StreamRecovery.Verdict;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

public class StreamRecoveryNetLostTest {
    private static final long CONNECTED = 500_000;
    private static final long UNPLUG = 600_000;
    private static final long END = UNPLUG + 9_960;
    private static final int DESKTOP = 881;
    private static final String RUNNING = StreamRecovery.RUNNING_GAME_UUID;
    private static final String RESUME = "9a1c5a25-58fe-40e0-b9aa-7d3f00000001";
    private static final String TERMINATE = "9a1c5a25-58fe-40e0-b9aa-7d3f00000004";

    private static Situation streaming() {
        Situation s = new Situation();
        s.enabled = true;
        s.streamed = true;
        return s;
    }

    private static List<String> uuids(boolean running) {
        return running ? Arrays.asList(RUNNING, RESUME, TERMINATE, "a-uuid", "d-uuid")
                : Arrays.asList("a-uuid", "d-uuid");
    }

    private static List<Integer> ids(boolean running, int runningId) {
        return running ? Arrays.asList(StreamRecovery.hiddenId(runningId), 2147483511, 2147483514, 12, DESKTOP)
                : Arrays.asList(12, DESKTOP);
    }

    private static List<String> titles(boolean running, String title) {
        return running ? Arrays.asList("     " + title, "  Resume", " Terminate", "Steam", "Desktop")
                : Arrays.asList("Steam", "Desktop");
    }

    @Test
    public void theReChecksSequenceResumesTheDesktopAnotherDeviceStarted() {
        boolean netLost = StreamEnd.boundNetworkLost(UNPLUG, CONNECTED, END, END + 400);
        assertTrue(netLost);
        assertEquals(StreamEnd.Lost.LOST, StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, 909, netLost));
        Series s = Series.onLoss(null, CONNECTED, END);
        assertEquals(Verdict.RECONNECT, StreamRecovery.afterLoss(StreamEnd.LOST_CONNECTION, streaming(), s, END + 403));
        assertTrue(StreamRecovery.cardAtOnce(true, netLost));
        StreamRecovery.Hidden hidden = StreamRecovery.hiddenRunning(uuids(true), ids(true, DESKTOP), titles(true, "Desktop"));
        assertEquals("Desktop", hidden.title);
        assertEquals(StreamRecovery.hiddenId(DESKTOP), hidden.id);
        Probe p = StreamRecovery.probe(true, 0, DESKTOP, hidden, "Desktop");
        assertEquals(Probe.READY, p);
        assertEquals(Next.RESTART, StreamRecovery.afterProbe(p, s.tried(), END + 593));
        assertEquals(Next.PC_ENDED, StreamRecovery.afterProbe(StreamRecovery.probe(true, 0, DESKTOP), s.tried(), END + 593));
        assertTrue(StreamRecovery.recoveryStart(0, DESKTOP, hidden, "Desktop"));
    }

    @Test
    public void nothingRunningOrAnotherAppIsThePcsEndAsBefore() {
        Series s = Series.begin(END).tried();
        StreamRecovery.Hidden none = StreamRecovery.hiddenRunning(uuids(false), ids(false, 0), titles(false, null));
        assertNull(none);
        assertEquals(Probe.NOT_RUNNING, StreamRecovery.probe(true, 0, DESKTOP, none, "Desktop"));
        assertEquals(Next.PC_ENDED, StreamRecovery.afterProbe(Probe.NOT_RUNNING, s, END + 600));
        assertFalse(StreamRecovery.recoveryStart(0, DESKTOP, none, "Desktop"));
        StreamRecovery.Hidden other = StreamRecovery.hiddenRunning(uuids(true), ids(true, 12), titles(true, "Steam"));
        assertEquals(Probe.OTHER_APP, StreamRecovery.probe(true, 0, DESKTOP, other, "Desktop"));
        assertEquals(Next.PC_ENDED, StreamRecovery.afterProbe(Probe.OTHER_APP, s, END + 600));
        assertFalse(StreamRecovery.recoveryStart(0, DESKTOP, other, "Desktop"));
        assertEquals(Probe.READY, StreamRecovery.probe(true, DESKTOP, DESKTOP, null, "Desktop"));
        assertEquals(Probe.OTHER_APP, StreamRecovery.probe(true, 12, DESKTOP, new StreamRecovery.Hidden(0, "Desktop"), "Desktop"));
        assertFalse(StreamRecovery.recoveryStart(12, DESKTOP, null, "Desktop"));
        assertTrue(StreamRecovery.recoveryStart(DESKTOP, DESKTOP, null, "Desktop"));
        assertEquals(Probe.NOT_PAIRED, StreamRecovery.probe(false, 0, DESKTOP, new StreamRecovery.Hidden(0, "Desktop"), "Desktop"));
        assertEquals(Probe.READY, StreamRecovery.probe(true, 0, DESKTOP,
                new StreamRecovery.Hidden(StreamRecovery.hiddenId(DESKTOP), "Renamed"), "Desktop"));
        assertEquals(Probe.READY, StreamRecovery.probe(true, 0, 1234567, new StreamRecovery.Hidden(1234567, "Desktop"),
                "     Desktop"));
        assertEquals(Probe.OTHER_APP, StreamRecovery.probe(true, 0, 12,
                new StreamRecovery.Hidden(StreamRecovery.hiddenId(DESKTOP), "Desktop"), "Desktop"));
        assertEquals(Probe.OTHER_APP, StreamRecovery.probe(true, 0, DESKTOP, new StreamRecovery.Hidden(77, "Desktop"), "Desktop"));
        assertEquals(Probe.READY, StreamRecovery.probe(true, 0, DESKTOP,
                new StreamRecovery.Hidden(2147483507, "Desktop"), "\u200B     Desktop"));
        assertEquals(Probe.READY, StreamRecovery.probe(true, 0, DESKTOP, new StreamRecovery.Hidden(0, "Desktop"), "Desktop"));
        assertEquals(Probe.OTHER_APP, StreamRecovery.probe(true, 0, DESKTOP, new StreamRecovery.Hidden(0, "Desktop"), null));
    }

    @Test
    public void thePcsOwnEndStillEndsIt() {
        assertEquals(ResumeRefusal.ENDED_BY_PC, StreamRecovery.resumeRefusal(
                StreamRecovery.RESUME_ENDED_STATUS, StreamRecovery.RESUME_ENDED_MESSAGE));
        assertEquals(ResumeRefusal.APP_CLOSED, StreamRecovery.resumeRefusal(
                StreamRecovery.RESUME_NO_APP_STATUS, StreamRecovery.RESUME_NO_APP_MESSAGE));
        assertEquals(StreamEnd.Lost.PC_ENDED, StreamEnd.judgeLost(true, true, EngineState.STOPPED, false, 909, true));
        assertEquals(Next.PC_ENDED, StreamRecovery.afterProbe(Probe.ENGINE_DOWN, Series.begin(END).tried(), END + 600));
    }

    @Test
    public void theHiddenEntryIsOnlyTheEnginesRunningGameCopy() {
        assertEquals("9a1c5a25-58fe-40e0-b9aa-7d3f00000007", StreamRecovery.RUNNING_GAME_UUID);
        StreamRecovery.Hidden h = StreamRecovery.hiddenRunning(Collections.singletonList(RUNNING),
                Collections.singletonList(5), Collections.singletonList("     Desktop"));
        assertEquals("Desktop", h.title);
        assertEquals("Desktop", StreamRecovery.hiddenRunning(Collections.singletonList(RUNNING),
                Collections.singletonList(5), Collections.singletonList("\u200B\u200C     Desktop")).title);
        assertNull(StreamRecovery.hiddenRunning(Arrays.asList(RESUME, "d-uuid"), Arrays.asList(1, 2),
                Arrays.asList("  Resume", "Desktop")));
        assertNull(StreamRecovery.hiddenRunning(null, null, null));
        assertNull(StreamRecovery.hiddenRunning(Collections.singletonList(RUNNING), Collections.singletonList(5),
                Collections.singletonList(null)));
    }

    @Test
    public void aListThePcWontGiveIsNoAnswer() {
        ca.pyrovision.tv.core.nvstream.http.NvApp placeholder =
                new ca.pyrovision.tv.core.nvstream.http.NvApp("Permission denied", 114514, false);
        try {
            StreamRecovery.hiddenRunning(Collections.singletonList(placeholder));
            org.junit.Assert.fail("a placeholder list must not mean nothing runs");
        } catch (java.io.IOException expected) {
        }
    }

    @Test
    public void theHiddenIdIsTheEngines() {
        assertEquals(881 ^ 0x40000000, StreamRecovery.hiddenId(881));
        assertEquals(1, StreamRecovery.hiddenId(0x40000000));
        int source = 2147483505 ^ 0x40000000;
        assertEquals(2147483508, StreamRecovery.hiddenId(source));
    }

    @Test
    public void theCardWaitsForTheHostWithoutALostNetwork() {
        assertFalse(StreamRecovery.cardAtOnce(true, false));
        assertFalse(StreamRecovery.cardAtOnce(false, true));
        assertTrue(StreamRecovery.cardAtOnce(true, true));
    }
}

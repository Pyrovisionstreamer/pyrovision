package ca.pyrovision.tv.stream;

import org.junit.Test;

import ca.pyrovision.tv.link.EngineState;

import static ca.pyrovision.tv.stream.StreamEnd.Lost.ASK_AGAIN;
import static ca.pyrovision.tv.stream.StreamEnd.Lost.LOST;
import static ca.pyrovision.tv.stream.StreamEnd.Lost.PC_ENDED;
import static ca.pyrovision.tv.stream.StreamRecovery.Series;
import static ca.pyrovision.tv.stream.StreamRecovery.Situation;
import static ca.pyrovision.tv.stream.StreamRecovery.Verdict;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class StreamEndNetLostTest {
    private static final long PIN = 500_000;
    private static final long UNPLUG = 600_000;
    private static final long END = UNPLUG + 10_000;
    private static final long ALIVE = 913;

    private static Situation streaming() {
        Situation s = new Situation();
        s.enabled = true;
        s.streamed = true;
        return s;
    }

    private static String outcome(StreamEnd.Lost v, EngineState engine, Situation s) {
        Verdict recover = StreamRecovery.afterLoss(StreamEnd.LOST_CONNECTION, s, Series.begin(END), END);
        if (v == PC_ENDED && StreamRecovery.trustHostEnd(engine, recover == Verdict.RECONNECT)) return "home";
        return recover == Verdict.RECONNECT ? "reconnect" : "dialog";
    }

    @Test
    public void theSittingsCaseReconnects() {
        assertTrue(StreamEnd.boundNetworkLost(UNPLUG, PIN, END, END));
        StreamEnd.Lost v = StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, ALIVE, true);
        assertEquals(LOST, v);
        assertEquals("reconnect", outcome(v, EngineState.RUNNING, streaming()));
        StreamEnd.Lost old = StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, ALIVE);
        assertEquals(PC_ENDED, old);
        assertEquals("home", outcome(old, EngineState.RUNNING, streaming()));
    }

    @Test
    public void stillListedDoesntSpendTheRecoverysWindowAsking() {
        assertEquals(LOST, StreamEnd.judgeLost(true, true, EngineState.RUNNING, true, ALIVE, true));
        assertEquals(LOST, StreamEnd.judgeLost(true, true, EngineState.UNREACHABLE, false, ALIVE, true));
    }

    @Test
    public void withoutALostNetworkAMinusOneIsJudgedAsBefore() {
        assertFalse(StreamEnd.boundNetworkLost(-1, PIN, END, END));
        String[][] table = {
                {"RUNNING", "false", "PC_ENDED", "LOST"},
                {"RUNNING", "true", "ASK_AGAIN", "ASK_AGAIN"},
                {"UNREACHABLE", "false", "PC_ENDED", "LOST"},
                {"UNREACHABLE", "true", "PC_ENDED", "LOST"},
                {"STOPPED", "false", "PC_ENDED", "PC_ENDED"},
                {"STOPPED", "true", "PC_ENDED", "PC_ENDED"},
                {"RESTARTING", "false", "PC_ENDED", "PC_ENDED"},
                {"RESTARTING", "true", "PC_ENDED", "PC_ENDED"},
                {"UNKNOWN", "false", "ASK_AGAIN", "ASK_AGAIN"},
                {"UNKNOWN", "true", "ASK_AGAIN", "ASK_AGAIN"},
        };
        for (String[] row : table) {
            EngineState e = EngineState.valueOf(row[0]);
            boolean listed = Boolean.parseBoolean(row[1]);
            assertEquals(row[0] + " " + row[1] + " alive", row[2],
                    StreamEnd.judgeLost(true, true, e, listed, ALIVE, false).name());
            assertEquals(row[0] + " " + row[1] + " silent", row[3],
                    StreamEnd.judgeLost(true, true, e, listed, StreamEnd.ALIVE_MS + 1, false).name());
            assertEquals(row[0] + " " + row[1] + " never", row[3],
                    StreamEnd.judgeLost(true, true, e, listed, Long.MAX_VALUE, false).name());
            assertEquals(ASK_AGAIN, StreamEnd.judgeLost(true, false, e, listed, ALIVE, false));
            assertEquals(LOST, StreamEnd.judgeLost(false, true, e, listed, ALIVE, false));
            assertEquals(StreamEnd.judgeLost(true, true, e, listed, ALIVE, false),
                    StreamEnd.judgeLost(true, true, e, listed, ALIVE));
        }
        StreamEnd.Lost v = StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, ALIVE, false);
        assertEquals(PC_ENDED, v);
        assertEquals("home", outcome(v, EngineState.RUNNING, streaming()));
    }

    @Test
    public void theHostsOwnWordStillWins() {
        for (EngineState e : new EngineState[]{EngineState.STOPPED, EngineState.RESTARTING}) {
            StreamEnd.Lost v = StreamEnd.judgeLost(true, true, e, false, ALIVE, true);
            assertEquals(PC_ENDED, v);
            assertEquals("home", outcome(v, e, streaming()));
            assertEquals(PC_ENDED, StreamEnd.judgeLost(true, true, e, true, Long.MAX_VALUE, true));
        }
        assertEquals(ASK_AGAIN, StreamEnd.judgeLost(true, false, EngineState.RUNNING, false, ALIVE, true));
        assertEquals(ASK_AGAIN, StreamEnd.judgeLost(true, true, EngineState.UNKNOWN, false, ALIVE, true));
        assertEquals(LOST, StreamEnd.judgeLost(false, true, EngineState.STOPPED, false, ALIVE, true));
    }

    @Test
    public void aNetworkLostLongAgoIsNoReason() {
        long end = UNPLUG + StreamEnd.NET_LOST_MS;
        assertTrue(StreamEnd.boundNetworkLost(UNPLUG, PIN, end, end));
        assertFalse(StreamEnd.boundNetworkLost(UNPLUG, PIN, end + 1, end + 1));
        assertFalse(StreamEnd.boundNetworkLost(UNPLUG, PIN, UNPLUG + 600_000, UNPLUG + 600_000));
        assertEquals(30_000, StreamEnd.NET_LOST_MS);
        long later = UNPLUG + 120_000;
        StreamEnd.Lost v = StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, ALIVE,
                StreamEnd.boundNetworkLost(UNPLUG, PIN, later, later));
        assertEquals(PC_ENDED, v);
    }

    @Test
    public void aNetworkLostBeforeThisStreamBeganIsNoReason() {
        long newStart = UNPLUG + 12_000;
        long end = newStart + 20_000;
        assertFalse(StreamEnd.boundNetworkLost(UNPLUG, newStart, end, end));
        assertTrue(StreamEnd.boundNetworkLost(PIN, PIN, PIN + 10_000, PIN + 10_000));
        assertFalse(StreamEnd.boundNetworkLost(UNPLUG, -1, END, END));
    }

    @Test
    public void androidsWordOfTheLossMayComeAfterTheMinusOne() {
        assertTrue(StreamEnd.boundNetworkLost(END + 300, PIN, END, END + 400));
        assertFalse(StreamEnd.boundNetworkLost(END + 500, PIN, END, END + 400));
    }

    @Test
    public void withRecoveryOffItIsTheLostConnectionDialogNotHome() {
        Situation off = streaming();
        off.enabled = false;
        StreamEnd.Lost v = StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, ALIVE, true);
        assertEquals("dialog", outcome(v, EngineState.RUNNING, off));
    }
}

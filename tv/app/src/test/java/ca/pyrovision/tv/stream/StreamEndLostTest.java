package ca.pyrovision.tv.stream;

import org.junit.Test;

import ca.pyrovision.tv.link.EngineState;

import static ca.pyrovision.tv.stream.StreamEnd.Lost.ASK_AGAIN;
import static ca.pyrovision.tv.stream.StreamEnd.Lost.LOST;
import static ca.pyrovision.tv.stream.StreamEnd.Lost.PC_ENDED;
import static org.junit.Assert.assertEquals;

public class StreamEndLostTest {
    private static final long ALIVE = 1_100;
    private static final long SILENT = 10_000;

    @Test
    public void withoutPyrovisionHostItIsTheOldDialog() {
        assertEquals(LOST, StreamEnd.judgeLost(false, true, EngineState.RUNNING, false, ALIVE));
        assertEquals(LOST, StreamEnd.judgeLost(false, false, EngineState.UNKNOWN, false, ALIVE));
    }

    @Test
    public void noAnswerFromAfterTheEndYetAsksAgain() {
        assertEquals(ASK_AGAIN, StreamEnd.judgeLost(true, false, EngineState.RUNNING, false, ALIVE));
        assertEquals(ASK_AGAIN, StreamEnd.judgeLost(true, false, EngineState.STOPPED, false, ALIVE));
        assertEquals(ASK_AGAIN, StreamEnd.judgeLost(true, true, EngineState.UNKNOWN, false, ALIVE));
    }

    @Test
    public void thePcEndedItFromPyrovisionHostOrTheAppQuit() {
        assertEquals(PC_ENDED, StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, ALIVE));
        assertEquals(ASK_AGAIN, StreamEnd.judgeLost(true, true, EngineState.RUNNING, true, ALIVE));
    }

    @Test
    public void aLostNetworkKeepsItsDialog() {
        assertEquals(LOST, StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, SILENT));
        assertEquals(LOST, StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, Long.MAX_VALUE));
        assertEquals(LOST, StreamEnd.judgeLost(true, true, EngineState.UNREACHABLE, false, SILENT));
    }

    @Test
    public void anEngineThatStoppedOrRestartsEndedItWhateverTheSilence() {
        assertEquals(PC_ENDED, StreamEnd.judgeLost(true, true, EngineState.STOPPED, true, ALIVE));
        assertEquals(PC_ENDED, StreamEnd.judgeLost(true, true, EngineState.STOPPED, false, SILENT));
        assertEquals(PC_ENDED, StreamEnd.judgeLost(true, true, EngineState.RESTARTING, false, SILENT));
        assertEquals(PC_ENDED, StreamEnd.judgeLost(true, true, EngineState.UNREACHABLE, false, ALIVE));
    }

    @Test
    public void aliveMeansUpToThreeSeconds() {
        assertEquals(PC_ENDED, StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, StreamEnd.ALIVE_MS));
        assertEquals(LOST, StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, StreamEnd.ALIVE_MS + 1));
        assertEquals(LOST, StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, -5));
    }

    @Test
    public void minusOneIsMoonlightsLostConnection() {
        assertEquals(-1, StreamEnd.LOST_CONNECTION);
    }
}

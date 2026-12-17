package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.link.LinkModels.Status;

public class EngineStateTest {
    private static Status status(boolean running, String state) {
        Status s = new Status(false, running, null, null, null, Double.NaN, Double.NaN, "good");
        s.engineState = state;
        return s;
    }

    @Test
    public void fromTheHostsStatus() {
        assertEquals(EngineState.UNKNOWN, EngineState.of(null));
        assertEquals(EngineState.RUNNING, EngineState.of(status(true, "running")));
        assertEquals(EngineState.RUNNING, EngineState.of(status(true, null)));
        assertEquals(EngineState.RESTARTING, EngineState.of(status(false, "restarting")));
        assertEquals(EngineState.STOPPED, EngineState.of(status(false, "stopped")));
        assertEquals(EngineState.UNREACHABLE, EngineState.of(status(false, "unreachable")));
        assertEquals(EngineState.UNREACHABLE, EngineState.of(status(false, "sleeping")));
        assertEquals(EngineState.UNREACHABLE, EngineState.of(status(false, null)));
    }

    @Test
    public void downMeansItCantStreamAndIsntComingBack() {
        assertTrue(EngineState.STOPPED.down());
        assertTrue(EngineState.UNREACHABLE.down());
        assertFalse(EngineState.RESTARTING.down());
        assertFalse(EngineState.RUNNING.down());
        assertFalse(EngineState.UNKNOWN.down());
    }

    @Test
    public void parsedFromTheStatusJson() throws Exception {
        Status s = LinkJson.status(new org.json.JSONObject(
                "{\"streaming\":false,\"engine\":{\"running\":false,\"version\":null,\"state\":\"stopped\"},"
                        + "\"health\":\"unknown\"}"));
        assertEquals(EngineState.STOPPED, EngineState.of(s));
    }
}

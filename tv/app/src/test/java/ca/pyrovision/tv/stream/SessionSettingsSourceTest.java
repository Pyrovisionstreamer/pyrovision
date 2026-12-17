package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.pyrowave.CodecPlanner;

public class SessionSettingsSourceTest {
    @Test
    public void theKindHomeStartedOnDecides() {
        assertTrue(SessionSettings.desktopSource("display", "Desktop"));
        assertFalse(SessionSettings.desktopSource("program", "Desktop"));
        assertFalse(SessionSettings.desktopSource("app", "Desktop"));
        assertTrue(SessionSettings.desktopSource("screen", "Desktop"));
        assertTrue(SessionSettings.desktopSource("screen", "Steam Big Picture"));
    }

    @Test
    public void aReconnectBetweenTheScreenAndAMonitorKeepsItsPlan() {
        assertFalse(SessionSettings.restartSource("display", "screen", "Desktop").dropOverrides);
        assertFalse(SessionSettings.restartSource("screen", "display", "Desktop").dropOverrides);
        assertTrue(SessionSettings.restartSource("screen", "program", "Desktop").dropOverrides);
        assertEquals("screen", SessionSettings.restartSource("display", "screen", "Desktop").startKind);
    }

    @Test
    public void withoutAKindTheMoonlightAppDecides() {
        assertTrue(SessionSettings.desktopSource(null, "Desktop"));
        assertTrue(SessionSettings.desktopSource(null, "desktop"));
        assertTrue(SessionSettings.desktopSource(null, null));
        assertFalse(SessionSettings.desktopSource(null, "Steam Big Picture"));
    }

    static CodecPlanner.Plan plan(String preference, String startKind, String appName) {
        CodecPlanner.Inputs in = new CodecPlanner.Inputs();
        in.preference = preference;
        in.capable = true;
        in.ethernet = true;
        in.desktopSource = SessionSettings.desktopSource(startKind, appName);
        return CodecPlanner.plan(in);
    }

    @Test
    public void aReconnectAfterASwitchToADisplayPlansHevc() {
        assertTrue(plan("auto", "program", "Desktop").pyrowave());
        SessionSettings.RestartSource r = SessionSettings.restartSource("program", "display", "Desktop");
        assertEquals("display", r.startKind);
        assertTrue(r.dropOverrides);
        CodecPlanner.Plan p = plan("auto", r.startKind, "Desktop");
        assertEquals(CodecPlanner.Codec.HEVC, p.codec);
        assertTrue(plan("pyrowave", r.startKind, "Desktop").pyrowave());
        SessionSettings.RestartSource again = SessionSettings.restartSource(r.startKind, "display", "Desktop");
        assertEquals("display", again.startKind);
        assertFalse(again.dropOverrides);
    }

    @Test
    public void aReconnectAfterASwitchToAProgramPlansPyroWave() {
        assertFalse(plan("auto", "display", "Desktop").pyrowave());
        SessionSettings.RestartSource r = SessionSettings.restartSource("display", "program", "Desktop");
        assertEquals("program", r.startKind);
        assertTrue(r.dropOverrides);
        assertTrue(plan("auto", r.startKind, "Desktop").pyrowave());
    }

    @Test
    public void overridesStayWhenTheReconnectStaysOnTheSameSideOfTheRule() {
        assertFalse(SessionSettings.restartSource("program", "program", "Desktop").dropOverrides);
        assertFalse(SessionSettings.restartSource("display", "display", "Desktop").dropOverrides);
        SessionSettings.RestartSource app = SessionSettings.restartSource("app", "program", "Desktop");
        assertEquals("program", app.startKind);
        assertFalse(app.dropOverrides);
        assertFalse(SessionSettings.restartSource(null, "display", "Desktop").dropOverrides);
        assertTrue(SessionSettings.restartSource(null, "program", "Desktop").dropOverrides);
        assertTrue(SessionSettings.restartSource(null, "display", "Steam Big Picture").dropOverrides);
    }

    @Test
    public void anUnknownShownSourceKeepsWhatTheStreamStartedOn() {
        SessionSettings.RestartSource r = SessionSettings.restartSource("program", null, "Desktop");
        assertEquals("program", r.startKind);
        assertFalse(r.dropOverrides);
        SessionSettings.RestartSource none = SessionSettings.restartSource(null, null, "Desktop");
        assertNull(none.startKind);
        assertFalse(none.dropOverrides);
    }
}

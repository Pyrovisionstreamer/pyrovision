package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.net.ConnectException;
import java.net.SocketTimeoutException;

import ca.pyrovision.tv.stream.SourcePick.Miss;

import ca.pyrovision.tv.link.LaunchTracker.Phase;
import ca.pyrovision.tv.link.LinkModels.Launch;
import ca.pyrovision.tv.link.LinkModels.SelectResult;
import ca.pyrovision.tv.link.LinkModels.SourceRef;

public class LaunchTrackerTest {
    private static Launch launch(String id, String state, String message, long elapsed) {
        return new Launch(id, "Steam", state, message, elapsed);
    }

    private static SelectResult accepted(String id) {
        return new SelectResult(null, launch(id, Launch.STARTING, null, 0));
    }

    @Test
    public void idleIgnoresEverything() {
        LaunchTracker t = new LaunchTracker();
        assertFalse(t.onLaunch(launch("app:1", Launch.FAILED, "old", 9)));
        assertEquals(Phase.IDLE, t.phase());
        assertFalse(t.busy());
    }

    @Test
    public void select200IsReadyAtOnce() {
        LaunchTracker t = new LaunchTracker();
        t.begin("app:1", "Steam");
        assertEquals(Phase.SELECTING, t.phase());
        assertTrue(t.busy());
        assertTrue(t.onSelected("app:1", new SelectResult(new SourceRef("program", "win:1"), null)));
        assertEquals(Phase.READY, t.phase());
    }

    @Test
    public void select202ThenStatusThenReady() {
        LaunchTracker t = new LaunchTracker();
        t.begin("app:1", "Steam");
        assertTrue(t.onSelected("app:1", accepted("app:1")));
        assertEquals(Phase.STARTING, t.phase());
        assertTrue(t.onLaunch(launch("app:1", Launch.STARTING, null, 12)));
        assertEquals(12, t.elapsedS());
        assertFalse(t.onLaunch(launch("app:1", Launch.STARTING, null, 12)));
        assertTrue(t.onLaunch(launch("app:1", Launch.READY, null, 14)));
        assertEquals(Phase.READY, t.phase());
        assertFalse(t.busy());
    }

    @Test
    public void failureCarriesTheMessage() {
        LaunchTracker t = new LaunchTracker();
        t.begin("app:1", "Steam");
        t.onSelected("app:1", accepted("app:1"));
        assertTrue(t.onLaunch(launch("app:1", Launch.FAILED, "Steam did not open a window within 60 s", 60)));
        assertEquals(Phase.FAILED, t.phase());
        assertEquals("Steam did not open a window within 60 s", t.message());
        t.clear();
        assertEquals(Phase.IDLE, t.phase());
        assertNull(t.appId());
    }

    @Test
    public void staleReportsBeforeTheAnswerAreIgnored() {
        LaunchTracker t = new LaunchTracker();
        t.begin("app:1", "Steam");
        assertFalse(t.onLaunch(launch("app:1", Launch.FAILED, "old failure", 60)));
        assertEquals(Phase.SELECTING, t.phase());
        t.onSelected("app:1", accepted("app:1"));
        assertEquals(Phase.STARTING, t.phase());
        assertNull(t.message());
    }

    @Test
    public void anotherAppsLaunchIsIgnored() {
        LaunchTracker t = new LaunchTracker();
        t.begin("app:1", "Steam");
        t.onSelected("app:1", accepted("app:1"));
        assertFalse(t.onLaunch(launch("app:2", Launch.FAILED, "someone else's", 3)));
        assertFalse(t.onSelected("app:2", accepted("app:2")));
        assertEquals(Phase.STARTING, t.phase());
    }

    @Test
    public void aNewerSelectReplacesTheOldOne() {
        LaunchTracker t = new LaunchTracker();
        t.begin("app:1", "Steam");
        t.begin("app:2", "Firefox");
        assertFalse(t.onSelected("app:1", accepted("app:1")));
        assertEquals(Phase.SELECTING, t.phase());
        assertEquals("Firefox", t.name());
    }

    @Test
    public void selectErrorFails() {
        LaunchTracker t = new LaunchTracker();
        t.begin("app:1", "Steam");
        assertTrue(t.onSelectFailed("app:1", new LinkException(409, "conflict", "HDMI-A-1 is asleep"), true));
        assertEquals(Phase.FAILED, t.phase());
        assertEquals("HDMI-A-1 is asleep", t.message());
        assertEquals(Miss.NONE, t.miss());
        assertFalse(t.onSelectFailed("app:1", new ConnectException(), true));
    }

    @Test
    public void readyAfterFailureNeedsANewSelect() {
        LaunchTracker t = new LaunchTracker();
        t.begin("app:1", "Steam");
        t.onSelected("app:1", accepted("app:1"));
        t.onLaunch(launch("app:1", Launch.FAILED, "no window", 60));
        assertFalse(t.onLaunch(launch("app:1", Launch.READY, null, 61)));
        assertEquals(Phase.FAILED, t.phase());
    }

    @Test
    public void anUnreachableHostIsToldApartUntilTheNextPick() {
        LaunchTracker t = new LaunchTracker();
        t.begin("a1", "Balatro");
        assertTrue(t.onSelectFailed("a1", new ConnectException("Failed to connect to /192.0.2.1:47970"), true));
        assertEquals(Miss.NO_HOST, t.miss());
        assertNull(t.message());
        t.begin("a1", "Balatro");
        assertEquals(Miss.NONE, t.miss());
        t.onSelectFailed("a1", new SocketTimeoutException("timeout"), true);
        assertEquals(Miss.LATE, t.miss());
        assertNull(t.message());
        t.begin("a1", "Balatro");
        t.onSelectFailed("a1", new LinkException(404, "not_found", "Unknown app"), true);
        assertEquals(Miss.NONE, t.miss());
        assertNull("the TV has its own words for a closed app", t.message());
    }

    @Test
    public void anotherKeyIsToldApart() {
        LaunchTracker t = new LaunchTracker();
        t.begin("a1", "Balatro");
        javax.net.ssl.SSLHandshakeException e = new javax.net.ssl.SSLHandshakeException("bad key");
        e.initCause(new LinkTls.PinMismatch("not pinned"));
        t.onSelectFailed("a1", LinkTls.classify(e, "192.0.2.80:47970"), true);
        assertEquals(Miss.OTHER_KEY, t.miss());
        assertNull(t.message());
    }
}

package ca.pyrovision.tv.core.nvstream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;

import ca.pyrovision.tv.core.nvstream.http.HostHttpResponseException;
import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;
import ca.pyrovision.tv.stream.StreamRecovery;
import ca.pyrovision.tv.stream.StreamRecovery.Series;
import ca.pyrovision.tv.stream.StreamRecovery.Situation;
import ca.pyrovision.tv.stream.StreamRecovery.Verdict;

public class NvConnectionStartRefusedTest {
    private static final String LOCKED = "The PC is locked. Unlock it at the PC to stream.";
    private static final long T0 = 1_000_000L;

    @Test
    public void a412FromLaunchIsThePcLock() {
        assertEquals(List.of("pcLockedRefused " + LOCKED, "stageFailed Desktop 0 412"),
                refused(false, 412, LOCKED));
    }

    @Test
    public void a412FromAResumeIsThePcLock() {
        assertEquals(List.of("pcLockedRefused " + LOCKED, "stageFailed Desktop 0 412"),
                refused(true, 412, LOCKED));
    }

    @Test
    public void otherCodesAreNotThePcLock() {
        assertEquals(List.of("gpuMemoryRefused out of memory", "stageFailed Desktop 0 507"),
                refused(false, 507, "out of memory"));
        assertEquals("resumeOnlyRefused", refused(true, 423, "ended").get(0).split(" ")[0]);
        for (int code : new int[]{400, 401, 403, 404, 409, 410, 413, 423, 470, 500, 503, 525, 599}) {
            List<String> heard = refused(false, code, "no");
            assertEquals(String.valueOf(code), List.of(
                    "displayMessage " + new HostHttpResponseException(code, "no").getMessage(),
                    "stageFailed Desktop 0 " + code), heard);
        }
        for (int code : new int[]{400, 401, 409, 413, 500, 503, 507, 599}) {
            for (String e : refused(true, code, "no")) {
                assertFalse(code + ": " + e, e.startsWith("pcLockedRefused"));
            }
        }
    }

    @Test
    public void aLockedStartDoesNotReconnect() {
        Series carried = new Series(T0, 2, 1);
        assertEquals(Verdict.NOT_LOST, StreamRecovery.afterStartFailure(
                StreamRecovery.transientStart("Desktop", 0, 412), streaming(), carried, T0 + 3_000));
        int http = MoonBridge.ML_PORT_FLAG_TCP_47984 | MoonBridge.ML_PORT_FLAG_TCP_47989;
        assertEquals(Verdict.RECONNECT, StreamRecovery.afterStartFailure(
                StreamRecovery.transientStart("Desktop", http, 0), streaming(), carried, T0 + 3_000));
    }

    @Test
    public void gameDropsAReconnectOnTheLock() throws Exception {
        String game = read("java/ca/pyrovision/tv/core/Game.java");
        int at = game.indexOf("private void pyroPcLockedFailure()");
        assertTrue(at > 0);
        String body = game.substring(at, game.indexOf("\n    }\n", at));
        assertTrue(body, body.contains("pyroRestartIntent = null;"));
        assertTrue(body, body.contains("false, this::finish);"));
        assertNotEquals(-1, game.indexOf("public void pcLockedRefused(String hostMessage)"));
        int recover = game.indexOf("private boolean pyroRecoverAfterStartFailure(");
        assertTrue(recover > 0);
        String guard = game.substring(recover, game.indexOf("return false;", recover));
        assertTrue(guard, guard.contains("|| pyroPcLocked ||"));
    }

    private static Situation streaming() {
        Situation s = new Situation();
        s.enabled = true;
        s.streamed = true;
        return s;
    }

    private static List<String> refused(boolean resumeOnly, int code, String message) {
        Recorder r = new Recorder();
        NvConnection.startRefused("Desktop", resumeOnly, new HostHttpResponseException(code, message), r);
        return r.heard;
    }

    private static String read(String path) throws Exception {
        for (String p : new String[]{"src/main", "app/src/main", "tv/app/src/main"}) {
            File f = new File(p, path);
            if (f.isFile()) return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
        }
        throw new AssertionError("can't find " + path + " from " + new File(".").getAbsolutePath());
    }

    private static final class Recorder implements NvConnectionListener {
        final List<String> heard = new ArrayList<>();

        @Override public void stageStarting(String stage) { heard.add("stageStarting " + stage); }
        @Override public void stageComplete(String stage) { heard.add("stageComplete " + stage); }
        @Override public void stageFailed(String stage, int portFlags, int errorCode) {
            heard.add("stageFailed " + stage + " " + portFlags + " " + errorCode);
        }
        @Override public void connectionStarted() { heard.add("connectionStarted"); }
        @Override public void connectionTerminated(int errorCode) { heard.add("connectionTerminated " + errorCode); }
        @Override public void connectionStatusUpdate(int connectionStatus) {}
        @Override public void displayMessage(String message) { heard.add("displayMessage " + message); }
        @Override public void displayTransientMessage(String message) { heard.add("displayTransientMessage " + message); }
        @Override public void rumble(short controllerNumber, short lowFreqMotor, short highFreqMotor) {}
        @Override public void rumbleTriggers(short controllerNumber, short leftTrigger, short rightTrigger) {}
        @Override public void setHdrMode(boolean enabled, byte[] hdrMetadata) {}
        @Override public void setMotionEventState(short controllerNumber, byte motionType, short reportRateHz) {}
        @Override public void setControllerLED(short controllerNumber, byte r, byte g, byte b) {}
        @Override public void gpuMemoryRefused(String hostMessage) { heard.add("gpuMemoryRefused " + hostMessage); }
        @Override public void pcLockedRefused(String hostMessage) { heard.add("pcLockedRefused " + hostMessage); }
        @Override public void resumeOnlyRefused(String why) { heard.add("resumeOnlyRefused " + why); }
    }
}

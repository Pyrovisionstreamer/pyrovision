package ca.pyrovision.tv.stream;

import android.view.KeyEvent;

import org.junit.Test;

import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;
import ca.pyrovision.tv.link.EngineState;

import static ca.pyrovision.tv.stream.StreamRecovery.End;
import static ca.pyrovision.tv.stream.StreamRecovery.Next;
import static ca.pyrovision.tv.stream.StreamRecovery.Probe;
import static ca.pyrovision.tv.stream.StreamRecovery.Series;
import static ca.pyrovision.tv.stream.StreamRecovery.Situation;
import static ca.pyrovision.tv.stream.StreamRecovery.Verdict;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class StreamRecoveryTest {
    private static final long T0 = 1_000_000;
    private static final int HTTP_PORTS = MoonBridge.ML_PORT_FLAG_TCP_47984 | MoonBridge.ML_PORT_FLAG_TCP_47989;
    private static final int RTSP_PORTS = 0x0001 | 0x0100;

    private static Situation streaming() {
        Situation s = new Situation();
        s.enabled = true;
        s.streamed = true;
        return s;
    }

    private static Verdict lost(int code, Situation s) {
        return StreamRecovery.afterLoss(code, s, Series.begin(T0), T0);
    }

    @Test
    public void everyCodeHasItsEnd() {
        assertEquals(End.PC_ENDED, StreamRecovery.classify(MoonBridge.ML_ERROR_GRACEFUL_TERMINATION));
        assertEquals(End.OUT_OF_MEMORY, StreamRecovery.classify(0x8007000E));
        assertEquals(End.DECODER, StreamRecovery.classify(DecoderRecovery.CLIENT_ERROR_DECODER));
        assertEquals(End.NO_START, StreamRecovery.classify(MoonBridge.ML_ERROR_NO_VIDEO_TRAFFIC));
        assertEquals(End.NO_START, StreamRecovery.classify(MoonBridge.ML_ERROR_NO_VIDEO_FRAME));
        assertEquals(End.NO_START, StreamRecovery.classify(MoonBridge.ML_ERROR_UNEXPECTED_EARLY_TERMINATION));
        assertEquals(End.PC_ERROR, StreamRecovery.classify(MoonBridge.ML_ERROR_PROTECTED_CONTENT));
        assertEquals(End.PC_ERROR, StreamRecovery.classify(MoonBridge.ML_ERROR_FRAME_CONVERSION));
        assertEquals(End.LOST, StreamRecovery.classify(-1));
        for (int e : new int[]{32, 99, 100, 101, 102, 103, 104, 107, 110, 111, 112, 113}) {
            assertEquals("errno " + e, End.LOST, StreamRecovery.classify(e));
        }
        for (int c : new int[]{1, 2, 13, 105, 0x0101, 0x0200, 0x80004005, 0x800e9403, 404, 503, -2, -105}) {
            assertEquals("code " + c, End.PC_ERROR, StreamRecovery.classify(c));
        }
    }

    @Test
    public void row1_thePcEndedItWithItsReasonNeverReconnects() {
        assertEquals(Verdict.NOT_LOST, lost(MoonBridge.ML_ERROR_GRACEFUL_TERMINATION, streaming()));
    }

    @Test
    public void row2_aPcEndWithoutAReasonGoesHomeBeforeRecoveryIsAsked() {
        assertEquals(StreamEnd.Lost.PC_ENDED, StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, 1_100));
        assertEquals(StreamEnd.Lost.PC_ENDED, StreamEnd.judgeLost(true, true, EngineState.STOPPED, false, 10_000));
        assertEquals(StreamEnd.Lost.PC_ENDED, StreamEnd.judgeLost(true, true, EngineState.RESTARTING, true, 10_000));
        assertEquals(StreamEnd.Lost.LOST, StreamEnd.judgeLost(true, true, EngineState.RUNNING, false, 10_000));
        assertEquals(Verdict.RECONNECT, lost(-1, streaming()));
    }

    @Test
    public void row3_endForEveryoneFromThisDeviceNeverReconnects() {
        Situation s = streaming();
        s.userEnding = true;
        assertEquals(Verdict.USER_ENDED, lost(-1, s));
        assertEquals(Verdict.USER_ENDED, lost(104, s));
        assertEquals(Verdict.NOT_LOST, lost(0, s));
    }

    @Test
    public void row4_theHostStoppingTheEngineNeverReconnects() {
        assertEquals(Verdict.NOT_LOST, lost(0, streaming()));
        assertTrue(StreamRecovery.trustHostEnd(EngineState.STOPPED, true));
        assertTrue(StreamRecovery.trustHostEnd(EngineState.RESTARTING, true));
        Situation s = streaming();
        s.engineDown = true;
        assertEquals(Verdict.RECONNECT, lost(-1, s));
        assertEquals(Next.PC_ENDED, StreamRecovery.afterProbe(Probe.ENGINE_DOWN, Series.begin(T0).tried(), T0));
        assertEquals(Next.PC_ENDED, StreamRecovery.afterProbe(StreamRecovery.probe(true, 0, 881), Series.begin(T0).tried(), T0));
    }

    @Test
    public void row4b_aStaleHostUnreachableDoesntEndTheStreamOverTheChecks() {
        assertFalse(StreamRecovery.trustHostEnd(EngineState.UNREACHABLE, true));
        assertTrue(StreamRecovery.trustHostEnd(EngineState.UNREACHABLE, false));
        assertEquals(Next.RESTART, StreamRecovery.afterProbe(Probe.READY, Series.begin(T0).tried(), T0 + 500));
    }

    @Test
    public void row4c_thePcRefusingTheResumeAfterItsOwnEndGoesHome() {
        assertEquals(StreamRecovery.ResumeRefusal.ENDED_BY_PC,
                StreamRecovery.resumeRefusal(StreamRecovery.RESUME_ENDED_STATUS, StreamRecovery.RESUME_ENDED_MESSAGE));
        assertEquals(423, StreamRecovery.RESUME_ENDED_STATUS);
        assertEquals(StreamRecovery.ResumeRefusal.ENDED_BY_PC, StreamRecovery.resumeRefusal(423, null));
        assertEquals(StreamRecovery.ResumeRefusal.APP_CLOSED, StreamRecovery.resumeRefusal(503, "No running app to resume"));
        assertEquals(StreamRecovery.ResumeRefusal.OTHER,
                StreamRecovery.resumeRefusal(503, "Failed to compose the Linux private streaming displays"));
        assertEquals(StreamRecovery.ResumeRefusal.OTHER, StreamRecovery.resumeRefusal(503, null));
        assertEquals(StreamRecovery.ResumeRefusal.OTHER, StreamRecovery.resumeRefusal(410, "App terminated."));
        assertEquals(StreamRecovery.ResumeRefusal.OTHER, StreamRecovery.resumeRefusal(403, "A paired TLS client identity is required"));
        assertEquals(StreamRecovery.ResumeRefusal.OTHER, StreamRecovery.resumeRefusal(409, "Virtual display client limit reached"));
    }

    @Test
    public void row4d_onlyARecoverysResumeCarriesTheMarker() {
        assertEquals("&pyrovision_reconnect=1", StreamRecovery.markerQuery(true, "resume"));
        assertEquals("", StreamRecovery.markerQuery(true, "launch"));
        assertEquals("", StreamRecovery.markerQuery(false, "resume"));
        assertEquals("", StreamRecovery.markerQuery(false, "launch"));
    }

    @Test
    public void row5_theUsersBackNeverReconnects() {
        Situation s = streaming();
        s.userEnding = true;
        assertEquals(Verdict.USER_ENDED, lost(-1, s));
        assertEquals(Verdict.USER_ENDED, lost(StreamRecovery.ENETUNREACH, s));
        assertEquals(Verdict.NOT_LOST, StreamRecovery.afterStartFailure(
                StreamRecovery.transientStart("Desktop", 0, 0), s, Series.begin(T0), T0));
        assertEquals(Verdict.USER_ENDED, StreamRecovery.afterStartFailure(true, s, Series.begin(T0), T0));
    }

    @Test
    public void row6_theUsersEndStreamNeverReconnects() {
        Situation s = streaming();
        s.userEnding = true;
        assertEquals(Verdict.USER_ENDED, lost(-1, s));
        Situation leave = streaming();
        leave.userEnding = true;
        assertEquals(Verdict.USER_ENDED, lost(110, leave));
    }

    @Test
    public void row7_noReconnectOnceThePairingIsGone() {
        Situation s = streaming();
        s.unpaired = true;
        assertEquals(Verdict.UNPAIRED, lost(-1, s));
        assertEquals(Probe.NOT_PAIRED, StreamRecovery.probe(false, 0, 7));
        assertEquals(Probe.NOT_PAIRED, StreamRecovery.refused(401));
        assertEquals(Probe.NOT_PAIRED, StreamRecovery.refused(403));
        assertEquals(Next.UNPAIRED, StreamRecovery.afterProbe(Probe.NOT_PAIRED, Series.begin(T0).tried(), T0));
        assertFalse(StreamRecovery.transientStart("Desktop", 0, 403));
        assertFalse(StreamRecovery.transientStart("Desktop", 0, 0));
    }

    @Test
    public void row8_noReconnectInTheBackgroundOrWithTheTvAsleep() {
        Situation s = streaming();
        s.away = true;
        assertEquals(Verdict.AWAY, lost(-1, s));
        assertEquals(Verdict.AWAY, StreamRecovery.afterStartFailure(true, s, Series.begin(T0), T0));
    }

    @Test
    public void row9_theToggleOffKeepsTheOldDialog() {
        Situation s = streaming();
        s.enabled = false;
        assertEquals(Verdict.OFF, lost(-1, s));
        assertEquals(Verdict.OFF, lost(StreamRecovery.ETIMEDOUT, s));
        assertEquals(Verdict.OFF, StreamRecovery.afterStartFailure(true, s, Series.begin(T0), T0));
    }

    @Test
    public void row10_theToggleIsOnByDefault() {
        assertTrue(StreamRecovery.PREF_DEFAULT);
        assertEquals("pyro_auto_reconnect", StreamRecovery.PREF_KEY);
    }

    @Test
    public void row11_outOfGraphicsMemoryNeverReconnects() {
        assertEquals(Verdict.NOT_LOST, lost(GpuMemory.TERMINATED, streaming()));
        Situation s = streaming();
        s.outOfMemory = true;
        assertEquals(Verdict.OUT_OF_MEMORY, lost(-1, s));
        assertFalse(StreamRecovery.transientStart("Desktop", 0, GpuMemory.LAUNCH_REFUSED));
    }

    @Test
    public void row12_thisDevicesDecoderNeverReconnects() {
        assertEquals(Verdict.NOT_LOST, lost(DecoderRecovery.CLIENT_ERROR_DECODER, streaming()));
        assertFalse(StreamRecovery.transientStart("video stream establishment", RTSP_PORTS, -1));
    }

    @Test
    public void row13_aStreamThatNeverStartedKeepsItsDialog() {
        for (int c : new int[]{MoonBridge.ML_ERROR_NO_VIDEO_TRAFFIC, MoonBridge.ML_ERROR_NO_VIDEO_FRAME,
                MoonBridge.ML_ERROR_UNEXPECTED_EARLY_TERMINATION}) {
            assertEquals(Verdict.NOT_LOST, lost(c, streaming()));
        }
        Situation s = streaming();
        s.streamed = false;
        assertEquals(Verdict.NEVER_STREAMED, lost(-1, s));
    }

    @Test
    public void row14_thePcsErrorsKeepTheirDialog() {
        assertEquals(Verdict.NOT_LOST, lost(MoonBridge.ML_ERROR_PROTECTED_CONTENT, streaming()));
        assertEquals(Verdict.NOT_LOST, lost(MoonBridge.ML_ERROR_FRAME_CONVERSION, streaming()));
        assertEquals(Verdict.NOT_LOST, lost(0x80004005, streaming()));
    }

    @Test
    public void row15_anotherReconnectAlreadyLeavingWins() {
        Situation s = streaming();
        s.otherRestart = true;
        assertEquals(Verdict.OTHER_RESTART, lost(-1, s));
        s.userEnding = true;
        assertEquals(Verdict.OTHER_RESTART, lost(-1, s));
    }

    @Test
    public void row16_aLostNetworkReconnects() {
        assertEquals(Verdict.RECONNECT, lost(-1, streaming()));
        for (int e : StreamRecovery.SOCKET_ERRORS) {
            assertEquals("errno " + e, Verdict.RECONNECT, lost(e, streaming()));
        }
    }

    @Test
    public void triesStartWithinTheGraceWhenEachFailsAtOnce() {
        Series s = Series.begin(T0);
        long now = T0;
        long[] starts = new long[StreamRecovery.MAX_TRIES];
        for (int i = 0; i < StreamRecovery.MAX_TRIES; i++) {
            long wait = s.nextWait(now);
            assertTrue("try " + (i + 1), wait > 0);
            now += wait;
            starts[i] = now - T0;
            assertTrue(s.checkBudgetMs(now) >= StreamRecovery.MIN_CHECK_MS);
            now += 20;
            s = s.tried();
            Next expected = i < StreamRecovery.MAX_TRIES - 1 ? Next.WAIT : Next.GIVE_UP;
            assertEquals("after try " + (i + 1), expected, StreamRecovery.afterProbe(Probe.UNREACHABLE, s, now));
        }
        assertEquals(500, starts[0]);
        assertEquals(1_500, starts[1]);
        assertEquals(3_000, starts[2]);
        assertEquals(5_000, starts[3]);
        assertEquals(7_500, starts[4]);
        assertTrue(starts[4] <= StreamRecovery.WINDOW_MS);
        assertEquals(-1, s.nextWait(now));
        assertEquals(Next.GIVE_UP, StreamRecovery.afterProbe(Probe.UNREACHABLE, s, now));
    }

    @Test
    public void aBrokenPathStillGetsEveryCheck() {
        Series s = Series.begin(T0);
        long now = T0;
        int tries = 0;
        long wait;
        while ((wait = s.nextWait(now)) >= 0) {
            now += wait;
            assertTrue(now - T0 <= StreamRecovery.WINDOW_MS - StreamRecovery.MIN_CHECK_MS);
            assertEquals(StreamRecovery.CHECK_CONNECT_MS, s.checkConnectMs(now));
            now += s.checkConnectMs(now);
            s = s.tried();
            tries++;
        }
        assertEquals(StreamRecovery.MAX_TRIES, tries);
        assertTrue(now - T0 <= StreamRecovery.WINDOW_MS);
    }

    @Test
    public void aCheckNeverOutlastsTheWindow() {
        Series s = Series.begin(T0);
        long now = T0;
        long wait;
        int tries = 0;
        while ((wait = s.nextWait(now)) >= 0) {
            now += wait;
            now += s.checkBudgetMs(now);
            assertTrue(now - T0 <= StreamRecovery.WINDOW_MS);
            s = s.tried();
            tries++;
        }
        assertEquals(1, tries);
        assertEquals(T0 + StreamRecovery.WINDOW_MS, now);
        Series late = new Series(T0, 4, 0);
        assertEquals(2_500, late.checkBudgetMs(T0 + 7_500));
        assertEquals(StreamRecovery.CHECK_CONNECT_MS, late.checkConnectMs(T0 + 7_500));
        assertEquals(600, late.checkConnectMs(T0 + 9_400));
        assertEquals(0, late.checkBudgetMs(T0 + 11_000));
        assertEquals(1, late.checkConnectMs(T0 + 11_000));
    }

    @Test
    public void aCheckThatRanLateIsFollowedAtOnce() {
        Series s = new Series(T0, 2, 0);
        assertEquals(0, s.nextWait(T0 + 4_000));
        assertEquals(500, s.nextWait(T0 + 2_500));
    }

    @Test
    public void theWindowIsInclusiveAndTheClockMustNotRunBackwards() {
        Series s = new Series(T0, 4, 0);
        assertEquals(0, s.nextWait(T0 + StreamRecovery.WINDOW_MS - StreamRecovery.MIN_CHECK_MS));
        assertEquals(-1, s.nextWait(T0 + StreamRecovery.WINDOW_MS - StreamRecovery.MIN_CHECK_MS + 1));
        assertEquals(-1, Series.begin(T0).nextWait(T0 - 1));
        assertEquals(-1, new Series(T0, StreamRecovery.MAX_TRIES, 0).nextWait(T0));
    }

    @Test
    public void aSpentSeriesNoLongerReconnects() {
        Series spent = new Series(T0, 1, 0);
        assertEquals(Verdict.SPENT, StreamRecovery.afterLoss(-1, streaming(), spent, T0 + 11_000));
        assertEquals(Verdict.SPENT, StreamRecovery.afterStartFailure(true, streaming(), spent, T0 + 11_000));
        assertEquals(Verdict.SPENT, StreamRecovery.afterLoss(-1, streaming(), null, T0));
    }

    @Test
    public void restartsAreBounded() {
        Series s = Series.begin(T0).tried();
        assertEquals(Next.RESTART, StreamRecovery.afterProbe(Probe.READY, s, T0 + 500));
        s = s.restarted();
        assertEquals(Next.RESTART, StreamRecovery.afterProbe(Probe.READY, s.tried(), T0 + 3_000));
        s = s.restarted();
        assertFalse(s.mayRestart());
        assertEquals(Next.GIVE_UP, StreamRecovery.afterProbe(Probe.READY, s.tried(), T0 + 5_000));
        assertEquals(StreamRecovery.MAX_RESTARTS, s.restarts);
    }

    @Test
    public void theLastChecksAnswerIsUsed() {
        Series s = new Series(T0, 5, 0);
        assertEquals(Next.RESTART, StreamRecovery.afterProbe(Probe.READY, s, T0 + StreamRecovery.WINDOW_MS));
    }

    @Test
    public void aStreamThatDropsAgainSoonGoesOnWithItsSeries() {
        Series carried = new Series(T0, 3, 1);
        long connected = T0 + 4_000;
        Series s = Series.onLoss(carried, connected, connected + 5_000);
        assertEquals(carried.since, s.since);
        assertEquals(3, s.tries);
        assertEquals(Verdict.SPENT, StreamRecovery.afterLoss(-1, streaming(), s, connected + 7_000));
        assertEquals(carried.since, Series.onLoss(carried, -1, T0 + 6_000).since);
        long later = connected + StreamRecovery.STABLE_MS;
        Series fresh = Series.onLoss(carried, connected, later);
        assertEquals(later, fresh.since);
        assertEquals(0, fresh.tries);
        assertEquals(0, fresh.restarts);
        assertEquals(Verdict.RECONNECT, StreamRecovery.afterLoss(-1, streaming(), fresh, later));
        assertEquals(T0 + 9, Series.onLoss(null, T0, T0 + 9).since);
    }

    @Test
    public void whatACheckFinds() {
        assertEquals(Probe.READY, StreamRecovery.probe(true, 881, 881));
        assertEquals(Probe.NOT_RUNNING, StreamRecovery.probe(true, 0, 881));
        assertEquals(Probe.NOT_RUNNING, StreamRecovery.probe(true, -1, 881));
        assertEquals(Probe.OTHER_APP, StreamRecovery.probe(true, 12, 881));
        assertEquals(Probe.NOT_PAIRED, StreamRecovery.probe(false, 881, 881));
        assertEquals(Probe.REFUSED, StreamRecovery.refused(503));
        assertEquals(Probe.REFUSED, StreamRecovery.refused(500));
    }

    @Test
    public void whatFollowsACheck() {
        Series s = Series.begin(T0).tried();
        assertEquals(Next.RESTART, StreamRecovery.afterProbe(Probe.READY, s, T0 + 500));
        assertEquals(Next.WAIT, StreamRecovery.afterProbe(Probe.UNREACHABLE, s, T0 + 500));
        assertEquals(Next.PC_ENDED, StreamRecovery.afterProbe(Probe.NOT_RUNNING, s, T0 + 500));
        assertEquals(Next.PC_ENDED, StreamRecovery.afterProbe(Probe.OTHER_APP, s, T0 + 500));
        assertEquals(Next.REFUSED, StreamRecovery.afterProbe(Probe.REFUSED, s, T0 + 500));
    }

    @Test
    public void transientStartFailures() {
        assertTrue(StreamRecovery.transientStart("Desktop", HTTP_PORTS, 0));
        assertTrue(StreamRecovery.transientStart("RTSP handshake", RTSP_PORTS, StreamRecovery.ETIMEDOUT));
        assertTrue(StreamRecovery.transientStart("control stream establishment", RTSP_PORTS, -1));
        assertTrue(StreamRecovery.transientStart("audio stream establishment", RTSP_PORTS, StreamRecovery.ECONNREFUSED));
        assertFalse(StreamRecovery.transientStart("RTSP handshake", RTSP_PORTS, 404));
        assertFalse(StreamRecovery.transientStart("RTSP handshake", RTSP_PORTS, 503));
        assertFalse(StreamRecovery.transientStart("Desktop", 0, 503));
        assertFalse(StreamRecovery.transientStart("Desktop", 0, 470));
        assertFalse(StreamRecovery.transientStart("Desktop", HTTP_PORTS, 401));
        assertFalse(StreamRecovery.transientStart("RTSP handshake", 0, StreamRecovery.ETIMEDOUT));
        assertFalse(StreamRecovery.transientStart(null, RTSP_PORTS, -1));
        assertFalse(StreamRecovery.transientStart("Video stream establishment", RTSP_PORTS, StreamRecovery.ETIMEDOUT));
    }

    @Test
    public void aReconnectsStartThatCouldntReachThePcGoesOn() {
        Series carried = new Series(T0, 2, 1);
        assertEquals(Verdict.RECONNECT, StreamRecovery.afterStartFailure(true, streaming(), carried, T0 + 3_000));
        assertEquals(Verdict.NOT_LOST, StreamRecovery.afterStartFailure(false, streaming(), carried, T0 + 3_000));
    }

    @Test
    public void backLeavesARecoveryWhenTheMenuWasOpenAtTheDrop() {
        assertEquals(StreamRecovery.Key.CONSUME, StreamRecovery.key(true, KeyEvent.KEYCODE_BACK, KeyEvent.ACTION_DOWN));
        assertEquals(StreamRecovery.Key.LEAVE, StreamRecovery.key(true, KeyEvent.KEYCODE_BACK, KeyEvent.ACTION_UP));
        assertFalse(InputCapture.captures(false, false, true, false));
    }

    @Test
    public void backLeavesARecoveryWhenACardWasOpenAtTheDrop() {
        assertEquals(StreamRecovery.Key.LEAVE, StreamRecovery.key(true, KeyEvent.KEYCODE_BACK, KeyEvent.ACTION_UP));
        assertEquals(StreamRecovery.Key.LEAVE, StreamRecovery.key(true, KeyEvent.KEYCODE_ESCAPE, KeyEvent.ACTION_UP));
        assertEquals(StreamRecovery.Key.CONSUME, StreamRecovery.key(true, KeyEvent.KEYCODE_ESCAPE, KeyEvent.ACTION_DOWN));
    }

    @Test
    public void aGamepadsBLeavesARecovery() {
        assertEquals(StreamRecovery.Key.CONSUME, StreamRecovery.key(true, KeyEvent.KEYCODE_BUTTON_B, KeyEvent.ACTION_DOWN));
        assertEquals(StreamRecovery.Key.LEAVE, StreamRecovery.key(true, KeyEvent.KEYCODE_BUTTON_B, KeyEvent.ACTION_UP));
    }

    @Test
    public void otherKeysAndStreamsWithoutARecoveryAreUntouched() {
        assertEquals(StreamRecovery.Key.PASS, StreamRecovery.key(true, KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.ACTION_UP));
        assertEquals(StreamRecovery.Key.PASS, StreamRecovery.key(true, KeyEvent.KEYCODE_BUTTON_A, KeyEvent.ACTION_UP));
        assertEquals(StreamRecovery.Key.PASS, StreamRecovery.key(true, KeyEvent.KEYCODE_MENU, KeyEvent.ACTION_UP));
        assertEquals(StreamRecovery.Key.PASS, StreamRecovery.key(false, KeyEvent.KEYCODE_BACK, KeyEvent.ACTION_UP));
        assertEquals(StreamRecovery.Key.PASS, StreamRecovery.key(false, KeyEvent.KEYCODE_BUTTON_B, KeyEvent.ACTION_DOWN));
    }

    @Test
    public void aSilentStreamSkipsTheHostWithRecoveryOn() {
        assertFalse(StreamRecovery.askHostFirst(true, StreamEnd.ALIVE_MS + 1));
        assertFalse(StreamRecovery.askHostFirst(true, Long.MAX_VALUE));
        assertTrue(StreamRecovery.askHostFirst(true, StreamEnd.ALIVE_MS));
        assertTrue(StreamRecovery.askHostFirst(true, 1_100));
        assertTrue(StreamRecovery.askHostFirst(false, 10_000));
    }

    @Test
    public void theReconnectKeepsAutosAskAndAFixedBitrate() {
        assertEquals(36_000, StreamRecovery.resumeKbps(true, 36_000));
        assertEquals(0, StreamRecovery.resumeKbps(false, 20_000));
        assertEquals(0, StreamRecovery.resumeKbps(true, 0));
    }

    @Test
    public void codesAsTheDialogShowsThem() {
        assertEquals("-1", StreamRecovery.codeText(-1));
        assertEquals("111", StreamRecovery.codeText(111));
        assertEquals("8007000e", StreamRecovery.codeText(0x8007000E));
        assertEquals("80000000", StreamRecovery.codeText(Integer.MIN_VALUE));
    }
}

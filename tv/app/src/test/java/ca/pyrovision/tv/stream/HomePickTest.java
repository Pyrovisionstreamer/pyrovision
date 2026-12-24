package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.net.ConnectException;
import java.net.SocketTimeoutException;
import java.util.Arrays;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.link.LinkException;
import ca.pyrovision.tv.link.LinkManager.State;
import ca.pyrovision.tv.link.LinkModels.Display;
import ca.pyrovision.tv.link.LinkModels.Program;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;
import ca.pyrovision.tv.stream.HomePick.Answer;
import ca.pyrovision.tv.stream.HomePick.Continue;

public class HomePickTest {
    private static final SourceRef DISCORD = new SourceRef("program", "p1");
    private static final SourceRef DESK = new SourceRef("display", "d1");
    // What a Windows Host says to a program picked before the stream (e21, 0.2.4)
    private static final LinkException NO_DISPLAY_YET = new LinkException(404, "not_found",
            "The device's display appears when its stream starts. It needs Windows 11 and the engine's display"
                    + " driver (see Health).");

    private static HomePick pick(boolean online) {
        return new HomePick(DISCORD, "Discord", online);
    }

    @Test
    public void onlyAProgramWaitsForTheHost() {
        assertTrue(HomePick.waits(DISCORD));
        assertFalse(HomePick.waits(DESK));
        assertFalse(HomePick.waits(null));
        assertTrue("a display is picked once the stream runs", PcScreen.selectOnceStreaming(DESK, false));
    }

    @Test
    public void anAcceptedProgramStarts() {
        assertTrue(pick(true).accepted().starts());
        assertEquals(Answer.ACCEPTED, pick(false).accepted());
    }

    @Test
    public void aRefusedProgramDoesntStart() {
        Answer a = pick(true).failed(new LinkException(404, "not_found", "Unknown program"), false);
        assertEquals(Answer.REFUSED, a);
        assertFalse(a.starts());
        assertEquals(Answer.REFUSED, pick(true).failed(new LinkException(500, "internal", "x"), true));
        assertEquals("gone on Windows too", Answer.REFUSED,
                pick(true).failed(new LinkException(404, "not_found", "Unknown program"), true));
    }

    @Test
    public void anUnreachableHostDoesntStart() {
        assertEquals(Answer.NO_HOST, pick(true).failed(new ConnectException(), false));
        assertEquals(Answer.NO_HOST, pick(false).failed(new SocketTimeoutException(), true));
        assertFalse(Answer.NO_HOST.starts());
    }

    @Test
    public void aSlowHostDoesntStart() {
        assertEquals(Answer.LATE, pick(true).failed(new SocketTimeoutException(), false));
        assertEquals(Answer.LATE, pick(true).late(Answer.NO_HOST));
        assertEquals(Answer.NO_HOST, pick(false).late(Answer.NO_HOST));
        assertFalse(Answer.LATE.starts());
    }

    @Test
    public void aLostLinkDoesntStart() {
        HomePick p = pick(true);
        assertNull(p.link(true, Answer.NO_HOST));
        assertEquals(Answer.NO_HOST, p.link(false, Answer.NO_HOST));
        assertNull("the late answer counts for nothing", p.accepted());
        p = pick(false);
        assertNull("still offline is no news", p.link(false, Answer.NO_HOST));
        assertNull(p.link(true, Answer.NO_HOST));
        assertEquals(Answer.NO_HOST, p.link(false, Answer.NO_HOST));
    }

    @Test
    public void anotherKeyIsNotAStoppedHost() {
        assertEquals(Answer.OTHER_KEY, pick(true).link(false, Answer.OTHER_KEY));
        HomePick p = pick(false);
        assertNull(p.link(false, Answer.OTHER_KEY));
        assertEquals(Answer.OTHER_KEY, p.late(Answer.OTHER_KEY));
        assertEquals("the link is up again", Answer.LATE, pick(true).late(Answer.OTHER_KEY));
        assertFalse(Answer.OTHER_KEY.starts());
        assertEquals("a refusal without a key", Answer.REFUSED,
                pick(true).failed(new LinkException(401, "unauthorized", "x"), false));
        assertEquals(Answer.NO_HOST, pick(true).failed(new javax.net.ssl.SSLHandshakeException("closed"), false));
    }

    private static Answer offline(State link) {
        return HomePick.unreachable(link, false);
    }

    @Test
    public void aForgottenPairingIsTold() {
        assertEquals(R.string.pyro_link_not_paired, HomePick.text(Answer.NOT_PAIRED));
        assertEquals(Answer.NOT_PAIRED, HomePick.unreachable(State.UNPAIRED, true));
        assertEquals("the first 401 took the link down before", Answer.NOT_PAIRED,
                pick(false).link(false, offline(State.UNPAIRED)));
        assertEquals(Answer.NOT_PAIRED, pick(true).link(false, offline(State.UNPAIRED)));
        assertEquals(Answer.NOT_PAIRED, pick(false).late(offline(State.UNPAIRED)));
        assertFalse(Answer.NOT_PAIRED.starts());
    }

    @Test
    public void otherFailuresKeepTheirText() {
        assertEquals("a drop, or one 401", Answer.NO_HOST, pick(true).link(false, offline(State.OFFLINE)));
        assertEquals(Answer.NO_HOST, pick(false).late(offline(State.OFFLINE)));
        assertEquals("one 401", Answer.REFUSED,
                pick(true).failed(new LinkException(401, "unauthorized", "x"), false));
        assertEquals("the move to the encrypted link may still be running", Answer.REFUSED,
                pick(true).failed(new LinkException(403, "tls_required", "x"), false));
        assertEquals(Answer.LATE, pick(true).failed(new SocketTimeoutException(), false));
        assertEquals(Answer.NO_HOST, pick(true).failed(new ConnectException(), false));
        for (Answer a : new Answer[] {Answer.NO_HOST, Answer.LATE, Answer.REFUSED}) {
            assertEquals(a.name(), 0, HomePick.text(a));
        }
    }

    @Test
    public void onlyTheFirstAnswerCounts() {
        HomePick p = pick(true);
        assertEquals(Answer.LATE, p.late(Answer.NO_HOST));
        assertNull(p.accepted());
        assertNull(p.failed(new ConnectException(), false));
    }

    @Test
    public void aHostThatNeedsTheStreamFirstStillStreams() {
        assertEquals(Answer.STREAM_FIRST, pick(true).failed(NO_DISPLAY_YET, true));
        assertEquals(Answer.STREAM_FIRST,
                pick(true).failed(new LinkException(409, "no_session", "No stream"), false));
        assertEquals(Answer.STREAM_FIRST, pick(true).failed(LinkException.badResponse("?"), false));
        assertTrue(Answer.STREAM_FIRST.starts());
    }

    @Test
    public void continueWaitsForItsLastProgram() {
        Sources s = new Sources(Arrays.asList(new Display("d1", "Desk", "", "DP-1", 1, 1, 60, true, null)),
                Arrays.asList(new Program("p1", "Discord", null, "discord", false, null)), null);
        SourceRef from = HomePick.continueSource(DISCORD, true, s);
        assertEquals(Continue.PICK, HomePick.onContinue(false, DISCORD, from));
        assertTrue(HomePick.waits(from));
        assertEquals(Continue.JOIN, HomePick.onContinue(true, DISCORD, from));

        SourceRef closed = new SourceRef("program", "p7");
        from = HomePick.continueSource(closed, true, s);
        assertEquals(DESK, from);
        assertEquals(Continue.SHOW, HomePick.onContinue(false, closed, from));
        assertEquals(Continue.PICK, HomePick.onContinue(false, DESK, DESK));
        assertFalse(HomePick.waits(DESK));
        assertEquals(Continue.MONITOR, HomePick.onContinue(false, null, null));
    }

    @Test
    public void continueWithoutAListNeverOpensTheMonitorForAProgram() {
        Sources none = Sources.empty();
        for (boolean online : new boolean[]{false, true}) {
            SourceRef from = HomePick.continueSource(DISCORD, online, none);
            assertEquals(DISCORD, from);
            assertEquals(Continue.PICK, HomePick.onContinue(false, DISCORD, from));
        }
        assertNull(HomePick.continueSource(DESK, false, none));
        assertNull(HomePick.continueSource(null, false, none));
    }

    @Test
    public void theMessageTellsAStoppedHostFromAnUnreachablePc() {
        assertEquals(R.string.pyro_link_error_no_host, HomePick.noHostText(true));
        assertEquals(R.string.pyro_pc_offline_asleep, HomePick.noHostText(false));
    }

    private static String delivered(Answer a) {
        StringBuilder did = new StringBuilder();
        pick(true).deliver(a, "why", new HomePick.Home() {
            @Override
            public void start(SourceRef pending, String pendingName) {
                did.append("start ").append(pending).append(' ').append(pendingName);
            }

            @Override
            public void tell(Answer answer, String why) {
                did.append("tell ").append(answer).append(' ').append(why);
            }
        });
        return did.toString();
    }

    @Test
    public void onlyATakenPickStartsAStream() {
        assertEquals("start null null", delivered(Answer.ACCEPTED));
        assertEquals("start " + DISCORD + " Discord", delivered(Answer.STREAM_FIRST));
        for (Answer a : new Answer[]{Answer.REFUSED, Answer.LATE, Answer.NO_HOST}) {
            assertEquals("tell " + a + " why", delivered(a));
        }
    }

    @Test
    public void aPickThatWasGivenUpIsntSent() {
        HomePick p = pick(true);
        assertTrue(p.wanted());
        p.late(Answer.NO_HOST);
        assertFalse(p.wanted());
        p = pick(true);
        p.drop();
        assertFalse(p.wanted());
        assertNull(p.accepted());
        assertNull(p.failed(new java.util.concurrent.CancellationException(), false));
    }

    @Test
    public void continueJoinsAStreamWhileReconnecting() {
        assertTrue(HomePick.joins(true, State.ONLINE, false));
        assertTrue(HomePick.joins(true, State.CONNECTING, false));
        assertTrue(HomePick.joins(true, State.OFFLINE, true));
        assertFalse("the status is old and nothing runs", HomePick.joins(true, State.OFFLINE, false));
        assertFalse(HomePick.joins(false, State.ONLINE, true));
    }

    @Test
    public void showTheMonitorNamesItWhenTheHostAnswers() {
        Sources s = new Sources(Arrays.asList(new Display("d1", "Desk", "", "DP-1", 1, 1, 60, true, null)),
                java.util.Collections.emptyList(), null);
        assertEquals(DESK, HomePick.monitor(true, s));
        assertNull(HomePick.monitor(false, s));
        assertNull(HomePick.monitor(true, Sources.empty()));
    }
}

package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.io.IOException;
import java.net.ConnectException;
import java.net.SocketTimeoutException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.link.LinkException;
import ca.pyrovision.tv.link.LinkModels.App;
import ca.pyrovision.tv.link.LinkModels.Display;
import ca.pyrovision.tv.link.LinkModels.Program;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;
import ca.pyrovision.tv.stream.SourcePick.Miss;

public class SourcePickTest {
    private static final Program DISCORD = program("p1", "Discord", "general - Discord");
    private static final Program FOOT = program("p2", "foot", "foot");
    private static final Program FILES = program("p3", "Files", null);

    private static Program program(String id, String name, String title) {
        return new Program(id, name, title, name, false, null);
    }

    private static Sources sources(Program... programs) {
        return new Sources(Arrays.asList(new Display("d1", "Desk", "", "DP-1", 3840, 2160, 60, false, null)),
                Arrays.asList(programs), Arrays.asList(new App("a1", "Balatro", App.RUNNING, "p9", null),
                new App("a2", "Hades", "stopped", null, null)), null);
    }

    private static List<SourcePick.Row> rows(Program... programs) {
        return SourcePick.rows(sources(programs));
    }

    @Test
    public void rowsKeepWhatTheOldListSaid() {
        List<SourcePick.Row> r = rows(DISCORD, FOOT, FILES);
        assertEquals(6, r.size());
        assertEquals(R.string.pyro_app_running, r.get(0).state);
        assertEquals(R.string.pyro_app_stopped, r.get(1).state);
        assertEquals("DP-1", r.get(2).detail);
        assertEquals("general - Discord", r.get(3).detail);
        assertNull(r.get(4).detail);
        assertNull(r.get(5).detail);
        assertTrue(SourcePick.rows(Sources.empty()).isEmpty());
    }

    @Test
    public void theShownRowIsTheAppWhoseWindowIsLive() {
        Sources s = sources(DISCORD);
        List<SourcePick.Row> r = SourcePick.rows(s);
        assertEquals(3, SourcePick.shown(r, s, DISCORD.ref()));
        assertEquals(0, SourcePick.shown(r, s, new SourceRef("program", "p9")));
        assertEquals(-1, SourcePick.shown(r, s, new SourceRef("program", "gone")));
        assertEquals(-1, SourcePick.shown(r, s, null));
    }

    @Test
    public void theFocusFollowsItsProgramWhenRowsMove() {
        List<SourcePick.Row> before = rows(DISCORD, FOOT), after = rows(FILES, DISCORD, FOOT);
        assertFalse(SourcePick.sameOrder(before, after));
        assertEquals(FOOT.ref(), after.get(SourcePick.focusAfter(before, FOOT.ref(), after)).ref);
        assertFalse(SourcePick.slipped(before, FOOT.ref(), after));
    }

    @Test
    public void aClosedProgramHandsTheFocusToItsNeighbour() {
        List<SourcePick.Row> before = rows(DISCORD, FOOT, FILES);
        List<SourcePick.Row> after = rows(DISCORD, FILES);
        assertEquals(FILES.ref(), after.get(SourcePick.focusAfter(before, FOOT.ref(), after)).ref);
        after = rows(DISCORD);
        assertEquals(DISCORD.ref(), after.get(SourcePick.focusAfter(before, FILES.ref(), after)).ref);
        assertEquals(-1, SourcePick.focusAfter(before, null, after));
        assertEquals(-1, SourcePick.focusAfter(before, FOOT.ref(), new ArrayList<>()));
    }

    @Test
    public void okRightAfterARowSlippedAwayPicksNothing() {
        List<SourcePick.Row> before = rows(DISCORD, FOOT), after = rows(DISCORD);
        assertTrue(SourcePick.slipped(before, FOOT.ref(), after));
        assertTrue("a tap: any move counts", SourcePick.slipped(before, null, after));
        assertFalse(SourcePick.slipped(before, null, rows(DISCORD, FOOT)));

        SourcePick.Open list = new SourcePick.Open(rows(DISCORD, FOOT, FILES));
        assertEquals(FOOT.ref(), list.pick(FOOT.ref(), 5).ref);
        list.update(rows(DISCORD, FILES), FOOT.ref(), 1000);
        assertNull(list.pick(FILES.ref(), 1000 + SourcePick.SETTLE_MS - 1));
        assertEquals(FILES.ref(), list.pick(FILES.ref(), 1000 + SourcePick.SETTLE_MS).ref);
        assertNull("closed", list.pick(FOOT.ref(), 9000));
        list.update(rows(FOOT, DISCORD, FILES), FILES.ref(), 9000);
        assertEquals("the focused row is still there", FILES.ref(), list.pick(FILES.ref(), 9000).ref);
    }

    @Test
    public void aHiddenRowHandsTheFocusToAVisibleOne() {
        assertEquals(3, SourcePick.neighbour(new boolean[]{true, true, false, true}, 1));
        assertEquals(0, SourcePick.neighbour(new boolean[]{true, false, true}, 2));
        assertEquals(-1, SourcePick.neighbour(new boolean[]{false, true}, 1));
    }

    @Test
    public void onlyATransportFailureMeansTheHostIsGone() {
        assertEquals(Miss.NO_HOST, SourcePick.miss(new ConnectException(), true));
        assertEquals("a dead link times out too", Miss.NO_HOST, SourcePick.miss(new SocketTimeoutException(), false));
        assertEquals(Miss.LATE, SourcePick.miss(new SocketTimeoutException(), true));
        assertEquals(Miss.NO_HOST, SourcePick.miss(new IOException("timeout"), true));
        assertEquals(Miss.NONE, SourcePick.miss(new LinkException(404, "not_found", "Unknown program"), true));
        assertEquals(Miss.NONE, SourcePick.miss(null, true));
    }

    @Test
    public void aFailedPickIsNotHiddenBehindStreaming() {
        assertEquals(SourcePick.Line.MISSED, SourcePick.line(Miss.LATE, true, false, false, false, true, false));
        assertEquals(SourcePick.Line.MISSED, SourcePick.line(Miss.NO_HOST, false, false, false, false, true, true));
        assertEquals(SourcePick.Line.FAILED, SourcePick.line(Miss.NONE, false, false, false, false, true, true));
        assertEquals(SourcePick.Line.LAUNCH, SourcePick.line(Miss.NONE, false, false, false, true, false, false));
        assertEquals(SourcePick.Line.SWITCHING, SourcePick.line(Miss.NONE, false, true, false, false, true, false));
        assertEquals(SourcePick.Line.STREAMING, SourcePick.line(Miss.NONE, false, false, false, false, true, false));
        assertEquals(SourcePick.Line.LIVE, SourcePick.line(Miss.NONE, true, false, false, false, false, false));
        assertEquals(SourcePick.Line.LAUNCH, SourcePick.line(Miss.NONE, true, false, true, false, false, false));
    }

    // Read from the source: only Fire OS restyles these lists, no emulator shows it.
    @Test
    public void theMenuUsesNoSystemList() throws Exception {
        String src = new String(Files.readAllBytes(Paths.get(
                "src/main/java/ca/pyrovision/tv/stream/StreamOverlay.java")), StandardCharsets.UTF_8);
        for (String call : new String[]{".setItems(", ".setSingleChoiceItems(", ".setMultiChoiceItems(",
                ".setAdapter(", ".setCursor("}) {
            assertFalse(call, src.contains(call));
        }
    }
}

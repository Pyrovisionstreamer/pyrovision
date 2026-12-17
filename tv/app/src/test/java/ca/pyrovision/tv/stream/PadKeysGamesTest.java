package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.Arrays;
import java.util.Collections;

import ca.pyrovision.tv.link.LinkModels;
import ca.pyrovision.tv.link.LinkModels.App;
import ca.pyrovision.tv.link.LinkModels.Program;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;

public class PadKeysGamesTest {
    private static final SourceRef WIN = prog("w1"), EDITOR = prog("w2"), DISPLAY =
            new SourceRef(LinkModels.KIND_DISPLAY, "edid:LG"), SCREEN = SourceRef.screen();

    private static SourceRef prog(String id) {
        return new SourceRef(LinkModels.KIND_PROGRAM, id);
    }

    private static Sources list(String gameWindow, String... windows) {
        Program[] programs = new Program[windows.length];
        for (int i = 0; i < windows.length; i++) {
            String app = windows[i].equals("w2") || windows[i].equals("w9") ? "editor" : windows[i].equals("w1") ? "game.exe" : "";
            programs[i] = new Program(windows[i], "n", "t", app, false, null);
        }
        return new Sources(Collections.emptyList(), Arrays.asList(programs),
                Collections.singletonList(new App("steam:1", "Game", "running", gameWindow, null)), null);
    }

    private static final Sources LIST = list("w1", "w1", "w2", "w3");

    private final PadKeysGames g = new PadKeysGames(null);

    private void live(SourceRef ref) {
        g.onLive(ref, 0);
        g.onList(LIST, ref, true, 10);
    }

    @Test
    public void keys() {
        assertEquals("app:steam:1", PadKeysGames.keyOf(WIN, LIST));
        assertEquals("app:steam:1", PadKeysGames.keyOf(new SourceRef(LinkModels.KIND_APP, "steam:1"), LIST));
        assertEquals("prog:editor", PadKeysGames.keyOf(EDITOR, LIST));
        assertNull("no program name", PadKeysGames.keyOf(prog("w3"), LIST));
        assertNull("not in the list", PadKeysGames.keyOf(prog("w7"), LIST));
        assertNull(PadKeysGames.keyOf(WIN, null));
        assertNull(PadKeysGames.keyOf(null, LIST));
        assertEquals("display:edid:LG", PadKeysGames.keyOf(DISPLAY, null));
        assertEquals("screen", PadKeysGames.keyOf(SCREEN, null));
    }

    @Test
    public void offUntilTurnedOnAndOnlyForThatGame() {
        assertEquals(PadKeys.Mode.OFF, g.mode());
        assertNull(g.game());
        assertFalse(g.toggle());
        live(WIN);
        assertEquals(PadKeys.Mode.OFF, g.mode());
        assertTrue(g.toggle());
        assertEquals(PadKeys.Mode.ON, g.mode());
        live(EDITOR);
        assertEquals(PadKeys.Mode.OFF, g.mode());
        live(WIN);
        assertEquals(PadKeys.Mode.ON, g.mode());
        assertTrue(g.toggle());
        assertEquals(PadKeys.Mode.OFF, g.mode());
        assertEquals("", g.encode());
    }

    @Test
    public void rememberedAcrossStreamsByGameNotWindow() {
        live(EDITOR);
        g.toggle();
        live(WIN);
        g.toggle();
        assertEquals("prog:editor\napp:steam:1", g.encode());
        PadKeysGames next = new PadKeysGames(g.encode());
        next.onLive(prog("w9"), 0);
        assertEquals(PadKeys.Mode.OFF, next.mode());
        next.onList(list(null, "w9"), prog("w9"), true, 1);
        assertEquals(PadKeys.Mode.ON, next.mode());
        assertEquals("", new PadKeysGames("").encode());
        assertEquals("junk isn't a game", "prog:x", new PadKeysGames("display:a\n\nprog:x\nscreen").encode());
    }

    @Test
    public void aScreenOnlyUntilTheSourceChanges() {
        for (SourceRef ref : new SourceRef[]{DISPLAY, SCREEN}) {
            assertFalse("needs no list", g.onLive(ref, 0));
            assertFalse(g.toggle());
            assertEquals(PadKeys.Mode.ON, g.mode());
            g.onList(LIST, ref, true, 1);
            assertEquals(PadKeys.Mode.ON, g.mode());
            live(EDITOR);
            assertEquals(PadKeys.Mode.OFF, g.mode());
            g.onLive(ref, 2);
            assertEquals(PadKeys.Mode.OFF, g.mode());
        }
        assertEquals("", g.encode());
    }

    @Test
    public void aScreenEndsAtTheNextScreenToo() {
        SourceRef other = new SourceRef(LinkModels.KIND_DISPLAY, "edid:Dell");
        for (SourceRef[] to : new SourceRef[][]{{DISPLAY, other}, {DISPLAY, SCREEN}, {SCREEN, DISPLAY}}) {
            g.onLive(to[0], 0);
            g.toggle();
            assertTrue(g.onScreen());
            g.onLive(to[1], 1);
            assertEquals(PadKeys.Mode.OFF, g.mode());
            assertFalse(g.onScreen());
        }
    }

    @Test
    public void onlyARememberedGameIsAKnownOne() {
        assertFalse(g.gameKnown());
        g.onLive(SCREEN, 0);
        assertFalse(g.gameKnown());
        g.onLive(DISPLAY, 0);
        assertFalse(g.gameKnown());
        g.onLive(WIN, 0);
        assertFalse("not yet", g.gameKnown());
        g.onList(LIST, WIN, true, 1);
        assertTrue(g.gameKnown());
        g.toggle();
        assertFalse("remembered", g.onScreen());
        live(EDITOR);
        assertTrue(g.gameKnown());
    }

    @Test
    public void aSwitchHoldsUntilAListShowsTheNewSource() {
        live(WIN);
        g.toggle();
        assertTrue(g.onLive(EDITOR, 1000));
        assertEquals(PadKeys.Mode.HOLD, g.mode());
        assertNull(g.game());
        assertFalse("not while it isn't known", g.toggle());
        g.onList(LIST, WIN, true, 1100);
        assertEquals(PadKeys.Mode.HOLD, g.mode());
        assertFalse(g.expire(1500));
        g.onList(LIST, EDITOR, true, 1600);
        assertEquals(PadKeys.Mode.OFF, g.mode());
        assertFalse(g.expire(9000));
        g.toggle();
        g.onLive(WIN, 2000);
        assertEquals(PadKeys.Mode.HOLD, g.mode());
        g.onList(LIST, WIN, true, 2100);
        assertEquals(PadKeys.Mode.ON, g.mode());
    }

    @Test
    public void aSwitchFromAnOffGameStaysOff() {
        live(EDITOR);
        g.onLive(WIN, 0);
        assertEquals(PadKeys.Mode.OFF, g.mode());
    }

    @Test
    public void aSourceNoListNamesIsOffAfterTheWait() {
        live(WIN);
        g.toggle();
        g.onLive(EDITOR, 1000);
        g.onLive(EDITOR, 2500);
        assertTrue(g.expire(3000));
        assertEquals(PadKeys.Mode.OFF, g.mode());
        assertFalse(g.expire(4000));
        g.onLive(prog("w3"), 5000);
        g.onList(LIST, prog("w3"), true, 5100);
        assertNull(g.game());
        assertTrue(g.expire(7000));
        assertEquals(PadKeys.Mode.OFF, g.mode());
        g.onLive(WIN, 8000);
        g.expire(10000);
        g.onList(LIST, WIN, false, 11000);
        assertEquals(PadKeys.Mode.ON, g.mode());
    }

    @Test
    public void listsAreFollowedOnlyOutsideASwitch() {
        live(WIN);
        g.toggle();
        g.onList(LIST, EDITOR, false, 1);
        assertEquals("app:steam:1", g.game());
        g.onList(LIST, EDITOR, true, 2);
        assertEquals("prog:editor", g.game());
        assertEquals(PadKeys.Mode.OFF, g.mode());
        g.onList(LIST, null, true, 3);
        g.onList(null, WIN, true, 3);
        assertEquals("prog:editor", g.game());
    }

    @Test
    public void aListThatForgetsTheGameForAMomentChangesNothing() {
        live(WIN);
        g.toggle();
        g.onList(list(null), WIN, true, 1);
        assertEquals(PadKeys.Mode.ON, g.mode());
        g.onList(list(null, "w1"), WIN, true, 2);
        assertEquals("app:steam:1", g.game());
        assertEquals(PadKeys.Mode.ON, g.mode());
    }

    @Test
    public void aProgramThatTurnsOutToBeALibraryGameIsThatGame() {
        g.onLive(WIN, 0);
        g.onList(list(null, "w1"), WIN, true, 1);
        assertEquals("prog:game.exe", g.game());
        g.onList(LIST, WIN, true, 2);
        assertEquals("app:steam:1", g.game());
    }
}

package ca.pyrovision.tv;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.link.LinkManager.State;
import ca.pyrovision.tv.ui.Res;

public class HomeNoteTest {
    private static final String HOME = "java/ca/pyrovision/tv/HomeActivity.java";
    private static final String LINK = "java/ca/pyrovision/tv/link/LinkManager.java";

    private static void assertInOrder(String code, String... parts) {
        int at = -1;
        for (String p : parts) {
            int next = code.indexOf(p, at + 1);
            assertTrue(p + " in " + code, next > at);
            at = next;
        }
    }

    @Test
    public void anEmptyHomeSaysWhy() {
        assertEquals(R.string.pyro_no_sources, HomeNote.emptyNote(State.ONLINE, true, true, false));
        assertEquals(R.string.pyro_home_connecting_note, HomeNote.emptyNote(State.CONNECTING, true, false, false));
        assertEquals(R.string.pyro_home_offline_note, HomeNote.emptyNote(State.OFFLINE, true, false, false));
    }

    @Test
    public void tilesOrNoPcNeedNoNote() {
        assertEquals(0, HomeNote.emptyNote(State.UNPAIRED, true, false, false));
        for (State s : State.values()) assertEquals(s.name(), 0, HomeNote.emptyNote(s, false, true, false));
    }

    @Test
    public void aPcThatRefusesThisDeviceIsNotOutOfReach() {
        for (boolean known : new boolean[] {false, true}) {
            assertEquals(0, HomeNote.emptyNote(State.OFFLINE, true, known, true));
        }
    }

    @Test
    public void noMonitorsWaitsForThePcsList() {
        assertEquals(0, HomeNote.emptyNote(State.ONLINE, true, false, false));
    }

    @Test
    public void theNotesReadAsApproved() {
        assertEquals("Looking for %1$s…", Res.value("string", "pyro_home_connecting_note"));
        assertEquals("Can\\'t reach %1$s. Make sure it\\'s on and awake.", Res.value("string", "pyro_home_offline_note"));
    }

    // source-text: HomeActivity is an Activity
    @Test
    public void theNoteFollowsTheLinkAndTheSources() {
        assertInOrder(Res.body(HOME, "public void onLinkState("), "if (hostName == null) return;", "showEmptyNote();");
        assertInOrder(Res.body(HOME, "private void fillTiles("),
                "noSources = noDisplays && sources.programs.isEmpty();", "showEmptyNote();");
        String show = Res.body(HOME, "private void showEmptyNote()");
        assertInOrder(show, "HomeNote.emptyNote(link.state(), noSources, link.sourcesKnown(), link.refused())",
                "emptyNote.setVisibility(note == 0 ? View.GONE : View.VISIBLE);",
                "emptyNote.setText(getString(note, store.hostName()));");
    }

    private static int count(String code, String part) {
        return code.split(java.util.regex.Pattern.quote(part), -1).length - 1;
    }

    // source-text: LinkManager needs a Context
    @Test
    public void onlyThePcsListMakesTheSourcesKnown() {
        assertInOrder(Res.body(LINK, "public void refreshSources()"),
                "lastSources = s;", "sourcesKnown = true;", "l.onSources(s)");
        String link = Res.text(LINK);
        assertEquals(1, count(link, "sourcesKnown = true"));
        assertTrue(link.contains("private boolean sourcesKnown;"));
        for (String reset : new String[] {"private void rebuildClient()", "public void unpairLocally()"}) {
            assertTrue(reset, Res.body(LINK, reset).contains("sourcesKnown = false;"));
        }
    }

    // source-text: as above
    @Test
    public void theLinkTellsARefusalFromAPcThatIsOff() {
        assertTrue(Res.body(LINK, "private void rebuildClient()").contains("refused = false;"));
        assertTrue(Res.body(LINK, "private void setState(State s, boolean refused, boolean otherKey)")
                .contains("if (state == s && this.refused == refused && this.otherKey == otherKey) return;"));
        assertTrue(Res.text(LINK).contains("setState(State.OFFLINE, answered, otherKey);"));
        String refresh = Res.body(LINK, "public void refresh()");
        assertInOrder(refresh, "isLinkTlsFailure(e)", "setState(State.OFFLINE, true, LinkTls.isOtherKey(e));", "catch (Exception e)",
                "setState(State.OFFLINE, e instanceof javax.net.ssl.SSLException);");
        assertEquals(1, count(Res.body(LINK, "private void waitForHost("), "setState(State.OFFLINE, true);"));
        assertEquals(2, count(Res.body(LINK, "private void judgeRejection("), "setState(State.OFFLINE, true);"));
        assertEquals("offline without a reason", 0, count(Res.text(LINK), "setState(State.OFFLINE);"));
    }

    // source-text: as above
    @Test
    public void onlyAConfirmedRefusalForgetsThePc() {
        String judge = Res.body(LINK, "private void judgeRejection(");
        assertInOrder(judge, "case FORGET:", "unpairLocally();", "case CHECK_AGAIN:");
        assertEquals(1, count(judge, "unpairLocally();"));
        assertTrue(Res.body(LINK, "public void unpairLocally()").contains("setState(State.UNPAIRED);"));
        assertEquals(1, count(Res.text(LINK), "setState(State.UNPAIRED);"));
    }

    // source-text: HomeActivity is an Activity
    @Test
    public void aWaitingPickSaysWhyThePcRefusesThisDevice() {
        assertTrue(Res.body(HOME, "private HomePick.Answer unreachable()")
                .contains("HomePick.unreachable(link.state(), link.otherKey())"));
        assertTrue(Res.body(HOME, "public void onLinkState(")
                .contains("pick.link(state == LinkManager.State.ONLINE, unreachable())"));
        assertTrue(Res.body(HOME, "private void streamOncePicked(").contains("pick.late(unreachable())"));
        assertTrue(Res.body(HOME, "private void tellPickFailed(")
                .contains("HomePick.text(answer) != 0 ? getString(HomePick.text(answer))"));
        assertInOrder(Res.body(HOME, "private void confirmForget()"), "endHomePick();", "link.forgetByUser(");
        assertInOrder(Res.body(HOME, "public boolean onPairAgain()"), "endHomePick();", "link.forgetByUser(",
                "openPairing();");
    }
}

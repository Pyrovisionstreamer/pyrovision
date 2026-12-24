package ca.pyrovision.tv.update;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.Arrays;

import ca.pyrovision.tv.link.LinkModels.Status;
import ca.pyrovision.tv.link.LinkModels.StreamSession;
import ca.pyrovision.tv.link.LinkModels.TvUpdate;
import ca.pyrovision.tv.settings.MapPrefs;
import io.nayuki.qrcodegen.QrCode;

public class TvUpdateNoticeTest {
    private static final int OWN = 4;
    private static final String PAGE =
            "https://github.com/Pyrovisionstreamer/pyrovision-testers/releases/tag/pyrovision-0.1.0.e17";

    private static TvUpdate update(int code) {
        return new TvUpdate(code, "0.1." + code, "Notes", PAGE);
    }

    private static Status idle(TvUpdate u) {
        Status s = new Status(false, true, "r17", null, null, Double.NaN, Double.NaN, Status.HEALTH_UNKNOWN);
        s.sessions = new ArrayList<>();
        s.tvUpdate = u;
        return s;
    }

    private static Status streaming(TvUpdate u, boolean you) {
        Status s = new Status(true, true, "r17", null, null, 2.0, 3.0, Status.HEALTH_GOOD);
        s.sessions = Arrays.asList(new StreamSession(you ? "Fire TV" : "Phone", "hevc", 1920, 1080, 40000, 2.0, you));
        s.tvUpdate = u;
        return s;
    }

    @Test
    public void onlyANewerVersion() {
        TvUpdateNotice n = new TvUpdateNotice(new MapPrefs(), OWN);
        assertNull("older", n.shown(idle(update(OWN - 1))));
        assertNull("equal", n.shown(idle(update(OWN))));
        TvUpdate newer = update(OWN + 1);
        assertSame(newer, n.shown(idle(newer)));
        assertNull("none", n.shown(idle(null)));
        assertNull("no status yet", n.shown(null));
    }

    @Test
    public void theTextFitsAPhoneToo() {
        for (String line : ca.pyrovision.tv.ui.Res.text("res/values/pyro_strings.xml").split("\n")) {
            if (line.contains("name=\"pyro_update_")) assertFalse(line, line.contains("TV"));
        }
    }

    @Test
    public void playBuildShowsNone() {
        TvUpdate newer = update(OWN + 1);
        assertSame("enabled: today's behaviour", newer,
                new TvUpdateNotice(new MapPrefs(), OWN, true).shown(idle(newer)));
        TvUpdateNotice play = new TvUpdateNotice(new MapPrefs(), OWN, false);
        assertNull("newer, not hidden, idle", play.shown(idle(newer)));
        assertNull(play.shown(idle(update(OWN + 100))));
        assertNull(play.shown(null));
    }

    @Test
    public void hiddenPerVersion() {
        MapPrefs prefs = new MapPrefs();
        TvUpdateNotice n = new TvUpdateNotice(prefs, OWN);
        TvUpdate five = update(5);
        n.hide(five);
        assertNull(n.shown(idle(five)));
        assertNull("kept", new TvUpdateNotice(prefs, OWN).shown(idle(update(5))));
        TvUpdate six = update(6);
        assertSame("a newer version shows again", six, n.shown(idle(six)));
        n.hide(six);
        assertNull(n.shown(idle(six)));
        n.hide(five);
        assertNull(n.shown(idle(six)));
        assertEquals(6, prefs.getInt(TvUpdateNotice.HIDDEN, 0));
        assertEquals(7, n.shown(idle(update(7))).versionCode);
    }

    @Test
    public void neverWhileThisDeviceStreams() {
        TvUpdateNotice n = new TvUpdateNotice(new MapPrefs(), OWN);
        TvUpdate u = update(5);
        assertNull(n.shown(streaming(u, true)));
        assertTrue(TvUpdateNotice.streamingHere(streaming(u, true)));
        assertSame(u, n.shown(streaming(u, false)));
        assertFalse(TvUpdateNotice.streamingHere(streaming(u, false)));
        Status old = streaming(u, true);
        old.sessions = null;
        assertNull(n.shown(old));
    }

    @Test
    public void newerIgnoresTheRest() {
        assertNull(TvUpdateNotice.newer(null, OWN));
        assertNull(TvUpdateNotice.newer(update(OWN), OWN));
        assertEquals(OWN + 1, TvUpdateNotice.newer(update(OWN + 1), OWN).versionCode);
    }

    @Test
    public void theReleasePageFitsASmallQrCode() {
        for (String page : new String[] {PAGE, PAGE + "-and-a-longer-tag-name-than-usual"}) {
            QrCode qr = QrImage.encode(page);
            assertEquals(qr.size + 8, QrImage.sideModules(qr));
            assertTrue("version " + qr.version + " for " + page.length() + " chars",
                    360 / QrImage.sideModules(qr) >= 5);
            assertTrue(qr.errorCorrectionLevel.ordinal() >= QrCode.Ecc.MEDIUM.ordinal());
        }
    }

    @Test
    public void shortUrlDropsTheScheme() {
        assertEquals("github.com/Pyrovisionstreamer/pyrovision-testers/releases/tag/pyrovision-0.1.0.e17",
                UpdateActivity.shortUrl(PAGE));
    }
}

package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import android.content.Intent;

import org.junit.Test;

import java.util.HashMap;
import java.util.Map;
import java.util.function.Function;
import java.util.function.Predicate;

import ca.pyrovision.tv.PyroStream;
import ca.pyrovision.tv.R;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.pyrowave.CodecPlanner;
import ca.pyrovision.tv.pyrowave.CodecPlanner.Codec;
import ca.pyrovision.tv.pyrowave.CodecPlanner.SizePick;

public class PickedSizeTest {
    private static final SourceRef DISPLAY = new SourceRef("display", "DP-1");
    private static final SourceRef GAME = new SourceRef("program", "w1");
    private static final Predicate<LinkModes.Mode> NOTHING = m -> false;

    /** The unit-test android.jar's Intent keeps no extras. */
    private static final class Extras extends Intent {
        final Map<String, Object> m = new HashMap<>();

        @Override
        public Intent putExtra(String k, String v) {
            m.put(k, v);
            return this;
        }

        @Override
        public Intent putExtra(String k, int v) {
            m.put(k, v);
            return this;
        }

        @Override
        public int getIntExtra(String k, int fallback) {
            Object v = m.get(k);
            return v instanceof Integer ? (Integer) v : fallback;
        }

        @Override
        public String getStringExtra(String k) {
            return (String) m.get(k);
        }

        @Override
        public void removeExtra(String k) {
            m.remove(k);
        }
    }

    private static void lowered(Extras i, int width, int height, int fps) {
        i.putExtra(PyroStream.EXTRA_WIDTH, width);
        i.putExtra(PyroStream.EXTRA_HEIGHT, height);
        i.putExtra(PyroStream.EXTRA_FPS, fps);
    }

    private static String asked(Extras i) {
        return i.m.get(PyroStream.EXTRA_WIDTH) + "x" + i.m.get(PyroStream.EXTRA_HEIGHT) + "@"
                + i.m.get(PyroStream.EXTRA_FPS);
    }

    /** Started on a program with 4K at 120 saved, then lowered by a card. */
    private static Extras cardLowered() {
        Extras i = new Extras();
        i.putExtra(PyroStream.EXTRA_START_KIND, "program");
        PyroStream.savedMode(i, "3840x2160@120");
        lowered(i, 1920, 1080, 60);
        i.putExtra(PyroStream.EXTRA_SIZE_PICK, SizePick.LOWERED.name());
        i.putExtra(PyroStream.EXTRA_BITRATE_KBPS, 40000);
        return i;
    }

    @Test
    public void aCardHoldsUntilAnotherKindOfSource() {
        Extras i = cardLowered();
        PyroStream.savedMode(i, "3840x2160@120");
        PyroStream.keepShownSource(i, GAME);
        assertEquals("1920x1080@60", asked(i));
        PyroStream.keepShownSource(i, DISPLAY);
        assertEquals("back to what is saved", "nullxnull@null", asked(i));
        assertEquals(SizePick.NONE, PyroStream.sizePick(i));
        assertNull("the bitrate belongs to the old format", i.m.get(PyroStream.EXTRA_BITRATE_KBPS));
    }

    @Test
    public void aNewerSavedModeBeatsWhatACardLowered() {
        Extras i = cardLowered();
        PyroStream.savedMode(i, "2560x1440@120");
        assertEquals("nullxnull@null", asked(i));
        assertEquals(SizePick.NONE, PyroStream.sizePick(i));
        lowered(i, 1920, 1080, 60);
        PyroStream.savedMode(i, "2560x1440@120");
        assertEquals("a card after it holds", "1920x1080@60", asked(i));
        PyroStream.savedMode(i, "2560x1440@90");
        assertEquals("nullxnull@null", asked(i));

        Extras launched = new Extras();
        lowered(launched, 1280, 720, 30);
        PyroStream.savedMode(launched, "auto@auto");
        assertEquals("a launch may still ask for a mode", "1280x720@30", asked(launched));
    }

    @Test
    public void aMenuPickRunsWhatItSaved() {
        Extras i = cardLowered();
        PyroStream.pickedMode(i);
        PyroStream.savedMode(i, "2560x1440@120");
        assertEquals("nullxnull@null", asked(i));
        assertEquals("its notice is due", SizePick.NEW, PyroStream.sizePick(i));
    }

    @Test
    public void aSavedSizeIsAPickAndAutomaticIsNot() {
        for (SizePick p : SizePick.values()) assertEquals(SizePick.NONE, SessionSettings.pick(p, true));
        assertEquals(SizePick.KEPT, SessionSettings.pick(SizePick.NONE, false));
        assertEquals(SizePick.NEW, SessionSettings.pick(SizePick.NEW, false));
        assertEquals(SizePick.LOWERED, SessionSettings.pick(SizePick.LOWERED, false));
    }

    @Test
    public void savingFromTheMenuDoesWhatSettingsDoes() {
        for (String[] kv : new String[][]{{"list_resolution", "2560x1440"}, {"list_fps", "120"}, {"list_fps", "auto"}}) {
            ca.pyrovision.tv.settings.MapPrefs p = new ca.pyrovision.tv.settings.MapPrefs();
            p.putInt("seekbar_bitrate_kbps", 1);
            new ca.pyrovision.tv.settings.SettingsLogic(p, null).setMode(kv[0], kv[1]);
            assertEquals(kv[1], p.getString(kv[0], null));
            assertTrue(p.getInt("seekbar_bitrate_kbps", 0) > 1);
            assertEquals(!kv[1].equals("auto"), p.getBoolean(LinkModes.USER_CHOSE_PREF, false));
        }
    }

    @Test
    public void anAutomaticSizeMakesRoomForAPickedFrameRate() {
        CodecPlanner.Inputs in = capable("pyrowave", 3840, 2160);
        in.named = true;
        in.decode = t -> 8000;
        in.fps = 60;
        SessionSettings.Offer o = SessionSettings.offer(in, SessionSettings.fpsAsk(in, 120), false, p -> NOTHING);
        assertEquals("1920x1080@120", o.runs.toString());
        in = capable("forceh265", 3840, 2160);
        o = SessionSettings.offer(in, SessionSettings.fpsAsk(in, 120), true, p -> m -> m.height <= 1440);
        assertEquals("2560x1440@120", o.runs.toString());
    }

    /** What the menu's rows say after a pick, an automatic choice and a card. */
    @Test
    public void theMenuShowsWhatIsSavedAndWhatRuns() {
        assertEquals("1440p", shown("2560x1440", "1440p", "1440p"));
        assertEquals("1440p · now 1080p", shown("2560x1440", "1440p", "1080p"));
        assertEquals("120 fps · now 60 fps", shown("120", "120 fps", "60 fps"));
        assertEquals("Automatic · 1440p", shown("auto", "", "1440p"));
        assertEquals("the tuner sets the rate", 0, StreamOverlay.usedBitrate(true, 40000));
        assertEquals(80000, StreamOverlay.usedBitrate(false, 80000));
    }

    private static String shown(String saved, String savedName, String runs) {
        int text = StreamOverlay.valueText(saved, savedName, runs);
        String now = ca.pyrovision.tv.ui.Res.value("string", "pyro_menu_now");
        return text == 0 ? runs : text == R.string.pyro_menu_now ? String.format(now, savedName, runs)
                : String.format(ca.pyrovision.tv.ui.Res.value("string", "pyro_mode_auto_for"), runs);
    }

    /** Only Automatic leaves PyroWave by itself. */
    @Test
    public void onlyAChosenFormatIsAskedAbout() {
        CodecPlanner.Inputs in = capable("pyrowave", 1920, 1080);
        in.named = true;
        assertEquals("PyroWave", session(in).namedFormat());
        in.named = false;
        assertNull(session(in).namedFormat());

        String overlay = "java/ca/pyrovision/tv/stream/StreamOverlay.java";
        String slow = ca.pyrovision.tv.ui.Res.body(overlay, "private void pyroWaveTooSlow(");
        assertTrue(slow, slow.indexOf("session.namedFormat() == null") < slow.indexOf("pyroWaveFallback(why)"));
        assertTrue(slow, slow.contains("showModeCard(\"format\""));
        String stepDown = ca.pyrovision.tv.ui.Res.body(overlay, "public void pyroWaveStepDown(");
        assertTrue(stepDown, stepDown.contains("pyroWaveTooSlow(why)") && !stepDown.contains("pyroWaveFallback("));
        String died = ca.pyrovision.tv.ui.Res.body("java/ca/pyrovision/tv/core/Game.java",
                "public void onPyroWaveFailed(");
        assertTrue(died, died.contains("pyroSession.namedFormat() != null"));
    }

    private static SessionSettings session(CodecPlanner.Inputs in) {
        return new SessionSettings(false, true, null, null, "n", "n", null, null, null, 0, 2, false,
                CodecPlanner.plan(in), in, null, null);
    }

    @Test
    public void onlyAPickThatChangesSomethingReconnects() {
        assertTrue(StreamOverlay.changes("90", "120", "120", false));
        assertTrue("Automatic over a fixed rate that runs", StreamOverlay.changes("auto", "120", "120", false));
        assertFalse(StreamOverlay.changes("120", "120", "120", false));
        assertTrue("back from a card", StreamOverlay.changes("120", "120", "60", true));
        assertFalse(StreamOverlay.changes("auto", "auto", "60", false));
        assertTrue("back from a card", StreamOverlay.changes("auto", "auto", "60", true));
    }

    @Test
    public void aPickerNeverFocusesAnUnavailableRow() {
        assertEquals(1, StreamOverlay.focusRow(new boolean[]{true, true, false}, 1));
        assertEquals(1, StreamOverlay.focusRow(new boolean[]{false, true, false}, 2));
        assertEquals(0, StreamOverlay.focusRow(new boolean[]{true, false}, -1));
    }

    /** A 120 Hz device in HEVC at a picked 1440p that a card lowered to 60 fps. */
    private static CodecPlanner.Inputs loweredTo60(String pref) {
        CodecPlanner.Inputs in = capable(pref, 2560, 1440);
        in.decode = t -> 8000;
        in.fps = 60;
        in.sizePick = SizePick.KEPT;
        in.fresh = new CodecPlanner.Ask(2560, 1440, 120, true, SizePick.KEPT);
        return in;
    }

    @Test
    public void aSourceSwitchPlansAtTheRateItsReconnectUses() {
        CodecPlanner.Inputs in = loweredTo60("auto");
        in.desktopSource = true;
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertEquals(Codec.HEVC, p.codec);
        assertNull("1440p120 is HEVC on a game too", CodecSwitch.afterSwitch(in, p, false, "display", "program"));
        in.decode = t -> 4000;
        assertEquals(120, CodecSwitch.afterSwitch(in, p, false, "display", "program").plan.fps);
    }

    @Test
    public void sizesAreCheckedAtTheRateTheyRunAt() {
        CodecPlanner.Inputs in = loweredTo60("auto");
        in.fresh = new CodecPlanner.Ask(2560, 1440, 120, false, SizePick.KEPT);
        assertNull("60 fps would fit PyroWave", offer(in, 2560, 1440, true, c -> m -> m.fps <= 60));
        assertEquals(120, offer(in, 2560, 1440, true, c -> m -> true).fps);
        in.fresh = new CodecPlanner.Ask(2560, 1440, 120, true, SizePick.KEPT);
        assertEquals("an automatic rate drops", 60, offer(in, 2560, 1440, true, c -> m -> m.fps <= 60).fps);
    }

    /** Whatever the menu offers is what the pick then runs. */
    @Test
    public void anOfferedPickRunsAsOffered() {
        int offered = 0;
        for (String pref : new String[]{"auto", "pyrowave", "forceh265", "forceav1", "neverh265"}) {
            for (int[] size : StreamOverlay.RESOLUTIONS) {
                for (int fps : new int[]{30, 60, 90, 120}) {
                    for (boolean free : new boolean[]{false, true}) {
                        for (long us : new long[]{-1, 4000, 8000, 16000}) {
                            CodecPlanner.Inputs in = capable(pref, 1920, 1080);
                            in.named = !pref.equals("auto");
                            in.decode = t -> us;
                            CodecPlanner.Ask ask = new CodecPlanner.Ask(size[0], size[1], fps, free, SizePick.NEW);
                            Predicate<LinkModes.Mode> decodes = m -> m.pixelRate() <= 3840L * 2160 * 60;
                            SessionSettings.Offer o = SessionSettings.offer(in, ask, true, p -> decodes);
                            if (o == null || o.runs == null) continue;
                            offered++;
                            CodecPlanner.Plan p = CodecPlanner.plan(in.asking(ask));
                            String what = pref + " " + size[1] + "@" + fps + " " + free + ": " + p;
                            assertEquals(what, size[0], o.runs.width);
                            if (!free) assertEquals(what, fps, o.runs.fps);
                            if (p.pyrowave()) {
                                assertEquals(what, size[0], p.width);
                                assertEquals(what, p.fps, o.runs.fps);
                            } else {
                                assertEquals(what, SessionSettings.pickedMode(p, true,
                                        new LinkModes.Mode(size[0], size[1], fps), free, decodes), o.runs);
                                assertTrue(what, decodes.test(o.runs));
                            }
                            if (in.named) assertEquals(what, CodecPlanner.label(CodecPlanner.plan(capable(pref, 1920, 1080)).codec), o.format);
                        }
                    }
                }
            }
        }
        assertTrue("" + offered, offered > 200);
    }

    @Test
    public void aNamedFormatShowsWhatItCantDoAndAutomaticHidesIt() {
        CodecPlanner.Inputs in = capable("pyrowave", 1920, 1080);
        in.named = true;
        in.fps = 120;
        in.decode = t -> 8000;
        SessionSettings.Offer o = offered(in, 2560, 1440, false);
        assertNull(o.runs);
        assertEquals("PyroWave", o.format);
        assertEquals("it could at a lower rate", 120, o.limitFps);
        in.decode = t -> -1;
        assertEquals("at no rate", 0, offered(in, 2560, 1440, false).limitFps);
        in.fpsFree = true;
        in.decode = t -> 8000;
        assertEquals(60, offered(in, 2560, 1440, false).runs.fps);
        in = capable("auto", 1920, 1080);
        assertNull(SessionSettings.offer(in, SessionSettings.sizeAsk(in, 3840, 2160), true, p -> NOTHING));
        in = capable("forceh265", 1920, 1080);
        in.named = true;
        assertEquals("HEVC", SessionSettings.offer(in, SessionSettings.sizeAsk(in, 3840, 2160), true, p -> NOTHING).format);
        assertEquals("a TV without PyroWave", 60, SessionSettings.offer(in, SessionSettings.sizeAsk(in, 3840, 2160),
                false, p -> NOTHING).runs.fps);
    }

    private static SessionSettings.Offer offered(CodecPlanner.Inputs in, int w, int h, boolean touch) {
        return SessionSettings.offer(in, SessionSettings.sizeAsk(in, w, h), touch, p -> m -> true);
    }

    @Test
    public void aStreamInAFallbacksFormatIsStillAutomatic() {
        CodecPlanner.Inputs in = capable("forceh265", 1920, 1080);
        assertNull("hidden, not disabled",
                SessionSettings.offer(in, SessionSettings.sizeAsk(in, 3840, 2160), true, p -> NOTHING));
    }

    @Test
    public void theMenusFrameRatesFollowTheScreen() {
        assertEquals("[30, 60]", rates(60, false, 60));
        assertEquals("[30, 60, 90, 120]", rates(120, false, 60));
        assertEquals("[30, 60, 90, 120]", rates(119.88f, false, 60));
        assertEquals("[30, 60, 90, 120, 144]", rates(144, false, 60));
        assertEquals("[30, 60, 90, 120]", rates(60, true, 60));
        assertEquals("[30, 60, 90, 120]", rates(0, false, 60));
        assertEquals("[30, 50, 60]", rates(50, false, 60));
        assertEquals("what runs is always there", "[30, 60, 75]", rates(60, false, 75));
    }

    private static String rates(float hz, boolean unlocked, int running) {
        java.util.TreeSet<Integer> r = new java.util.TreeSet<>(LinkModes.frameRates(hz, unlocked));
        r.add(running);
        return r.toString();
    }

    private static CodecPlanner.Inputs capable(String pref, int w, int h) {
        CodecPlanner.Inputs in = new CodecPlanner.Inputs();
        in.preference = pref;
        in.capable = true;
        in.ethernet = true;
        in.width = w;
        in.height = h;
        in.displayWidth = 3840;
        in.displayHeight = 2160;
        return in;
    }

    private static CodecPlanner.Inputs outOfMemory(boolean display) {
        CodecPlanner.Inputs in = capable("auto", 2560, 1440);
        in.desktopSource = display;
        in.desktopPyroWave = true;
        in.sizePick = SizePick.KEPT;
        return in;
    }

    private static int notice(CodecPlanner.Plan p, SizePick pick, int lastPyroWidth, boolean touch, boolean decodes) {
        LinkModes.Mode m = new LinkModes.Mode(2560, 1440, 60);
        return SessionSettings.pickNotice(p, pick, false, lastPyroWidth, touch, m, m, m, decodes);
    }

    @Test
    public void aPickLostToGraphicsMemorySaysSo() {
        for (boolean display : new boolean[]{true, false}) {
            CodecPlanner.Plan p = CodecPlanner.plan(outOfMemory(display));
            assertEquals("HEVC already ran out of memory", Codec.PYROWAVE, p.codec);
            assertEquals(1920, p.width);
            assertEquals("the move", R.string.pyro_size_memory, notice(p, SizePick.KEPT, 0, true, true));
            assertEquals("a tier blocked later", R.string.pyro_size_memory, notice(p, SizePick.KEPT, 2560, true, true));
            assertEquals("a new pick", R.string.pyro_size_memory, notice(p, SizePick.NEW, 1920, true, true));
            assertEquals("said once", 0, notice(p, SizePick.KEPT, 1920, true, true));
        }
        CodecPlanner.Inputs carried = outOfMemory(true);
        carried.decode = t -> 2000;
        CodecPlanner.Plan p = CodecPlanner.plan(carried);
        assertEquals(2560, p.width);
        assertEquals(0, notice(p, SizePick.NEW, 0, true, true));
    }

    @Test
    public void theMenuLeavesOutSizesGraphicsMemoryRulesOut() {
        CodecPlanner.Inputs in = outOfMemory(true);
        assertFalse(offered(in, 2560, 1440, true, c -> m -> true));
        assertTrue(offered(in, 1280, 720, true, c -> m -> true));
        in.decode = t -> 2000;
        assertTrue(offered(in, 2560, 1440, true, c -> NOTHING));
    }

    private static boolean offered(CodecPlanner.Inputs in, int w, int h, boolean touch,
                                   Function<Codec, Predicate<LinkModes.Mode>> decoders) {
        return offer(in, w, h, touch, decoders) != null;
    }

    private static LinkModes.Mode offer(CodecPlanner.Inputs in, int w, int h, boolean touch,
                                        Function<Codec, Predicate<LinkModes.Mode>> decoders) {
        SessionSettings.Offer o = SessionSettings.offer(in, SessionSettings.sizeAsk(in, w, h), touch,
                p -> decoders.apply(p.codec));
        return o != null ? o.runs : null;
    }

    @Test
    public void aNamedFormatsLimitIsSaidWithWhatRuns() {
        CodecPlanner.Inputs in = capable("pyrowave", 2560, 1440);
        in.fps = 120;
        in.fpsFree = true;
        in.decode = t -> 8000;
        in.sizePick = SizePick.NEW;
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        LinkModes.Mode asked = new LinkModes.Mode(2560, 1440, 120), runs = new LinkModes.Mode(p.width, p.height, p.fps);
        assertEquals(R.string.pyro_size_rate, SessionSettings.pickNotice(p, SizePick.NEW, true, 0, false, asked, runs, runs, true));
        in.fpsFree = false;
        p = CodecPlanner.plan(in);
        runs = new LinkModes.Mode(p.width, p.height, p.fps);
        assertEquals("a chosen rate stays", "1920x1080@120", runs.toString());
        assertEquals(R.string.pyro_size_smaller,
                SessionSettings.pickNotice(p, SizePick.KEPT, true, 0, false, asked, runs, runs, true));
        assertEquals("said once", 0, SessionSettings.pickNotice(p, SizePick.KEPT, true, 1920, false, asked, runs, runs, true));
        assertEquals("an automatic size", 0, SessionSettings.pickNotice(p, SizePick.NONE, true, 0, false, asked, runs, runs, true));
    }

    @Test
    public void theNoticesStartWithWhatRuns() {
        LinkModes.Mode runs = new LinkModes.Mode(2560, 1440, 120), asked = new LinkModes.Mode(3840, 2160, 120);
        assertEquals("Streaming 1440p at 120 fps in HEVC. PyroWave can't do that here.",
                said("pyro_size_codec", Codec.HEVC, runs, asked));
        assertEquals("Streaming 1440p at 120 fps in PyroWave. The PC is short of graphics memory.",
                said("pyro_size_memory", Codec.PYROWAVE, runs, asked));
        assertEquals("Streaming 1440p at 120 fps in HEVC, this device's limit at that size.",
                said("pyro_size_device", Codec.HEVC, runs, asked));
        assertEquals("Streaming 1440p at 120 fps in HEVC. This device may not keep up.",
                said("pyro_size_may_lag", Codec.HEVC, runs, asked));
        assertEquals("Streaming 1440p at 120 fps in HEVC, this connection's limit.",
                said("pyro_link_mode_now", Codec.HEVC, runs, asked));
        assertEquals("Streaming 1440p at 120 fps in PyroWave, its limit at that size here.",
                said("pyro_size_rate", Codec.PYROWAVE, runs, asked));
        assertEquals("Streaming 1440p at 120 fps in PyroWave. It can't do 4K here.",
                said("pyro_size_smaller", Codec.PYROWAVE, runs, asked));
        assertEquals("Streaming 1440p at 120 fps in H.264. PyroWave isn't available here.",
                said("pyro_format_missing", Codec.H264, runs, asked));
    }

    private static String said(String name, Codec codec, LinkModes.Mode runs, LinkModes.Mode asked) {
        return String.format(java.util.Locale.ROOT, ca.pyrovision.tv.ui.Res.value("string", name).replace("\\'", "'"),
                SessionSettings.noticeArgs(codec, runs, asked));
    }

    @Test
    public void aTvWithoutPyroWaveStreamsWhatIsSavedWhateverTheDecoderClaims() {
        CodecPlanner.Inputs in = capable("auto", 1920, 1080);
        in.capable = false;
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        LinkModes.Mode m = new LinkModes.Mode(3840, 2160, 60);
        Predicate<LinkModes.Mode> only30 = x -> x.fps <= 30;
        assertTrue(offered(in, 3840, 2160, false, c -> NOTHING));
        assertEquals(60, SessionSettings.pickedMode(p, false, m, true, only30).fps);
        assertEquals(0, notice(p, SizePick.NEW, 0, false, false));

        assertFalse("a phone", offered(in, 3840, 2160, true, c -> NOTHING));
        assertEquals(30, SessionSettings.pickedMode(p, true, m, true, only30).fps);
        assertEquals(60, SessionSettings.pickedMode(p, true, m, false, only30).fps);
        assertEquals(R.string.pyro_size_may_lag, notice(p, SizePick.NEW, 0, true, false));
    }

    @Test
    public void aPickThatLeavesPyroWaveFollowsTheDecoderOnATvToo() {
        CodecPlanner.Inputs in = capable("auto", 2560, 1440);
        in.sizePick = SizePick.NEW;
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertTrue(p.offForSize);
        assertNull(offer(in, 2560, 1440, false, c -> NOTHING));
        assertEquals(30, SessionSettings.pickedMode(p, false, new LinkModes.Mode(2560, 1440, 60), true, x -> x.fps <= 30).fps);
        assertEquals(R.string.pyro_size_codec, notice(p, SizePick.NEW, 1920, false, true));
    }

    @Test
    public void theMenuAsksTheDecoderOfTheFormatThatWillRun() {
        CodecPlanner.Inputs in = capable("auto", 1920, 1080);
        in.hostHevc = false;
        assertTrue(CodecPlanner.plan(in).pyrowave());
        assertFalse(offered(in, 3840, 2160, true, c -> m -> c != Codec.H264));
        assertTrue(offered(in, 3840, 2160, true, c -> m -> c == Codec.H264));
    }

    @Test
    public void aRateFromPyroWaveDoesntStartAnotherFormat() {
        assertEquals(0, SessionSettings.carriedKbps(300000, 2560, false));
        assertEquals(300000, SessionSettings.carriedKbps(300000, 2560, true));
        assertEquals(35000, SessionSettings.carriedKbps(35000, 0, false));
        CodecPlanner.Inputs in = capable("auto", 2560, 1440);
        in.sizePick = SizePick.KEPT;
        in.tierBlocks = t -> true;
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertEquals(Codec.HEVC, p.codec);
        assertEquals(R.string.pyro_size_codec, notice(p, SizePick.KEPT, 2560, true, true));
        assertEquals("said once", 0, notice(p, SizePick.KEPT, 0, true, true));
    }

    @Test
    public void aFixedRateLeavesRoomOnTheNetworkPort() {
        int max = SessionSettings.maxFixedKbps(false, 0, 100);
        assertEquals(80000, max);
        assertArrayEquals(new int[]{0, 20000, 30000, 40000, 50000, 60000, 80000}, Bitrates.normal(max, 0));
        assertEquals(80000, Bitrates.used(150000, false, 0, max));
        assertEquals(60000, Bitrates.used(60000, false, 0, max));
        assertEquals("unknown", 150000, SessionSettings.maxFixedKbps(false, 0, 0));
        assertEquals("gigabit", 150000, SessionSettings.maxFixedKbps(false, 0, 1000));
    }

    @Test
    public void pyroWaveStaysWithinTheNetworkPortWithoutATest() {
        for (String pref : new String[]{"auto", "pyrowave"}) {
            CodecPlanner.Inputs in = capable(pref, 2560, 1440);
            in.decode = t -> 2000;
            in.adapterMbps = 100;
            CodecPlanner.Plan p = CodecPlanner.plan(in);
            assertTrue(p.pyrowave());
            assertEquals("1440p needs 140 Mbps", 1920, p.width);
            assertEquals(80000, p.maxKbps);
            assertEquals(80000, p.startKbps);
            assertEquals("the engine paces to it", 100, p.linkClaimMbps);
            in.sizePick = SizePick.NEW;
            in.named = pref.equals("pyrowave");
            assertEquals(!in.named, CodecPlanner.plan(in).offForSize);
            assertNull("the menu knows the port too", offer(in, 2560, 1440, false, c -> NOTHING));
            in.adapterMbps = 1000;
            CodecPlanner.Plan gigabit = CodecPlanner.plan(in);
            in.adapterMbps = 0;
            assertEquals(CodecPlanner.plan(in).toString(), gigabit.toString());
            assertEquals(2560, gigabit.width);
        }
    }

    @Test
    public void aTvIsNotOfferedWhatItsDecoderCantPlay() {
        Predicate<LinkModes.Mode> upTo4k60 = m -> m.pixelRate() <= 3840L * 2160 * 60;
        CodecPlanner.Inputs in = capable("forceh265", 3840, 2160);
        in.named = true;
        in.sizePick = SizePick.KEPT;
        in.fps = 120;
        assertNull("4K120", SessionSettings.offer(in, SessionSettings.fpsAsk(in, 120), false, p -> upTo4k60).runs);
        assertEquals(60, SessionSettings.offer(in, SessionSettings.fpsAsk(in, 60), false, p -> upTo4k60).runs.fps);
        assertEquals(120, SessionSettings.offer(in, SessionSettings.sizeAsk(in, 1920, 1080), false, p -> upTo4k60).runs.fps);
        in.sizePick = SizePick.NONE;
        assertNull("an automatic 4K", SessionSettings.offer(in, SessionSettings.fpsAsk(in, 120), false, p -> upTo4k60).runs);
        assertEquals("a 4K TV that plays 1080p", new LinkModes.Mode(1920, 1080, 120), SessionSettings.offer(in,
                SessionSettings.fpsAsk(in, 120), false, p -> m -> m.height <= 1080).runs);
        in.fpsFree = true;
        assertEquals("an automatic rate", 60, SessionSettings.offer(in, SessionSettings.sizeAsk(in, 3840, 2160), false,
                p -> upTo4k60).runs.fps);
    }

    @Test
    public void onlyA60PickedInTheMenuTurnsOff120WhenPossible() {
        for (String[] kv : new String[][]{{"list_fps", "120"}, {"list_fps", "30"}, {"list_fps", "auto"},
                {"list_resolution", "1920x1080"}, {"list_fps", "60"}}) {
            ca.pyrovision.tv.settings.MapPrefs p = new ca.pyrovision.tv.settings.MapPrefs();
            p.putBoolean(HighFrameRate.PREF_KEY, true);
            StreamOverlay.keepPickedRate(p, kv[0], kv[1]);
            assertEquals(kv[1], !kv[1].equals("60"), p.getBoolean(HighFrameRate.PREF_KEY, false));
        }
        assertTrue("60 while 120 runs", StreamOverlay.changes("60", "60", "120", false));
    }

    @Test
    public void theConnectionIsBlamedOnlyForWhatItTakes() {
        LinkModes.Inputs in = new LinkModes.Inputs();
        in.autoSize = in.autoFps = true;
        in.deviceTop = new LinkModes.Mode(3840, 2160, 60);
        assertFalse("never measured", LinkModes.linkLimits(in));
        in.linkMbps = 300;
        assertFalse("fast enough", LinkModes.linkLimits(in));
        in.linkMbps = 40;
        assertTrue(LinkModes.linkLimits(in));
        in.linkMbps = 300;
        in.lowered = new LinkModes.Mode(1920, 1080, 60);
        assertTrue("a stream that stuttered", LinkModes.linkLimits(in));
        // 1440p saved, and the decoder can't do it at 120
        in = new LinkModes.Inputs();
        in.configured = new LinkModes.Mode(2560, 1440, 60);
        in.autoFps = true;
        in.deviceTop = new LinkModes.Mode(3840, 2160, 60);
        in.linkMbps = 300;
        assertEquals(60, LinkModes.choose(in).mode.fps);
        assertFalse("the decoder's limit", LinkModes.linkLimits(in));
    }

    @Test
    public void aRaisedRateNamesNoLimit() {
        assertEquals(R.string.pyro_mode_now, SessionSettings.raisedNotice(R.string.pyro_link_mode_now));
        assertEquals(R.string.pyro_mode_now, SessionSettings.raisedNotice(R.string.pyro_size_device));
        assertEquals("still true", R.string.pyro_size_codec, SessionSettings.raisedNotice(R.string.pyro_size_codec));
        assertEquals(0, SessionSettings.raisedNotice(0));
    }

    @Test
    public void leavingAChosenPyroWaveIsNewsOncePerChain() {
        assertTrue("a launch", SessionSettings.formatNews(false, 0));
        assertTrue("PyroWave ran until this restart", SessionSettings.formatNews(true, 1920));
        assertFalse("already said", SessionSettings.formatNews(true, 0));
    }

    @Test
    public void aMissingPyroWaveNamesTheRealReason() {
        ca.pyrovision.tv.pyrowave.ProbeStore s =
                new ca.pyrovision.tv.pyrowave.ProbeStore(new ca.pyrovision.tv.settings.MapPrefs());
        assertEquals(R.string.pyro_format_unchecked, SessionSettings.missingNotice(s.get("k"), false));
        assertEquals("the PC comes first", R.string.pyro_format_missing, SessionSettings.missingNotice(s.get("k"), true));
        s.record("k", false, "no Vulkan 1.3", null);
        assertEquals(R.string.pyro_format_missing, SessionSettings.missingNotice(s.get("k"), false));
        s.record("k", true, null, null);
        s.rendererDidNotStart("k", null);
        for (int i = 0; i < 3 && s.get("k").capable(); i++) s.rendererDidNotStart("k", null);
        assertFalse(s.get("k").capable());
        assertEquals(R.string.pyro_format_stopped, SessionSettings.missingNotice(s.get("k"), false));
        assertTrue("names the row", ca.pyrovision.tv.ui.Res.value("string", "pyro_format_stopped")
                .contains(ca.pyrovision.tv.ui.Res.value("string", "pyro_set_pyrowave_recheck")));
    }
}

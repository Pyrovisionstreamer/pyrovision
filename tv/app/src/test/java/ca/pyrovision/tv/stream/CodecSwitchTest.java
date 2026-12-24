package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.HashMap;
import java.util.Map;

import ca.pyrovision.tv.PyroStream;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.pyrowave.CodecPlanner;

public class CodecSwitchTest {
    static final CodecPlanner.Codec HEVC = CodecPlanner.Codec.HEVC;
    static final CodecPlanner.Codec PYROWAVE = CodecPlanner.Codec.PYROWAVE;

    static final class MapExtras implements CodecSwitch.Extras {
        final Map<String, Boolean> m = new HashMap<>();

        @Override
        public boolean get(String key) {
            return m.getOrDefault(key, false);
        }

        @Override
        public void set(String key, boolean on) {
            if (on) m.put(key, true);
            else m.remove(key);
        }
    }

    static CodecPlanner.Inputs started(String pref, String startKind, String appName, CodecSwitch.Extras e,
                                       boolean ethernet) {
        CodecPlanner.Inputs in = new CodecPlanner.Inputs();
        in.preference = pref;
        in.capable = true;
        in.ethernet = ethernet;
        in.desktopSource = SessionSettings.desktopSource(startKind, appName);
        in.desktopPyroWave = CodecSwitch.displayPyroWave(e);
        return in;
    }

    static CodecPlanner.Inputs started(String pref, String startKind) {
        return started(pref, startKind, "Desktop", new MapExtras(), true);
    }

    @Test
    public void aGameSwitchedToADisplayReconnectsWithHevc() {
        CodecPlanner.Inputs in = started("auto", "program");
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertTrue(p.pyrowave());
        CodecSwitch.Switch s = CodecSwitch.afterSwitch(in, p, true, null, "display");
        assertNotNull(s);
        assertEquals(HEVC, s.plan.codec);
        assertTrue(s.towardHevc());
        assertTrue(s.plan.reason, s.plan.reason.contains("not a whole display"));
        assertFalse(in.desktopSource);
    }

    @Test
    public void aDisplaySwitchedToAProgramReconnectsWithPyroWave() {
        CodecPlanner.Inputs in = started("auto", "display");
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertEquals(HEVC, p.codec);
        CodecSwitch.Switch s = CodecSwitch.afterSwitch(in, p, false, null, "program");
        assertNotNull(s);
        assertEquals(PYROWAVE, s.plan.codec);
        assertFalse(s.towardHevc());
        assertEquals(CodecPlanner.PYROWAVE_START_KBPS, s.plan.startKbps);
        assertTrue(s.plan.linkClaimMbps > 0);
        assertNotNull(CodecSwitch.afterSwitch(in, p, false, null, "app"));
    }

    @Test
    public void thisTvsScreenIsAWholeDisplay() {
        CodecPlanner.Inputs in = started("auto", "program");
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertTrue(p.pyrowave());
        CodecSwitch.Switch s = CodecSwitch.afterSwitch(in, p, true, "program", "screen");
        assertNotNull(s);
        assertEquals(HEVC, s.plan.codec);
        in = started("auto", "screen");
        p = CodecPlanner.plan(in);
        assertEquals(HEVC, p.codec);
        assertNotNull(CodecSwitch.afterSwitch(in, p, false, "screen", "program"));
        assertNull(CodecSwitch.afterSwitch(in, p, false, "screen", "display"));
        in = started("auto", "display");
        assertNull(CodecSwitch.afterSwitch(in, CodecPlanner.plan(in), false, "display", "screen"));
    }

    @Test
    public void aCodecChosenInSettingsNeverChanges() {
        for (String pref : new String[]{"pyrowave", "forceh265", "neverh265", "forceav1"}) {
            for (String[] kinds : new String[][]{{"program", "display"}, {"display", "program"}}) {
                CodecPlanner.Inputs in = started(pref, kinds[0]);
                CodecPlanner.Plan p = CodecPlanner.plan(in);
                assertNull(pref + " " + kinds[0], CodecSwitch.afterSwitch(in, p, p.pyrowave(), null, kinds[1]));
            }
        }
    }

    @Test
    public void graphicsMemoryMovesOnlyAutomaticToAnotherFormat() {
        for (String pref : new String[]{"auto", "pyrowave", "forceh265", "neverh265", "forceav1"}) {
            CodecPlanner.Inputs in = started(pref, "display");
            assertEquals(pref, pref.equals("auto"),
                    CodecSwitch.pyroWaveForMemory(true, in, CodecPlanner.plan(in), false));
        }
    }

    @Test
    public void aFallbacksCodecNeverChanges() {
        CodecPlanner.Inputs in = started(CodecPlanner.PREF_HEVC, "program");
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertNull(CodecSwitch.afterSwitch(in, p, false, null, "display"));
        in = started(CodecPlanner.PREF_HEVC, "display");
        assertNull(CodecSwitch.afterSwitch(in, CodecPlanner.plan(in), false, null, "program"));
        in = started("auto", "program");
        p = CodecPlanner.plan(in);
        assertTrue(p.pyrowave());
        assertNull(CodecSwitch.afterSwitch(in, p, false, null, "display"));
        in = started("auto", "display");
        in.blockedHere = true;
        assertNull(CodecSwitch.afterSwitch(in, CodecPlanner.plan(in), false, null, "program"));
        in.blockedHere = false;
        in.blockedOnPc = true;
        assertNull(CodecSwitch.afterSwitch(in, CodecPlanner.plan(in), false, null, "program"));
    }

    @Test
    public void noReconnectWhenAutoPlansTheSameCodec() {
        CodecPlanner.Inputs wifi = started("auto", "program", "Desktop", new MapExtras(), false);
        CodecPlanner.Plan p = CodecPlanner.plan(wifi);
        assertEquals(HEVC, p.codec);
        assertNull(CodecSwitch.afterSwitch(wifi, p, false, null, "display"));
        wifi = started("auto", "display", "Desktop", new MapExtras(), false);
        assertNull(CodecSwitch.afterSwitch(wifi, CodecPlanner.plan(wifi), false, null, "program"));
        CodecPlanner.Inputs fire = started("auto", "display");
        fire.capable = false;
        assertNull(CodecSwitch.afterSwitch(fire, CodecPlanner.plan(fire), false, null, "program"));
        CodecPlanner.Inputs stock = started("auto", "display");
        stock.hostLacksPyroWave = true;
        assertNull(CodecSwitch.afterSwitch(stock, CodecPlanner.plan(stock), false, null, "program"));
        CodecPlanner.Inputs slow = started("auto", "display");
        slow.measuredLinkMbps = 60;
        assertNull(CodecSwitch.afterSwitch(slow, CodecPlanner.plan(slow), false, null, "program"));
    }

    @Test
    public void aGameSwitchedToADisplayReconnectsWithHevcNeverAv1() {
        CodecPlanner.Inputs in = started("auto", "program", "Desktop", new MapExtras(), true);
        CodecPlanner.hostCodecs(in, 0x1 | 0x100 | 0x10000 | 0x00800000L);
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertTrue(p.pyrowave());
        CodecSwitch.Switch s = CodecSwitch.afterSwitch(in, p, true, null, "display");
        assertNotNull(s);
        assertEquals(HEVC, s.plan.codec);
        assertTrue(s.towardHevc());
    }

    @Test
    public void anAv1ChoiceNeverSwitches() {
        CodecPlanner.Inputs in = started("forceav1", "program", "Desktop", new MapExtras(), true);
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertEquals(CodecPlanner.Codec.AV1, p.codec);
        assertNull(CodecSwitch.afterSwitch(in, p, false, null, "display"));
        in = started("forceav1", "display", "Desktop", new MapExtras(), true);
        assertNull(CodecSwitch.afterSwitch(in, CodecPlanner.plan(in), false, null, "program"));
    }

    @Test
    public void noReconnectOnTheSameSideOfTheRule() {
        CodecPlanner.Inputs program = started("auto", "program");
        CodecPlanner.Plan p = CodecPlanner.plan(program);
        assertNull(CodecSwitch.afterSwitch(program, p, true, null, "program"));
        assertNull(CodecSwitch.afterSwitch(program, p, true, null, "app"));
        CodecPlanner.Inputs display = started("auto", "display");
        assertNull(CodecSwitch.afterSwitch(display, CodecPlanner.plan(display), false, null, "display"));
        assertNull(CodecSwitch.afterSwitch(program, p, true, null, null));
        assertNull(CodecSwitch.afterSwitch(null, p, true, null, "display"));
        assertNull(CodecSwitch.afterSwitch(program, null, true, null, "display"));
    }

    @Test
    public void theSwitchReconnectAlwaysPlansAfresh() {
        for (String startKind : new String[]{null, "display", "program", "app"}) {
            for (String app : new String[]{"Desktop", "desktop", "Steam Big Picture", null}) {
                for (String to : new String[]{"display", "program"}) {
                    CodecPlanner.Inputs in = started("auto", startKind, app, new MapExtras(), true);
                    CodecPlanner.Plan p = CodecPlanner.plan(in);
                    CodecSwitch.Switch s = CodecSwitch.afterSwitch(in, p, p.pyrowave(), null, to);
                    SessionSettings.RestartSource r = SessionSettings.restartSource(startKind, to, app);
                    String what = startKind + " " + app + " -> " + to;
                    assertEquals(what, r.dropOverrides, s != null);
                    assertEquals(what, to, r.startKind);
                    if (s != null) {
                        CodecPlanner.Inputs next = started("auto", r.startKind, app, new MapExtras(), true);
                        assertEquals(what, s.plan.codec, CodecPlanner.plan(next).codec);
                    }
                }
            }
        }
    }

    @Test
    public void onlyTheSourceThisMenuAskedFor() {
        SourceRef m1 = new SourceRef("display", "DP-1"), m2 = new SourceRef("display", "DP-2");
        SourceRef game = new SourceRef("program", "w1"), other = new SourceRef("program", "w2");
        SourceRef steam = new SourceRef("app", "app:7f3a");
        assertTrue(CodecSwitch.ownSwitch(m1, new SourceRef("display", "DP-1"), null, false));
        assertTrue(CodecSwitch.ownSwitch(game, game, game, false));
        assertFalse(CodecSwitch.ownSwitch(m1, m2, m2, false));
        assertFalse(CodecSwitch.ownSwitch(game, other, other, false));
        assertFalse(CodecSwitch.ownSwitch(game, m1, m1, false));
        assertFalse(CodecSwitch.ownSwitch(null, m1, m1, true));
        assertFalse(CodecSwitch.ownSwitch(null, game, steam, true));
        assertFalse(CodecSwitch.ownSwitch(m1, null, null, true));
    }

    @Test
    public void aHostAppsWindowOnly() {
        SourceRef m1 = new SourceRef("display", "DP-1");
        SourceRef window = new SourceRef("program", "w1"), other = new SourceRef("program", "w2");
        SourceRef steam = new SourceRef("app", "app:7f3a"), browser = new SourceRef("app", "app:99");
        assertTrue(CodecSwitch.ownSwitch(steam, window, steam, false));
        assertTrue(CodecSwitch.ownSwitch(steam, window, steam, true));
        assertTrue(CodecSwitch.ownSwitch(steam, window, window, true));
        assertFalse(CodecSwitch.ownSwitch(steam, other, other, false));
        assertFalse(CodecSwitch.ownSwitch(steam, other, browser, false));
        assertFalse(CodecSwitch.ownSwitch(steam, m1, m1, true));
    }

    @Test
    public void anAskEndsWithTheFirstLiveChangeOrWhenItIsOnScreen() {
        SourceRef m1 = new SourceRef("display", "DP-1"), m2 = new SourceRef("display", "DP-2");
        SourceRef game = new SourceRef("program", "w1");
        SourceRef steam = new SourceRef("app", "app:7f3a");
        assertNull(CodecSwitch.askAfterLive(m1, true));
        assertNull(CodecSwitch.askAfterLive(m1, false));
        assertNull(CodecSwitch.askAfterLive(game, false));
        assertNull(CodecSwitch.askAfterLive(null, false));
        assertNull(CodecSwitch.askAfterLive(steam, true));
        assertEquals(steam, CodecSwitch.askAfterLive(steam, false));
        assertTrue(CodecSwitch.askSettled(m1, new SourceRef("display", "DP-1")));
        assertTrue(CodecSwitch.askSettled(game, game));
        assertFalse(CodecSwitch.askSettled(m1, m2));
        assertFalse(CodecSwitch.askSettled(m1, null));
        assertFalse(CodecSwitch.askSettled(null, m1));
        assertFalse(CodecSwitch.askSettled(steam, steam));
    }

    @Test
    public void theSwitchItselfMustCross() {
        CodecPlanner.Inputs in = started("auto", "program");
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertTrue(p.pyrowave());
        assertNull(CodecSwitch.afterSwitch(in, p, true, "display", "display"));
        assertNotNull(CodecSwitch.afterSwitch(in, p, true, "program", "display"));
        CodecPlanner.Inputs desk = started("auto", "display");
        CodecPlanner.Plan h = CodecPlanner.plan(desk);
        assertNull(CodecSwitch.afterSwitch(desk, h, false, "program", "program"));
        assertNotNull(CodecSwitch.afterSwitch(desk, h, false, "display", "program"));
        assertNull(CodecSwitch.afterSwitch(in, p, true, "display", "program"));
    }

    @Test
    public void outOfMemoryOnTheSwitchsHevcReconnectsOnceWithPyroWave() {
        MapExtras e = new MapExtras();
        CodecPlanner.Inputs in = started("auto", "program", "Desktop", e, true);
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertTrue(p.pyrowave());

        CodecSwitch.Switch s = CodecSwitch.afterSwitch(in, p, true, null, "display");
        CodecSwitch.reconnecting(e);
        CodecSwitch.switching(e, s.towardHevc());
        assertTrue(CodecSwitch.switchedToHevc(e));
        assertTrue(e.get(PyroStream.EXTRA_SWITCHED_TO_HEVC));

        in = started("auto", "display", "Desktop", e, true);
        p = CodecPlanner.plan(in);
        assertEquals(HEVC, p.codec);
        assertTrue(CodecSwitch.pyroWaveForMemory(CodecSwitch.switchedToHevc(e), in, p, false));
        CodecSwitch.reconnecting(e);
        CodecSwitch.keepPyroWave(e);
        assertFalse(CodecSwitch.switchedToHevc(e));
        assertTrue(e.get(PyroStream.EXTRA_DISPLAY_PYROWAVE));

        in = started("auto", "display", "Desktop", e, true);
        p = CodecPlanner.plan(in);
        assertTrue(p.pyrowave());
        assertTrue(p.reason, p.reason.contains("graphics memory"));
        assertFalse(CodecSwitch.pyroWaveForMemory(CodecSwitch.switchedToHevc(e), in, p, false));
        assertFalse(CodecSwitch.pyroWaveForMemory(true, in, p, false));
        assertNull(CodecSwitch.afterSwitch(in, p, true, null, "program"));
    }

    @Test
    public void theChainNeverLoopsAndAFreshStartFollowsSwitchesAgain() {
        MapExtras e = new MapExtras();
        CodecSwitch.reconnecting(e);
        CodecSwitch.keepPyroWave(e);
        for (int i = 0; i < 3; i++) {
            CodecSwitch.reconnecting(e);
            assertTrue(CodecSwitch.displayPyroWave(e));
            assertFalse(CodecSwitch.switchedToHevc(e));
        }
        for (String[] kinds : new String[][]{{"display", "program"}, {"program", "display"}}) {
            CodecPlanner.Inputs in = started("auto", kinds[0], "Desktop", e, true);
            CodecPlanner.Plan p = CodecPlanner.plan(in);
            assertTrue(kinds[0], p.pyrowave());
            assertNull(kinds[0], CodecSwitch.afterSwitch(in, p, true, null, kinds[1]));
            assertFalse(kinds[0], CodecSwitch.pyroWaveForMemory(CodecSwitch.switchedToHevc(e), in, p, false));
        }
        MapExtras fresh = new MapExtras();
        CodecPlanner.Inputs in = started("auto", "display", "Desktop", fresh, true);
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertEquals(HEVC, p.codec);
        assertNotNull(CodecSwitch.afterSwitch(in, p, false, null, "program"));
    }

    @Test
    public void theMarkLastsOneReconnect() {
        MapExtras e = new MapExtras();
        CodecSwitch.reconnecting(e);
        CodecSwitch.switching(e, true);
        CodecSwitch.reconnecting(e);
        assertFalse(CodecSwitch.switchedToHevc(e));
        CodecPlanner.Inputs in = started("auto", "display", "Desktop", e, true);
        assertFalse(CodecSwitch.pyroWaveForMemory(CodecSwitch.switchedToHevc(e), in, CodecPlanner.plan(in), false));
        assertFalse(CodecSwitch.displayPyroWave(e));
    }

    @Test
    public void elsewhereOutOfMemoryStillShowsTheDialog() {
        MapExtras home = new MapExtras();
        CodecPlanner.Inputs in = started("auto", "display", "Desktop", home, true);
        assertFalse(CodecSwitch.pyroWaveForMemory(CodecSwitch.switchedToHevc(home), in, CodecPlanner.plan(in), false));
        MapExtras e = new MapExtras();
        CodecSwitch.reconnecting(e);
        CodecSwitch.switching(e, false);
        assertFalse(CodecSwitch.switchedToHevc(e));
        assertTrue(e.m.isEmpty());
        CodecPlanner.Inputs game = started("auto", "program", "Desktop", e, true);
        CodecPlanner.Plan p = CodecPlanner.plan(game);
        assertTrue(p.pyrowave());
        assertFalse(CodecSwitch.pyroWaveForMemory(true, game, p, false));
        CodecPlanner.Inputs forced = started(CodecPlanner.PREF_HEVC, "display", "Desktop", e, true);
        assertFalse(CodecSwitch.pyroWaveForMemory(true, forced, CodecPlanner.plan(forced), false));
        CodecPlanner.Inputs wifi = started("auto", "display", "Desktop", e, false);
        assertFalse(CodecSwitch.pyroWaveForMemory(true, wifi, CodecPlanner.plan(wifi), false));
        CodecPlanner.Inputs blocked = started("auto", "display", "Desktop", e, true);
        blocked.blockedHere = true;
        assertFalse(CodecSwitch.pyroWaveForMemory(true, blocked, CodecPlanner.plan(blocked), false));
        CodecPlanner.Inputs stock = started("auto", "display", "Desktop", e, true);
        stock.hostLacksPyroWave = true;
        assertFalse(CodecSwitch.pyroWaveForMemory(true, stock, CodecPlanner.plan(stock), false));
        assertFalse(CodecSwitch.pyroWaveForMemory(true, null, null, false));
    }

    @Test
    public void theGuardLeavesAnotherReconnectAlone() {
        MapExtras e = new MapExtras();
        CodecSwitch.reconnecting(e);
        CodecSwitch.switching(e, true);
        CodecPlanner.Inputs in = started("auto", "display", "Desktop", e, true);
        CodecPlanner.Plan p = CodecPlanner.plan(in);
        assertTrue(CodecSwitch.pyroWaveForMemory(true, in, p, false));
        assertFalse(CodecSwitch.pyroWaveForMemory(true, in, p, true));
    }

    @Test
    public void theLinesWords() throws Exception {
        String xml = read("res/values/pyro_strings.xml");
        assertTrue(xml.contains("<string name=\"pyro_switch_sharper\">Switching to %1$s for a sharper desktop…</string>"));
        assertTrue(xml.contains("<string name=\"pyro_switch_pyrowave\">Switching to PyroWave for lower latency…</string>"));
        assertTrue(xml.contains("<string name=\"pyro_switch_no_memory\">Not enough PC graphics memory"
                + " for %1$s. Staying on PyroWave…</string>"));
        assertTrue(xml.contains("<string name=\"pyro_pyrowave_fallback\">Network too slow for PyroWave."
                + " Switching to %1$s…</string>"));
        assertTrue(xml.contains("<string name=\"pyro_pyrowave_not_offered\">This PC doesn\\'t offer PyroWave."
                + " Switching to %1$s…</string>"));
        assertTrue(xml.contains("<string name=\"pyro_pyrowave_fallback_generic\">Network too slow for PyroWave."
                + " Switching video format…</string>"));
        assertTrue(xml.contains("<string name=\"pyro_switch_no_memory_generic\">Not enough PC graphics"
                + " memory. Staying on PyroWave…</string>"));
        assertFalse(xml.contains("pyro_av1_failed"));
        assertFalse(xml.contains("H.264"));
        assertEquals(null, CodecPlanner.announced(CodecPlanner.Codec.H264));
        assertEquals("AV1", CodecPlanner.label(CodecPlanner.Codec.AV1));
        assertEquals("HEVC", CodecPlanner.label(CodecPlanner.Codec.HEVC));
        assertEquals("H.264", CodecPlanner.label(CodecPlanner.Codec.H264));
    }

    private static String read(String path) throws Exception {
        for (String p : new String[]{"src/main", "app/src/main", "tv/app/src/main"}) {
            File f = new File(p, path);
            if (f.isFile()) return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
        }
        throw new AssertionError("can't find " + path + " from " + new File(".").getAbsolutePath());
    }
}

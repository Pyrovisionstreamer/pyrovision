package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.Arrays;
import java.util.Collections;
import java.util.List;

import ca.pyrovision.tv.link.LinkModels;
import ca.pyrovision.tv.link.LinkModels.Display;
import ca.pyrovision.tv.link.LinkModels.Screen;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;

public class PcScreenTest {
    static final Display M1 = new Display("edid:giga", "Monitor 1", "G32QC", "DP-1", 2560, 1440, 59.94, false, null);
    static final Display M2 = new Display("edid:lg", "Monitor 2", "LG", "DP-2", 2560, 1440, 59.94, false, null);

    static Sources v110(boolean active, Screen.Mode mode) {
        return new Sources(Arrays.asList(M1, M2), Collections.emptyList(),
                new Screen(1920, 1080, 120, Collections.emptyList(), true, active, mode, Screen.POLICY_MATCH));
    }

    static Sources v19() {
        return new Sources(Arrays.asList(M1, M2), Collections.emptyList(),
                new Screen(1920, 1080, 120, Collections.emptyList()));
    }

    @Test
    public void displaysAreTheMonitorsOnly() {
        assertEquals(Arrays.asList(M1.ref(), M2.ref()), PcScreen.displayRows(v110(false, null)));
        assertEquals(Arrays.asList(M1.ref(), M2.ref()), PcScreen.displayRows(v110(true, new Screen.Mode(1920, 1080, 120))));
        assertEquals(Arrays.asList(M1.ref(), M2.ref()), PcScreen.displayRows(v19()));
        assertTrue(PcScreen.displayRows(null).isEmpty());
        assertTrue(PcScreen.displayRows(Sources.empty()).isEmpty());
    }

    @Test
    public void whatIsOnScreen() {
        assertEquals(SourceRef.screen(), PcScreen.activeIn(v110(true, null), M1.ref()));
        assertEquals(M1.ref(), PcScreen.activeIn(v110(false, null), M1.ref()));
        assertNull(PcScreen.activeIn(v19(), null));
        LinkModels.Program p = new LinkModels.Program("win:1", "Steam", "Steam", "steam", true, null);
        Sources s = new Sources(Collections.emptyList(), Collections.singletonList(p),
                new Screen(1920, 1080, 120, Collections.emptyList(), true, true, null, Screen.POLICY_MATCH));
        assertEquals(p.ref(), PcScreen.activeIn(s, null));
    }

    @Test
    public void desktopLaunchesAskForAMonitorProgramLaunchesDoNot() {
        assertTrue(PcScreen.launchShowsMonitor(true, LinkModels.KIND_DISPLAY, LinkModels.KIND_DISPLAY));
        assertFalse(PcScreen.launchShowsMonitor(true, LinkModels.KIND_PROGRAM, LinkModels.KIND_PROGRAM));
        assertFalse(PcScreen.launchShowsMonitor(true, LinkModels.KIND_APP, LinkModels.KIND_APP));
        assertFalse(PcScreen.launchShowsMonitor(true, null, LinkModels.KIND_PROGRAM));
        assertFalse(PcScreen.launchShowsMonitor(true, null, LinkModels.KIND_APP));
        assertFalse(PcScreen.launchShowsMonitor(true, LinkModels.KIND_PROGRAM, LinkModels.KIND_DISPLAY));
        assertTrue(PcScreen.launchShowsMonitor(true, null, LinkModels.KIND_DISPLAY));
        assertTrue(PcScreen.launchShowsMonitor(true, null, LinkModels.KIND_SCREEN));
        assertFalse(PcScreen.launchShowsMonitor(false, null, null));
        assertFalse(PcScreen.launchShowsMonitor(false, LinkModels.KIND_DISPLAY, LinkModels.KIND_DISPLAY));
    }

    @Test
    public void continueJoiningAStreamOfUnknownSourceSendsNothing() {
        assertFalse(PcScreen.launchShowsMonitor(true, null, null));
    }

    @Test
    public void onWindowsAProgramPickOnAMonitorStreamReconnects() {
        SourceRef program = new SourceRef(LinkModels.KIND_PROGRAM, "win:1");
        SourceRef app = new SourceRef(LinkModels.KIND_APP, "app:1");
        assertTrue(PcScreen.pickReconnects(true, true, program));
        assertTrue(PcScreen.pickReconnects(true, true, app));
        assertFalse(PcScreen.pickReconnects(true, true, M2.ref()));
        assertFalse(PcScreen.pickReconnects(true, false, program));
        assertFalse(PcScreen.pickReconnects(false, true, program));
        assertFalse(PcScreen.pickReconnects(true, true, null));
    }

    @Test
    public void theLaunchQueryCarriesTheFlag() throws Exception {
        assertEquals("&virtualDisplay=0", PcScreen.launchQuery(true));
        assertEquals("", PcScreen.launchQuery(false));
        String game = read("java/ca/pyrovision/tv/core/Game.java");
        assertTrue(game.contains(".setShowPcMonitor(pyroLaunchShowsMonitor())"));
        assertFalse(game.contains("pyro_pc_screen"));
        assertTrue(game.contains("d.pcScreen = ca.pyrovision.tv.stream.PcScreen.MONITOR;"));
        String http = read("java/ca/pyrovision/tv/core/nvstream/http/NvHTTP.java");
        int flag = http.indexOf("PcScreen.launchQuery(context.streamConfig.getShowPcMonitor())");
        assertTrue(flag > 0);
        assertTrue(flag > http.indexOf("\"&gcpersist=\""));
        assertTrue(flag < http.indexOf("MoonBridge.getLaunchUrlQueryParameters()", flag));
    }

    @Test
    public void noSettingNoticeOrScreenWords() throws Exception {
        String strings = read("res/values/pyro_strings.xml");
        for (String gone : new String[]{"pyro_set_pc_screen", "pyro_pc_screen_", "pyro_screen_notice",
                "pyro_screen_tv", "pyro_screen_device", "pyro_screen_hint", "pyro_screen_unavailable"}) {
            assertFalse(gone, strings.contains("name=\"" + gone));
        }
    }

    private static String read(String path) throws Exception {
        for (String p : new String[]{"src/main", "app/src/main", "tv/app/src/main"}) {
            java.io.File f = new java.io.File(p, path);
            if (f.isFile()) {
                return new String(java.nio.file.Files.readAllBytes(f.toPath()), java.nio.charset.StandardCharsets.UTF_8);
            }
        }
        throw new AssertionError("can't find " + path + " from " + new java.io.File(".").getAbsolutePath());
    }

    @Test
    public void thePanelIsTheLargestModeAtItsBestRefresh() {
        List<DisplayModes.Mode> fire = Arrays.asList(new DisplayModes.Mode(1, 3840, 2160, 60f),
                new DisplayModes.Mode(2, 3840, 2160, 59.94f), new DisplayModes.Mode(3, 1920, 1080, 120f),
                new DisplayModes.Mode(4, 3840, 2160, 50f));
        DisplayModes.Mode p = PcScreen.panel(fire);
        assertEquals(3840, p.width);
        assertEquals(60f, p.hz, 1e-6);
        List<DisplayModes.Mode> phone = Arrays.asList(new DisplayModes.Mode(1, 1440, 3168, 60f),
                new DisplayModes.Mode(2, 1440, 3168, 120f), new DisplayModes.Mode(3, 1080, 2376, 120f));
        p = PcScreen.panel(phone);
        assertEquals(3168, p.width);
        assertEquals(1440, p.height);
        assertEquals(120f, p.hz, 1e-6);
        assertNull(PcScreen.panel(null));
        assertNull(PcScreen.panel(Collections.emptyList()));
    }

    @Test
    public void monitorsProgramsAndAppsAreRememberedNeverTheScreen() {
        assertTrue(PcScreen.remembered(M1.ref()));
        assertTrue(PcScreen.remembered(new SourceRef(LinkModels.KIND_PROGRAM, "win:1")));
        assertTrue(PcScreen.remembered(new SourceRef(LinkModels.KIND_APP, "app:1")));
        assertFalse(PcScreen.remembered(SourceRef.screen()));
        assertFalse(PcScreen.remembered(null));
    }

    @Test
    public void continueResumesAMonitorOrProgramAsBefore() {
        Sources s = v110(false, null);
        assertEquals(M2.ref(), PcScreen.continueSource(M2.ref(), true, s));
        SourceRef program = new SourceRef(LinkModels.KIND_PROGRAM, "win:1");
        assertEquals(program, PcScreen.continueSource(program, true, s));
        assertEquals(M1.ref(), PcScreen.continueSource(M2.ref(), false, s));
        assertEquals(M1.ref(), PcScreen.continueSource(null, false, s));
        Display activeM2 = new Display("edid:lg", "Monitor 2", "LG", "DP-2", 2560, 1440, 59.94, true, null);
        assertEquals(activeM2.ref(), PcScreen.defaultMonitor(new Sources(Arrays.asList(M1, activeM2),
                Collections.emptyList(), null)));
        assertNull(PcScreen.continueSource(null, false, Sources.empty()));
        assertNull(PcScreen.defaultMonitor(null));
    }

    @Test
    public void aStoredContinueOnThisTvsDisplayFallsBackToTheDefaultMonitor() throws Exception {
        Sources s = v110(false, null);
        assertEquals(M1.ref(), PcScreen.continueSource(SourceRef.screen(), true, s));
        SourceRef displayForm = ca.pyrovision.tv.link.LinkJson.event("{\"type\": \"source_changed\","
                + " \"source\": {\"kind\": \"display\", \"id\": \"screen\"}, \"live\": true}").source;
        assertEquals(SourceRef.screen(), displayForm);
        assertEquals(M1.ref(), PcScreen.continueSource(displayForm, true, s));
        assertEquals(M1.ref(), PcScreen.reconnectSource(SourceRef.screen(), s));
        assertNull(PcScreen.reconnectSource(SourceRef.screen(), Sources.empty()));
        assertEquals(M2.ref(), PcScreen.reconnectSource(M2.ref(), s));
        SourceRef program = new SourceRef(LinkModels.KIND_PROGRAM, "win:1");
        assertEquals(program, PcScreen.reconnectSource(program, s));
        assertNull(PcScreen.reconnectSource(null, s));
    }

    @Test
    public void monitorsWaitForTheStreamProgramsDoNot() {
        assertTrue(PcScreen.selectOnceStreaming(M1.ref(), false));
        assertFalse(PcScreen.selectOnceStreaming(new SourceRef(LinkModels.KIND_PROGRAM, "win:1"), false));
        assertFalse(PcScreen.selectOnceStreaming(M1.ref(), true));
        assertFalse(PcScreen.selectOnceStreaming(null, false));
    }

    @Test
    public void aPickEndsTheDroppedPendingSourcesSwitching() {
        assertNull(PcScreen.switchingAfterDrop(M1.ref(), M1.ref()));
        assertEquals(M1.ref(), PcScreen.switchingAfterDrop(M1.ref(), M2.ref()));
        assertEquals(M1.ref(), PcScreen.switchingAfterDrop(M1.ref(), null));
        assertNull(PcScreen.switchingAfterDrop(null, M2.ref()));
    }

    @Test
    public void anAppPickEndsAnySwitchingLeft() {
        assertNull(PcScreen.switchingAfterPick(M1.ref(), null, true));
        assertNull(PcScreen.switchingAfterPick(M1.ref(), M2.ref(), true));
        assertEquals(M1.ref(), PcScreen.switchingAfterPick(M1.ref(), M2.ref(), false));
        assertNull(PcScreen.switchingAfterPick(M2.ref(), M2.ref(), false));
    }

    @Test
    public void aReportedScreenStillPlansAsAWholeDisplay() {
        assertTrue(SessionSettings.desktopSource(LinkModels.KIND_SCREEN, null));
        Sources s = v110(true, new Screen.Mode(1920, 1080, 240));
        assertEquals(240, HighFrameRate.sourceRefreshHz(s, SourceRef.screen(), true, true), 1e-9);
    }
}

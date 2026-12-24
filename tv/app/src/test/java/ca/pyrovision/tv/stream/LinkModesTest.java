package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.settings.MapPrefs;
import ca.pyrovision.tv.stream.LinkModes.Mode;

public class LinkModesTest {
    private static final Mode K4_120 = new Mode(3840, 2160, 120), K4_60 = new Mode(3840, 2160, 60),
            P1440_120 = new Mode(2560, 1440, 120), P1440_60 = new Mode(2560, 1440, 60),
            P1080_120 = new Mode(1920, 1080, 120), P1080_60 = new Mode(1920, 1080, 60),
            P1080_30 = new Mode(1920, 1080, 30), P720_60 = new Mode(1280, 720, 60);

    @Test
    public void theTable() {
        assertEquals(0, LinkModes.maxPixelRate(0));
        assertEquals(0, LinkModes.maxPixelRate(1000));
        assertEquals(0, LinkModes.maxPixelRate(180));
        assertEquals(3840L * 2160 * 60, LinkModes.maxPixelRate(179));
        assertEquals(3840L * 2160 * 60, LinkModes.maxPixelRate(100));
        assertEquals(3840L * 2160 * 60, LinkModes.maxPixelRate(94));
        assertEquals(3840L * 2160 * 60, LinkModes.maxPixelRate(90));
        assertEquals(2560L * 1440 * 60, LinkModes.maxPixelRate(89));
        assertEquals(2560L * 1440 * 60, LinkModes.maxPixelRate(45));
        assertEquals(1920L * 1080 * 60, LinkModes.maxPixelRate(44));
        assertEquals(1920L * 1080 * 60, LinkModes.maxPixelRate(5));
    }

    @Test
    public void aFastOrUnknownLinkKeepsTheTop() {
        assertEquals(K4_120, LinkModes.recommend(K4_120, 0));
        assertEquals(K4_120, LinkModes.recommend(K4_120, 940));
    }

    @Test
    public void frameRateGoesFirst() {
        assertEquals(K4_60, LinkModes.recommend(K4_120, 100));
        assertEquals(P1440_120, LinkModes.recommend(P1440_120, 100));
        assertEquals(P1080_120, LinkModes.recommend(P1080_120, 100));
        assertEquals(P1440_60, LinkModes.recommend(P1440_120, 50));
    }

    @Test
    public void thenResolutionAndNeverBelow1080p60() {
        assertEquals(P1440_60, LinkModes.recommend(K4_60, 50));
        assertEquals(P1440_60, LinkModes.recommend(K4_120, 50));
        assertEquals(P1080_60, LinkModes.recommend(K4_120, 20));
        assertEquals(P1080_60, LinkModes.recommend(P1080_120, 20));
        assertEquals(P1080_60, LinkModes.recommend(P1080_60, 5));
        assertEquals(P1080_30, LinkModes.recommend(P1080_30, 5));
        assertEquals(P720_60, LinkModes.recommend(P720_60, 5));
        assertEquals(new Mode(2520, 1080, 60), LinkModes.recommend(new Mode(5120, 2194, 60), 20));
    }

    @Test
    public void aPickedRowIsNotLowered() {
        assertEquals(new Mode(1920, 1080, 120), LinkModes.recommend(K4_120, 50, false, true));
        assertEquals(K4_60, LinkModes.recommend(K4_120, 50, true, false));
        assertEquals(K4_120, LinkModes.recommend(K4_120, 50, false, false));
    }

    @Test
    public void theStartBitrateOnlyWhereEvenTheFloorModeIsTooMuch() {
        assertEquals(40000, LinkModes.recommendedStartKbps(100, 40000, K4_60));
        assertEquals(40000, LinkModes.recommendedStartKbps(0, 40000, P1080_60));
        assertEquals(40000, LinkModes.recommendedStartKbps(50, 40000, P1080_60));
        assertEquals(24000, LinkModes.recommendedStartKbps(40, 40000, P1080_60));
        assertEquals(40000, LinkModes.recommendedStartKbps(40, 40000, P1440_60));
        assertEquals(10000, LinkModes.recommendedStartKbps(8, 40000, P1080_60));
    }

    @Test
    public void aReconnectsStartHint() {
        assertEquals(13500, LinkModes.hintKbps(30000, K4_60, P1440_60, 150000));
        assertEquals(40000, LinkModes.hintKbps(30000, P1080_60, K4_60, 40000));
        assertEquals(10000, LinkModes.hintKbps(12000, K4_120, P1080_60, 150000));
        assertEquals(0, LinkModes.hintKbps(0, K4_60, P1080_60, 40000));
    }

    @Test
    public void changedALot() {
        assertTrue(LinkModes.changedALot(-1, 100));
        assertFalse(LinkModes.changedALot(100, 94));
        assertFalse(LinkModes.changedALot(100, 120));
        assertTrue(LinkModes.changedALot(100, 130));
        assertTrue(LinkModes.changedALot(100, 70));
        assertTrue(LinkModes.changedALot(95, 85));
        assertTrue(LinkModes.changedALot(100, 0));
        assertTrue(LinkModes.changedALot(0, 100));
        assertFalse(LinkModes.changedALot(0, 0));
    }

    @Test
    public void aNetworkTestThatChangedALotEndsALowering() {
        LinkModes.Store store = new LinkModes.Store(new MapPrefs());
        assertEquals(-1, store.recommendationMbps("k"));
        store.followAdapter("k", 100);
        assertEquals(100, store.recommendationMbps("k"));
        store.lower("k", P1440_60, 0, 1000);
        assertFalse(store.onNetworkTest("k", 94));
        assertEquals(P1440_60, store.lowered("k"));
        assertTrue(store.onNetworkTest("k", 0));
        assertEquals(0, store.recommendationMbps("k"));
        assertNull(store.lowered("k"));
    }

    @Test
    public void anAdapterOfAnotherRowUpdatesTheRecommendationButKeepsALowering() {
        LinkModes.Store store = new LinkModes.Store(new MapPrefs());
        store.followAdapter("k", 1000);
        assertEquals(1000, store.recommendationMbps("k"));
        store.lower("k", P1440_60, 0, 1000);
        store.followAdapter("k", 940);
        assertEquals(1000, store.recommendationMbps("k"));
        store.followAdapter("k", 100);
        assertEquals(100, store.recommendationMbps("k"));
        assertEquals(P1440_60, store.lowered("k"));
        store.followAdapter("k", 0);
        assertEquals(100, store.recommendationMbps("k"));
    }

    @Test
    public void stepDownOrderAndFloors() {
        assertEquals(K4_60, LinkModes.stepDown(K4_120));
        assertEquals(P1440_60, LinkModes.stepDown(K4_60));
        assertEquals(P1080_60, LinkModes.stepDown(P1440_60));
        assertNull(LinkModes.stepDown(P1080_60));
        assertNull(LinkModes.stepDown(P1080_30));
        assertNull(LinkModes.stepDown(P720_60));
        assertEquals(P1080_60, LinkModes.stepDown(P1080_120));
        assertEquals(P1440_120, LinkModes.stepDown(K4_120, false, true));
    }

    @Test
    public void oneCardOfAKindPerTenMinutes() {
        assertTrue(LinkModes.popupAllowed(0, 1_000_000));
        assertFalse(LinkModes.popupAllowed(1_000_000, 1_599_999));
        assertTrue(LinkModes.popupAllowed(1_000_000, 1_600_000));
        assertTrue(LinkModes.popupAllowed(2_000_000, 1_000_000));
        LinkModes.Store store = new LinkModes.Store(new MapPrefs());
        assertEquals(0, store.popupShownMs("down"));
        store.popupShown("down", 1_234_567_890_123L);
        assertEquals(1_234_567_890_123L, store.popupShownMs("down"));
        assertEquals(0, store.popupShownMs("up"));
    }

    @Test
    public void theLoweredModeIsRememberedWithItsHintAndClimbsBack() {
        LinkModes.Store store = new LinkModes.Store(new MapPrefs());
        store.lower("k", P1080_60, 13500, 1000);
        assertEquals(P1080_60, store.lowered("k"));
        assertEquals(13500, store.takeHint("k"));
        assertEquals(0, store.takeHint("k"));
        assertEquals(P1440_60, store.climb("k", K4_120, 0, 2000));
        assertEquals(K4_60, store.climb("k", K4_120, 0, 3000));
        assertEquals(K4_120, store.climb("k", K4_120, 0, 4000));
        assertNull(store.lowered("k"));
        assertNull(store.climb("k", K4_120, 0, 5000));
        assertNull(LinkModes.stepUp(K4_60, K4_60));
        assertEquals(K4_120, LinkModes.stepUp(K4_60, K4_120));
    }

    @Test
    public void aClimbThatHadToBeLoweredAgainDoublesTheNextWait() {
        LinkModes.Store store = new LinkModes.Store(new MapPrefs());
        assertEquals(LinkModes.CLIMB_AFTER_CLEAN_MS, LinkModes.climbWaitMs(store.failedClimbs("k")));
        store.lower("k", P1440_60, 0, 0);
        store.climb("k", K4_60, 0, 1_000_000);
        store.lower("k", P1440_60, 0, 1_000_000 + 3_600_000);
        assertEquals(1, store.failedClimbs("k"));
        assertEquals(2 * LinkModes.CLIMB_AFTER_CLEAN_MS, LinkModes.climbWaitMs(store.failedClimbs("k")));
        store.climb("k", K4_60, 0, 10_000_000);
        store.lower("k", P1440_60, 0, 10_000_001);
        assertEquals(4 * LinkModes.CLIMB_AFTER_CLEAN_MS, LinkModes.climbWaitMs(store.failedClimbs("k")));
        assertEquals(LinkModes.CLIMB_AFTER_CLEAN_MS << 5, LinkModes.climbWaitMs(99));
        store.climb("k", K4_60, 0, 20_000_000);
        store.lower("k", P1440_60, 0, 20_000_000 + 2 * 86_400_000L);
        assertEquals(2, store.failedClimbs("k"));
        store.followAdapter("k", 100);
        assertTrue(store.onNetworkTest("k", 40));
        assertEquals(0, store.failedClimbs("k"));
    }

    @Test
    public void settingsClearEveryLowering() {
        LinkModes.Store store = new LinkModes.Store(new MapPrefs());
        store.lower("a", P1080_60, 0, 0);
        store.lower("b", P1440_60, 0, 0);
        store.clearAll();
        assertNull(store.lowered("a"));
        assertNull(store.lowered("b"));
        store.lower("a", P1440_60, 0, 0);
        assertEquals(P1440_60, store.lowered("a"));
    }

    @Test
    public void theLastModeAndAMoveToANewKey() {
        MapPrefs prefs = new MapPrefs();
        LinkModes.Store store = new LinkModes.Store(prefs);
        store.followAdapter("old", 100);
        store.lower("old", P1440_60, 9000, 0);
        store.streamed("old", P1440_60);
        assertEquals(P1440_60, store.lastMode("old"));
        assertTrue(store.move("old", "new") >= 4);
        assertEquals(100, store.recommendationMbps("new"));
        assertEquals(P1440_60, store.lowered("new"));
        assertEquals(P1440_60, store.lastMode("new"));
        assertEquals(9000, store.takeHint("new"));
        assertEquals(-1, store.recommendationMbps("old"));
    }

    private static LinkModes.Inputs auto(Mode device, int linkMbps) {
        LinkModes.Inputs in = new LinkModes.Inputs();
        in.autoSize = true;
        in.autoFps = true;
        in.deviceTop = device;
        in.linkMbps = linkMbps;
        return in;
    }

    @Test
    public void automaticGoesUpToWhatTheDeviceAndLinkAllow() {
        assertEquals(K4_120, LinkModes.choose(auto(K4_120, 0)).mode);
        assertEquals(K4_60, LinkModes.choose(auto(K4_120, 94)).mode);
        assertEquals(P1080_60, LinkModes.choose(auto(P1080_60, 94)).mode);
        assertEquals(P1080_60, LinkModes.choose(auto(K4_120, -1)).mode);
        assertEquals(P1080_60, LinkModes.choose(auto(null, 94)).mode);
    }

    @Test
    public void eachSettingsRowShowsItsOwnAutomaticValue() {
        assertEquals("4K", LinkModes.automaticSize(auto(K4_120, 0), "auto").size());
        assertEquals(120, LinkModes.automaticFps(auto(K4_120, 0), "auto").fps);
        // 94 Mbps carries 4K at 60 fps
        assertEquals(60, LinkModes.automaticFps(auto(K4_120, 94), "auto").fps);
        assertEquals(120, LinkModes.automaticFps(auto(K4_120, 94), "1920x1080").fps);
        LinkModes.Inputs in = auto(K4_120, 94);
        LinkModes.automaticSize(in, "60");
        assertEquals("the first row leaves nothing behind", K4_60, LinkModes.automaticFps(in, "auto"));
    }

    @Test
    public void aPickedRowIsKept() {
        LinkModes.Inputs in = auto(K4_120, 50);
        in.autoSize = false;
        in.configured = new Mode(3840, 2160, 60);
        assertEquals(K4_60, LinkModes.choose(in).mode);
        in.autoSize = true;
        in.autoFps = false;
        in.configured = new Mode(1920, 1080, 120);
        assertEquals(P1080_120, LinkModes.choose(in).mode);
    }

    @Test
    public void aRememberedLoweringAppliesToAutomaticRowsOnly() {
        LinkModes.Inputs in = auto(K4_120, 0);
        in.lowered = P1440_60;
        LinkModes.Choice c = LinkModes.choose(in);
        assertEquals(P1440_60, c.mode);
        assertEquals(K4_120, c.ceiling);
        assertTrue(c.lowered);
        in.autoFps = false;
        in.configured = new Mode(1920, 1080, 120);
        assertEquals(P1440_120, LinkModes.choose(in).mode);
        in.autoSize = false;
        in.configured = K4_120;
        assertEquals(K4_120, LinkModes.choose(in).mode);
        assertFalse(LinkModes.choose(in).lowered);
    }

    @Test
    public void aReconnectsOwnModeIsKeptAndKnowsItsCeiling() {
        LinkModes.Inputs in = auto(K4_120, 94);
        in.requested = P1440_60;
        LinkModes.Choice c = LinkModes.choose(in);
        assertEquals(P1440_60, c.mode);
        assertEquals(K4_60, c.ceiling);
        assertTrue(c.lowered);
    }

    @Test
    public void migrationToAutomatic() {
        assertArrayEquals(new String[]{"auto", "auto"}, LinkModes.migrateToAuto(false, false, "3840x2160", "120"));
        assertArrayEquals(new String[]{"3840x2160", "120"}, LinkModes.migrateToAuto(false, true, "3840x2160", "120"));
        assertArrayEquals(new String[]{"2560x1440", "60"}, LinkModes.migrateToAuto(true, false, "2560x1440", "60"));
    }

    @Test
    public void theDevicesTop() {
        assertEquals(K4_60, LinkModes.deviceTop(3840, 2160, 60));
        assertEquals(K4_120, LinkModes.deviceTop(3840, 2160, 119.88f));
        assertEquals(P1440_60, LinkModes.deviceTop(2560, 1440, 60));
        assertEquals(P1080_60, LinkModes.deviceTop(1920, 1080, 59.94f));
        assertEquals(P1080_60, LinkModes.deviceTop(0, 0, 0));
    }

    @Test
    public void theTunerAsksForAModeStepOnlyAtItsFloor() {
        BitrateTuner t = new BitrateTuner(BitrateTuner.Profile.HEVC, 12000, 0, 0, 150000, false, false, 0);
        t.streamStarted(0);
        BitrateTuner.Sample bad = new BitrateTuner.Sample(20, 0, 0);
        BitrateTuner.Decision first = BitrateTuner.Decision.NONE;
        int s = 0;
        for (; s < 60 && first.action == BitrateTuner.Action.NONE; s++) first = t.onSample(s * 1000L, bad);
        assertEquals(BitrateTuner.Action.DOWN, first.action);
        assertEquals(10000, first.askKbps);
        t.changeApplied(s * 1000L);
        BitrateTuner.Decision next = BitrateTuner.Decision.NONE;
        int floorFrom = s;
        for (; s < 120 && next.action == BitrateTuner.Action.NONE; s++) next = t.onSample(s * 1000L, bad);
        assertEquals(BitrateTuner.Action.MODE_DOWN, next.action);
        assertTrue("after " + (s - floorFrom) + " s", s - floorFrom >= 10);
        BitrateTuner p = new BitrateTuner(BitrateTuner.Profile.PYROWAVE, 80000, 0, 0, 300000, false, false, 0);
        p.streamStarted(0);
        for (int i = 0; i < 60; i++) {
            assertFalse(p.onSample(i * 1000L, bad).action == BitrateTuner.Action.MODE_DOWN);
        }
    }

    @Test
    public void troubleFreeTimeIgnoresTheTunersOwnChanges() {
        BitrateTuner t = new BitrateTuner(BitrateTuner.Profile.HEVC, 40000, 0, 0, 150000, true, false, 0);
        t.streamStarted(0);
        BitrateTuner.Sample good = new BitrateTuner.Sample(2, 0, 0);
        for (int s = 0; s < 200; s++) {
            if (t.onSample(s * 1000L, good).action != BitrateTuner.Action.NONE) t.changeApplied(s * 1000L);
        }
        assertTrue(t.changes() > 0);
        assertEquals(199_000, t.troubleFreeForMs(199_000));
        t.onSample(200_000, new BitrateTuner.Sample(40, 0, 0));
        assertEquals(5_000, t.troubleFreeForMs(205_000));
    }

    @Test
    public void aNetworkTestsLinkForTheTable() {
        assertEquals(94, LinkModes.testLinkMbps(true, false, 94));
        assertEquals(0, LinkModes.testLinkMbps(true, true, 800));
        assertEquals(300, LinkModes.testLinkMbps(false, true, 300));
        assertEquals(60, LinkModes.testLinkMbps(false, false, 60));
        assertEquals(1, LinkModes.testLinkMbps(false, false, 0));
        assertEquals(K4_60, LinkModes.choose(auto(K4_120, LinkModes.testLinkMbps(false, false, 120))).mode);
        LinkModes.Store store = new LinkModes.Store(new MapPrefs());
        assertTrue(store.onNetworkTest("wifi", LinkModes.testLinkMbps(false, true, 300)));
        assertEquals(300, store.recommendationMbps("wifi"));
    }

    @Test
    public void aSlowerAdapterReplacesNoLimit() {
        LinkModes.Store store = new LinkModes.Store(new MapPrefs());
        assertTrue(store.onNetworkTest("k", 0));
        store.followAdapter("k", 1000);
        assertEquals(0, store.recommendationMbps("k"));
        store.followAdapter("k", 100);
        assertEquals(100, store.recommendationMbps("k"));
    }

    @Test
    public void settingsClearHintsToo() {
        LinkModes.Store store = new LinkModes.Store(new MapPrefs());
        store.lower("k", P1080_60, 13500, 0);
        store.clearAll();
        assertEquals(0, store.takeHint("k"));
        store.hint("k", 9000);
        assertEquals(9000, store.takeHint("k"));
    }

    @Test
    public void theMenusSizeTakesTheLinksFrameRate() {
        LinkModes.Inputs in = auto(K4_120, 94);
        in.requested = new Mode(3840, 2160, 120);
        in.requestedFpsFree = true;
        assertEquals(K4_60, LinkModes.choose(in).mode);
        in.requestedFpsFree = false;
        assertEquals(K4_120, LinkModes.choose(in).mode);
    }

    @Test
    public void loweredMeansFewerPixelsAndAClimbNeverPassesTheCeiling() {
        LinkModes.Inputs in = auto(K4_60, 0);
        in.requested = new Mode(3840, 1600, 60);
        assertTrue(LinkModes.choose(in).lowered);
        in.requested = K4_60;
        assertFalse(LinkModes.choose(in).lowered);
        assertEquals(P1440_60, LinkModes.stepUp(new Mode(2520, 1080, 60), P1440_60));
        assertEquals(P1440_60, LinkModes.stepUp(P1080_60, P1440_60));
    }

    @Test
    public void troubleAndAdapterRecords() {
        LinkModes.Store store = new LinkModes.Store(new MapPrefs());
        store.troubled("k");
        store.troubled("k");
        assertEquals(2, store.troubleStreams("k"));
        assertFalse(store.adapterChanged("k", 100));
        store.tested("k", 1000);
        assertEquals(0, store.troubleStreams("k"));
        assertTrue(store.adapterChanged("k", 100));
        assertFalse(store.adapterChanged("k", 1000));
        assertFalse(store.adapterChanged("k", 0));
    }

    @Test
    public void automaticIsThisTvsOwnModeAndSettingsShowIt() {
        Mode tv4k = LinkModes.deviceTop(3840, 2160, 60);
        assertEquals(K4_60, LinkModes.choose(auto(tv4k, 0)).mode);
        assertEquals(K4_60, LinkModes.choose(auto(tv4k, 94)).mode);
        assertEquals(P1440_60, LinkModes.choose(auto(tv4k, 60)).mode);
        assertEquals(P1080_60, LinkModes.choose(auto(tv4k, -1)).mode);
        Mode fireTv = LinkModes.deviceTop(1920, 1080, 60);
        assertEquals(P1080_60, LinkModes.choose(auto(fireTv, 0)).mode);
        assertEquals("4K · 60 fps", K4_60.label());
        assertEquals("1440p · 120 fps", P1440_120.label());
        assertEquals("1080p · 60 fps", P1080_60.label());
    }

    @Test
    public void aPickedSizeIsNeverLowered() {
        for (int link : new int[]{-1, 0, 30, 94, 1000}) {
            for (Mode pick : new Mode[]{P1080_120, P1440_120, K4_120}) {
                LinkModes.Inputs in = auto(P1080_60, link);
                in.requested = pick;
                in.requestedFpsFree = true;
                Mode m = LinkModes.choose(in).mode;
                assertEquals(pick + " at " + link, pick.width, m.width);
                assertEquals(pick + " at " + link, pick.height, m.height);
            }
        }
    }

    @Test
    public void aFreeFrameRateFollowsTheDecoder() {
        assertEquals(K4_60, LinkModes.atFps(K4_120, m -> m.fps <= 60));
        assertEquals(K4_120, LinkModes.atFps(K4_120, m -> true));
        assertEquals("nothing fits: the pick stays", K4_120, LinkModes.atFps(K4_120, m -> false));
        assertEquals("never raised", P1080_30, LinkModes.atFps(P1080_30, m -> m.fps == 60));
    }
}

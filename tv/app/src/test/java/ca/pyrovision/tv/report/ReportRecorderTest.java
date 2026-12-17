package ca.pyrovision.tv.report;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNotSame;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertSame;

import org.junit.Test;

import java.util.function.LongFunction;

public class ReportRecorderTest {
    private static final long T0 = 100_000;

    private static ReportRecorder connected(long at) {
        ReportRecorder r = new ReportRecorder();
        r.connected(at, 1080, 60, "HEVC", "wifi", false);
        return r;
    }

    private static long feed(ReportRecorder r, long from, int seconds, LongFunction<StutterAnalysis.Sample> kind) {
        long t = from;
        for (int i = 0; i < seconds; i++, t += 1000) r.add(kind.apply(t));
        return t;
    }

    @Test
    public void aCleanStreamGetsNoReport() {
        ReportRecorder r = connected(T0);
        feed(r, T0, 3600, Samples::clean);
        assertNull(r.finish(1L));
        assertEquals(0, r.stutters());
    }

    @Test
    public void oneShortBlipGetsNoReport() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 600, Samples::clean);
        t = feed(r, t, 3, Samples::lossy);
        feed(r, t, 600, Samples::clean);
        assertNull(r.finish(1L));
        assertEquals(1, r.stutters());
    }

    @Test
    public void theWarmUpAfterEachConnectDoesNotCount() {
        ReportRecorder r = connected(T0);
        feed(r, T0, 5, Samples::lossy);
        feed(r, T0 + 5000, 60, Samples::clean);
        assertNull(r.finish(1L));
        assertEquals(60, r.seconds());
    }

    @Test
    public void repeatedLossIsReportedAsTheNetwork() {
        ReportRecorder r = connected(T0);
        r.autoBitrate();
        long t = feed(r, T0 + 6000, 120, Samples::clean);
        for (int i = 0; i < 6; i++) {
            t = feed(r, t, 1, Samples::lossy);
            t = feed(r, t, 3, Samples::clean);
        }
        r.bitrateCut(30_000);
        feed(r, t, 60, Samples::clean);
        StreamReport rep = r.finish(1234L);
        assertNotNull(rep);
        assertEquals(StutterAnalysis.Cause.NETWORK, rep.cause);
        assertEquals(6, rep.troubleSeconds);
        assertEquals(6, rep.stutters);
        assertEquals(1, rep.bitrateCuts);
        assertEquals(30_000, rep.lowestKbps);
        assertEquals(6f, rep.frameLossPct, 0f);
        assertEquals(1080, rep.height);
        assertEquals(60, rep.fps);
        assertEquals("HEVC", rep.videoFormat);
        assertEquals("wifi", rep.transport);
        assertEquals(1234L, rep.endedAtMs);
        assertEquals(195, rep.seconds);
    }

    @Test
    public void troubleWithoutOneStageBehindItGetsNoReport() {
        ReportRecorder r = connected(T0);
        long t = T0 + 6000;
        java.util.List<LongFunction<StutterAnalysis.Sample>> kinds = java.util.Arrays.asList(
                Samples::lossy, Samples::slowPc, Samples::slowDecode);
        for (int round = 0; round < 2; round++) {
            for (LongFunction<StutterAnalysis.Sample> k : kinds) {
                t = feed(r, t, 1, k);
                t = feed(r, t, 2, Samples::clean);
            }
        }
        assertNull(r.finish(1L));
    }

    @Test
    public void theWorstWindowIsKept() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 30, Samples::clean);
        for (int i = 0; i < 4; i++) {
            t = feed(r, t, 1, Samples::slowPc);
            t = feed(r, t, 2, Samples::clean);
        }
        t = feed(r, t, 60, Samples::clean);
        for (int i = 0; i < 8; i++) {
            t = feed(r, t, 1, Samples::slowDecode);
            t = feed(r, t, 1, Samples::clean);
        }
        feed(r, t, 600, Samples::clean);
        StreamReport rep = r.finish(1L);
        assertNotNull(rep);
        assertEquals(StutterAnalysis.Cause.DECODE, rep.cause);
        assertEquals(8, rep.troubleSeconds);
        assertEquals(40f, rep.decodeMs, 0f);
        assertEquals(5, rep.stutters);
    }

    @Test
    public void aShortStreamGetsNoReport() {
        ReportRecorder r = connected(T0);
        feed(r, T0 + 5000, 9, Samples::lossy);
        assertNull(r.finish(1L));
        feed(r, T0 + 14_000, 1, Samples::lossy);
        assertNotNull(r.finish(1L));
    }

    @Test
    public void autoOffLeavesCutsUnknown() {
        ReportRecorder r = connected(T0);
        feed(r, T0 + 5000, 20, Samples::slowPc);
        StreamReport rep = r.finish(1L);
        assertEquals(-1, rep.bitrateCuts);
        assertEquals(StutterAnalysis.Cause.PC, rep.cause);
    }

    @Test
    public void aReconnectContinuesTheSameStream() {
        ReportRecorder first = ReportRecorder.begin(false);
        first.connected(T0, 2160, 60, "PyroWave", "eth", false);
        long t = feed(first, T0 + 5000, 10, Samples::clean);
        t = feed(first, t, 4, Samples::slowDecode);
        ReportRecorder second = ReportRecorder.begin(true);
        assertSame(first, second);
        second.connected(t + 4000, 1080, 60, "PyroWave", "eth", false);
        feed(second, t + 9000, 30, Samples::clean);
        StreamReport rep = second.finish(1L);
        assertNotNull(rep);
        assertEquals(StutterAnalysis.Cause.DECODE, rep.cause);
        assertEquals(1080, rep.height);
        ReportRecorder.end(second);
        assertNotSame(second, ReportRecorder.begin(true));
        ReportRecorder.end(ReportRecorder.begin(false));
    }

    @Test
    public void aNewStreamStartsAfresh() {
        ReportRecorder a = ReportRecorder.begin(false);
        ReportRecorder b = ReportRecorder.begin(false);
        assertNotSame(a, b);
        ReportRecorder.end(b);
    }

    private static long gap(ReportRecorder r, long t, long ms, LongFunction<StutterAnalysis.Sample> kind) {
        long next = t - 1000 + ms;
        r.add(kind.apply(next));
        return next + 1000;
    }

    @Test
    public void threeFreezesNameTheCause() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 20, Samples::clean);
        for (int i = 0; i < 3; i++) {
            t = gap(r, t, 3000, Samples::clean);
            t = feed(r, t, 3, Samples::clean);
        }
        feed(r, t, 30, Samples::clean);
        StreamReport rep = r.finish(1L);
        assertNotNull("three freezes, six frozen seconds", rep);
        assertEquals(StutterAnalysis.Cause.FREEZE, rep.cause);
        assertEquals(6, rep.troubleSeconds);
        assertEquals(3, rep.stutters);
        assertEquals(3, rep.freezes);
    }

    @Test
    public void twoCapturePausesOnACleanStreamAreNoReport() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 20, Samples::clean);
        t = gap(r, t, 3500, Samples::clean);
        t = feed(r, t, 12, Samples::clean);
        t = gap(r, t, 3500, Samples::clean);
        feed(r, t, 30, Samples::clean);
        assertNull(r.finish(1L));
    }

    @Test
    public void oneLongHangNamesTheCause() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 20, Samples::clean);
        t = gap(r, t, 6000, Samples::clean);
        feed(r, t, 30, Samples::clean);
        StreamReport rep = r.finish(1L);
        assertNotNull(rep);
        assertEquals(StutterAnalysis.Cause.FREEZE, rep.cause);
        assertEquals(1, rep.freezes);
    }

    @Test
    public void twoShortFreezesOfEightSecondsInAllAreNot() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 20, Samples::clean);
        for (int i = 0; i < 2; i++) {
            t = gap(r, t, 4900, Samples::clean);
            t = feed(r, t, 2, Samples::clean);
        }
        feed(r, t, 30, Samples::clean);
        assertNull(r.finish(1L));
    }

    @Test
    public void aSwitchTheUserOrPcMadeIsNoFreeze() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 20, Samples::clean);
        for (int i = 0; i < 4; i++) {
            r.quiet(t);
            t = gap(r, t, 4000, Samples::lossy);
            t = feed(r, t, 6, Samples::clean);
        }
        feed(r, t, 30, Samples::clean);
        assertNull(r.finish(1L));
    }

    @Test
    public void aFreezeEndingInLossIsTheNetworks() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 20, Samples::clean);
        t = gap(r, t, 4000, Samples::lossy);
        feed(r, t, 30, Samples::clean);
        StreamReport rep = r.finish(1L);
        assertNotNull(rep);
        assertEquals(StutterAnalysis.Cause.NETWORK, rep.cause);
        assertEquals(4, rep.troubleSeconds);
    }

    @Test
    public void aStillPictureOrALongPauseIsNoFreeze() {
        ReportRecorder r = connected(T0);
        long t = T0 + 6000;
        for (int i = 0; i < 3; i++) {
            t = feed(r, t, 5, Samples::clean);
            t = feed(r, t, 1, at -> {
                StutterAnalysis.Sample s = Samples.clean(at);
                s.receivedFps = 4f;
                s.renderedFps = 4f;
                return s;
            });
            t = gap(r, t, 4000, Samples::clean);
        }
        for (int i = 0; i < 3; i++) {
            t = feed(r, t, 5, Samples::clean);
            t = gap(r, t, 20_000, Samples::clean);
        }
        assertNull(r.finish(1L));
    }

    @Test
    public void aRecoveryWithLossAroundItIsTheNetworks() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 20, Samples::clean);
        t = feed(r, t, 1, Samples::lossy);
        r.connected(t + 3000, 1080, 60, "HEVC", "wifi", true);
        feed(r, t + 8000, 30, Samples::clean);
        StreamReport rep = r.finish(1L);
        assertNotNull(rep);
        assertEquals(StutterAnalysis.Cause.NETWORK, rep.cause);
        assertEquals(4, rep.troubleSeconds);

        ReportRecorder after = connected(T0);
        t = feed(after, T0 + 6000, 20, Samples::clean);
        after.connected(t + 4000, 1080, 60, "HEVC", "wifi", true);
        t = feed(after, t + 9000, 1, Samples::lossy);
        feed(after, t, 30, Samples::clean);
        assertEquals(StutterAnalysis.Cause.NETWORK, after.finish(1L).cause);
    }

    @Test
    public void aRecoveryWithoutLossIsAFreeze() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 20, Samples::clean);
        r.connected(t + 5000, 1080, 60, "HEVC", "wifi", true);
        feed(r, t + 10_000, 30, Samples::clean);
        StreamReport rep = r.finish(1L);
        assertNotNull(rep);
        assertEquals(StutterAnalysis.Cause.FREEZE, rep.cause);
        assertEquals(1, rep.freezes);

        ReportRecorder shortOne = connected(T0);
        t = feed(shortOne, T0 + 6000, 20, Samples::clean);
        shortOne.connected(t + 3000, 1080, 60, "HEVC", "wifi", true);
        feed(shortOne, t + 8000, 30, Samples::clean);
        assertNull(shortOne.finish(1L));
    }

    @Test
    public void aRecoveryAtTheVeryEndStillCounts() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 20, Samples::lossy);
        r.connected(t + 3000, 1080, 60, "HEVC", "wifi", true);
        StreamReport rep = r.finish(1L);
        assertNotNull(rep);
        assertEquals(StutterAnalysis.Cause.NETWORK, rep.cause);
    }

    @Test
    public void twoOneSecondSpikesAreNoReport() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 10, Samples::clean);
        t = feed(r, t, 1, Samples::slowPc);
        t = feed(r, t, 14, Samples::clean);
        t = feed(r, t, 1, Samples::slowPc);
        feed(r, t, 30, Samples::clean);
        assertNull(r.finish(1L));
    }

    @Test
    public void badCleanBadIsOneStutterAtRealSampleSpacing() {
        ReportRecorder r = connected(T0);
        long t = T0 + 6000;
        for (int i = 0; i < 10; i++, t += 1016) r.add(Samples.clean(t));
        r.add(Samples.lossy(t));
        t += 1016;
        r.add(Samples.clean(t));
        t += 1016;
        r.add(Samples.lossy(t));
        assertEquals(1, r.stutters());
    }

    @Test
    public void secondsAfterAnAutoChangeAreAutos() {
        ReportRecorder r = connected(T0);
        r.autoBitrate();
        long t = feed(r, T0 + 15_000, 20, Samples::clean);
        for (int i = 0; i < 3; i++) {
            r.bitrateChanged(t, true);
            t = feed(r, t, 3, Samples::lossy);
            t = feed(r, t, 5, Samples::clean);
        }
        feed(r, t, 20, Samples::clean);
        assertNull(r.finish(1L));
    }

    @Test
    public void autoBitratesWarmUpIsFifteenSeconds() {
        ReportRecorder r = connected(T0);
        r.autoBitrate();
        feed(r, T0 + 5000, 10, Samples::lossy);
        feed(r, T0 + 15_000, 30, Samples::clean);
        assertNull(r.finish(1L));
        assertEquals(30, r.seconds());
    }

    @Test
    public void aSteadyShareOfFramesNotShownIsThePanelNotAStutter() {
        ReportRecorder r = connected(T0);
        LongFunction<StutterAnalysis.Sample> steady = at -> {
            StutterAnalysis.Sample s = Samples.clean(at);
            s.renderedFps = 50f;
            s.displayHz = 60f;
            return s;
        };
        feed(r, T0 + 6000, 120, steady);
        assertNull(r.finish(1L));
        long t = T0 + 126_000;
        for (int i = 0; i < 5; i++) {
            t = feed(r, t, 1, Samples::skipped);
            t = feed(r, t, 3, steady);
        }
        StreamReport rep = r.finish(1L);
        assertNotNull(rep);
        assertEquals(StutterAnalysis.Cause.DISPLAY, rep.cause);
    }

    @Test
    public void afterACutOnlyTheKeyframeSecondIsSkipped() {
        ReportRecorder r = connected(T0);
        r.autoBitrate();
        long t = feed(r, T0 + 15_000, 20, Samples::clean);
        r.bitrateCut(30_000);
        r.bitrateChanged(t, false);
        t = feed(r, t, 1, Samples::lossy);
        t = feed(r, t, 5, Samples::lossy);
        feed(r, t, 20, Samples::clean);
        StreamReport rep = r.finish(1L);
        assertNotNull(rep);
        assertEquals(StutterAnalysis.Cause.NETWORK, rep.cause);
        assertEquals(5, rep.troubleSeconds);
    }

    @Test
    public void aProblemPresentFromTheStartIsReported() {
        ReportRecorder r = connected(T0);
        feed(r, T0 + 6000, 60, at -> {
            StutterAnalysis.Sample s = Samples.clean(at);
            s.renderedFps = 30f;
            return s;
        });
        StreamReport rep = r.finish(1L);
        assertNotNull(rep);
        assertEquals(StutterAnalysis.Cause.DISPLAY, rep.cause);
    }

    @Test
    public void aFailedReportStaysFailedAcrossTheReconnectChain() {
        ReportRecorder first = ReportRecorder.begin(false);
        first.connected(T0, 1080, 60, "HEVC", "wifi", false);
        long t = feed(first, T0 + 6000, 30, Samples::lossy);
        first.fail();
        ReportRecorder second = ReportRecorder.begin(true);
        assertSame(first, second);
        second.connected(t + 4000, 1080, 60, "HEVC", "wifi", false);
        feed(second, t + 9000, 30, Samples::lossy);
        assertNull(second.finish(1L));
        ReportRecorder.end(second);
    }

    @Test
    public void aGapAfterASourceSwitchIsNoFreeze() {
        ReportRecorder r = connected(T0);
        long t = feed(r, T0 + 6000, 20, Samples::clean);
        r.quiet(t);
        t = gap(r, t, 7000, Samples::clean);
        feed(r, t, 30, Samples::clean);
        assertNull(r.finish(1L));
    }
}

package ca.pyrovision.tv.report;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.function.LongFunction;

import ca.pyrovision.tv.report.StutterAnalysis.Cause;
import ca.pyrovision.tv.report.StutterAnalysis.Result;
import ca.pyrovision.tv.report.StutterAnalysis.Sample;

public class StutterAnalysisTest {
    private static List<Sample> window(int bad, LongFunction<Sample> kind) {
        List<Sample> w = new ArrayList<>();
        for (int i = 0; i < 30; i++) {
            long t = i * 1000L;
            w.add(i % 3 == 0 && i / 3 < bad ? kind.apply(t) : Samples.clean(t));
        }
        return w;
    }

    @Test
    public void aCleanWindowHasNoCauseAndNoTrouble() {
        Result r = StutterAnalysis.analyse(window(0, Samples::clean));
        assertNull(r.cause);
        assertEquals(0, r.troubleSeconds);
        assertEquals(30, r.samples);
        assertFalse(r.hasIssues());
    }

    @Test
    public void eachStageIsNamedFromItsOwnFigure() {
        assertEquals(Cause.NETWORK, StutterAnalysis.analyse(window(5, Samples::lossy)).cause);
        assertEquals(Cause.PC, StutterAnalysis.analyse(window(5, Samples::slowPc)).cause);
        assertEquals(Cause.DECODE, StutterAnalysis.analyse(window(5, Samples::slowDecode)).cause);
        assertEquals(Cause.DISPLAY, StutterAnalysis.analyse(window(5, Samples::skipped)).cause);
    }

    @Test
    public void theStageWithMostVotesWinsAndTiesGoToTheNetwork() {
        List<Sample> w = window(4, Samples::slowPc);
        for (int i = 1; i < 30 && i < 1 + 3 * 6; i += 3) w.set(i, Samples.slowDecode(i * 1000L));
        Result r = StutterAnalysis.analyse(w);
        assertEquals(Cause.DECODE, r.cause);
        assertEquals(6, r.causeVotes());

        List<Sample> tie = window(4, Samples::slowPc);
        for (int i = 1; i < 12; i += 3) tie.set(i, Samples.lossy(i * 1000L));
        assertEquals(Cause.NETWORK, StutterAnalysis.analyse(tie).cause);
    }

    @Test
    public void aCauseNeedsThreeVotes() {
        Result r = StutterAnalysis.analyse(window(2, Samples::slowPc));
        assertNull(r.cause);
        assertEquals(2, r.troubleSeconds);
        assertEquals(Cause.PC, StutterAnalysis.analyse(window(3, Samples::slowPc)).cause);
    }

    @Test
    public void frameLossWithoutAnyLostPacketIsTheTvsOwnDrop() {
        Sample s = Samples.clean(0);
        s.frameLossPct = 9.6f;
        s.packetLossPct = 0f;
        assertFalse(StutterAnalysis.networkVote(s));
        s.packetLossPct = Float.NaN;
        assertTrue(StutterAnalysis.networkVote(s));
    }

    @Test
    public void pyroWaveDamagedFramesAndJitterAreNetworkVotes() {
        Sample damaged = Samples.clean(0);
        damaged.damagedPct = 3f;
        assertTrue(StutterAnalysis.networkVote(damaged));
        Sample jitter = Samples.clean(0);
        jitter.jitterMs = 16f;
        assertFalse(StutterAnalysis.networkVote(jitter));
        jitter.jitterMs = 17f;
        assertTrue(StutterAnalysis.networkVote(jitter));
    }

    @Test
    public void thePcVotesFromNineTenthsOfTheFrameAtLeast12Ms() {
        Sample s = Samples.clean(0);
        s.pcMs = 14.9f;
        assertFalse(StutterAnalysis.pcVote(s));
        s.pcMs = 15f;
        assertTrue(StutterAnalysis.pcVote(s));
        Sample fast = new Sample(0, 120);
        fast.pcMs = 10f;
        assertFalse(StutterAnalysis.pcVote(fast));
        fast.pcMs = 12f;
        assertTrue(StutterAnalysis.pcVote(fast));
    }

    @Test
    public void decoderLatencyOfASmoothStreamDoesNotVote() {
        Sample s = Samples.clean(0);
        s.decodeMs = 20f;
        assertFalse(StutterAnalysis.decodeVote(s));
        Sample fast = new Sample(0, 120);
        fast.receivedFps = 120f;
        fast.decodeMs = 18f;
        assertFalse(StutterAnalysis.decodeVote(fast));
        s.decodeMs = 34f;
        assertTrue(StutterAnalysis.decodeVote(s));
        Sample still = Samples.clean(0);
        still.receivedFps = 3f;
        still.decodeMs = 300f;
        assertFalse(StutterAnalysis.decodeVote(still));
    }

    @Test
    public void aWindowWithIssuesOutranksOneWithMoreScatteredTrouble() {
        Result named = StutterAnalysis.analyse(window(5, Samples::lossy));
        List<Sample> w = window(0, Samples::clean);
        w.set(0, Samples.lossy(0)); w.set(3, Samples.lossy(3000));
        w.set(6, Samples.slowPc(6000)); w.set(9, Samples.slowPc(9000));
        w.set(12, Samples.slowDecode(12000)); w.set(15, Samples.slowDecode(15000));
        Result scattered = StutterAnalysis.analyse(w);
        assertEquals(6, scattered.troubleSeconds);
        assertNull(scattered.cause);
        assertFalse(scattered.worseThan(named));
        assertTrue(named.worseThan(scattered));
    }

    @Test
    public void framesNotShownCountOnlyWhenNothingElseExplainsThem() {
        Sample s = Samples.skipped(0);
        assertTrue(StutterAnalysis.displayVote(s));
        s.frameLossPct = 5f;
        s.packetLossPct = 5f;
        assertFalse("the network's bunching", StutterAnalysis.displayVote(s));

        Sample faster = Samples.skipped(0);
        faster.receivedFps = 120f;
        faster.renderedFps = 60f;
        faster.displayHz = Float.NaN;
        assertFalse("without the panel's rate, streams above 60 fps aren't judged", StutterAnalysis.displayVote(faster));
        assertTrue(Float.isNaN(StutterAnalysis.notShownPct(faster)));

        Sample still = Samples.clean(0);
        still.receivedFps = 4f;
        still.renderedFps = 2f;
        assertFalse("a still desktop sends few frames", StutterAnalysis.displayVote(still));
        assertTrue(Float.isNaN(StutterAnalysis.notShownPct(still)));
    }

    @Test
    public void unknownFiguresNeverVote() {
        Sample s = new Sample(0, 60);
        assertFalse(StutterAnalysis.trouble(s));
        Result r = StutterAnalysis.analyse(java.util.Collections.singletonList(s));
        assertTrue(Float.isNaN(r.pcMs));
        assertTrue(Float.isNaN(r.decodeMs));
        assertEquals(0, r.wifiMbps);
        assertEquals(Integer.MIN_VALUE, r.rssiDbm);
        assertEquals(-1, r.refreshes);
    }

    @Test
    public void theWindowKeepsTheLargestFiguresAndTheLowestWifi() {
        List<Sample> w = window(5, Samples::lossy);
        w.get(4).wifiMbps = 433;
        w.get(4).rssiDbm = -58;
        w.get(7).wifiMbps = 144;
        w.get(7).rssiDbm = -71;
        w.get(9).decodeMs = 11f;
        w.get(2).refreshes = 2;
        Result r = StutterAnalysis.analyse(w);
        assertEquals(6f, r.frameLossPct, 0f);
        assertEquals(9f, r.packetLossPct, 0f);
        assertEquals(11f, r.decodeMs, 0f);
        assertEquals(144, r.wifiMbps);
        assertEquals(-71, r.rssiDbm);
        assertEquals(2, r.refreshes);
    }

    @Test
    public void pyroWavesGpuDecodeVotesFromNineTenthsOfTheFrame() {
        Sample s = Samples.clean(0);
        s.gpuDecode = true;
        s.decodeMs = 14.9f;
        assertFalse(StutterAnalysis.decodeVote(s));
        s.decodeMs = 15f;
        assertTrue(StutterAnalysis.decodeVote(s));
        s.gpuDecode = false;
        assertFalse(StutterAnalysis.decodeVote(s));
    }

    @Test
    public void thePanelsRealRefreshRateDecidesWhatCanBeShown() {
        Sample s = Samples.clean(0);
        s.displayHz = 50f;
        s.renderedFps = 50f;
        assertFalse(StutterAnalysis.judgedRate(s));
        assertFalse(StutterAnalysis.displayVote(s));
        assertTrue(Float.isNaN(StutterAnalysis.notShownPct(s)));
        Sample fast = Samples.clean(0);
        fast.receivedFps = 120f;
        fast.renderedFps = 80f;
        fast.displayHz = 120f;
        assertTrue(StutterAnalysis.judgedRate(fast));
        assertTrue(StutterAnalysis.displayVote(fast));
    }

    @Test
    public void between70And85PercentFramesNotShownVoteOnlyAsADrop() {
        Sample s = Samples.clean(0);
        s.renderedFps = 47f;
        s.shownBaseline = Float.NaN;
        assertFalse("no baseline yet", StutterAnalysis.displayVote(s));
        s.shownBaseline = 0.85f;
        assertFalse("within 10 points of the usual", StutterAnalysis.displayVote(s));
        s.shownBaseline = 0.95f;
        assertTrue(StutterAnalysis.displayVote(s));
    }

    @Test
    public void under70PercentShownAlwaysVotes() {
        Sample s = Samples.clean(0);
        s.renderedFps = 40f;
        s.shownBaseline = Float.NaN;
        assertTrue(StutterAnalysis.displayVote(s));
        s.shownBaseline = 0.6f;
        assertTrue(StutterAnalysis.displayVote(s));
    }

    @Test
    public void anUnknownWifiSignalIsBlank() {
        assertFalse(StutterAnalysis.knownRssi(-127));
        assertFalse(StutterAnalysis.knownRssi(Integer.MIN_VALUE));
        assertFalse(StutterAnalysis.knownRssi(0));
        assertTrue(StutterAnalysis.knownRssi(-60));
        List<Sample> w = window(0, Samples::clean);
        w.get(1).rssiDbm = -127;
        w.get(2).rssiDbm = -58;
        assertEquals(-58, StutterAnalysis.analyse(w).rssiDbm);
    }
}

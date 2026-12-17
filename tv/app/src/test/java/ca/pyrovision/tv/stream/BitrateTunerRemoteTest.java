package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.Arrays;
import java.util.Collections;
import java.util.List;

import ca.pyrovision.tv.stream.BitrateTuner.Action;
import ca.pyrovision.tv.stream.BitrateTuner.Decision;
import ca.pyrovision.tv.stream.BitrateTuner.Profile;
import ca.pyrovision.tv.stream.BitrateTuner.Sample;

public class BitrateTunerRemoteTest {
    private long now;
    private BitrateTuner t;

    private BitrateTuner tuner(int start, boolean remote) {
        now = 0;
        t = new BitrateTuner(Profile.HEVC, start, 0, 0, 150000, true, remote, 0);
        t.streamStarted(0);
        return t;
    }

    private Decision feed(Sample s, int n) {
        for (int i = 0; i < n; i++) {
            now += 1000;
            Decision d = t.onSample(now, s);
            if (d.action != Action.NONE) {
                t.changeApplied(now);
                return d;
            }
        }
        return Decision.NONE;
    }

    private static Sample wan(double rtt, double var) {
        return new Sample(rtt, var, 0, Double.NaN, Double.NaN, Double.NaN, rtt + 10);
    }

    @Test
    public void aSteadyInternetRoundTripBecomesTheBaseline() {
        tuner(40000, true);
        assertTrue(t.remote());
        feed(wan(35, 2), 10);
        assertEquals(35.0, t.baselineMs(), 0.001);
        assertEquals(45.0, t.restingTotalMs(), 0.001);
        assertEquals(55.0, t.latencyTargetMs(), 0.001);
        Decision d = feed(wan(35, 2), 110);
        assertTrue(d.toString(), d.action != Action.DOWN);
        assertTrue(t.currentKbps() >= 40000);
    }

    @Test
    public void theSamePathOnALanTunerFallsToTheFloor() {
        tuner(40000, false);
        assertFalse(t.remote());
        for (int i = 0; i < 120 && t.currentKbps() > 10000; i++) feed(wan(35, 2), 1);
        assertEquals(10000, t.currentKbps());
        assertTrue(Double.isNaN(t.baselineMs()));
    }

    @Test
    public void theOldConstructorIsALanTuner() {
        assertFalse(new BitrateTuner(Profile.HEVC, 40000, 0, 0, 150000, true, 0).remote());
    }

    @Test
    public void aRiseOf10MsStillStepsRemotely() {
        tuner(40000, true);
        feed(wan(35, 2), 10);
        assertEquals(Action.DOWN, feed(wan(46, 3), 3).action);
    }

    @Test
    public void aRiseInsideTheRelativeBudgetDoesNot() {
        tuner(40000, true);
        feed(wan(35, 2), 10);
        Decision d = feed(wan(41, 2), 30);
        assertTrue(d.toString(), d.action != Action.DOWN);
    }

    @Test
    public void withUnknownTotalsTheBudgetIsTheRestingRoundTripPlus10() {
        tuner(40000, true);
        feed(new Sample(35, 2, 0), 10);
        assertEquals(35.0, t.baselineMs(), 0.001);
        assertEquals(Action.NONE, feed(new Sample(40, 2, 0), 15).action);
        assertEquals(Action.NONE, feed(new Sample(44, 3, 0), 15).action);
        assertEquals(Action.DOWN, feed(new Sample(45, 3, 0), 3).action);
        tuner(40000, false);
        feed(new Sample(2, 1, 0), 10);
        assertEquals(Action.DOWN, feed(new Sample(6, 2, 0), 3).action);
    }

    @Test
    public void lossStepsRemotely() {
        tuner(40000, true);
        feed(wan(35, 2), 20);
        Sample lossy = new Sample(35, 2, 5, Double.NaN, Double.NaN, Double.NaN, 45);
        assertEquals(Action.DOWN, feed(lossy, 4).action);
    }

    @Test
    public void theFloorIsTheLowestQuietRoundTrip() {
        tuner(40000, true);
        feed(wan(35, 2), 4);
        feed(wan(45, 2), 1);
        feed(wan(35, 2), 4);
        assertEquals(35.0, t.baselineMs(), 0.001);
    }

    @Test
    public void noisySecondsDoNotSetTheFloor() {
        tuner(40000, true);
        feed(wan(35, 2), 4);
        feed(new Sample(20, 9, 0, Double.NaN, Double.NaN, Double.NaN, 30), 2);
        assertTrue(Double.isNaN(t.baselineMs()));
        feed(wan(35, 2), 5);
        assertEquals(35.0, t.baselineMs(), 0.001);
    }

    @Test
    public void aNetworkChangeForgetsTheFloor() {
        tuner(40000, true);
        feed(wan(35, 2), 10);
        t.resetBaseline(now);
        feed(wan(60, 2), 7);
        assertEquals(60.0, t.baselineMs(), 0.001);
        assertEquals(Action.NONE, feed(wan(62, 2), 30).action);
    }

    @Test
    public void noHeadroomSpeedUpRemotely() {
        tuner(40000, true);
        feed(wan(35, 1), 15);
        assertTrue(t.headroomMs() >= BitrateTuner.HEADROOM_BIG_MS);
        assertEquals(Action.NONE, feed(wan(35, 1), 100).action);
        Decision d = feed(wan(35, 1), 30);
        assertEquals(Action.PROBE, d.action);
        assertEquals(44000, d.askKbps);
    }

    private static final List<String> HOME = Arrays.asList("10.0.0.0/24", "fe80::/64");

    @Test
    public void thePcOnThisLinkIsTheLan() {
        assertFalse(NetworkKey.remote(false, false, "10.0.0.50", HOME));
        assertFalse(NetworkKey.remote(false, false, "fe80::1%wlan0", HOME));
    }

    @Test
    public void aTunnelPublicOrRoutedAddressIsRemote() {
        assertTrue(NetworkKey.remote(false, false, "100.64.0.7", HOME));
        assertTrue(NetworkKey.remote(false, false, "203.0.113.9", HOME));
        assertTrue(NetworkKey.remote(false, false, "10.0.2.50", HOME));
    }

    @Test
    public void aVpnOrCellularIsRemote() {
        assertTrue(NetworkKey.remote(true, false, "10.0.0.50", HOME));
        assertTrue(NetworkKey.remote(false, true, "10.0.0.50", HOME));
    }

    @Test
    public void whatCantBeToldStaysTheLan() {
        assertFalse(NetworkKey.remote(false, false, "my-pc.local", HOME));
        assertFalse(NetworkKey.remote(false, false, "100.64.0.7", Collections.emptyList()));
        assertFalse(NetworkKey.remote(false, false, null, HOME));
    }
}

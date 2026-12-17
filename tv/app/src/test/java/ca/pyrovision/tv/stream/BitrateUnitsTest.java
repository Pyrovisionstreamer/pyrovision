package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

public class BitrateUnitsTest {
    @Test
    public void hevcStereoHighQualityIsEightyPercentMinus1012() {
        BitrateUnits u = BitrateUnits.forSession(false, 40000, 2);
        assertEquals(512, u.audioKbps);
        for (int ask : new int[]{20000, 40000, 44000, 100000, 150000}) {
            assertEquals(ask, (int) (ask * 0.8) - 1012, u.encoderKbps(ask));
        }
    }

    @Test
    public void lowQualityAudioBelowFifteenMbpsAtConnect() {
        BitrateUnits u = BitrateUnits.forSession(false, 12000, 2);
        assertEquals(192, u.audioKbps);
        assertEquals(9600 - 192 - 500, u.encoderKbps(12000));
        assertEquals(32000 - 192 - 500, u.encoderKbps(40000));
    }

    @Test
    public void capsKeepTinyAsksPositive() {
        BitrateUnits u = BitrateUnits.forSession(false, 40000, 2);
        assertEquals(576, u.encoderKbps(1000));
        assertEquals(0, u.encoderKbps(0));
    }

    @Test
    public void surroundSubtractsPerChannel() {
        BitrateUnits u = BitrateUnits.forSession(false, 40000, 6);
        assertEquals(1536, u.audioKbps);
        assertEquals(32000 - 1536 - 500, u.encoderKbps(40000));
    }

    @Test
    public void pyrowaveHasNoFecDivisionAndPaysAudioParity() {
        BitrateUnits u = BitrateUnits.forSession(true, 100000, 2);
        assertEquals(100000 - 1268, u.encoderKbps(100000));
    }

    @Test
    public void pyrowaveLiveValueIsTheWireAsk() {
        BitrateUnits u = BitrateUnits.forSession(true, 100000, 2);
        assertEquals(150000, u.liveKbps(150000));
        assertEquals(80000, u.liveKbps(80000));
        assertEquals(120000, u.askForLive(120000));
        assertEquals(0, u.liveKbps(0));
    }

    @Test
    public void hevcLiveValueIsTheEncoderRate() {
        BitrateUnits u = BitrateUnits.forSession(false, 40000, 2);
        assertEquals(u.encoderKbps(50000), u.liveKbps(50000));
        assertEquals(u.askForEncoder(u.encoderKbps(50000)), u.askForLive(u.liveKbps(50000)));
        assertEquals(0.8 * 40000 - 1012, u.liveKbps(40000), 0.5);
    }

    @Test
    public void askForEncoderInvertsExactly() {
        BitrateUnits u = BitrateUnits.forSession(false, 40000, 2);
        for (int ask = 15000; ask <= 150000; ask += 1500) {
            int enc = u.encoderKbps(ask);
            int back = u.askForEncoder(enc);
            assertEquals(enc, u.encoderKbps(back));
            assertEquals(true, back <= ask);
        }
    }

    @Test
    public void liveRaiseFromTheStartIsAboveTheStartingEncoderRate() {
        BitrateUnits u = BitrateUnits.forSession(false, 40000, 2);
        assertEquals(30988, u.liveKbps(40000));
        assertEquals(35788, u.liveKbps(46000));
    }

    @Test
    public void aHigherAskNeverLowersTheEncoderRate() {
        for (boolean pyro : new boolean[] {false, true}) {
            for (int channels : new int[] {2, 6, 8}) {
                for (int start : new int[] {5000, 15000, 40000, 100000}) {
                    BitrateUnits u = BitrateUnits.forSession(pyro, start, channels);
                    int prev = u.liveKbps(1000);
                    for (int ask = 1001; ask <= 200000; ask += 7) {
                        int now = u.liveKbps(ask);
                        assertEquals("pyro " + pyro + " ch " + channels + " start " + start + " ask " + ask,
                                true, now >= prev);
                        prev = now;
                    }
                }
            }
        }
    }
}

package ca.pyrovision.tv.stream;

import android.media.AudioDeviceInfo;
import android.media.AudioFormat;
import android.media.AudioManager;

import org.junit.Test;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class SurroundRouteTest {
    private static final int SPEAKER = 2;

    private static SurroundRoute.Route hisenseArc(int sdk) {
        SurroundRoute.Route r = new SurroundRoute.Route();
        r.sdk = sdk;
        r.deviceType = SurroundRoute.TYPE_HDMI_ARC;
        r.encodings = new int[] {SurroundRoute.ENCODING_AC3, 6 };
        r.ac3DirectLegacy = true;
        r.directPlaybackSupport = sdk >= 33 ? SurroundRoute.DIRECT_PLAYBACK_BITSTREAM_SUPPORTED : -1;
        r.encoderAvailable = true;
        r.hearingConfirmed = true;
        return r;
    }

    private static SurroundRoute.Output auto(SurroundRoute.Route r) {
        return SurroundRoute.decide(SurroundRoute.Mode.AUTOMATIC, 6, r).output;
    }

    @Test
    public void constantsMatchTheSdk() {
        assertEquals(AudioDeviceInfo.TYPE_HDMI, SurroundRoute.TYPE_HDMI);
        assertEquals(AudioDeviceInfo.TYPE_HDMI_ARC, SurroundRoute.TYPE_HDMI_ARC);
        assertEquals(AudioDeviceInfo.TYPE_HDMI_EARC, SurroundRoute.TYPE_HDMI_EARC);
        assertEquals(AudioDeviceInfo.TYPE_BUILTIN_SPEAKER, SPEAKER);
        assertEquals(AudioFormat.ENCODING_PCM_16BIT, SurroundRoute.ENCODING_PCM_16BIT);
        assertEquals(AudioFormat.ENCODING_PCM_8BIT, SurroundRoute.ENCODING_PCM_8BIT);
        assertEquals(AudioFormat.ENCODING_PCM_FLOAT, SurroundRoute.ENCODING_PCM_FLOAT);
        assertEquals(AudioFormat.ENCODING_PCM_24BIT_PACKED, SurroundRoute.ENCODING_PCM_24BIT_PACKED);
        assertEquals(AudioFormat.ENCODING_PCM_32BIT, SurroundRoute.ENCODING_PCM_32BIT);
        assertEquals(AudioFormat.ENCODING_AC3, SurroundRoute.ENCODING_AC3);
        assertEquals(AudioFormat.ENCODING_E_AC3, 6);
        assertEquals(AudioManager.DIRECT_PLAYBACK_BITSTREAM_SUPPORTED,
                SurroundRoute.DIRECT_PLAYBACK_BITSTREAM_SUPPORTED);
    }

    @Test
    public void hisenseArcPicksAc3OnEveryApiLevel() {
        for (int sdk = 30; sdk <= 36; sdk++) {
            assertEquals("sdk " + sdk, SurroundRoute.Output.AC3, auto(hisenseArc(sdk)));
        }
    }

    @Test
    public void withoutAnEncoderItIsAlwaysPcm() {
        SurroundRoute.Route r = hisenseArc(30);
        r.encoderAvailable = false;
        assertEquals(SurroundRoute.Output.PCM, auto(r));
        assertEquals(SurroundRoute.Output.PCM, SurroundRoute.decide(SurroundRoute.Mode.AC3, 6, r).output);
        assertEquals("no AC-3 encoder", SurroundRoute.decide(SurroundRoute.Mode.AUTOMATIC, 6, r).reason);
    }

    @Test
    public void stereoSpeakersAndPcmOnlyStayPcm() {
        assertEquals(SurroundRoute.Output.PCM,
                SurroundRoute.decide(SurroundRoute.Mode.AUTOMATIC, 2, hisenseArc(30)).output);
        assertEquals(SurroundRoute.Output.PCM,
                SurroundRoute.decide(SurroundRoute.Mode.AC3, 2, hisenseArc(30)).output);
        assertEquals(SurroundRoute.Output.PCM,
                SurroundRoute.decide(SurroundRoute.Mode.PCM_ONLY, 6, hisenseArc(30)).output);
        assertEquals(SurroundRoute.Output.PCM,
                SurroundRoute.decide(null, 6, hisenseArc(30)).output);
    }

    @Test
    public void aFailedProbeIsPcm() {
        assertEquals(SurroundRoute.Output.PCM, SurroundRoute.decide(SurroundRoute.Mode.AUTOMATIC, 6, null).output);
        assertEquals(SurroundRoute.Output.PCM, SurroundRoute.decide(SurroundRoute.Mode.AC3, 6, null).output);
    }

    @Test
    public void theSpeakerIsPcmThoughItListsAc3() {
        SurroundRoute.Route r = hisenseArc(30);
        r.deviceType = SPEAKER;
        r.encodings = new int[] {SurroundRoute.ENCODING_PCM_16BIT, SurroundRoute.ENCODING_AC3};
        assertEquals(SurroundRoute.Output.PCM, auto(r));
        r.encodings = new int[] {SurroundRoute.ENCODING_AC3};
        assertEquals(SurroundRoute.Output.PCM, auto(r));
    }

    @Test
    public void hdmiThatTakesPcmStaysPcm() {
        SurroundRoute.Route r = hisenseArc(30);
        r.deviceType = SurroundRoute.TYPE_HDMI;
        r.encodings = new int[] {SurroundRoute.ENCODING_PCM_16BIT, SurroundRoute.ENCODING_AC3};
        assertEquals(SurroundRoute.Output.PCM, auto(r));
        r.encodings = new int[] {SurroundRoute.ENCODING_AC3, SurroundRoute.ENCODING_PCM_FLOAT};
        assertEquals(SurroundRoute.Output.PCM, auto(r));
        SurroundRoute.Route p = hisenseArc(31);
        p.pcmProfileSixOrMore = true;
        assertEquals(SurroundRoute.Output.PCM, auto(p));
        assertEquals("route takes PCM", SurroundRoute.decide(SurroundRoute.Mode.AUTOMATIC, 6, p).reason);
    }

    @Test
    public void plainHdmiWithOnlyAc3PicksAc3() {
        SurroundRoute.Route r = hisenseArc(30);
        r.deviceType = SurroundRoute.TYPE_HDMI;
        assertEquals(SurroundRoute.Output.AC3, auto(r));
    }

    @Test
    public void earcOnlyFromApi31() {
        SurroundRoute.Route r = hisenseArc(30);
        r.deviceType = SurroundRoute.TYPE_HDMI_EARC;
        assertEquals(SurroundRoute.Output.PCM, auto(r));
        r.sdk = 31;
        assertEquals(SurroundRoute.Output.AC3, auto(r));
    }

    @Test
    public void emptyOrAc3lessEncodingsArePcm() {
        SurroundRoute.Route r = hisenseArc(30);
        r.encodings = new int[0];
        assertEquals(SurroundRoute.Output.PCM, auto(r));
        r.encodings = new int[] {6};
        assertEquals(SurroundRoute.Output.PCM, auto(r));
    }

    @Test
    public void api33NeedsTheBitstreamBit() {
        SurroundRoute.Route r = hisenseArc(33);
        r.ac3DirectLegacy = true;
        r.directPlaybackSupport = 1;
        assertEquals(SurroundRoute.Output.PCM, auto(r));
        r.directPlaybackSupport = 0;
        assertEquals(SurroundRoute.Output.PCM, auto(r));
        r.directPlaybackSupport = -1;
        assertEquals(SurroundRoute.Output.PCM, auto(r));
        r.directPlaybackSupport = 1 | SurroundRoute.DIRECT_PLAYBACK_BITSTREAM_SUPPORTED;
        assertEquals(SurroundRoute.Output.AC3, auto(r));
    }

    @Test
    public void beforeApi33TheOldCheckDecides() {
        SurroundRoute.Route r = hisenseArc(32);
        r.ac3DirectLegacy = false;
        r.directPlaybackSupport = SurroundRoute.DIRECT_PLAYBACK_BITSTREAM_SUPPORTED;
        assertEquals(SurroundRoute.Output.PCM, auto(r));
        assertFalse(SurroundRoute.ac3Passthrough(r));
        r.ac3DirectLegacy = true;
        assertTrue(SurroundRoute.ac3Passthrough(r));
    }

    @Test
    public void automaticWaitsForTheHearingCheck() {
        SurroundRoute.Route r = hisenseArc(30);
        r.hearingConfirmed = false;
        assertEquals(SurroundRoute.Output.PCM, auto(r));
        assertEquals(SurroundRoute.Output.AC3, SurroundRoute.decide(SurroundRoute.Mode.AC3, 6, r).output);
    }

    @Test
    public void ac3AsksThePcForSixChannels() {
        SurroundRoute.Decision ac3 = SurroundRoute.decide(SurroundRoute.Mode.AUTOMATIC, 8, hisenseArc(30));
        assertEquals(SurroundRoute.Output.AC3, ac3.output);
        assertEquals(6, SurroundRoute.hostChannels(ac3, 8));
        assertEquals(6, SurroundRoute.hostChannels(ac3, 6));
        SurroundRoute.Decision pcm = SurroundRoute.decide(SurroundRoute.Mode.PCM_ONLY, 8, hisenseArc(30));
        assertEquals(8, SurroundRoute.hostChannels(pcm, 8));
        assertEquals(2, SurroundRoute.hostChannels(
                SurroundRoute.decide(SurroundRoute.Mode.AUTOMATIC, 2, hisenseArc(30)), 2));
    }

    @Test
    public void theReasonIsInTheLogLine() {
        assertEquals("AC3 (route passes AC-3 through)",
                SurroundRoute.decide(SurroundRoute.Mode.AUTOMATIC, 6, hisenseArc(30)).toString());
    }
}

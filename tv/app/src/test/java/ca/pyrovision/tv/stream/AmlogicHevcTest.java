package ca.pyrovision.tv.stream;

import org.junit.Test;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class AmlogicHevcTest {
    @Test
    public void noHevcRfiOnAnyAmlogicDecoder() {
        assertTrue(AmlogicHevc.noHevcRfi("c2.amlogic.hevc.decoder"));
        assertTrue(AmlogicHevc.noHevcRfi("OMX.amlogic.hevc.decoder.awesome2"));
        assertTrue(AmlogicHevc.noHevcRfi("OMX.amlogic.hevc"));
    }

    @Test
    public void ourTvsDecodersAreUntouched() {
        for (String name : new String[]{"OMX.MTK.VIDEO.DECODER.HEVC", "c2.mtk.hevc.decoder",
                "OMX.MS.HEVC.Decoder", "c2.qti.hevc.decoder", "c2.exynos.hevc.decoder", null}) {
            assertFalse(name, AmlogicHevc.noHevcRfi(name));
            assertFalse(name, AmlogicHevc.omitsLowLatency("video/hevc", name, false));
            assertFalse(name, AmlogicHevc.omitsLowLatency("video/hevc", name, true));
        }
    }

    @Test
    public void lowLatencyFlagsOffOnlyForCodec2AmlogicHevcOffFireTv() {
        assertTrue(AmlogicHevc.omitsLowLatency("video/hevc", "c2.amlogic.hevc.decoder", false));
        assertFalse(AmlogicHevc.omitsLowLatency("video/hevc", "c2.amlogic.hevc.decoder", true));
        assertFalse(AmlogicHevc.omitsLowLatency("video/hevc", "OMX.amlogic.hevc.decoder.awesome2", false));
        assertFalse(AmlogicHevc.omitsLowLatency("video/avc", "c2.amlogic.avc.decoder", false));
        assertFalse(AmlogicHevc.omitsLowLatency("video/av01", "c2.amlogic.av1.decoder", false));
    }
}

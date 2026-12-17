package ca.pyrovision.tv.stream;

import org.junit.Test;

import static ca.pyrovision.tv.stream.DecoderCrash.Verdict.COUNT;
import static ca.pyrovision.tv.stream.DecoderCrash.Verdict.DISPLAY_LOST;
import static ca.pyrovision.tv.stream.DecoderCrash.Verdict.STREAM_ENDING;
import static org.junit.Assert.assertEquals;

public class DecoderCrashTest {
    private static final long NOW = 1_000_000;

    @Test
    public void aFailureMidStreamIsACrash() {
        assertEquals(COUNT, DecoderCrash.classify(false, true, NOW, -1, false));
        assertEquals(COUNT, DecoderCrash.classify(false, false, NOW, -1, false));
        assertEquals(COUNT, DecoderCrash.classify(false, true, NOW, NOW - 60_000, false));
    }

    @Test
    public void theStreamEndingIsNoCrash() {
        assertEquals(STREAM_ENDING, DecoderCrash.classify(true, true, NOW, -1, false));
        assertEquals(STREAM_ENDING, DecoderCrash.classify(true, false, NOW, NOW - 1000, true));
    }

    @Test
    public void aTvSwitchedOffOrChangingModeIsNoCrash() {
        assertEquals(DISPLAY_LOST, DecoderCrash.classify(false, true, NOW, NOW - 30_000, true));
        assertEquals(DISPLAY_LOST, DecoderCrash.classify(false, true, NOW, NOW - 4_000, false));
        assertEquals(DISPLAY_LOST, DecoderCrash.classify(false, true, NOW, NOW - DecoderCrash.DISPLAY_WINDOW_MS, false));
        assertEquals(COUNT, DecoderCrash.classify(false, true, NOW, NOW - DecoderCrash.DISPLAY_WINDOW_MS - 1, false));
    }

    @Test
    public void phonesKeepUpstreamsCount() {
        assertEquals(COUNT, DecoderCrash.classify(false, false, NOW, NOW - 1_000, true));
    }
}

package ca.pyrovision.tv.core.binding.video;

import static org.junit.Assert.assertEquals;

import android.media.MediaCodec;
import android.os.Trace;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;

import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.atomic.AtomicInteger;

import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;
import ca.pyrovision.tv.stream.DecoderNudge;
import ca.pyrovision.tv.stream.FrameTrace;

/**
 * Where submitDecodeUnit writes pv.submit and records the frame: before it waits for the next input
 * buffer, because the decoder can finish the frame during that wait.
 */
public class SubmitCounterTest {
    private final List<String> events = new ArrayList<>();
    private final FrameTrace trace = new FrameTrace();
    private MediaCodecDecoderRenderer renderer;
    private boolean releaseInWait;

    private final class Codec extends MediaCodec {
        private long queuedPts = -1;

        @Override
        public void queueInputBuffer(int index, int offset, int size, long presentationTimeUs, int flags) {
            events.add("queue");
            queuedPts = presentationTimeUs;
        }

        @Override
        public int dequeueInputBuffer(long timeoutUs) {
            events.add("wait");
            if (releaseInWait && queuedPts >= 0) {
                events.add("released " + trace.onRelease(queuedPts, 1, 1, true));
            }
            return 0;
        }
    }

    @Before
    public void setUp() throws Exception {
        // Without its constructor, which looks for the device's decoders
        Class<?> unsafe = Class.forName("sun.misc.Unsafe");
        Field instance = unsafe.getDeclaredField("theUnsafe");
        instance.setAccessible(true);
        renderer = (MediaCodecDecoderRenderer) unsafe.getMethod("allocateInstance", Class.class)
                .invoke(instance.get(null), MediaCodecDecoderRenderer.class);
        set("videoDecoder", new Codec());
        set("codecRecoveryType", new AtomicInteger());
        set("activeWindowVideoStats", new VideoStats());
        set("lastWindowVideoStats", new VideoStats());
        set("globalVideoStats", new VideoStats());
        set("nudgePts", new DecoderNudge.PtsRing(8));
        set("dupPts", new DecoderNudge.PtsRing(8));
        set("nextInputBufferIndex", -1);
        set("loggedPicNals", true);
        Trace.onCounter = (name, value) -> events.add(name + "=" + value);
    }

    @After
    public void tearDown() {
        Trace.onCounter = null;
    }

    private void set(String field, Object value) throws Exception {
        Field f = MediaCodecDecoderRenderer.class.getDeclaredField(field);
        f.setAccessible(true);
        f.set(renderer, value);
    }

    private void submit(int frame, int frameType) {
        byte[] data = {0, 0, 0, 1, 2, 3};
        assertEquals(MoonBridge.DR_OK, renderer.submitDecodeUnit(data, data.length, MoonBridge.BUFFER_TYPE_PICDATA,
                frame, frameType, (char) 0, 1, 2, 3, 4));
    }

    @Test
    public void theCounterIsWrittenBeforeTheWaitForTheNextBuffer() throws Exception {
        set("frameTrace", trace);
        submit(41, MoonBridge.FRAME_TYPE_PFRAME);
        assertEquals(List.of("wait", "queue", "pv.submit=41", "wait"), events);
    }

    @Test
    public void aFrameReleasedDuringTheWaitIsKnown() throws Exception {
        set("frameTrace", trace);
        releaseInWait = true;
        submit(41, MoonBridge.FRAME_TYPE_PFRAME);
        assertEquals(List.of("wait", "queue", "pv.submit=41", "wait", "released 41"), events);
    }

    @Test
    public void noCounterForANudge() throws Exception {
        set("frameTrace", trace);
        submit(41, MoonBridge.FRAME_TYPE_NUDGE);
        assertEquals(List.of("wait", "queue", "wait"), events);
    }

    @Test
    public void noCounterWithoutTheFrameTrace() {
        submit(41, MoonBridge.FRAME_TYPE_PFRAME);
        assertEquals(List.of("wait", "queue", "wait"), events);
    }
}

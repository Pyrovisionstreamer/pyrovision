package android.media;

import java.nio.ByteBuffer;

/** In place of android.jar's final class: what MediaCodecDecoderRenderer's input side needs. */
public class MediaCodec {
    public static final int BUFFER_FLAG_SYNC_FRAME = 1;
    public static final int BUFFER_FLAG_CODEC_CONFIG = 2;

    public static class CodecException extends IllegalStateException {
    }

    public static class BufferInfo {
        public int offset, size, flags;
        public long presentationTimeUs;
    }

    public void queueInputBuffer(int index, int offset, int size, long presentationTimeUs, int flags) {
    }

    public int dequeueInputBuffer(long timeoutUs) {
        return 0;
    }

    public ByteBuffer getInputBuffer(int index) {
        return ByteBuffer.allocate(1000);
    }
}

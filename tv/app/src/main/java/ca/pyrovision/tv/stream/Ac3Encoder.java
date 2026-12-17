package ca.pyrovision.tv.stream;

import ca.pyrovision.tv.BuildConfig;

public final class Ac3Encoder implements Ac3Path.Encoder {
    private static Boolean loaded;

    private long handle;
    private final int frameBytes;

    public static synchronized boolean available() {
        if (loaded == null) {
            boolean ok = false;
            if (BuildConfig.AC3_OUTPUT) {
                try {
                    System.loadLibrary("pyroac3");
                    ok = true;
                } catch (Throwable t) {
                    ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: AC-3 encoder library did not load: " + t);
                }
            }
            loaded = ok;
        }
        return loaded;
    }

    private Ac3Encoder(long handle) {
        this.handle = handle;
        this.frameBytes = nativeFrameBytes(handle);
    }

    public static Ac3Encoder open(int sampleRate, int bitRate) {
        if (!available()) {
            return null;
        }
        long h = nativeOpen(sampleRate, bitRate);
        return h == 0 ? null : new Ac3Encoder(h);
    }

    @Override
    public int frameBytes() {
        return frameBytes;
    }

    @Override
    public synchronized int encode(short[] pcm, int offset, byte[] out) {
        return handle == 0 ? -1 : nativeEncode(handle, pcm, offset, out);
    }

    @Override
    public synchronized void close() {
        if (handle != 0) {
            nativeClose(handle);
            handle = 0;
        }
    }

    private static native long nativeOpen(int sampleRate, int bitRate);

    private static native int nativeFrameBytes(long handle);

    private static native int nativeEncode(long handle, short[] pcm, int offset, byte[] out);

    private static native void nativeClose(long handle);
}

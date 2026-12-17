package ca.pyrovision.tv.pyrowave;

import android.os.Process;
import android.view.Surface;

import ca.pyrovision.tv.core.LimeLog;

public final class PyroWaveNative {
    private static Boolean loaded;

    static final int PATH_HINT = -1;
    static final int PATH_NONE = -2;

    private PyroWaveNative() {}

    public static synchronized boolean load() {
        if (loaded != null) return loaded;
        String why = PyroCapability.level0(Process.is64Bit());
        if (why != null) {
            LimeLog.info("PyroWave unavailable: " + why);
            loaded = false;
            return false;
        }
        try {
            System.loadLibrary("pyrowave-renderer");
            loaded = true;
        } catch (UnsatisfiedLinkError e) {
            LimeLog.info("PyroWave renderer not in this build: " + e.getMessage());
            loaded = false;
        }
        return loaded;
    }

    static native String nativeProbe();

    static native String nativeSelfTest(int width, int height, int iterations, int path);

    static native String nativeCheckReference(int path, int comparePath);

    static native long nativeCreate(Surface surface, int width, int height, int frameRate, boolean chroma444, int path);

    static native int nativeDecodePath(long handle);

    static native int nativeDebugPathOverride();

    static native long nativeSink();

    static native void nativeDestroy(long handle);
}

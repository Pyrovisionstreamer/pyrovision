package ca.pyrovision.tv.pyrowave;

import android.app.Activity;
import android.os.SystemClock;
import android.view.SurfaceHolder;

import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.binding.video.CrashListener;
import ca.pyrovision.tv.core.binding.video.MediaCodecDecoderRenderer;
import ca.pyrovision.tv.core.binding.video.PerfOverlayListener;
import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;
import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;
import ca.pyrovision.tv.stream.PerfStats;

public final class PyroDecoderRenderer extends MediaCodecDecoderRenderer {
    static final int FRAMES_UNTIL_OK = 120;
    private static final ExecutorService STORE_WRITER = Executors.newSingleThreadExecutor(r -> {
        Thread t = new Thread(r, "PyroWave verdict");
        t.setDaemon(true);
        return t;
    });

    private final CodecPlanner.Plan plan;
    private final ProbeStore store;
    private boolean tracked = true;
    private final String cacheKey;
    private final PerfOverlayListener perfListener;
    private final PyroFrameStats stats = new PyroFrameStats();
    private final String frameSendRow;
    private SurfaceHolder holder;
    private long serverCodecModes = -1;

    private volatile boolean pyroActive;
    private volatile boolean bitstreamMismatch;
    private volatile boolean stopping;
    private long handle;
    private int width, height, format;
    private int shown;
    private boolean markedOk, failed;
    private long nextClockPairMs;

    public PyroDecoderRenderer(Activity activity, PreferenceConfiguration prefs, CrashListener crashListener,
                               int consecutiveCrashCount, boolean meteredData, boolean requestedHdr,
                               String glRenderer, PerfOverlayListener perfListener, CodecPlanner.Plan plan) {
        super(activity, prefs, crashListener, consecutiveCrashCount, meteredData, requestedHdr, glRenderer, perfListener);
        this.plan = plan;
        this.perfListener = perfListener;
        this.frameSendRow = activity.getString(ca.pyrovision.tv.R.string.pyro_badge_frame_send);
        this.store = plan.pyrowave() ? PyroProbe.store(activity) : null;
        this.cacheKey = plan.pyrowave() ? PyroProbe.cacheKey(activity) : null;
    }

    public CodecPlanner.Plan plan() {
        return plan;
    }

    public boolean pyroWaveActive() {
        return pyroActive;
    }

    public boolean bitstreamMismatch() {
        return bitstreamMismatch;
    }

    private boolean expectPyroWave() {
        return plan.pyrowave() && (serverCodecModes < 0 || (serverCodecModes & MoonBridge.SCM_PYROWAVE) != 0);
    }

    @Override
    public void onServerCodecModeSupport(long modes) {
        serverCodecModes = modes;
        if (plan.pyrowave() && (modes & MoonBridge.SCM_PYROWAVE) == 0) {
            LimeLog.info("Pyrovision: the host does not offer PyroWave; the stream falls back to " + plan.fallback);
        }
    }

    @Override
    public void setRenderTarget(SurfaceHolder renderTarget) {
        this.holder = renderTarget;
        super.setRenderTarget(renderTarget);
    }

    @Override
    public int getCapabilities() {
        return expectPyroWave() ? 0 : super.getCapabilities();
    }

    @Override
    public int getPreferredColorSpace() {
        return plan.pyrowave() ? MoonBridge.COLORSPACE_REC_709 : super.getPreferredColorSpace();
    }

    @Override
    public int getPreferredColorRange() {
        return plan.pyrowave() ? MoonBridge.COLOR_RANGE_LIMITED : super.getPreferredColorRange();
    }

    @Override
    public int setup(int format, int width, int height, int redrawRate) {
        if ((format & MoonBridge.VIDEO_FORMAT_MASK_PYROWAVE) == 0) {
            return super.setup(format, width, height, redrawRate);
        }
        this.format = format;
        this.width = width;
        this.height = height;
        String hostId = MoonBridge.getHostPyroWaveBitstreamId();
        if (hostId != null && !hostId.isEmpty() && !hostId.equalsIgnoreCase(MoonBridge.PYROWAVE_BITSTREAM_ID)) {
            LimeLog.severe("Pyrovision: PyroWave bitstream " + hostId + " on the host, " + MoonBridge.PYROWAVE_BITSTREAM_ID
                    + " here: refusing the stream (it would decode garbage)");
            bitstreamMismatch = true;
            return -2;
        }
        if (hostId == null || hostId.isEmpty()) {
            LimeLog.warning("Pyrovision: the host did not say which PyroWave bitstream it sends");
        }
        if ((format & ~MoonBridge.VIDEO_FORMAT_PYROWAVE & MoonBridge.VIDEO_FORMAT_MASK_PYROWAVE) != 0) {
            LimeLog.severe("Pyrovision: only 8-bit 4:2:0 PyroWave is supported, got format " + Integer.toHexString(format));
            return -5;
        }
        if (!PyroWaveNative.load()) {
            return -3;
        }
        if (holder == null || holder.getSurface() == null || !holder.getSurface().isValid()) {
            LimeLog.severe("Pyrovision: no surface for PyroWave");
            return -4;
        }
        DecodePath path = plan.decodePath;
        int override = PyroWaveNative.nativeDebugPathOverride();
        tracked = override < 0 || path == null || override == path.code;
        if (!tracked) {
            LimeLog.warning("Pyrovision: debug.pyrowave.path overrides the plan's " + path.label
                    + " path: this stream's failures are not recorded");
        }
        if (tracked) store.rendererStarting(path);
        handle = PyroWaveNative.nativeCreate(holder.getSurface(), width, height, redrawRate, false,
                path != null ? path.code : PyroWaveNative.PATH_HINT);
        if (handle == 0) {
            if (tracked) store.rendererDidNotStart(cacheKey, plan.decodePath);
            LimeLog.severe("Pyrovision: PyroWave renderer setup failed");
            return -4;
        }
        MoonBridge.setPyroWaveSink(PyroWaveNative.nativeSink(), handle);
        pyroActive = true;
        DecodePath used = PyroWaveNative.nativeDecodePath(handle) == DecodePath.FRAGMENT.code ? DecodePath.FRAGMENT
                : DecodePath.COMPUTE;
        LimeLog.info("Pyrovision: PyroWave " + width + "x" + height + "@" + redrawRate + " on the " + used.label + " path"
                + (path != null && path != used ? " (the plan said " + path.label + ": debug.pyrowave.path)" : "")
                + " (" + plan + ")");
        return 0;
    }

    @Override
    public void start() {
        if (!pyroActive) super.start();
    }

    @Override
    public void prepareForStop() {
        if (!pyroActive) {
            super.prepareForStop();
            return;
        }
        stopping = true;
        MoonBridge.stopPyroWave();
    }

    public void hostOutOfMemory() {
        stopping = true;
        if (pyroActive && tracked) STORE_WRITER.execute(store::rendererOk);
    }

    @Override
    public void stop() {
        if (!pyroActive) {
            super.stop();
            return;
        }
        prepareForStop();
    }

    @Override
    public void cleanup() {
        if (!pyroActive) {
            super.cleanup();
            return;
        }
        pyroActive = false;
        MoonBridge.setPyroWaveSink(0, 0);
        if (handle != 0) {
            PyroWaveNative.nativeDestroy(handle);
            handle = 0;
        }
        if (tracked) store.rendererOk();
    }

    @Override
    public void setHdrMode(boolean enabled, byte[] hdrMetadata) {
        if (!pyroActive) super.setHdrMode(enabled, hdrMetadata);
    }

    @Override
    public int getActiveVideoFormat() {
        return pyroActive ? format : super.getActiveVideoFormat();
    }

    @Override
    public void onPyroWaveFrame(int frameNumber, char hostLatency10, long receiveTimeUs, long enqueueTimeUs,
                                long lastPacketReceiveTimeUs, int status, boolean partial, int lostPackets, int cpuUs, int gpuDecodeUs,
                                int rtpTimestamp, long submitNs, long doneNs) {
        ca.pyrovision.tv.stream.FrameTrace trace = getFrameTrace();
        if (trace != null) {
            trace.onPyroFrame(frameNumber, rtpTimestamp, hostLatency10, receiveTimeUs, enqueueTimeUs, submitNs, doneNs, status);
            if (SystemClock.uptimeMillis() >= nextClockPairMs) {
                nextClockPairMs = SystemClock.uptimeMillis() + 10000;
                addClockPair(trace);
            }
        }
        if (status == PyroFrameStats.PRESENTED) {
            if (++shown == FRAMES_UNTIL_OK && !markedOk) {
                markedOk = true;
                if (tracked) STORE_WRITER.execute(store::rendererOk);
            }
        } else if (status == PyroFrameStats.ERROR && !failed && !stopping) {
            failed = true;
            LimeLog.severe("Pyrovision: the PyroWave renderer failed after " + shown + " frames; reconnecting with " + plan.fallback);
            if (tracked) STORE_WRITER.execute(() -> store.rendererFailed(cacheKey, plan.decodePath, ProbeStore.RENDERER_FAILED));
            perfListener.onPyroWaveFailed("the PyroWave renderer failed");
        }
        PyroFrameStats.Window w = stats.onFrame(SystemClock.uptimeMillis(), frameNumber, hostLatency10, status,
                partial, lostPackets, cpuUs, gpuDecodeUs,
                ca.pyrovision.tv.stream.FrameSend.frameUs(receiveTimeUs, lastPacketReceiveTimeUs));
        if (w == null) return;
        long rttInfo = MoonBridge.getEstimatedRttInfo();
        double[] packet = packetLossWindow(w.received);
        perfListener.onPerfStats(new PerfStats((int) (rttInfo >> 32), (int) rttInfo, w.decodeMs(), w.hostMs,
                w.lossPercent, w.receivedFps, w.renderedFps, width, height, "PyroWave (Vulkan)", -1,
                w.damagedPercent, (float) packet[0], (float) packet[1], w.gpuDecodeMs, w.frameSendMs));
        perfListener.onPerfUpdate(String.format(Locale.ROOT,
                "PyroWave %dx%d, %.0f fps in, %.0f fps shown\n"
                        + "Damaged %.1f %% (%d partial, %d undecodable), %d packets lost\n"
                        + "GPU decode %.2f ms, renderer %.2f ms, host %.1f ms\n"
                        + "Network %d ms (variance %d ms)",
                width, height, w.receivedFps, w.renderedFps, w.damagedPercent, w.partial, w.dropped, w.lostPackets,
                w.gpuDecodeMs, w.cpuMs, w.hostMs, (int) (rttInfo >> 32), (int) rttInfo)
                + "\n" + String.format(Locale.ROOT, frameSendRow,
                        ca.pyrovision.tv.stream.FrameSend.number(w.frameSendMs)));
    }
}

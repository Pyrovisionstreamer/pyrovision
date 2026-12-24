package ca.pyrovision.tv.core.binding.video;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.atomic.AtomicInteger;

import org.jcodec.codecs.h264.H264Utils;
import org.jcodec.codecs.h264.io.model.SeqParameterSet;
import org.jcodec.codecs.h264.io.model.VUIParameters;

import ca.pyrovision.tv.BuildConfig;
import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.nvstream.av.video.VideoDecoderRenderer;
import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;
import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;

import android.app.Activity;
import android.content.Context;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaFormat;
import android.media.MediaCodec.BufferInfo;
import android.media.MediaCodec.CodecException;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Process;
import android.os.SystemClock;
import android.os.Trace;
import android.util.Range;
import android.view.Choreographer;
import android.view.SurfaceHolder;

public class MediaCodecDecoderRenderer extends VideoDecoderRenderer implements Choreographer.FrameCallback {

    private static final boolean USE_FRAME_RENDER_TIME = false;
    private static final boolean FRAME_RENDER_TIME_ONLY = USE_FRAME_RENDER_TIME && false;

    private MediaCodecInfo avcDecoder;
    private MediaCodecInfo hevcDecoder;
    private MediaCodecInfo av1Decoder;

    private final ArrayList<byte[]> vpsBuffers = new ArrayList<>();
    private final ArrayList<byte[]> spsBuffers = new ArrayList<>();
    private final ArrayList<byte[]> ppsBuffers = new ArrayList<>();
    private boolean submittedCsd;
    private byte[] currentHdrMetadata;

    private int nextInputBufferIndex = -1;
    private ByteBuffer nextInputBuffer;

    private Context context;
    private Activity activity;
    private MediaCodec videoDecoder;
    private Thread rendererThread;
    private boolean needsSpsBitstreamFixup, isExynos4;
    private boolean adaptivePlayback, directSubmit, fusedIdrFrame;
    private boolean constrainedHighProfile;
    private boolean refFrameInvalidationAvc, refFrameInvalidationHevc, refFrameInvalidationAv1;
    private byte optimalSlicesPerFrame;
    private boolean refFrameInvalidationActive;
    private int initialWidth, initialHeight;
    private int videoFormat;
    private SurfaceHolder renderTarget;
    private volatile boolean stopping;
    private CrashListener crashListener;
    private boolean reportedCrash;
    private int consecutiveCrashCount;
    private String glRenderer;
    private boolean foreground = true;
    private PerfOverlayListener perfListener;

    private static final int CR_MAX_TRIES = 10;
    private static final int CR_RECOVERY_TYPE_NONE = 0;
    private static final int CR_RECOVERY_TYPE_FLUSH = 1;
    private static final int CR_RECOVERY_TYPE_RESTART = 2;
    private static final int CR_RECOVERY_TYPE_RESET = 3;
    private AtomicInteger codecRecoveryType = new AtomicInteger(CR_RECOVERY_TYPE_NONE);
    private final Object codecRecoveryMonitor = new Object();

    private static final int CR_FLAG_INPUT_THREAD = 0x1;
    private static final int CR_FLAG_RENDER_THREAD = 0x2;
    private static final int CR_FLAG_CHOREOGRAPHER = 0x4;
    private static final int CR_FLAG_ALL = CR_FLAG_INPUT_THREAD | CR_FLAG_RENDER_THREAD | CR_FLAG_CHOREOGRAPHER;
    private int codecRecoveryThreadQuiescedFlags = 0;
    private int codecRecoveryAttempts = 0;
    private volatile String pyroDecoderFailure;
    private int pyroRequiredInputSize;
    private long pyroFramesOutAtRecovery;
    private long pyroLastRecoveryMs;
    private int pyroTotalRecoveries;
    private volatile boolean pyroExpectedRestart;
    private boolean pyroRecoveriesReported;
    private volatile Exception pyroPendingRecoveryReport;

    private MediaFormat inputFormat;
    private MediaFormat outputFormat;
    private MediaFormat configuredFormat;

    private boolean needsBaselineSpsHack;
    private SeqParameterSet savedSps;

    private RendererException initialException;
    private long initialExceptionTimestamp;
    private static final int EXCEPTION_REPORT_DELAY_MS = 3000;

    private VideoStats activeWindowVideoStats;
    private VideoStats lastWindowVideoStats;
    private VideoStats globalVideoStats;

    private long lastTimestampUs;
    private int lastFrameNumber;
    private int idrFrames;
    private volatile String activeDecoderName;
    private volatile int acceptedLowLatencyTry = -1;

    public int getAcceptedLowLatencyTry() {
        return acceptedLowLatencyTry;
    }

    public String getActiveDecoderName() {
        return activeDecoderName;
    }
    private long baseTimestampUs;
    private int refreshRate;
    private PreferenceConfiguration prefs;

    private LinkedBlockingQueue<Integer> outputBufferQueue = new LinkedBlockingQueue<>();
    private static final int OUTPUT_BUFFER_QUEUE_LIMIT = 2;

    private volatile ca.pyrovision.tv.stream.FrameTrace frameTrace;
    private final long[] outputPts = new long[256];
    private HandlerThread frameRenderedThread;
    private long nextClockPairMs;
    private byte[] picTail;
    private byte[] picPush;
    private boolean picPushDup, picShowDup;
    private long dupOffsetUs = 1;
    private int decoderFrameRate;
    private final ca.pyrovision.tv.stream.DecoderNudge.PtsRing dupPts = new ca.pyrovision.tv.stream.DecoderNudge.PtsRing(32);
    private boolean loggedPicNals;
    private final ca.pyrovision.tv.stream.DecoderNudge.PtsRing nudgePts = new ca.pyrovision.tv.stream.DecoderNudge.PtsRing(32);
    private long nudgesIn;
    private final ca.pyrovision.tv.stream.PacketLoss packetLoss = new ca.pyrovision.tv.stream.PacketLoss();
    private final long[] packetCounters = new long[ca.pyrovision.tv.stream.PacketLoss.COUNT];

    public void setFrameTrace(ca.pyrovision.tv.stream.FrameTrace trace) {
        this.frameTrace = trace;
    }

    public ca.pyrovision.tv.stream.FrameTrace getFrameTrace() {
        return frameTrace;
    }

    private static void countRelease(int frame) {
        if (frame >= 0) Trace.setCounter("pv.release", frame);
    }

    private boolean isUnshownOutput(long ptsUs) {
        return nudgePts.contains(ptsUs) || (picPushDup && !picShowDup && dupPts.contains(ptsUs));
    }

    private void releaseUnshown(int outIndex, long ptsUs, ca.pyrovision.tv.stream.FrameTrace trace) {
        if (trace != null) {
            long t = System.nanoTime();
            trace.onOutput(ptsUs, t);
            trace.onRelease(ptsUs, t, 0, false);
        }
        videoDecoder.releaseOutputBuffer(outIndex, false);
    }

    public boolean wantsDecoderNudge() {
        MediaCodecInfo info = hevcDecoder != null ? hevcDecoder : avcDecoder;
        return ca.pyrovision.tv.stream.DecoderNudge.wanted(
                ca.pyrovision.tv.stream.DecoderTail.readMode(context.getExternalFilesDir(null)),
                info != null ? info.getName() : null);
    }

    protected static void addClockPair(ca.pyrovision.tv.stream.FrameTrace trace) {
        long a = System.nanoTime();
        long li = MoonBridge.getMicroseconds();
        long b = System.nanoTime();
        trace.addClockPair(li, a + (b - a) / 2);
    }

    protected double[] packetLossWindow(long framesSeen) {
        MoonBridge.getVideoPacketStats(packetCounters);
        ca.pyrovision.tv.stream.PacketLoss.Window w = packetLoss.update(packetCounters);
        return new double[] {w.lossPercent(framesSeen), w.recoveredPercent()};
    }

    public boolean canDecodeAt(int width, int height, int fps) {
        MediaCodecInfo info = av1Decoder != null ? av1Decoder : hevcDecoder != null ? hevcDecoder : avcDecoder;
        String mime = av1Decoder != null ? "video/av01" : hevcDecoder != null ? "video/hevc" : "video/avc";
        if (info == null) return false;
        try {
            MediaCodecInfo.VideoCapabilities caps = info.getCapabilitiesForType(mime).getVideoCapabilities();
            return caps != null && caps.areSizeAndRateSupported(width, height, fps);
        } catch (RuntimeException e) {
            return false;
        }
    }
    private long lastRenderedFrameTimeNanos;
    private HandlerThread choreographerHandlerThread;
    private Handler choreographerHandler;

    private int numSpsIn;
    private int numPpsIn;
    private int numVpsIn;
    private int numFramesIn;
    private volatile int numFramesOut;

    private MediaCodecInfo findAvcDecoder() {
        MediaCodecInfo decoder = MediaCodecHelper.findProbableSafeDecoder("video/avc", MediaCodecInfo.CodecProfileLevel.AVCProfileHigh);
        if (decoder == null) {
            decoder = MediaCodecHelper.findFirstDecoder("video/avc");
        }
        return decoder;
    }

    private boolean decoderCanMeetPerformancePoint(MediaCodecInfo.VideoCapabilities caps, PreferenceConfiguration prefs) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            MediaCodecInfo.VideoCapabilities.PerformancePoint targetPerfPoint = new MediaCodecInfo.VideoCapabilities.PerformancePoint(prefs.width, prefs.height, prefs.fps);
            List<MediaCodecInfo.VideoCapabilities.PerformancePoint> perfPoints = caps.getSupportedPerformancePoints();
            if (perfPoints != null) {
                for (MediaCodecInfo.VideoCapabilities.PerformancePoint perfPoint : perfPoints) {
                    if (perfPoint.covers(targetPerfPoint)) {
                        return true;
                    }
                }

                return false;
            }
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            try {
                Range<Double> fpsRange = caps.getAchievableFrameRatesFor(prefs.width, prefs.height);
                if (fpsRange != null) {
                    return prefs.fps <= fpsRange.getUpper();
                }
            } catch (IllegalArgumentException e) {
                return false;
            }
        }

        return caps.areSizeAndRateSupported(prefs.width, prefs.height, prefs.fps);
    }

    private boolean decoderCanMeetPerformancePointWithHevcAndNotAvc(MediaCodecInfo hevcDecoderInfo, MediaCodecInfo avcDecoderInfo, PreferenceConfiguration prefs) {
        MediaCodecInfo.VideoCapabilities avcCaps = avcDecoderInfo.getCapabilitiesForType("video/avc").getVideoCapabilities();
        MediaCodecInfo.VideoCapabilities hevcCaps = hevcDecoderInfo.getCapabilitiesForType("video/hevc").getVideoCapabilities();

        return !decoderCanMeetPerformancePoint(avcCaps, prefs) && decoderCanMeetPerformancePoint(hevcCaps, prefs);
    }

    private boolean decoderCanMeetPerformancePointWithAv1AndNotHevc(MediaCodecInfo av1DecoderInfo, MediaCodecInfo hevcDecoderInfo, PreferenceConfiguration prefs) {
        MediaCodecInfo.VideoCapabilities av1Caps = av1DecoderInfo.getCapabilitiesForType("video/av01").getVideoCapabilities();
        MediaCodecInfo.VideoCapabilities hevcCaps = hevcDecoderInfo.getCapabilitiesForType("video/hevc").getVideoCapabilities();

        return !decoderCanMeetPerformancePoint(hevcCaps, prefs) && decoderCanMeetPerformancePoint(av1Caps, prefs);
    }

    private boolean decoderCanMeetPerformancePointWithAv1AndNotAvc(MediaCodecInfo av1DecoderInfo, MediaCodecInfo avcDecoderInfo, PreferenceConfiguration prefs) {
        MediaCodecInfo.VideoCapabilities avcCaps = avcDecoderInfo.getCapabilitiesForType("video/avc").getVideoCapabilities();
        MediaCodecInfo.VideoCapabilities av1Caps = av1DecoderInfo.getCapabilitiesForType("video/av01").getVideoCapabilities();

        return !decoderCanMeetPerformancePoint(avcCaps, prefs) && decoderCanMeetPerformancePoint(av1Caps, prefs);
    }

    private MediaCodecInfo findHevcDecoder(PreferenceConfiguration prefs, boolean meteredNetwork, boolean requestedHdr) {
        if (prefs.videoFormat == PreferenceConfiguration.FormatOption.FORCE_H264) {
            return null;
        }

        MediaCodecInfo hevcDecoderInfo = MediaCodecHelper.findProbableSafeDecoder("video/hevc", -1);
        if (hevcDecoderInfo != null) {
            if (!MediaCodecHelper.decoderIsWhitelistedForHevc(hevcDecoderInfo)) {
                LimeLog.info("Found HEVC decoder, but it's not whitelisted - "+hevcDecoderInfo.getName());

                if (prefs.videoFormat == PreferenceConfiguration.FormatOption.FORCE_HEVC || prefs.pyroHevcFallback) {
                    LimeLog.info("Forcing HEVC enabled despite non-whitelisted decoder");
                }
                else if (requestedHdr) {
                    LimeLog.info("Forcing HEVC enabled for HDR streaming");
                }
                else if (prefs.width > 4096 || prefs.height > 4096) {
                    LimeLog.info("Forcing HEVC enabled for over 4K streaming");
                }
                else if (avcDecoder != null && decoderCanMeetPerformancePointWithHevcAndNotAvc(hevcDecoderInfo, avcDecoder, prefs)) {
                    LimeLog.info("Using non-whitelisted HEVC decoder to meet performance point");
                }
                else {
                    return null;
                }
            }
        }

        return hevcDecoderInfo;
    }

    private MediaCodecInfo findAv1Decoder(PreferenceConfiguration prefs) {
        if (prefs.videoFormat != PreferenceConfiguration.FormatOption.FORCE_AV1) {
            return null;
        }

        MediaCodecInfo decoderInfo = MediaCodecHelper.findProbableSafeDecoder("video/av01", -1);
        if (decoderInfo != null) {
            if (!MediaCodecHelper.isDecoderWhitelistedForAv1(decoderInfo)) {
                LimeLog.info("Found AV1 decoder, but it's not whitelisted - "+decoderInfo.getName());

                if (prefs.videoFormat == PreferenceConfiguration.FormatOption.FORCE_AV1) {
                    LimeLog.info("Forcing AV1 enabled despite non-whitelisted decoder");
                }
                else if (hevcDecoder != null && decoderCanMeetPerformancePointWithAv1AndNotHevc(decoderInfo, hevcDecoder, prefs)) {
                    LimeLog.info("Using non-whitelisted AV1 decoder to meet performance point");
                }
                else if (hevcDecoder == null && decoderCanMeetPerformancePointWithAv1AndNotAvc(decoderInfo, avcDecoder, prefs)) {
                    LimeLog.info("Using non-whitelisted AV1 decoder to meet performance point");
                }
                else {
                    return null;
                }
            }
        }

        return decoderInfo;
    }

    public void setRenderTarget(SurfaceHolder renderTarget) {
        this.renderTarget = renderTarget;
    }

    public MediaCodecDecoderRenderer(Activity activity, PreferenceConfiguration prefs,
                                     CrashListener crashListener, int consecutiveCrashCount,
                                     boolean meteredData, boolean requestedHdr,
                                     String glRenderer, PerfOverlayListener perfListener) {
        this.context = activity;
        this.activity = activity;
        this.prefs = prefs;
        this.crashListener = crashListener;
        this.consecutiveCrashCount = consecutiveCrashCount;
        this.glRenderer = glRenderer;
        this.perfListener = perfListener;

        this.activeWindowVideoStats = new VideoStats();
        this.lastWindowVideoStats = new VideoStats();
        this.globalVideoStats = new VideoStats();

        avcDecoder = findAvcDecoder();
        if (avcDecoder != null) {
            LimeLog.info("Selected AVC decoder: "+avcDecoder.getName());
        }
        else {
            LimeLog.warning("No AVC decoder found");
        }

        hevcDecoder = findHevcDecoder(prefs, meteredData, requestedHdr);
        if (hevcDecoder != null) {
            LimeLog.info("Selected HEVC decoder: "+hevcDecoder.getName());
        }
        else {
            LimeLog.info("No HEVC decoder found");
        }

        av1Decoder = findAv1Decoder(prefs);
        if (av1Decoder != null) {
            LimeLog.info("Selected AV1 decoder: "+av1Decoder.getName());
        }
        else {
            LimeLog.info("No AV1 decoder found");
        }

        int avcOptimalSlicesPerFrame = 0;
        int hevcOptimalSlicesPerFrame = 0;
        if (avcDecoder != null) {
            directSubmit = MediaCodecHelper.decoderCanDirectSubmit(avcDecoder.getName());
            refFrameInvalidationAvc = MediaCodecHelper.decoderSupportsRefFrameInvalidationAvc(avcDecoder.getName(), prefs.height);
            avcOptimalSlicesPerFrame = MediaCodecHelper.getDecoderOptimalSlicesPerFrame(avcDecoder.getName());

            if (directSubmit) {
                LimeLog.info("Decoder "+avcDecoder.getName()+" will use direct submit");
            }
            if (refFrameInvalidationAvc) {
                LimeLog.info("Decoder "+avcDecoder.getName()+" will use reference frame invalidation for AVC");
            }
            LimeLog.info("Decoder "+avcDecoder.getName()+" wants "+avcOptimalSlicesPerFrame+" slices per frame");
        }

        if (hevcDecoder != null) {
            refFrameInvalidationHevc = MediaCodecHelper.decoderSupportsRefFrameInvalidationHevc(hevcDecoder);
            hevcOptimalSlicesPerFrame = MediaCodecHelper.getDecoderOptimalSlicesPerFrame(hevcDecoder.getName());

            if (refFrameInvalidationHevc) {
                LimeLog.info("Decoder "+hevcDecoder.getName()+" will use reference frame invalidation for HEVC");
            }

            LimeLog.info("Decoder "+hevcDecoder.getName()+" wants "+hevcOptimalSlicesPerFrame+" slices per frame");
        }

        if (av1Decoder != null) {
            refFrameInvalidationAv1 = MediaCodecHelper.decoderSupportsRefFrameInvalidationAv1(av1Decoder);

            if (refFrameInvalidationAv1) {
                LimeLog.info("Decoder "+av1Decoder.getName()+" will use reference frame invalidation for AV1");
            }
        }

        optimalSlicesPerFrame = (byte)Math.max(avcOptimalSlicesPerFrame, hevcOptimalSlicesPerFrame);
        LimeLog.info("Requesting "+optimalSlicesPerFrame+" slices per frame");

        if (consecutiveCrashCount % 2 == 1) {
            refFrameInvalidationAvc = refFrameInvalidationHevc = false;
            LimeLog.warning("Disabling RFI due to previous crash");
        }
    }

    public boolean isHevcSupported() {
        return hevcDecoder != null;
    }

    public boolean isAvcSupported() {
        return avcDecoder != null;
    }

    public boolean isHevcMain10Hdr10Supported() {
        if (hevcDecoder == null) {
            return false;
        }

        for (MediaCodecInfo.CodecProfileLevel profileLevel : hevcDecoder.getCapabilitiesForType("video/hevc").profileLevels) {
            if (profileLevel.profile == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10) {
                LimeLog.info("HEVC decoder "+hevcDecoder.getName()+" supports HEVC Main10 HDR10");
                return true;
            }
        }

        return false;
    }

    public boolean isAv1Supported() {
        return av1Decoder != null;
    }

    public boolean isAv1Main10Supported() {
        if (av1Decoder == null) {
            return false;
        }

        for (MediaCodecInfo.CodecProfileLevel profileLevel : av1Decoder.getCapabilitiesForType("video/av01").profileLevels) {
            if (profileLevel.profile == MediaCodecInfo.CodecProfileLevel.AV1ProfileMain10HDR10) {
                LimeLog.info("AV1 decoder "+av1Decoder.getName()+" supports AV1 Main 10 HDR10");
                return true;
            }
        }

        return false;
    }

    public int getPreferredColorSpace() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O || hevcDecoder != null || av1Decoder != null) {
            return MoonBridge.COLORSPACE_REC_709;
        }
        else {
            return MoonBridge.COLORSPACE_REC_601;
        }
    }

    public int getPreferredColorRange() {
        if (prefs.fullRange) {
            return MoonBridge.COLOR_RANGE_FULL;
        }
        else {
            return MoonBridge.COLOR_RANGE_LIMITED;
        }
    }

    public void notifyVideoForeground() {
        foreground = true;
    }

    public void notifyVideoBackground() {
        foreground = false;
    }

    public int getActiveVideoFormat() {
        return this.videoFormat;
    }

    private MediaFormat createBaseMediaFormat(String mimeType) {
        MediaFormat videoFormat = MediaFormat.createVideoFormat(mimeType, initialWidth, initialHeight);

        videoFormat.setInteger(MediaFormat.KEY_FRAME_RATE, decoderFrameRate > 0 ? decoderFrameRate : refreshRate);

        if ("video/av01".equals(mimeType)) {
            videoFormat.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, ca.pyrovision.tv.stream.Av1Watch.maxInputBytes(
                    initialWidth, initialHeight, prefs.bitrate, refreshRate));
        }

        if (adaptivePlayback) {
            videoFormat.setInteger(MediaFormat.KEY_MAX_WIDTH, initialWidth);
            videoFormat.setInteger(MediaFormat.KEY_MAX_HEIGHT, initialHeight);
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            videoFormat.setInteger(MediaFormat.KEY_COLOR_RANGE,
                    getPreferredColorRange() == MoonBridge.COLOR_RANGE_FULL ?
                    MediaFormat.COLOR_RANGE_FULL : MediaFormat.COLOR_RANGE_LIMITED);

            if ((getActiveVideoFormat() & MoonBridge.VIDEO_FORMAT_MASK_10BIT) == 0) {
                videoFormat.setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO);
                switch (getPreferredColorSpace()) {
                    case MoonBridge.COLORSPACE_REC_601:
                        videoFormat.setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT601_NTSC);
                        break;
                    case MoonBridge.COLORSPACE_REC_709:
                        videoFormat.setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709);
                        break;
                    case MoonBridge.COLORSPACE_REC_2020:
                        videoFormat.setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT2020);
                        break;
                }
            }
        }

        return videoFormat;
    }

    private void configureAndStartDecoder(MediaFormat format) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            if (currentHdrMetadata != null) {
                ByteBuffer hdrStaticInfo = ByteBuffer.allocate(25).order(ByteOrder.LITTLE_ENDIAN);
                ByteBuffer hdrMetadata = ByteBuffer.wrap(currentHdrMetadata).order(ByteOrder.LITTLE_ENDIAN);

                hdrStaticInfo.put((byte) 0);
                hdrStaticInfo.putShort(hdrMetadata.getShort());
                hdrStaticInfo.putShort(hdrMetadata.getShort());
                hdrStaticInfo.putShort(hdrMetadata.getShort());
                hdrStaticInfo.putShort(hdrMetadata.getShort());
                hdrStaticInfo.putShort(hdrMetadata.getShort());
                hdrStaticInfo.putShort(hdrMetadata.getShort());
                hdrStaticInfo.putShort(hdrMetadata.getShort());
                hdrStaticInfo.putShort(hdrMetadata.getShort());
                hdrStaticInfo.putShort(hdrMetadata.getShort());
                hdrStaticInfo.putShort(hdrMetadata.getShort());
                hdrStaticInfo.putShort(hdrMetadata.getShort());
                hdrStaticInfo.putShort(hdrMetadata.getShort());

                hdrStaticInfo.rewind();
                format.setByteBuffer(MediaFormat.KEY_HDR_STATIC_INFO, hdrStaticInfo);
            }
            else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                format.removeKey(MediaFormat.KEY_HDR_STATIC_INFO);
            }
        }

        if (pyroRequiredInputSize > 0) {
            int asked = format.containsKey(MediaFormat.KEY_MAX_INPUT_SIZE)
                    ? format.getInteger(MediaFormat.KEY_MAX_INPUT_SIZE) : 0;
            format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, Math.max(asked, pyroRequiredInputSize));
        }

        LimeLog.info("Configuring with format: "+format);

        try {
            videoDecoder.configure(format, renderTarget.getSurface(), null, 0);
        } catch (IllegalArgumentException e) {
            if (pyroRequiredInputSize > 0 && !stopping && renderTarget.getSurface() != null
                    && renderTarget.getSurface().isValid()) {
                throw new IllegalStateException("Decoder refused input buffer size " + pyroRequiredInputSize, e);
            }
            throw e;
        }

        configuredFormat = format;

        submittedCsd = false;
        vpsBuffers.clear();
        spsBuffers.clear();
        ppsBuffers.clear();

        inputFormat = videoDecoder.getInputFormat();
        LimeLog.info("Input format: "+inputFormat);

        videoDecoder.setVideoScalingMode(MediaCodec.VIDEO_SCALING_MODE_SCALE_TO_FIT);

        videoDecoder.start();

    }

    private boolean tryConfigureDecoder(MediaCodecInfo selectedDecoderInfo, MediaFormat format, boolean throwOnCodecError) {
        boolean configured = false;
        try {
            videoDecoder = MediaCodec.createByCodecName(selectedDecoderInfo.getName());
            configureAndStartDecoder(format);
            LimeLog.info("Using codec " + selectedDecoderInfo.getName() + " for hardware decoding " + format.getString(MediaFormat.KEY_MIME));
            configured = true;
        } catch (IllegalArgumentException e) {
            e.printStackTrace();
            if (throwOnCodecError) {
                throw e;
            }
        } catch (IllegalStateException e) {
            e.printStackTrace();
            if (throwOnCodecError) {
                throw e;
            }
        } catch (IOException e) {
            e.printStackTrace();
            if (throwOnCodecError) {
                throw new RuntimeException(e);
            }
        } finally {
            if (!configured && videoDecoder != null) {
                videoDecoder.release();
                videoDecoder = null;
            }
        }
        return configured;
    }

    public int initializeDecoder(boolean throwOnCodecError) {
        String mimeType;
        MediaCodecInfo selectedDecoderInfo;

        if ((videoFormat & MoonBridge.VIDEO_FORMAT_MASK_H264) != 0) {
            mimeType = "video/avc";
            selectedDecoderInfo = avcDecoder;

            if (avcDecoder == null) {
                LimeLog.severe("No available AVC decoder!");
                return -1;
            }

            if (initialWidth > 4096 || initialHeight > 4096) {
                LimeLog.severe("> 4K streaming only supported on HEVC");
                return -1;
            }

            needsSpsBitstreamFixup = MediaCodecHelper.decoderNeedsSpsBitstreamRestrictions(selectedDecoderInfo.getName());
            needsBaselineSpsHack = MediaCodecHelper.decoderNeedsBaselineSpsHack(selectedDecoderInfo.getName());
            constrainedHighProfile = MediaCodecHelper.decoderNeedsConstrainedHighProfile(selectedDecoderInfo.getName());
            isExynos4 = MediaCodecHelper.isExynos4Device();
            if (needsSpsBitstreamFixup) {
                LimeLog.info("Decoder "+selectedDecoderInfo.getName()+" needs SPS bitstream restrictions fixup");
            }
            if (needsBaselineSpsHack) {
                LimeLog.info("Decoder "+selectedDecoderInfo.getName()+" needs baseline SPS hack");
            }
            if (constrainedHighProfile) {
                LimeLog.info("Decoder "+selectedDecoderInfo.getName()+" needs constrained high profile");
            }
            if (isExynos4) {
                LimeLog.info("Decoder "+selectedDecoderInfo.getName()+" is on Exynos 4");
            }

            refFrameInvalidationActive = refFrameInvalidationAvc;
        }
        else if ((videoFormat & MoonBridge.VIDEO_FORMAT_MASK_H265) != 0) {
            mimeType = "video/hevc";
            selectedDecoderInfo = hevcDecoder;

            if (hevcDecoder == null) {
                LimeLog.severe("No available HEVC decoder!");
                return -2;
            }

            refFrameInvalidationActive = refFrameInvalidationHevc;
        }
        else if ((videoFormat & MoonBridge.VIDEO_FORMAT_MASK_AV1) != 0) {
            mimeType = "video/av01";
            selectedDecoderInfo = av1Decoder;

            if (av1Decoder == null) {
                LimeLog.severe("No available AV1 decoder!");
                return -2;
            }

            refFrameInvalidationActive = refFrameInvalidationAv1;
        }
        else {
            LimeLog.severe("Unknown format");
            return -3;
        }

        adaptivePlayback = MediaCodecHelper.decoderSupportsAdaptivePlayback(selectedDecoderInfo, mimeType);
        fusedIdrFrame = MediaCodecHelper.decoderSupportsFusedIdrFrame(selectedDecoderInfo, mimeType);

        for (int tryNumber = 0;; tryNumber++) {
            LimeLog.info("Decoder configuration try: "+tryNumber);

            MediaFormat mediaFormat = createBaseMediaFormat(mimeType);

            boolean newFormat = MediaCodecHelper.setDecoderLowLatencyOptions(mediaFormat, selectedDecoderInfo, tryNumber);

            if (tryConfigureDecoder(selectedDecoderInfo, mediaFormat, !newFormat && throwOnCodecError)) {
                acceptedLowLatencyTry = tryNumber;
                activeDecoderName = selectedDecoderInfo.getName();
                LimeLog.info("Pyrovision: decoder " + selectedDecoderInfo.getName()
                        + " accepted low-latency try " + tryNumber
                        + (tryNumber == 0 ? " (all low-latency options)" : " (fewer options)"));
                break;
            }

            if (!newFormat) {
                return -5;
            }
        }

        final ca.pyrovision.tv.stream.FrameTrace renderedTrace = frameTrace;
        if (renderedTrace != null && !USE_FRAME_RENDER_TIME) {
            if (frameRenderedThread == null) {
                frameRenderedThread = new HandlerThread("Video - FrameTrace");
                frameRenderedThread.start();
            }
            videoDecoder.setOnFrameRenderedListener(new MediaCodec.OnFrameRenderedListener() {
                @Override
                public void onFrameRendered(MediaCodec mediaCodec, long presentationTimeUs, long renderTimeNanos) {
                    renderedTrace.onRendered(presentationTimeUs, renderTimeNanos);
                }
            }, new Handler(frameRenderedThread.getLooper()));
        }

        if (USE_FRAME_RENDER_TIME) {
            videoDecoder.setOnFrameRenderedListener(new MediaCodec.OnFrameRenderedListener() {
                @Override
                public void onFrameRendered(MediaCodec mediaCodec, long presentationTimeUs, long renderTimeNanos) {
                    long delta = (renderTimeNanos / 1000000L) - (presentationTimeUs / 1000);
                    if (delta >= 0 && delta < 1000) {
                        if (USE_FRAME_RENDER_TIME) {
                            activeWindowVideoStats.totalTimeMs += delta;
                        }
                    }
                }
            }, null);
        }

        return 0;
    }

    @Override
    public int setup(int format, int width, int height, int redrawRate) {
        this.initialWidth = width;
        this.initialHeight = height;
        this.videoFormat = format;
        this.refreshRate = redrawRate;

        String tailMode = ca.pyrovision.tv.stream.DecoderTail.readMode(context.getExternalFilesDir(null));
        boolean hevcStream = (format & MoonBridge.VIDEO_FORMAT_MASK_H265) != 0;
        picTail = ca.pyrovision.tv.stream.DecoderTail.forMode(tailMode, hevcStream);
        picPush = ca.pyrovision.tv.stream.DecoderTail.pushFor(tailMode, hevcStream);
        picPushDup = ca.pyrovision.tv.stream.DecoderTail.pushesDuplicate(tailMode);
        picShowDup = ca.pyrovision.tv.stream.DecoderTail.showsDuplicate(tailMode);
        dupOffsetUs = ca.pyrovision.tv.stream.DecoderTail.dupOffsetUs(tailMode, redrawRate);
        decoderFrameRate = ca.pyrovision.tv.stream.DecoderTail.decoderFrameRate(tailMode, redrawRate);
        if ((format & (MoonBridge.VIDEO_FORMAT_MASK_H264 | MoonBridge.VIDEO_FORMAT_MASK_H265)) == 0) {
            picTail = null;
            picPush = null;
            picPushDup = false;
        }
        if (tailMode != null) {
            LimeLog.info("Pyrovision: decoder tail '" + tailMode + "' -> "
                    + (picTail != null ? picTail.length + " bytes appended"
                    : picPush != null ? "push buffer of " + picPush.length + " bytes"
                    : picPushDup ? "push a copy of each picture (+" + dupOffsetUs + " us, decoder "
                    + decoderFrameRate + " fps)" : "none"));
        }

        return initializeDecoder(false);
    }

    private boolean doCodecRecoveryIfRequired(int quiescenceFlag) {
        boolean recovered = pyroDoCodecRecoveryIfRequired(quiescenceFlag);
        Exception report = pyroPendingRecoveryReport;
        if (report != null) {
            pyroPendingRecoveryReport = null;
            crashListener.notifyRecoveries(report);
        }
        return recovered;
    }

    private boolean pyroDoCodecRecoveryIfRequired(int quiescenceFlag) {
        if (codecRecoveryType.get() == CR_RECOVERY_TYPE_NONE) {
            return false;
        }

        synchronized (codecRecoveryMonitor) {
            if (choreographerHandlerThread == null) {
                codecRecoveryThreadQuiescedFlags |= CR_FLAG_CHOREOGRAPHER;
            }

            codecRecoveryThreadQuiescedFlags |= quiescenceFlag;

            if (codecRecoveryThreadQuiescedFlags == CR_FLAG_ALL) {
                nextInputBuffer = null;
                nextInputBufferIndex = -1;
                outputBufferQueue.clear();

                if (codecRecoveryType.get() == CR_RECOVERY_TYPE_FLUSH) {
                    LimeLog.warning("Flushing decoder");
                    try {
                        videoDecoder.flush();
                        codecRecoveryType.set(CR_RECOVERY_TYPE_NONE);
                    } catch (IllegalStateException e) {
                        e.printStackTrace();

                        codecRecoveryType.set(CR_RECOVERY_TYPE_RESTART);
                    }
                }

                if (codecRecoveryType.get() != CR_RECOVERY_TYPE_NONE) {
                    codecRecoveryAttempts++;
                    pyroFramesOutAtRecovery = numFramesOut;
                    pyroLastRecoveryMs = SystemClock.uptimeMillis();
                    LimeLog.info("Codec recovery attempt: "+codecRecoveryAttempts);
                    if (pyroExpectedRestart) {
                        pyroExpectedRestart = false;
                    } else if (ca.pyrovision.tv.stream.DecoderRecovery.reportsCrash(++pyroTotalRecoveries)
                            && !pyroRecoveriesReported) {
                        pyroRecoveriesReported = true;
                        pyroPendingRecoveryReport = new IllegalStateException(
                                "the decoder needed " + pyroTotalRecoveries + " recoveries this stream");
                    }
                }

                if (codecRecoveryType.get() == CR_RECOVERY_TYPE_RESTART) {
                    LimeLog.warning("Trying to restart decoder after CodecException");
                    try {
                        videoDecoder.stop();
                        configureAndStartDecoder(configuredFormat);
                        codecRecoveryType.set(CR_RECOVERY_TYPE_NONE);
                    } catch (IllegalArgumentException e) {
                        e.printStackTrace();

                        stopping = true;
                        codecRecoveryType.set(CR_RECOVERY_TYPE_NONE);
                    } catch (IllegalStateException e) {
                        e.printStackTrace();

                        codecRecoveryType.set(CR_RECOVERY_TYPE_RESET);
                    }
                }

                if (codecRecoveryType.get() == CR_RECOVERY_TYPE_RESET) {
                    LimeLog.warning("Trying to reset decoder after CodecException");
                    try {
                        videoDecoder.reset();
                        configureAndStartDecoder(configuredFormat);
                        codecRecoveryType.set(CR_RECOVERY_TYPE_NONE);
                    } catch (IllegalArgumentException e) {
                        e.printStackTrace();

                        stopping = true;
                        codecRecoveryType.set(CR_RECOVERY_TYPE_NONE);
                    } catch (IllegalStateException e) {
                        e.printStackTrace();
                    }
                }

                if (codecRecoveryType.get() == CR_RECOVERY_TYPE_RESET) {
                    LimeLog.warning("Trying to recreate decoder after CodecException");
                    videoDecoder.release();

                    try {
                        int err = initializeDecoder(true);
                        if (err != 0) {
                            throw new IllegalStateException("Decoder reset failed: " + err);
                        }
                        codecRecoveryType.set(CR_RECOVERY_TYPE_NONE);
                    } catch (IllegalArgumentException e) {
                        e.printStackTrace();

                        stopping = true;
                        codecRecoveryType.set(CR_RECOVERY_TYPE_NONE);
                    } catch (RuntimeException e) {
                        e.printStackTrace();
                        failDecoder("the decoder couldn't be set up again after it failed (" + e + ")", e);
                        return true;
                    }
                }

                codecRecoveryThreadQuiescedFlags = 0;
                codecRecoveryMonitor.notifyAll();
            }
            else {
                while (ca.pyrovision.tv.stream.DecoderRecovery.keepWaiting(
                        codecRecoveryType.get() != CR_RECOVERY_TYPE_NONE,
                        codecRecoveryThreadQuiescedFlags, quiescenceFlag)) {
                    try {
                        LimeLog.info("Waiting to quiesce decoder threads: "+codecRecoveryThreadQuiescedFlags);
                        codecRecoveryMonitor.wait(1000);
                    } catch (InterruptedException e) {
                        e.printStackTrace();

                        Thread.currentThread().interrupt();

                        break;
                    }
                }
            }
        }

        return true;
    }

    private boolean pyroRecoveryAttemptsLeft() {
        if (codecRecoveryAttempts > 0 && ca.pyrovision.tv.stream.DecoderRecovery.refill(
                numFramesOut - pyroFramesOutAtRecovery, SystemClock.uptimeMillis() - pyroLastRecoveryMs)) {
            LimeLog.info("Pyrovision: decoder ran well since its last recovery; recovery attempts start again");
            codecRecoveryAttempts = 0;
        }
        return codecRecoveryAttempts < CR_MAX_TRIES;
    }

    public String decoderFailure() {
        return pyroDecoderFailure;
    }

    private void failDecoder(String reason, Exception cause) {
        boolean teardown;
        synchronized (codecRecoveryMonitor) {
            if (pyroDecoderFailure != null) {
                return;
            }
            teardown = stopping;
            pyroDecoderFailure = reason;
            stopping = true;
            codecRecoveryType.set(CR_RECOVERY_TYPE_NONE);
            codecRecoveryThreadQuiescedFlags = 0;
            codecRecoveryMonitor.notifyAll();
        }
        if (teardown) {
            LimeLog.info("Pyrovision: decoder failure while the stream stops, not reported: " + reason);
            return;
        }
        LimeLog.severe("Pyrovision: the decoder can't go on, ending the stream: " + reason);
        if (!reportedCrash) {
            reportedCrash = true;
            crashListener.notifyCrash(cause != null ? cause : new IllegalStateException(reason));
        }
        MoonBridge.bridgeClConnectionTerminated(ca.pyrovision.tv.stream.DecoderRecovery.CLIENT_ERROR_DECODER);
    }

    private boolean handleDecoderException(IllegalStateException e) {
        if (stopping) {
            return false;
        }

        if (e instanceof CodecException) {
            CodecException codecExc = (CodecException) e;

            if (codecExc.isTransient()) {
                LimeLog.warning(codecExc.getDiagnosticInfo());
                return true;
            }

            LimeLog.severe(codecExc.getDiagnosticInfo());

            if (pyroRecoveryAttemptsLeft()) {
                if (codecExc.isRecoverable()) {
                    if (codecRecoveryType.compareAndSet(CR_RECOVERY_TYPE_NONE, CR_RECOVERY_TYPE_RESTART)) {
                        LimeLog.info("Decoder requires restart for recoverable CodecException");
                        e.printStackTrace();
                    }
                    else if (codecRecoveryType.compareAndSet(CR_RECOVERY_TYPE_FLUSH, CR_RECOVERY_TYPE_RESTART)) {
                        LimeLog.info("Decoder flush promoted to restart for recoverable CodecException");
                        e.printStackTrace();
                    }
                    else if (codecRecoveryType.get() != CR_RECOVERY_TYPE_RESET && codecRecoveryType.get() != CR_RECOVERY_TYPE_RESTART) {
                        throw new IllegalStateException("Unexpected codec recovery type: " + codecRecoveryType.get());
                    }
                }
                else if (!codecExc.isRecoverable()) {
                    if (codecRecoveryType.compareAndSet(CR_RECOVERY_TYPE_NONE, CR_RECOVERY_TYPE_RESET)) {
                        LimeLog.info("Decoder requires reset for non-recoverable CodecException");
                        e.printStackTrace();
                    }
                    else if (codecRecoveryType.compareAndSet(CR_RECOVERY_TYPE_FLUSH, CR_RECOVERY_TYPE_RESET)) {
                        LimeLog.info("Decoder flush promoted to reset for non-recoverable CodecException");
                        e.printStackTrace();
                    }
                    else if (codecRecoveryType.compareAndSet(CR_RECOVERY_TYPE_RESTART, CR_RECOVERY_TYPE_RESET)) {
                        LimeLog.info("Decoder restart promoted to reset for non-recoverable CodecException");
                        e.printStackTrace();
                    }
                    else if (codecRecoveryType.get() != CR_RECOVERY_TYPE_RESET) {
                        throw new IllegalStateException("Unexpected codec recovery type: " + codecRecoveryType.get());
                    }
                }

                return false;
            }
        }
        else {
            if (pyroRecoveryAttemptsLeft()) {
                if (codecRecoveryType.compareAndSet(CR_RECOVERY_TYPE_NONE, CR_RECOVERY_TYPE_RESET)) {
                    LimeLog.info("Decoder requires reset for IllegalStateException");
                    e.printStackTrace();
                }
                else if (codecRecoveryType.compareAndSet(CR_RECOVERY_TYPE_FLUSH, CR_RECOVERY_TYPE_RESET)) {
                    LimeLog.info("Decoder flush promoted to reset for IllegalStateException");
                    e.printStackTrace();
                }
                else if (codecRecoveryType.compareAndSet(CR_RECOVERY_TYPE_RESTART, CR_RECOVERY_TYPE_RESET)) {
                    LimeLog.info("Decoder restart promoted to reset for IllegalStateException");
                    e.printStackTrace();
                }
                else if (codecRecoveryType.get() != CR_RECOVERY_TYPE_RESET) {
                    throw new IllegalStateException("Unexpected codec recovery type: " + codecRecoveryType.get());
                }

                return false;
            }
        }

        if (codecRecoveryType.get() == CR_RECOVERY_TYPE_NONE) {
            if (initialException != null) {
                if (SystemClock.uptimeMillis() - initialExceptionTimestamp >= EXCEPTION_REPORT_DELAY_MS) {
                    failDecoder("the decoder kept failing after " + codecRecoveryAttempts + " recoveries ("
                            + e + ")", initialException);
                }
            }
            else {
                initialException = new RendererException(this, e);
                initialExceptionTimestamp = SystemClock.uptimeMillis();
            }
        }

        return false;
    }

    @Override
    public void doFrame(long frameTimeNanos) {
        if (stopping) {
            return;
        }

        frameTimeNanos -= activity.getWindowManager().getDefaultDisplay().getAppVsyncOffsetNanos();

        long actualFrameTimeDeltaNs = frameTimeNanos - lastRenderedFrameTimeNanos;
        long expectedFrameTimeDeltaNs = 800000000 / refreshRate;
        if (actualFrameTimeDeltaNs >= expectedFrameTimeDeltaNs) {
            Integer nextOutputBuffer = outputBufferQueue.poll();
            if (nextOutputBuffer != null) {
                try {
                    videoDecoder.releaseOutputBuffer(nextOutputBuffer, frameTimeNanos);
                    ca.pyrovision.tv.stream.FrameTrace trace = frameTrace;
                    if (trace != null && nextOutputBuffer < outputPts.length) {
                        countRelease(trace.onRelease(outputPts[nextOutputBuffer], System.nanoTime(), frameTimeNanos, true));
                    }

                    lastRenderedFrameTimeNanos = frameTimeNanos;
                    activeWindowVideoStats.totalFramesRendered++;
                } catch (IllegalStateException ignored) {
                    try {
                        videoDecoder.releaseOutputBuffer(nextOutputBuffer, false);
                    } catch (IllegalStateException e) {
                        e.printStackTrace();
                        handleDecoderException(e);
                    }
                }
            }
        }

        doCodecRecoveryIfRequired(CR_FLAG_CHOREOGRAPHER);

        Choreographer.getInstance().postFrameCallback(this);
    }

    private void startChoreographerThread() {
        if (prefs.framePacing != PreferenceConfiguration.FRAME_PACING_BALANCED) {
            return;
        }

        choreographerHandlerThread = new HandlerThread("Video - Choreographer", Process.THREAD_PRIORITY_DEFAULT + Process.THREAD_PRIORITY_MORE_FAVORABLE);
        choreographerHandlerThread.start();

        choreographerHandler = new Handler(choreographerHandlerThread.getLooper());
        choreographerHandler.post(new Runnable() {
            @Override
            public void run() {
                Choreographer.getInstance().postFrameCallback(MediaCodecDecoderRenderer.this);
            }
        });
    }

    private void startRendererThread()
    {
        rendererThread = new Thread() {
            @Override
            public void run() {
                BufferInfo info = new BufferInfo();
                while (!stopping) {
                    try {
                        int outIndex = videoDecoder.dequeueOutputBuffer(info, 50000);
                        if (outIndex >= 0 && isUnshownOutput(info.presentationTimeUs)) {
                            releaseUnshown(outIndex, info.presentationTimeUs, frameTrace);
                            continue;
                        }
                        if (outIndex >= 0) {
                            long presentationTimeUs = info.presentationTimeUs;
                            int lastIndex = outIndex;
                            final ca.pyrovision.tv.stream.FrameTrace trace = frameTrace;
                            if (trace != null) trace.onOutput(presentationTimeUs, System.nanoTime());

                            numFramesOut++;

                            if (prefs.framePacing != PreferenceConfiguration.FRAME_PACING_BALANCED) {
                                while ((outIndex = videoDecoder.dequeueOutputBuffer(info, 0)) >= 0) {
                                    if (isUnshownOutput(info.presentationTimeUs)) {
                                        releaseUnshown(outIndex, info.presentationTimeUs, trace);
                                        continue;
                                    }
                                    videoDecoder.releaseOutputBuffer(lastIndex, false);
                                    if (trace != null) {
                                        long t = System.nanoTime();
                                        trace.onRelease(presentationTimeUs, t, 0, false);
                                        trace.onOutput(info.presentationTimeUs, t);
                                    }

                                    numFramesOut++;

                                    lastIndex = outIndex;
                                    presentationTimeUs = info.presentationTimeUs;
                                }

                                if (prefs.framePacing == PreferenceConfiguration.FRAME_PACING_MAX_SMOOTHNESS ||
                                        prefs.framePacing == PreferenceConfiguration.FRAME_PACING_CAP_FPS) {
                                    videoDecoder.releaseOutputBuffer(lastIndex, 0);
                                    if (trace != null) countRelease(trace.onRelease(presentationTimeUs, System.nanoTime(), 0, true));
                                }
                                else {
                                    long releaseNs = System.nanoTime();
                                    videoDecoder.releaseOutputBuffer(lastIndex, releaseNs);
                                    if (trace != null) countRelease(trace.onRelease(presentationTimeUs, releaseNs, releaseNs, true));
                                }

                                activeWindowVideoStats.totalFramesRendered++;
                            }
                            else {
                                if (outputBufferQueue.size() == OUTPUT_BUFFER_QUEUE_LIMIT) {
                                    try {
                                        int oldest = outputBufferQueue.take();
                                        videoDecoder.releaseOutputBuffer(oldest, false);
                                        if (trace != null && oldest < outputPts.length) {
                                            trace.onRelease(outputPts[oldest], System.nanoTime(), 0, false);
                                        }
                                    } catch (InterruptedException e) {
                                        return;
                                    }
                                }

                                if (trace != null && lastIndex < outputPts.length) outputPts[lastIndex] = presentationTimeUs;
                                outputBufferQueue.add(lastIndex);
                            }

                            long delta = SystemClock.uptimeMillis() - (presentationTimeUs / 1000);
                            if (delta >= 0 && delta < 1000) {
                                activeWindowVideoStats.decoderTimeMs += delta;
                                if (!USE_FRAME_RENDER_TIME) {
                                    activeWindowVideoStats.totalTimeMs += delta;
                                }
                            }
                        } else {
                            switch (outIndex) {
                                case MediaCodec.INFO_TRY_AGAIN_LATER:
                                    break;
                                case MediaCodec.INFO_OUTPUT_FORMAT_CHANGED:
                                    LimeLog.info("Output format changed");
                                    outputFormat = videoDecoder.getOutputFormat();
                                    LimeLog.info("New output format: " + outputFormat);
                                    break;
                                default:
                                    break;
                            }
                        }
                    } catch (IllegalStateException e) {
                        handleDecoderException(e);
                    } finally {
                        doCodecRecoveryIfRequired(CR_FLAG_RENDER_THREAD);
                    }
                }
            }
        };
        rendererThread.setName("Video - Renderer (MediaCodec)");
        rendererThread.setPriority(Thread.NORM_PRIORITY + 2);
        rendererThread.start();
    }

    private boolean fetchNextInputBuffer() {
        long startTime;
        boolean codecRecovered;

        if (nextInputBuffer != null) {
            return true;
        }

        startTime = SystemClock.uptimeMillis();

        try {
            while (nextInputBufferIndex < 0 && !stopping) {
                nextInputBufferIndex = videoDecoder.dequeueInputBuffer(10000);
            }

            if (nextInputBufferIndex >= 0) {
                nextInputBuffer = videoDecoder.getInputBuffer(nextInputBufferIndex);
                if (nextInputBuffer == null) {
                    nextInputBufferIndex = -1;
                }
            }
        } catch (IllegalStateException e) {
            handleDecoderException(e);
            return false;
        } finally {
            codecRecovered = doCodecRecoveryIfRequired(CR_FLAG_INPUT_THREAD);
        }

        if (codecRecovered) {
            return false;
        }

        int deltaMs = (int)(SystemClock.uptimeMillis() - startTime);

        if (deltaMs >= 20) {
            LimeLog.warning("Dequeue input buffer ran long: " + deltaMs + " ms");
        }

        if (nextInputBuffer == null) {
            if (deltaMs >= 5000 && initialException == null) {
                failDecoder("the decoder took no input for " + deltaMs + " ms",
                        new RendererException(this, new DecoderHungException(deltaMs)));
            }

            return false;
        }

        return true;
    }

    @Override
    public void start() {
        startRendererThread();
        startChoreographerThread();
    }

    public void prepareForStop() {
        stopping = true;

        if (rendererThread != null) {
            rendererThread.interrupt();
        }

        if (android.os.Looper.myLooper() == android.os.Looper.getMainLooper()) {
            codecRecoveryType.set(CR_RECOVERY_TYPE_NONE);
        }
        else {
            synchronized (codecRecoveryMonitor) {
                codecRecoveryType.set(CR_RECOVERY_TYPE_NONE);
                codecRecoveryMonitor.notifyAll();
            }
        }

        if (choreographerHandler != null) {
            choreographerHandler.post(new Runnable() {
                @Override
                public void run() {
                    choreographerHandlerThread.quit();

                    Choreographer.getInstance().removeFrameCallback(MediaCodecDecoderRenderer.this);
                }
            });
        }
    }

    @Override
    public void stop() {
        prepareForStop();

        synchronized (codecRecoveryMonitor) {
            codecRecoveryType.set(CR_RECOVERY_TYPE_NONE);
            codecRecoveryMonitor.notifyAll();
        }

        if (choreographerHandlerThread != null) {
            try {
                choreographerHandlerThread.join();
            } catch (InterruptedException e) {
                e.printStackTrace();

                Thread.currentThread().interrupt();
            }
        }

        try {
            rendererThread.join();
        } catch (InterruptedException e) {
            e.printStackTrace();

            Thread.currentThread().interrupt();
        }
    }

    @Override
    public void cleanup() {
        if (videoDecoder != null) {
            videoDecoder.release();
        }
        if (frameRenderedThread != null) {
            frameRenderedThread.quitSafely();
            frameRenderedThread = null;
        }
    }

    @Override
    public void setHdrMode(boolean enabled, byte[] hdrMetadata) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            if (currentHdrMetadata != null && (!enabled || hdrMetadata == null)) {
                currentHdrMetadata = null;
            }
            else if (enabled && hdrMetadata != null && !Arrays.equals(currentHdrMetadata, hdrMetadata)) {
                currentHdrMetadata = hdrMetadata;
            }
            else {
                return;
            }

            codecRecoveryAttempts = 0;
            pyroExpectedRestart = true;

            if (!codecRecoveryType.compareAndSet(CR_RECOVERY_TYPE_NONE, CR_RECOVERY_TYPE_RESTART)) {
                codecRecoveryType.compareAndSet(CR_RECOVERY_TYPE_FLUSH, CR_RECOVERY_TYPE_RESTART);
            }
        }
    }

    private boolean queueNextInputBuffer(long timestampUs, int codecFlags) {
        return queueNextInputBuffer(timestampUs, codecFlags, -1);
    }

    /** countedFrame: the frame to count as pv.submit, or -1. */
    private boolean queueNextInputBuffer(long timestampUs, int codecFlags, int countedFrame) {
        boolean codecRecovered;

        try {
            videoDecoder.queueInputBuffer(nextInputBufferIndex,
                    0, nextInputBuffer.position(),
                    timestampUs, codecFlags);
            // Here, not after the return: the wait for the next buffer can outlast the decode
            if (countedFrame >= 0) Trace.setCounter("pv.submit", countedFrame);

            nextInputBufferIndex = -1;
            nextInputBuffer = null;
        } catch (IllegalStateException e) {
            if (handleDecoderException(e)) {
                nextInputBuffer.clear();
            }
            else {
                nextInputBufferIndex = -1;
                nextInputBuffer = null;
            }
            return false;
        } finally {
            codecRecovered = doCodecRecoveryIfRequired(CR_FLAG_INPUT_THREAD);
        }

        if (codecRecovered) {
            return false;
        }

        return fetchNextInputBuffer();
    }

    private void doProfileSpecificSpsPatching(SeqParameterSet sps) {
        if (sps.profileIdc == 100 && constrainedHighProfile) {
            LimeLog.info("Setting constraint set flags for constrained high profile");
            sps.constraintSet4Flag = true;
            sps.constraintSet5Flag = true;
        }
        else if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            sps.constraintSet4Flag = false;
            sps.constraintSet5Flag = false;
        }
    }

    @SuppressWarnings("deprecation")
    @Override
    public int submitDecodeUnit(byte[] decodeUnitData, int decodeUnitLength, int decodeUnitType,
                                int frameNumber, int frameType, char frameHostProcessingLatency,
                                long receiveTimeUs, long enqueueTimeUs, long lastPacketReceiveTimeUs,
                                int rtpTimestamp) {
        if (stopping) {
            return MoonBridge.DR_OK;
        }
        final ca.pyrovision.tv.stream.FrameTrace trace = frameTrace;
        final long traceSubmitNs = trace != null ? System.nanoTime() : 0;

        if (lastFrameNumber == 0) {
            activeWindowVideoStats.measurementStartTimestamp = SystemClock.uptimeMillis();
        } else if (frameNumber != lastFrameNumber && frameNumber != lastFrameNumber + 1) {
            activeWindowVideoStats.framesLost += frameNumber - lastFrameNumber - 1;
            activeWindowVideoStats.totalFrames += frameNumber - lastFrameNumber - 1;
            activeWindowVideoStats.frameLossEvents++;
        }

        if (lastFrameNumber != frameNumber && frameType == MoonBridge.FRAME_TYPE_IDR) {
            idrFrames++;
            vpsBuffers.clear();
            spsBuffers.clear();
            ppsBuffers.clear();
        }

        lastFrameNumber = frameNumber;

        if (SystemClock.uptimeMillis() >= activeWindowVideoStats.measurementStartTimestamp + 1000) {
            {
                VideoStats lastTwo = new VideoStats();
                lastTwo.add(lastWindowVideoStats);
                lastTwo.add(activeWindowVideoStats);
                VideoStatsFps fps = lastTwo.getFps();
                long rttInfo = MoonBridge.getEstimatedRttInfo();
                float hostMs = lastTwo.framesWithHostProcessingLatency > 0
                        ? (float)lastTwo.totalHostProcessingLatency / 10 / lastTwo.framesWithHostProcessingLatency
                        : Float.NaN;
                float decodeMs = lastTwo.totalFramesReceived > 0
                        ? (float)lastTwo.decoderTimeMs / lastTwo.totalFramesReceived : Float.NaN;
                float loss = ca.pyrovision.tv.stream.DecoderNudge.lossPercent(
                        lastTwo.framesLost, lastTwo.totalFrames, lastTwo.nudgesReceived);
                double[] packet = packetLossWindow(activeWindowVideoStats.totalFramesReceived
                        + activeWindowVideoStats.nudgesReceived);
                ca.pyrovision.tv.stream.PerfStats ps = new ca.pyrovision.tv.stream.PerfStats(
                        (int)(rttInfo >> 32), (int)rttInfo, decodeMs, hostMs, loss,
                        fps.receivedFps, fps.renderedFps, initialWidth, initialHeight,
                        activeDecoderName, idrFrames, Float.NaN, (float)packet[0], (float)packet[1], Float.NaN,
                        ca.pyrovision.tv.stream.FrameSend.averageMs(lastTwo.frameSendUs, lastTwo.frameSendFrames));
                VideoStats one = activeWindowVideoStats;
                ps.second = ca.pyrovision.tv.stream.PerfStats.Second.of(one.totalHostProcessingLatency,
                        one.framesWithHostProcessingLatency, one.decoderTimeMs, one.totalFramesReceived,
                        one.framesLost, one.totalFrames, one.nudgesReceived, one.totalFramesRendered,
                        (SystemClock.uptimeMillis() - one.measurementStartTimestamp) / 1000f,
                        one.frameSendUs, one.frameSendFrames);
                perfListener.onPerfStats(ps);
                if (trace != null && SystemClock.uptimeMillis() >= nextClockPairMs) {
                    nextClockPairMs = SystemClock.uptimeMillis() + 10000;
                    addClockPair(trace);
                }

            }
            if (prefs.enablePerfOverlay) {
                VideoStats lastTwo = new VideoStats();
                lastTwo.add(lastWindowVideoStats);
                lastTwo.add(activeWindowVideoStats);
                VideoStatsFps fps = lastTwo.getFps();
                String decoder;

                if ((videoFormat & MoonBridge.VIDEO_FORMAT_MASK_H264) != 0) {
                    decoder = avcDecoder.getName();
                } else if ((videoFormat & MoonBridge.VIDEO_FORMAT_MASK_H265) != 0) {
                    decoder = hevcDecoder.getName();
                } else if ((videoFormat & MoonBridge.VIDEO_FORMAT_MASK_AV1) != 0) {
                    decoder = av1Decoder.getName();
                } else {
                    decoder = "(unknown)";
                }

                float decodeTimeMs = (float)lastTwo.decoderTimeMs / lastTwo.totalFramesReceived;
                long rttInfo = MoonBridge.getEstimatedRttInfo();
                StringBuilder sb = new StringBuilder();
                sb.append(context.getString(R.string.perf_overlay_streamdetails, initialWidth, initialHeight, fps.totalFps)).append('\n');
                sb.append(context.getString(R.string.perf_overlay_decoder, decoder)).append('\n');
                sb.append(context.getString(R.string.perf_overlay_incomingfps, fps.receivedFps)).append('\n');
                sb.append(context.getString(R.string.perf_overlay_renderingfps, fps.renderedFps)).append('\n');
                sb.append(context.getString(R.string.perf_overlay_netdrops,
                        ca.pyrovision.tv.stream.DecoderNudge.lossPercent(
                                lastTwo.framesLost, lastTwo.totalFrames, lastTwo.nudgesReceived))).append('\n');
                sb.append(context.getString(R.string.perf_overlay_netlatency,
                        (int)(rttInfo >> 32), (int)rttInfo)).append('\n');
                if (lastTwo.framesWithHostProcessingLatency > 0) {
                    sb.append(context.getString(R.string.perf_overlay_hostprocessinglatency,
                            (float)lastTwo.minHostProcessingLatency / 10,
                            (float)lastTwo.maxHostProcessingLatency / 10,
                            (float)lastTwo.totalHostProcessingLatency / 10 / lastTwo.framesWithHostProcessingLatency)).append('\n');
                }
                sb.append(context.getString(R.string.perf_overlay_dectime, decodeTimeMs)).append('\n');
                sb.append(context.getString(R.string.pyro_badge_frame_send, ca.pyrovision.tv.stream.FrameSend.number(
                        ca.pyrovision.tv.stream.FrameSend.averageMs(lastTwo.frameSendUs, lastTwo.frameSendFrames))));
                perfListener.onPerfUpdate(sb.toString());
            }

            globalVideoStats.add(activeWindowVideoStats);
            lastWindowVideoStats.copy(activeWindowVideoStats);
            activeWindowVideoStats.clear();
            activeWindowVideoStats.measurementStartTimestamp = SystemClock.uptimeMillis();
        }

        boolean csdSubmittedForThisFrame = false;

        if (frameType == MoonBridge.FRAME_TYPE_IDR) {
            if (decodeUnitType == MoonBridge.BUFFER_TYPE_SPS && (videoFormat & MoonBridge.VIDEO_FORMAT_MASK_H264) != 0) {
                numSpsIn++;

                ByteBuffer spsBuf = ByteBuffer.wrap(decodeUnitData);
                int startSeqLen = decodeUnitData[2] == 0x01 ? 3 : 4;

                spsBuf.position(startSeqLen + 1);

                SeqParameterSet sps = H264Utils.readSPS(spsBuf);

                if (!refFrameInvalidationActive && Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
                    if (initialWidth <= 720 && initialHeight <= 480 && refreshRate <= 60) {
                        LimeLog.info("Patching level_idc to 31");
                        sps.levelIdc = 31;
                    }
                    else if (initialWidth <= 1280 && initialHeight <= 720 && refreshRate <= 60) {
                        LimeLog.info("Patching level_idc to 32");
                        sps.levelIdc = 32;
                    }
                    else if (initialWidth <= 1920 && initialHeight <= 1080 && refreshRate <= 60) {
                        LimeLog.info("Patching level_idc to 42");
                        sps.levelIdc = 42;
                    }
                    else {
                    }
                }

                if (!refFrameInvalidationActive) {
                    LimeLog.info("Patching num_ref_frames in SPS");
                    sps.numRefFrames = 1;
                }

                if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O &&
                        sps.vuiParams != null &&
                        hevcDecoder == null &&
                        av1Decoder == null) {
                    sps.vuiParams.videoSignalTypePresentFlag = false;
                    sps.vuiParams.colourDescriptionPresentFlag = false;
                    sps.vuiParams.chromaLocInfoPresentFlag = false;
                }

                if (needsSpsBitstreamFixup || isExynos4 || Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    if (sps.vuiParams == null) {
                        LimeLog.info("Adding VUI parameters");
                        sps.vuiParams = new VUIParameters();
                    }

                    if (sps.vuiParams.bitstreamRestriction == null) {
                        LimeLog.info("Adding bitstream restrictions");
                        sps.vuiParams.bitstreamRestriction = new VUIParameters.BitstreamRestriction();
                        sps.vuiParams.bitstreamRestriction.motionVectorsOverPicBoundariesFlag = true;
                        sps.vuiParams.bitstreamRestriction.maxBytesPerPicDenom = 2;
                        sps.vuiParams.bitstreamRestriction.maxBitsPerMbDenom = 1;
                        sps.vuiParams.bitstreamRestriction.log2MaxMvLengthHorizontal = 16;
                        sps.vuiParams.bitstreamRestriction.log2MaxMvLengthVertical = 16;
                        sps.vuiParams.bitstreamRestriction.numReorderFrames = 0;
                    }
                    else {
                        LimeLog.info("Patching bitstream restrictions");
                    }

                    sps.vuiParams.bitstreamRestriction.maxDecFrameBuffering = sps.numRefFrames;

                    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
                        sps.vuiParams.bitstreamRestriction.maxBytesPerPicDenom = 2;
                        sps.vuiParams.bitstreamRestriction.maxBitsPerMbDenom = 1;
                    }
                }
                else if (sps.vuiParams != null) {
                    sps.vuiParams.bitstreamRestriction = null;
                }

                if (needsBaselineSpsHack) {
                    LimeLog.info("Hacking SPS to baseline");
                    sps.profileIdc = 66;
                    savedSps = sps;
                }

                doProfileSpecificSpsPatching(sps);

                ByteBuffer escapedNalu = H264Utils.writeSPS(sps, decodeUnitLength);

                byte[] naluBuffer = new byte[startSeqLen + 1 + escapedNalu.limit()];
                System.arraycopy(decodeUnitData, 0, naluBuffer, 0, startSeqLen + 1);
                escapedNalu.get(naluBuffer, startSeqLen + 1, escapedNalu.limit());

                spsBuffers.add(naluBuffer);
                return MoonBridge.DR_OK;
            }
            else if (decodeUnitType == MoonBridge.BUFFER_TYPE_VPS) {
                numVpsIn++;

                byte[] naluBuffer = new byte[decodeUnitLength];
                System.arraycopy(decodeUnitData, 0, naluBuffer, 0, decodeUnitLength);
                vpsBuffers.add(naluBuffer);
                return MoonBridge.DR_OK;
            }
            else if (decodeUnitType == MoonBridge.BUFFER_TYPE_SPS) {
                numSpsIn++;
                if (numSpsIn == 1 && (picTail != null || picPush != null)) {
                    StringBuilder hex = new StringBuilder();
                    for (byte[] b : vpsBuffers) for (byte x : b) hex.append(String.format("%02x", x));
                    for (int i = 0; i < decodeUnitLength; i++) hex.append(String.format("%02x", decodeUnitData[i]));
                    LimeLog.info("Pyrovision: HEVC VPS+SPS " + hex);
                }

                byte[] naluBuffer = new byte[decodeUnitLength];
                System.arraycopy(decodeUnitData, 0, naluBuffer, 0, decodeUnitLength);
                spsBuffers.add(naluBuffer);
                return MoonBridge.DR_OK;
            }
            else if (decodeUnitType == MoonBridge.BUFFER_TYPE_PPS) {
                numPpsIn++;

                byte[] naluBuffer = new byte[decodeUnitLength];
                System.arraycopy(decodeUnitData, 0, naluBuffer, 0, decodeUnitLength);
                ppsBuffers.add(naluBuffer);
                return MoonBridge.DR_OK;
            }
            else if ((videoFormat & (MoonBridge.VIDEO_FORMAT_MASK_H264 | MoonBridge.VIDEO_FORMAT_MASK_H265)) != 0) {
                if (!submittedCsd || !fusedIdrFrame) {
                    if (!fetchNextInputBuffer()) {
                        return MoonBridge.DR_NEED_IDR;
                    }

                    for (byte[] vpsBuffer : vpsBuffers) {
                        nextInputBuffer.put(vpsBuffer);
                    }
                    for (byte[] spsBuffer : spsBuffers) {
                        nextInputBuffer.put(spsBuffer);
                    }
                    for (byte[] ppsBuffer : ppsBuffers) {
                        nextInputBuffer.put(ppsBuffer);
                    }

                    if (!queueNextInputBuffer(0, MediaCodec.BUFFER_FLAG_CODEC_CONFIG)) {
                        return MoonBridge.DR_NEED_IDR;
                    }

                    csdSubmittedForThisFrame = true;

                    submittedCsd = true;

                    if (needsBaselineSpsHack) {
                        needsBaselineSpsHack = false;

                        if (!replaySps()) {
                            return MoonBridge.DR_NEED_IDR;
                        }

                        LimeLog.info("SPS replay complete");
                    }
                }
            }
        }

        final boolean nudge = frameType == MoonBridge.FRAME_TYPE_NUDGE;
        if (nudge) {
            activeWindowVideoStats.nudgesReceived++;
        } else if (frameHostProcessingLatency != 0) {
            if (activeWindowVideoStats.minHostProcessingLatency != 0) {
                activeWindowVideoStats.minHostProcessingLatency = (char) Math.min(activeWindowVideoStats.minHostProcessingLatency, frameHostProcessingLatency);
            } else {
                activeWindowVideoStats.minHostProcessingLatency = frameHostProcessingLatency;
            }
            activeWindowVideoStats.framesWithHostProcessingLatency += 1;
        }
        if (!nudge) {
            activeWindowVideoStats.maxHostProcessingLatency = (char) Math.max(activeWindowVideoStats.maxHostProcessingLatency, frameHostProcessingLatency);
            activeWindowVideoStats.totalHostProcessingLatency += frameHostProcessingLatency;

            activeWindowVideoStats.totalFramesReceived++;
            activeWindowVideoStats.totalFrames++;

            long sendUs = ca.pyrovision.tv.stream.FrameSend.frameUs(receiveTimeUs, lastPacketReceiveTimeUs);
            if (sendUs >= 0) {
                activeWindowVideoStats.frameSendUs += sendUs;
                activeWindowVideoStats.frameSendFrames++;
            }
        }

        if (!FRAME_RENDER_TIME_ONLY && !nudge) {
            activeWindowVideoStats.totalTimeMs += (enqueueTimeUs - receiveTimeUs) / 1000;
        }

        if (!fetchNextInputBuffer()) {
            return MoonBridge.DR_NEED_IDR;
        }

        int codecFlags = 0;

        if (frameType == MoonBridge.FRAME_TYPE_IDR) {
            codecFlags |= MediaCodec.BUFFER_FLAG_SYNC_FRAME;

            if (fusedIdrFrame && !csdSubmittedForThisFrame) {
                for (byte[] vpsBuffer : vpsBuffers) {
                    nextInputBuffer.put(vpsBuffer);
                }
                for (byte[] spsBuffer : spsBuffers) {
                    nextInputBuffer.put(spsBuffer);
                }
                for (byte[] ppsBuffer : ppsBuffers) {
                    nextInputBuffer.put(ppsBuffer);
                }
            }
        }

        if (baseTimestampUs == 0) {
            baseTimestampUs = (SystemClock.uptimeMillis() * 1000) - enqueueTimeUs;
        }

        long timestampUs = baseTimestampUs + enqueueTimeUs;
        if (timestampUs <= lastTimestampUs) {
            timestampUs = lastTimestampUs + 1;
        }
        lastTimestampUs = timestampUs;

        if (decodeUnitLength > nextInputBuffer.limit() - nextInputBuffer.position()) {
            long needed = (long) nextInputBuffer.position() + decodeUnitLength;
            int grown = pyroRecoveryAttemptsLeft() ? ca.pyrovision.tv.stream.DecoderRecovery.grownInputSize(
                    needed, nextInputBuffer.limit(), pyroRequiredInputSize) : 0;
            if (grown > 0) {
                LimeLog.warning("Pyrovision: growing the decoder's input buffer from " + nextInputBuffer.limit()
                        + " to " + grown + " bytes (the frame needs " + needed + ")");
                pyroRequiredInputSize = grown;
                pyroExpectedRestart = true;
                if (!codecRecoveryType.compareAndSet(CR_RECOVERY_TYPE_NONE, CR_RECOVERY_TYPE_RESTART)) {
                    codecRecoveryType.compareAndSet(CR_RECOVERY_TYPE_FLUSH, CR_RECOVERY_TYPE_RESTART);
                }
                doCodecRecoveryIfRequired(CR_FLAG_INPUT_THREAD);
                return MoonBridge.DR_NEED_IDR;
            }
            failDecoder("the decoder takes no frame this large (" + needed + " bytes, input buffer "
                    + nextInputBuffer.limit() + ", asked for " + pyroRequiredInputSize + ")",
                    new InputTooLargeException("Decode unit length " + decodeUnitLength
                            + " too large for input buffer " + nextInputBuffer.limit()));
            return MoonBridge.DR_NEED_IDR;
        }

        if (nudge) {
            nudgePts.add(timestampUs);
            if (nudgesIn++ == 0) {
                LimeLog.info("Pyrovision: decoder nudges arriving (first after frame " + (frameNumber - 1) + ")");
            }
        } else {
            numFramesIn++;
        }

        nextInputBuffer.put(decodeUnitData, 0, decodeUnitLength);
        if (decodeUnitType == MoonBridge.BUFFER_TYPE_PICDATA) {
            if (!loggedPicNals && frameType != MoonBridge.FRAME_TYPE_IDR) {
                loggedPicNals = true;
                LimeLog.info("Pyrovision: picture NAL types " + ca.pyrovision.tv.stream.DecoderTail.nalTypes(
                        decodeUnitData, decodeUnitLength, (videoFormat & MoonBridge.VIDEO_FORMAT_MASK_H265) != 0));
            }
            if (picTail != null && nextInputBuffer.remaining() >= picTail.length) {
                nextInputBuffer.put(picTail);
            }
        }

        final boolean traced = trace != null && decodeUnitType == MoonBridge.BUFFER_TYPE_PICDATA;
        if (traced) {
            // First: the output can be released while this thread waits for the next buffer
            trace.onSubmit(frameNumber, rtpTimestamp, frameHostProcessingLatency, receiveTimeUs, enqueueTimeUs,
                    traceSubmitNs, 0, timestampUs);
            if (nudge) {
                trace.onNudge(timestampUs);
            }
        }
        if (!queueNextInputBuffer(timestampUs, codecFlags, traced && !nudge ? frameNumber : -1)) {
            return MoonBridge.DR_NEED_IDR;
        }
        if ((picPush != null || picPushDup) && decodeUnitType == MoonBridge.BUFFER_TYPE_PICDATA) {
            if (!fetchNextInputBuffer()) {
                return MoonBridge.DR_NEED_IDR;
            }
            if (picPushDup) {
                nextInputBuffer.put(decodeUnitData, 0, decodeUnitLength);
            } else {
                nextInputBuffer.put(picPush);
            }
            lastTimestampUs = timestampUs + (picPushDup ? dupOffsetUs : 1);
            if (picPushDup) {
                dupPts.add(lastTimestampUs);
            }
            if (!queueNextInputBuffer(lastTimestampUs, 0)) {
                return MoonBridge.DR_NEED_IDR;
            }
        }
        if (traced) {
            trace.onQueued(timestampUs, System.nanoTime());
        }

        return MoonBridge.DR_OK;
    }

    private boolean replaySps() {
        if (!fetchNextInputBuffer()) {
            return false;
        }

        nextInputBuffer.put(new byte[]{0x00, 0x00, 0x00, 0x01, 0x67});

        savedSps.profileIdc = 100;

        doProfileSpecificSpsPatching(savedSps);

        ByteBuffer escapedNalu = H264Utils.writeSPS(savedSps, 128);
        nextInputBuffer.put(escapedNalu);

        savedSps = null;

        return queueNextInputBuffer(0, MediaCodec.BUFFER_FLAG_CODEC_CONFIG);
    }

    @Override
    public int getCapabilities() {
        int capabilities = 0;

        capabilities |= MoonBridge.CAPABILITY_SLICES_PER_FRAME(optimalSlicesPerFrame);

        if (refFrameInvalidationAvc) {
            capabilities |= MoonBridge.CAPABILITY_REFERENCE_FRAME_INVALIDATION_AVC;
        }
        if (refFrameInvalidationHevc) {
            capabilities |= MoonBridge.CAPABILITY_REFERENCE_FRAME_INVALIDATION_HEVC;
        }
        if (refFrameInvalidationAv1) {
            capabilities |= MoonBridge.CAPABILITY_REFERENCE_FRAME_INVALIDATION_AV1;
        }

        if (directSubmit) {
            capabilities |= MoonBridge.CAPABILITY_DIRECT_SUBMIT;
        }

        return capabilities;
    }

    public int getAverageEndToEndLatency() {
        if (globalVideoStats.totalFramesReceived == 0) {
            return 0;
        }
        return (int)(globalVideoStats.totalTimeMs / globalVideoStats.totalFramesReceived);
    }

    public int getAverageDecoderLatency() {
        if (globalVideoStats.totalFramesReceived == 0) {
            return 0;
        }
        return (int)(globalVideoStats.decoderTimeMs / globalVideoStats.totalFramesReceived);
    }

    public static class InputTooLargeException extends IllegalArgumentException {
        InputTooLargeException(String message) {
            super(message);
        }
    }

    static class DecoderHungException extends RuntimeException {
        private int hangTimeMs;

        DecoderHungException(int hangTimeMs) {
            this.hangTimeMs = hangTimeMs;
        }

        public String toString() {
            String str = "";

            str += "Hang time: "+hangTimeMs+" ms"+ RendererException.DELIMITER;
            str += super.toString();

            return str;
        }
    }

    static class RendererException extends RuntimeException {
        private static final long serialVersionUID = 8985937536997012406L;
        protected static final String DELIMITER = BuildConfig.DEBUG ? "\n" : " | ";

        private String text;

        RendererException(MediaCodecDecoderRenderer renderer, Exception e) {
            this.text = generateText(renderer, e);
        }

        public String toString() {
            return text;
        }

        private String generateText(MediaCodecDecoderRenderer renderer, Exception originalException) {
            String str;

            if (renderer.numVpsIn == 0 && renderer.numSpsIn == 0 && renderer.numPpsIn == 0) {
                str = "PreSPSError";
            }
            else if (renderer.numSpsIn > 0 && renderer.numPpsIn == 0) {
                str = "PrePPSError";
            }
            else if (renderer.numPpsIn > 0 && renderer.numFramesIn == 0) {
                str = "PreIFrameError";
            }
            else if (renderer.numFramesIn > 0 && renderer.outputFormat == null) {
                str = "PreOutputConfigError";
            }
            else if (renderer.outputFormat != null && renderer.numFramesOut == 0) {
                str = "PreOutputError";
            }
            else if (renderer.numFramesOut <= renderer.refreshRate * 30) {
                str = "EarlyOutputError";
            }
            else {
                str = "ErrorWhileStreaming";
            }

            str += "Format: "+String.format("%x", renderer.videoFormat)+DELIMITER;
            str += "AVC Decoder: "+((renderer.avcDecoder != null) ? renderer.avcDecoder.getName():"(none)")+DELIMITER;
            str += "HEVC Decoder: "+((renderer.hevcDecoder != null) ? renderer.hevcDecoder.getName():"(none)")+DELIMITER;
            str += "AV1 Decoder: "+((renderer.av1Decoder != null) ? renderer.av1Decoder.getName():"(none)")+DELIMITER;
            if (renderer.avcDecoder != null) {
                Range<Integer> avcWidthRange = renderer.avcDecoder.getCapabilitiesForType("video/avc").getVideoCapabilities().getSupportedWidths();
                str += "AVC supported width range: "+avcWidthRange+DELIMITER;
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    try {
                        Range<Double> avcFpsRange = renderer.avcDecoder.getCapabilitiesForType("video/avc").getVideoCapabilities().getAchievableFrameRatesFor(renderer.initialWidth, renderer.initialHeight);
                        str += "AVC achievable FPS range: "+avcFpsRange+DELIMITER;
                    } catch (IllegalArgumentException e) {
                        str += "AVC achievable FPS range: UNSUPPORTED!"+DELIMITER;
                    }
                }
            }
            if (renderer.hevcDecoder != null) {
                Range<Integer> hevcWidthRange = renderer.hevcDecoder.getCapabilitiesForType("video/hevc").getVideoCapabilities().getSupportedWidths();
                str += "HEVC supported width range: "+hevcWidthRange+DELIMITER;
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    try {
                        Range<Double> hevcFpsRange = renderer.hevcDecoder.getCapabilitiesForType("video/hevc").getVideoCapabilities().getAchievableFrameRatesFor(renderer.initialWidth, renderer.initialHeight);
                        str += "HEVC achievable FPS range: " + hevcFpsRange + DELIMITER;
                    } catch (IllegalArgumentException e) {
                        str += "HEVC achievable FPS range: UNSUPPORTED!"+DELIMITER;
                    }
                }
            }
            if (renderer.av1Decoder != null) {
                Range<Integer> av1WidthRange = renderer.av1Decoder.getCapabilitiesForType("video/av01").getVideoCapabilities().getSupportedWidths();
                str += "AV1 supported width range: "+av1WidthRange+DELIMITER;
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    try {
                        Range<Double> av1FpsRange = renderer.av1Decoder.getCapabilitiesForType("video/av01").getVideoCapabilities().getAchievableFrameRatesFor(renderer.initialWidth, renderer.initialHeight);
                        str += "AV1 achievable FPS range: " + av1FpsRange + DELIMITER;
                    } catch (IllegalArgumentException e) {
                        str += "AV1 achievable FPS range: UNSUPPORTED!"+DELIMITER;
                    }
                }
            }
            str += "Configured format: "+renderer.configuredFormat+DELIMITER;
            str += "Input format: "+renderer.inputFormat+DELIMITER;
            str += "Output format: "+renderer.outputFormat+DELIMITER;
            str += "Adaptive playback: "+renderer.adaptivePlayback+DELIMITER;
            str += "GL Renderer: "+renderer.glRenderer+DELIMITER;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                str += "SOC: "+Build.SOC_MANUFACTURER+" - "+Build.SOC_MODEL+DELIMITER;
                str += "Performance class: "+Build.VERSION.MEDIA_PERFORMANCE_CLASS+DELIMITER;
            }
            str += "Consecutive crashes: "+renderer.consecutiveCrashCount+DELIMITER;
            str += "RFI active: "+renderer.refFrameInvalidationActive+DELIMITER;
            str += "Using modern SPS patching: "+(Build.VERSION.SDK_INT >= Build.VERSION_CODES.O)+DELIMITER;
            str += "Fused IDR frames: "+renderer.fusedIdrFrame+DELIMITER;
            str += "Video dimensions: "+renderer.initialWidth+"x"+renderer.initialHeight+DELIMITER;
            str += "FPS target: "+renderer.refreshRate+DELIMITER;
            str += "Bitrate: "+renderer.prefs.bitrate+" Kbps"+DELIMITER;
            str += "CSD stats: "+renderer.numVpsIn+", "+renderer.numSpsIn+", "+renderer.numPpsIn+DELIMITER;
            str += "Frames in-out: "+renderer.numFramesIn+", "+renderer.numFramesOut+DELIMITER;
            str += "Total frames received: "+renderer.globalVideoStats.totalFramesReceived+DELIMITER;
            str += "Total frames rendered: "+renderer.globalVideoStats.totalFramesRendered+DELIMITER;
            str += "Frame losses: "+renderer.globalVideoStats.framesLost+" in "+renderer.globalVideoStats.frameLossEvents+" loss events"+DELIMITER;
            str += "Average end-to-end client latency: "+renderer.getAverageEndToEndLatency()+"ms"+DELIMITER;
            str += "Average hardware decoder latency: "+renderer.getAverageDecoderLatency()+"ms"+DELIMITER;
            str += "Frame pacing mode: "+renderer.prefs.framePacing+DELIMITER;

            if (originalException instanceof CodecException) {
                CodecException ce = (CodecException) originalException;

                str += "Diagnostic Info: " + ce.getDiagnosticInfo() + DELIMITER;
                str += "Recoverable: " + ce.isRecoverable() + DELIMITER;
                str += "Transient: " + ce.isTransient() + DELIMITER;

                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    str += "Codec Error Code: " + ce.getErrorCode() + DELIMITER;
                }
            }

            str += originalException.toString();

            return str;
        }
    }
}

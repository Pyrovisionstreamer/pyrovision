package ca.pyrovision.tv.stream;

public final class PerfStats {
    public final int rttMs;
    public final int rttVarianceMs;
    public final float decodeMs;
    public final float hostFrameMs;
    public final float lossPercent;
    public final float receivedFps;
    public final float renderedFps;
    public final int width;
    public final int height;
    public final String decoder;
    public final int idrCount;
    public final float damagedPercent;
    public final float packetLossPercent;
    public final float fecRecoveredPercent;
    public final float gpuDecodeMs;
    public final float frameSendMs;

    public Second second;

    public static final class Second {
        public final float hostMs, decodeMs, lossPercent, receivedFps, renderedFps;
        public final float frameSendMs;

        public Second(float hostMs, float decodeMs, float lossPercent, float receivedFps, float renderedFps) {
            this(hostMs, decodeMs, lossPercent, receivedFps, renderedFps, Float.NaN);
        }

        public Second(float hostMs, float decodeMs, float lossPercent, float receivedFps, float renderedFps,
                      float frameSendMs) {
            this.hostMs = hostMs;
            this.decodeMs = decodeMs;
            this.lossPercent = lossPercent;
            this.receivedFps = receivedFps;
            this.renderedFps = renderedFps;
            this.frameSendMs = frameSendMs;
        }

        public static Second of(long hostSum10, int hostFrames, long decoderTimeMs, int framesReceived,
                                int framesLost, int totalFrames, int nudges, int framesRendered, float seconds) {
            return of(hostSum10, hostFrames, decoderTimeMs, framesReceived, framesLost, totalFrames, nudges,
                    framesRendered, seconds, 0, 0);
        }

        public static Second of(long hostSum10, int hostFrames, long decoderTimeMs, int framesReceived,
                                int framesLost, int totalFrames, int nudges, int framesRendered, float seconds,
                                long frameSendUs, int frameSendFrames) {
            return new Second(hostFrames > 0 ? hostSum10 / 10f / hostFrames : Float.NaN,
                    framesReceived > 0 ? (float) decoderTimeMs / framesReceived : Float.NaN,
                    DecoderNudge.lossPercent(framesLost, totalFrames, nudges),
                    seconds > 0 ? framesReceived / seconds : Float.NaN,
                    seconds > 0 ? framesRendered / seconds : Float.NaN,
                    FrameSend.averageMs(frameSendUs, frameSendFrames));
        }
    }

    public PerfStats(int rttMs, int rttVarianceMs, float decodeMs, float hostFrameMs, float lossPercent,
                     float receivedFps, float renderedFps, int width, int height, String decoder) {
        this(rttMs, rttVarianceMs, decodeMs, hostFrameMs, lossPercent, receivedFps, renderedFps,
                width, height, decoder, -1);
    }

    public PerfStats(int rttMs, int rttVarianceMs, float decodeMs, float hostFrameMs, float lossPercent,
                     float receivedFps, float renderedFps, int width, int height, String decoder, int idrCount) {
        this(rttMs, rttVarianceMs, decodeMs, hostFrameMs, lossPercent, receivedFps, renderedFps,
                width, height, decoder, idrCount, Float.NaN);
    }

    public PerfStats(int rttMs, int rttVarianceMs, float decodeMs, float hostFrameMs, float lossPercent,
                     float receivedFps, float renderedFps, int width, int height, String decoder, int idrCount,
                     float damagedPercent) {
        this(rttMs, rttVarianceMs, decodeMs, hostFrameMs, lossPercent, receivedFps, renderedFps,
                width, height, decoder, idrCount, damagedPercent, Float.NaN, Float.NaN);
    }

    public PerfStats(int rttMs, int rttVarianceMs, float decodeMs, float hostFrameMs, float lossPercent,
                     float receivedFps, float renderedFps, int width, int height, String decoder, int idrCount,
                     float damagedPercent, float packetLossPercent, float fecRecoveredPercent) {
        this(rttMs, rttVarianceMs, decodeMs, hostFrameMs, lossPercent, receivedFps, renderedFps,
                width, height, decoder, idrCount, damagedPercent, packetLossPercent, fecRecoveredPercent, Float.NaN);
    }

    public PerfStats(int rttMs, int rttVarianceMs, float decodeMs, float hostFrameMs, float lossPercent,
                     float receivedFps, float renderedFps, int width, int height, String decoder, int idrCount,
                     float damagedPercent, float packetLossPercent, float fecRecoveredPercent, float gpuDecodeMs) {
        this(rttMs, rttVarianceMs, decodeMs, hostFrameMs, lossPercent, receivedFps, renderedFps,
                width, height, decoder, idrCount, damagedPercent, packetLossPercent, fecRecoveredPercent, gpuDecodeMs,
                Float.NaN);
    }

    public PerfStats(int rttMs, int rttVarianceMs, float decodeMs, float hostFrameMs, float lossPercent,
                     float receivedFps, float renderedFps, int width, int height, String decoder, int idrCount,
                     float damagedPercent, float packetLossPercent, float fecRecoveredPercent, float gpuDecodeMs,
                     float frameSendMs) {
        this.frameSendMs = frameSendMs;
        this.gpuDecodeMs = gpuDecodeMs;
        this.packetLossPercent = packetLossPercent;
        this.fecRecoveredPercent = fecRecoveredPercent;
        this.damagedPercent = damagedPercent;
        this.idrCount = idrCount;
        this.rttMs = rttMs;
        this.rttVarianceMs = rttVarianceMs;
        this.decodeMs = decodeMs;
        this.hostFrameMs = hostFrameMs;
        this.lossPercent = lossPercent;
        this.receivedFps = receivedFps;
        this.renderedFps = renderedFps;
        this.width = width;
        this.height = height;
        this.decoder = decoder;
    }

    public ca.pyrovision.tv.link.LinkModels.ClientStats toClientStats(int bitrateKbps) {
        return new ca.pyrovision.tv.link.LinkModels.ClientStats(rttMs, rttVarianceMs, decodeMs,
                lossPercent, bitrateKbps > 0 ? bitrateKbps : Double.NaN);
    }

    public ca.pyrovision.tv.link.LinkModels.ClientStats toClientStats(int bitrateKbps, int rssiDbm,
            String pacing, float displayHz, String bitrateControl) {
        ca.pyrovision.tv.link.LinkModels.ClientStats s = toClientStats(bitrateKbps);
        s.receivedFps = receivedFps;
        s.renderedFps = renderedFps;
        s.decoder = decoder;
        s.idrCount = idrCount >= 0 ? idrCount : Double.NaN;
        s.wifiRssiDbm = rssiDbm != Integer.MIN_VALUE ? rssiDbm : Double.NaN;
        s.pacing = pacing;
        s.displayHz = displayHz;
        s.bitrateControl = bitrateControl;
        return s;
    }

    public double tunerLossPercent() {
        return !Float.isNaN(packetLossPercent) ? packetLossPercent : lossPercent;
    }

    public static double total(double hostMs, double netMs, double decodeMs) {
        if (Double.isNaN(netMs) || Double.isNaN(decodeMs) || decodeMs <= 0) return Double.NaN;
        return (Double.isNaN(hostMs) ? 0 : hostMs) + netMs + decodeMs;
    }

    public static double tunerTotal(double hostMs, double netMs, double decodeMs) {
        return Double.isNaN(hostMs) ? Double.NaN : total(hostMs, netMs, decodeMs);
    }
}

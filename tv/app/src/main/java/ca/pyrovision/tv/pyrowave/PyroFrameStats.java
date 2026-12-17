package ca.pyrovision.tv.pyrowave;

public final class PyroFrameStats {
    public static final int PRESENTED = 0, DROPPED = 1, NOT_SHOWN = 2, SURFACE_LOST = 3, ERROR = -1;
    static final long WINDOW_MS = 1000;

    public static final class Window {
        public final float seconds;
        public final int received, missing;
        public final int presented, partial, dropped, notShown;
        public final float receivedFps, renderedFps;
        public final float lossPercent;
        public final float damagedPercent;
        public final float hostMs;
        public final float gpuDecodeMs;
        public final float cpuMs;
        public final int lostPackets;
        public final float frameSendMs;

        Window(float seconds, int received, int missing, int presented, int partial, int dropped, int notShown,
               float hostMs, float gpuDecodeMs, float cpuMs, int lostPackets, float frameSendMs) {
            this.seconds = seconds;
            this.received = received;
            this.missing = missing;
            this.presented = presented;
            this.partial = partial;
            this.dropped = dropped;
            this.notShown = notShown;
            this.receivedFps = seconds > 0 ? received / seconds : 0;
            this.renderedFps = seconds > 0 ? presented / seconds : 0;
            int total = received + missing;
            this.lossPercent = total > 0 ? missing * 100f / total : 0;
            this.damagedPercent = received > 0 ? (partial + dropped) * 100f / received : 0;
            this.hostMs = hostMs;
            this.gpuDecodeMs = gpuDecodeMs;
            this.cpuMs = cpuMs;
            this.lostPackets = lostPackets;
            this.frameSendMs = frameSendMs;
        }

        public float decodeMs() {
            return Float.isNaN(gpuDecodeMs) ? cpuMs : gpuDecodeMs;
        }
    }

    private long startMs = -1;
    private int lastFrame;
    private int received, missing, presented, partial, dropped, notShown, lostPackets;
    private long hostSum10, hostCount, gpuSum, gpuCount, cpuSum, sendSumUs;
    private int sendCount;
    private int errors;

    public int errors() {
        return errors;
    }

    public Window onFrame(long nowMs, int frameNumber, char hostLatency10, int status, boolean isPartial,
                          int lost, int cpuUs, int gpuUs) {
        return onFrame(nowMs, frameNumber, hostLatency10, status, isPartial, lost, cpuUs, gpuUs, -1);
    }

    public Window onFrame(long nowMs, int frameNumber, char hostLatency10, int status, boolean isPartial,
                          int lost, int cpuUs, int gpuUs, long sendUs) {
        if (startMs < 0) startMs = nowMs;
        if (lastFrame != 0 && frameNumber > lastFrame + 1) missing += frameNumber - lastFrame - 1;
        if (frameNumber > lastFrame) lastFrame = frameNumber;
        received++;
        switch (status) {
            case PRESENTED:
                presented++;
                if (isPartial) partial++;
                break;
            case DROPPED:
                dropped++;
                break;
            case NOT_SHOWN:
                notShown++;
                if (isPartial) partial++;
                break;
            case SURFACE_LOST:
                notShown++;
                break;
            default:
                errors++;
                break;
        }
        lostPackets += lost;
        if (hostLatency10 != 0) {
            hostSum10 += hostLatency10;
            hostCount++;
        }
        if (gpuUs > 0) {
            gpuSum += gpuUs;
            gpuCount++;
        }
        cpuSum += Math.max(0, cpuUs);
        if (sendUs >= 0) {
            sendSumUs += sendUs;
            sendCount++;
        }

        long elapsed = nowMs - startMs;
        if (elapsed < WINDOW_MS) return null;
        Window w = new Window(elapsed / 1000f, received, missing, presented, partial, dropped, notShown,
                hostCount > 0 ? hostSum10 / 10f / hostCount : Float.NaN,
                gpuCount > 0 ? gpuSum / 1000f / gpuCount : Float.NaN,
                received > 0 ? cpuSum / 1000f / received : 0, lostPackets,
                ca.pyrovision.tv.stream.FrameSend.averageMs(sendSumUs, sendCount));
        startMs = nowMs;
        received = missing = presented = partial = dropped = notShown = lostPackets = sendCount = 0;
        hostSum10 = hostCount = gpuSum = gpuCount = cpuSum = sendSumUs = 0;
        return w;
    }
}

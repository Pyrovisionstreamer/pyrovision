package ca.pyrovision.tv.stream;

import java.io.IOException;
import java.util.Arrays;
import java.util.Locale;

public final class FrameTrace {
    public static final int CAPACITY = 8192;
    static final int MAX_CLOCK_PAIRS = 512;
    static final int MAX_HOST_TIMES = 2048;
    static final int LOOKBACK = 256;

    public static final byte ST_NONE = 0;
    public static final byte ST_SHOWN = 1;
    public static final byte ST_DROPPED = 2;
    public static final byte ST_PW_SHOWN = 3;
    public static final byte ST_PW_NOT_SHOWN = 4;
    public static final byte ST_PW_DROPPED = 5;
    public static final byte ST_PW_ERROR = 6;
    public static final byte ST_NUDGE = 7;

    static final String HEADER = "frame,rtp,host_us10,receive_us,enqueue_us,submit_ns,queued_ns,pts_us,"
            + "output_ns,release_ns,target_ns,rendered_ns,status";

    private final int capacity;
    private final int[] frame, rtp, hostUs10;
    private final long[] receiveUs, enqueueUs, submitNs, queuedNs, ptsUs, outputNs, releaseNs, targetNs, renderedNs;
    private final byte[] status;
    private int next;
    private long recorded;

    private final long[] pairLiUs = new long[MAX_CLOCK_PAIRS], pairMonoNs = new long[MAX_CLOCK_PAIRS];
    private int pairs;
    private final long[][] hostTimes = new long[MAX_HOST_TIMES][];
    private int hostTimeCount;
    private long renderedCallbacks, unmatchedRendered;

    public FrameTrace() {
        this(CAPACITY);
    }

    FrameTrace(int capacity) {
        this.capacity = capacity;
        frame = new int[capacity];
        rtp = new int[capacity];
        hostUs10 = new int[capacity];
        receiveUs = new long[capacity];
        enqueueUs = new long[capacity];
        submitNs = new long[capacity];
        queuedNs = new long[capacity];
        ptsUs = new long[capacity];
        outputNs = new long[capacity];
        releaseNs = new long[capacity];
        targetNs = new long[capacity];
        renderedNs = new long[capacity];
        status = new byte[capacity];
    }

    public synchronized FrameTrace snapshot() {
        FrameTrace c = new FrameTrace(capacity);
        System.arraycopy(frame, 0, c.frame, 0, capacity);
        System.arraycopy(rtp, 0, c.rtp, 0, capacity);
        System.arraycopy(hostUs10, 0, c.hostUs10, 0, capacity);
        System.arraycopy(receiveUs, 0, c.receiveUs, 0, capacity);
        System.arraycopy(enqueueUs, 0, c.enqueueUs, 0, capacity);
        System.arraycopy(submitNs, 0, c.submitNs, 0, capacity);
        System.arraycopy(queuedNs, 0, c.queuedNs, 0, capacity);
        System.arraycopy(ptsUs, 0, c.ptsUs, 0, capacity);
        System.arraycopy(outputNs, 0, c.outputNs, 0, capacity);
        System.arraycopy(releaseNs, 0, c.releaseNs, 0, capacity);
        System.arraycopy(targetNs, 0, c.targetNs, 0, capacity);
        System.arraycopy(renderedNs, 0, c.renderedNs, 0, capacity);
        System.arraycopy(status, 0, c.status, 0, capacity);
        c.next = next;
        c.recorded = recorded;
        System.arraycopy(pairLiUs, 0, c.pairLiUs, 0, pairs);
        System.arraycopy(pairMonoNs, 0, c.pairMonoNs, 0, pairs);
        c.pairs = pairs;
        System.arraycopy(hostTimes, 0, c.hostTimes, 0, hostTimeCount);
        c.hostTimeCount = hostTimeCount;
        c.renderedCallbacks = renderedCallbacks;
        c.unmatchedRendered = unmatchedRendered;
        return c;
    }

    public synchronized void onSubmit(int frameNumber, int rtpTimestamp, int hostLatencyUs10, long receiveTimeUs,
                                      long enqueueTimeUs, long submitTimeNs, long queuedTimeNs, long pts) {
        int i = next;
        frame[i] = frameNumber;
        rtp[i] = rtpTimestamp;
        hostUs10[i] = hostLatencyUs10;
        receiveUs[i] = receiveTimeUs;
        enqueueUs[i] = enqueueTimeUs;
        submitNs[i] = submitTimeNs;
        queuedNs[i] = queuedTimeNs;
        ptsUs[i] = pts;
        outputNs[i] = 0;
        releaseNs[i] = 0;
        targetNs[i] = 0;
        renderedNs[i] = 0;
        status[i] = ST_NONE;
        next = (i + 1) % capacity;
        recorded++;
    }

    /** The input buffer of a submitted frame is queued. */
    public synchronized void onQueued(long pts, long nowNs) {
        int i = find(pts);
        if (i >= 0) queuedNs[i] = nowNs;
    }

    public synchronized void onNudge(long pts) {
        int i = find(pts);
        if (i >= 0) status[i] = ST_NUDGE;
    }

    public synchronized void onOutput(long pts, long nowNs) {
        int i = find(pts);
        if (i >= 0 && outputNs[i] == 0) outputNs[i] = nowNs;
    }

    /** The frame number, or -1 when the pts is unknown or already released. */
    public synchronized int onRelease(long pts, long nowNs, long target, boolean render) {
        int i = find(pts);
        if (i < 0 || releaseNs[i] != 0) return -1;
        releaseNs[i] = nowNs;
        targetNs[i] = target;
        if (status[i] != ST_NUDGE) status[i] = render ? ST_SHOWN : ST_DROPPED;
        return frame[i];
    }

    public synchronized void onRendered(long pts, long renderTimeNs) {
        renderedCallbacks++;
        int i = find(pts);
        if (i < 0) {
            unmatchedRendered++;
            return;
        }
        if (renderedNs[i] == 0) renderedNs[i] = renderTimeNs;
    }

    public synchronized void onPyroFrame(int frameNumber, int rtpTimestamp, int hostLatencyUs10, long receiveTimeUs,
                                         long enqueueTimeUs, long submitTimeNs, long doneNs, int pwStatus) {
        onSubmit(frameNumber, rtpTimestamp, hostLatencyUs10, receiveTimeUs, enqueueTimeUs, submitTimeNs, submitTimeNs, 0);
        int i = (next - 1 + capacity) % capacity;
        outputNs[i] = doneNs;
        releaseNs[i] = doneNs;
        status[i] = pwStatus == 0 ? ST_PW_SHOWN : pwStatus == 1 ? ST_PW_DROPPED
                : pwStatus == 2 || pwStatus == 3 ? ST_PW_NOT_SHOWN : ST_PW_ERROR;
    }

    public synchronized void addClockPair(long liUs, long monoNs) {
        if (pairs < MAX_CLOCK_PAIRS) {
            pairLiUs[pairs] = liUs;
            pairMonoNs[pairs] = monoNs;
            pairs++;
        }
    }

    public synchronized void addHostTime(long t0, long rx, long tx, long t3) {
        if (hostTimeCount < MAX_HOST_TIMES) hostTimes[hostTimeCount++] = new long[] {t0, rx, tx, t3};
    }

    public synchronized long recorded() {
        return recorded;
    }

    public synchronized int size() {
        return (int) Math.min(recorded, capacity);
    }

    public synchronized long[] bestHostTime() {
        return ClockSync.best(hostTimes, hostTimeCount);
    }

    private int find(long pts) {
        int n = (int) Math.min(recorded, Math.min(capacity, LOOKBACK));
        for (int k = 1; k <= n; k++) {
            int i = (next - k + capacity) % capacity;
            if (ptsUs[i] == pts) return i;
        }
        return -1;
    }

    public synchronized void writeCsv(Appendable out, String meta) throws IOException {
        out.append("# pyrovision frametrace v1 ").append(meta == null ? "" : meta).append('\n');
        out.append("# clocks: *_ns = TV CLOCK_MONOTONIC (System.nanoTime), *_us = LiGetMicroseconds,"
                + " host = PC CLOCK_MONOTONIC; status: none shown dropped pw-shown pw-notshown pw-dropped pw-error nudge\n");
        for (int p = 0; p < pairs; p++) {
            out.append("# clock li_us=").append(Long.toString(pairLiUs[p]))
                    .append(" mono_ns=").append(Long.toString(pairMonoNs[p])).append('\n');
        }
        for (int h = 0; h < hostTimeCount; h++) {
            long[] s = hostTimes[h];
            out.append("# hosttime t0_ns=").append(Long.toString(s[0])).append(" rx_ns=").append(Long.toString(s[1]))
                    .append(" tx_ns=").append(Long.toString(s[2])).append(" t3_ns=").append(Long.toString(s[3])).append('\n');
        }
        out.append("# rendered callbacks ").append(Long.toString(renderedCallbacks))
                .append(", unmatched ").append(Long.toString(unmatchedRendered)).append('\n');
        out.append(HEADER).append('\n');
        int n = size();
        int first = (int) ((recorded - n) % capacity);
        for (int k = 0; k < n; k++) {
            int i = (first + k) % capacity;
            out.append(Integer.toString(frame[i])).append(',')
                    .append(Long.toString(rtp[i] & 0xffffffffL)).append(',')
                    .append(Integer.toString(hostUs10[i])).append(',')
                    .append(Long.toString(receiveUs[i])).append(',')
                    .append(Long.toString(enqueueUs[i])).append(',')
                    .append(Long.toString(submitNs[i])).append(',')
                    .append(Long.toString(queuedNs[i])).append(',')
                    .append(Long.toString(ptsUs[i])).append(',')
                    .append(Long.toString(outputNs[i])).append(',')
                    .append(Long.toString(releaseNs[i])).append(',')
                    .append(Long.toString(targetNs[i])).append(',')
                    .append(Long.toString(renderedNs[i])).append(',')
                    .append(statusName(status[i])).append('\n');
        }
    }

    static String statusName(byte s) {
        switch (s) {
            case ST_SHOWN: return "shown";
            case ST_DROPPED: return "dropped";
            case ST_PW_SHOWN: return "pw-shown";
            case ST_PW_NOT_SHOWN: return "pw-notshown";
            case ST_PW_DROPPED: return "pw-dropped";
            case ST_PW_ERROR: return "pw-error";
            case ST_NUDGE: return "nudge";
            default: return "none";
        }
    }

    public synchronized String summary() {
        int n = size();
        int first = (int) ((recorded - n) % capacity);
        double[] dec = new double[n], hold = new double[n], present = new double[n];
        int nd = 0, nh = 0, np = 0, shown = 0, dropped = 0, nudges = 0;
        for (int k = 0; k < n; k++) {
            int i = (first + k) % capacity;
            if (status[i] == ST_NUDGE) {
                nudges++;
                continue;
            }
            if (status[i] == ST_SHOWN || status[i] == ST_PW_SHOWN) shown++;
            if (status[i] == ST_DROPPED || status[i] == ST_PW_NOT_SHOWN || status[i] == ST_PW_DROPPED) dropped++;
            if (outputNs[i] > 0) dec[nd++] = (outputNs[i] - submitNs[i]) / 1e6;
            if (releaseNs[i] > 0 && outputNs[i] > 0) hold[nh++] = (releaseNs[i] - outputNs[i]) / 1e6;
            if (renderedNs[i] > 0 && releaseNs[i] > 0) present[np++] = (renderedNs[i] - releaseNs[i]) / 1e6;
        }
        long[] best = ClockSync.best(hostTimes, hostTimeCount);
        return String.format(Locale.ROOT,
                "%d frames (%d shown, %d dropped)%s; decode p50 %.2f p95 %.2f ms; hold p50 %.2f ms;"
                        + " release->rendered p50 %.2f p95 %.2f ms (n=%d); clock pairs %d; host offset %s",
                n - nudges, shown, dropped, nudges > 0 ? " + " + nudges + " nudges" : "", pct(dec, nd, 50), pct(dec, nd, 95), pct(hold, nh, 50),
                pct(present, np, 50), pct(present, np, 95), np, pairs,
                best == null ? "none" : String.format(Locale.ROOT, "%.3f ms (rtt %.2f ms, %d samples)",
                        best[0] / 1e6, best[1] / 1e6, hostTimeCount));
    }

    static double pct(double[] v, int n, double q) {
        if (n == 0) return Double.NaN;
        double[] s = Arrays.copyOf(v, n);
        Arrays.sort(s);
        return s[(int) Math.min(n - 1, Math.round((n - 1) * q / 100.0))];
    }
}

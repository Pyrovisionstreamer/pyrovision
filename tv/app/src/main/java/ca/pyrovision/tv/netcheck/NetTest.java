package ca.pyrovision.tv.netcheck;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.IOException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.BitSet;
import java.util.Collections;
import java.util.List;
import java.util.Locale;

public final class NetTest {
    private NetTest() {}

    public static final int PACKET_SIZE = 1392;
    public static final int DATAGRAM_BYTES = PACKET_SIZE + 48;
    public static final int WIRE_BYTES = PACKET_SIZE + 134;
    public static final int DURATION_MS = 2000;
    public static final int MIN_DURATION_MS = 500;
    public static final int STEP_MS = 800;

    static final int[] ETHERNET_MBPS = {200, 400, 800};
    static final int[] WIFI_MBPS = {50, 100, 200};

    static final double MAX_LOSS_PCT = 0.5;
    static final double MAX_GROWTH_MS = 20;
    static final int GROWTH_TAIL_MS = 200;
    static final double HOST_SENT_MIN = 0.98;

    public static final int SLOW_BELOW_MBPS = 250;
    public static final int FAST_ETHERNET_BELOW_MBPS = 120;

    public enum Transport {
        ETHERNET("ethernet"), WIFI("wifi"), OTHER("other");

        public final String wire;

        Transport(String wire) {
            this.wire = wire;
        }

        static Transport of(String s) {
            for (Transport t : values()) if (t.wire.equals(s)) return t;
            return OTHER;
        }
    }

    public enum Outcome {
        CLEAN("clean"),
        LIMITED("limited"),
        HOST_LIMITED("host_limited"),
        NO_DATA("no_data");

        public final String wire;

        Outcome(String wire) {
            this.wire = wire;
        }

        static Outcome of(String s) {
            for (Outcome o : values()) if (o.wire.equals(s)) return o;
            return NO_DATA;
        }
    }

    public enum Verdict {
        FINE("fine"),
        SLOW_HUB("slow_hub"),
        SLOW_100("slow_100");

        public final String wire;

        Verdict(String wire) {
            this.wire = wire;
        }
    }

    public static int expectedPackets(int kbps) {
        return expectedPackets(kbps, DURATION_MS);
    }

    public static int expectedPackets(int kbps, int durationMs) {
        return (int) ((long) kbps * durationMs / (8L * WIRE_BYTES));
    }

    public static final class Measurement {
        public final int offeredKbps;
        public int durationMs;
        public int expected;
        public int sent = -1;
        public int sendRetries;
        public int foreign;
        public int receiveBuffer;
        public final int[] seq;
        public final long[] atNs;
        public int count;

        public Measurement(int offeredKbps) {
            this(offeredKbps, DURATION_MS);
        }

        public Measurement(int offeredKbps, int durationMs) {
            this.offeredKbps = offeredKbps;
            this.durationMs = durationMs;
            int cap = expectedPackets(offeredKbps, durationMs) + 256;
            seq = new int[cap];
            atNs = new long[cap];
        }

        public boolean add(int s, long t) {
            if (count >= seq.length) return false;
            seq[count] = s;
            atNs[count] = t;
            count++;
            return true;
        }
    }

    public static final class Step {
        public final int offeredMbps;
        public final Outcome outcome;
        public final double receivedMbps;
        public final double lossPct;
        public final double growthMs;
        public final int received, sent;

        public Step(int offeredMbps, Outcome outcome, double receivedMbps, double lossPct, double growthMs,
                    int received, int sent) {
            this.offeredMbps = offeredMbps;
            this.outcome = outcome;
            this.receivedMbps = receivedMbps;
            this.lossPct = lossPct;
            this.growthMs = growthMs;
            this.received = received;
            this.sent = sent;
        }

        @Override
        public String toString() {
            return String.format(Locale.ROOT, "%d Mbps: %s, %.0f Mbps arrived, %.2f%% lost, delay +%.1f ms (%d of %d)",
                    offeredMbps, outcome.wire, receivedMbps, lossPct, growthMs, received, sent);
        }
    }

    public static Step analyze(Measurement m) {
        int offeredMbps = m.offeredKbps / 1000;
        int durationMs = m.durationMs > 0 ? m.durationMs : DURATION_MS;
        int expected = m.expected > 0 ? m.expected : expectedPackets(m.offeredKbps, durationMs);
        int sent = m.sent >= 0 ? m.sent : expected;
        if (expected <= 0) return new Step(offeredMbps, Outcome.NO_DATA, 0, 0, 0, 0, sent);

        BitSet seen = new BitSet(expected);
        int[] seqs = new int[Math.min(m.count, expected)];
        long[] at = new long[seqs.length];
        int n = 0;
        long first = Long.MAX_VALUE, last = Long.MIN_VALUE;
        for (int i = 0; i < m.count && n < seqs.length; i++) {
            int s = m.seq[i];
            if (s < 0 || s >= expected || seen.get(s)) continue;
            seen.set(s);
            seqs[n] = s;
            at[n] = m.atNs[i];
            first = Math.min(first, at[n]);
            last = Math.max(last, at[n]);
            n++;
        }
        boolean hostLimited = m.sent >= 0 && sent < HOST_SENT_MIN * expected;
        if (n == 0) {
            return new Step(offeredMbps, hostLimited ? Outcome.HOST_LIMITED : Outcome.NO_DATA, 0, sent > 0 ? 100 : 0, 0, 0, sent);
        }
        double lossPct = sent > 0 ? Math.max(0, 100.0 * (sent - n) / sent) : 0;

        double durationNs = durationMs * 1e6;
        double spanNs = Math.max(last - first, durationNs * (1 - 1.0 / expected));
        double receivedMbps = (double) n * WIRE_BYTES * 8 / spanNs * 1000;

        double growth = growthMs(seqs, at, n, expected, durationMs);
        Outcome o;
        if (hostLimited) o = Outcome.HOST_LIMITED;
        else if (lossPct <= MAX_LOSS_PCT && growth <= MAX_GROWTH_MS) o = Outcome.CLEAN;
        else o = Outcome.LIMITED;
        return new Step(offeredMbps, o, receivedMbps, lossPct, growth, n, sent);
    }

    static double growthMs(int[] seqs, long[] at, int n, int expected, int durationMs) {
        if (n < 20) return 0;
        Integer[] order = new Integer[n];
        long base = Long.MAX_VALUE;
        for (int i = 0; i < n; i++) {
            order[i] = i;
            base = Math.min(base, at[i] - sendSlotNs(seqs[i], expected, durationMs));
        }
        Arrays.sort(order, (a, b) -> Integer.compare(seqs[a], seqs[b]));
        long tailFromNs = Math.max(0, durationMs - GROWTH_TAIL_MS) * 1_000_000L;
        int from = n;
        while (from > 0 && sendSlotNs(seqs[order[from - 1]], expected, durationMs) >= tailFromNs) from--;
        from = Math.min(from, n - 5);
        double tail = medianOffset(order, from, n, seqs, at, expected, durationMs);
        return Math.max(0, (tail - base) / 1e6);
    }

    private static double medianOffset(Integer[] order, int from, int to, int[] seqs, long[] at, int expected,
                                       int durationMs) {
        long[] off = new long[to - from];
        for (int i = from; i < to; i++) {
            int k = order[i];
            off[i - from] = at[k] - sendSlotNs(seqs[k], expected, durationMs);
        }
        Arrays.sort(off);
        return off[off.length / 2];
    }

    static long sendSlotNs(int seq, int expected, int durationMs) {
        return (long) seq * durationMs / expected * 1_000_000L;
    }

    static int[] ladder(Transport t) {
        return t == Transport.ETHERNET ? ETHERNET_MBPS : WIFI_MBPS;
    }

    static boolean looksLikeNoise(Step s) {
        return s.outcome == Outcome.NO_DATA
                || s.outcome == Outcome.LIMITED && s.receivedMbps >= NOISE_SHARE * s.offeredMbps;
    }

    static final double NOISE_SHARE = 0.95;

    public static int nextMbps(Transport t, List<Step> steps) {
        int[] ladder = ladder(t);
        int n = steps.size();
        if (n == 0) return ladder[0];
        Step last = steps.get(n - 1);
        if (last.outcome != Outcome.CLEAN) {
            boolean retried = n >= 2 && steps.get(n - 2).offeredMbps == last.offeredMbps;
            boolean firstGotNothing = n == 1 && last.outcome == Outcome.NO_DATA;
            return !retried && !firstGotNothing && looksLikeNoise(last) ? last.offeredMbps : 0;
        }
        for (int r : ladder) {
            if (r > last.offeredMbps) return r;
        }
        return 0;
    }

    public interface Prober {
        Measurement probe(int kbps, int durationMs) throws IOException, InterruptedException;
    }

    public interface Progress {
        void onStep(int mbps, int index);
    }

    public static Result run(Transport t, Prober prober, Progress progress, long nowMs, StringBuilder log)
            throws IOException, InterruptedException {
        List<Step> steps = new ArrayList<>();
        for (int mbps = nextMbps(t, steps); mbps > 0; mbps = nextMbps(t, steps)) {
            if (Thread.currentThread().isInterrupted()) throw new InterruptedException();
            if (progress != null) progress.onStep(mbps, steps.size());
            Measurement m = prober.probe(mbps * 1000, STEP_MS);
            Step s = analyze(m);
            if (log != null) {
                log.append(log.length() > 0 ? "; " : "").append(s).append(" in ").append(m.durationMs).append(" ms")
                        .append(m.sendRetries > 0 ? ", " + m.sendRetries + " send retries" : "")
                        .append(m.foreign > 0 ? ", " + m.foreign + " foreign" : "");
            }
            steps.add(s);
        }
        return result(t, steps, nowMs);
    }

    public static final class Result {
        public final Transport transport;
        public final long testedAtMs;
        public final int cleanMbps;
        public final int linkMbps;
        public final boolean atLeast;
        public final boolean hostLimited;
        public final List<Step> steps;

        public Result(Transport transport, long testedAtMs, int cleanMbps, int linkMbps, boolean atLeast,
                      boolean hostLimited, List<Step> steps) {
            this.transport = transport;
            this.testedAtMs = testedAtMs;
            this.cleanMbps = cleanMbps;
            this.linkMbps = linkMbps;
            this.atLeast = atLeast;
            this.hostLimited = hostLimited;
            this.steps = Collections.unmodifiableList(new ArrayList<>(steps));
        }

        @Override
        public String toString() {
            return transport.wire + " " + (atLeast ? ">= " : "~") + linkMbps + " Mbps (clean " + cleanMbps
                    + (hostLimited ? ", PC limited" : "") + ")";
        }
    }

    public static Result result(Transport t, List<Step> steps, long nowMs) {
        int clean = 0;
        for (Step s : steps) {
            if (s.outcome == Outcome.CLEAN) clean = Math.max(clean, s.offeredMbps);
        }
        Step stop = steps.isEmpty() ? null : steps.get(steps.size() - 1);
        if (stop != null && stop.outcome == Outcome.CLEAN) stop = null;
        int arrived = stop == null ? 0 : (int) Math.min(stop.offeredMbps, Math.round(stop.receivedMbps));
        int link;
        boolean atLeast, hostLimited = false;
        if (stop == null) {
            link = clean;
            atLeast = true;
        } else if (stop.outcome == Outcome.HOST_LIMITED) {
            link = clean;
            atLeast = true;
            hostLimited = true;
        } else if (looksLikeNoise(stop)) {
            link = Math.max(clean, arrived);
            atLeast = true;
        } else {
            link = Math.max(clean, arrived);
            atLeast = false;
        }
        if (link <= 0) return null;
        return new Result(t, nowMs, clean, link, atLeast, hostLimited, steps);
    }

    public static int limitMbps(Result r) {
        return r == null || r.atLeast || r.transport != Transport.ETHERNET ? 0 : r.linkMbps;
    }

    public static Transport transport(boolean wifi, boolean ethernet) {
        if (ethernet && !wifi) return Transport.ETHERNET;
        return wifi ? Transport.WIFI : Transport.OTHER;
    }

    public static Verdict verdict(Result r) {
        if (r == null || r.transport != Transport.ETHERNET || r.atLeast) return Verdict.FINE;
        if (r.linkMbps < FAST_ETHERNET_BELOW_MBPS) return Verdict.SLOW_100;
        if (r.linkMbps < SLOW_BELOW_MBPS) return Verdict.SLOW_HUB;
        return Verdict.FINE;
    }

    public static int roundedMbps(int mbps) {
        return Math.max(10, (int) Math.round(mbps / 10.0) * 10);
    }

    public static JSONObject toJson(Result r) {
        try {
            JSONArray steps = new JSONArray();
            for (Step s : r.steps) {
                steps.put(new JSONObject()
                        .put("offered_mbps", s.offeredMbps)
                        .put("outcome", s.outcome.wire)
                        .put("received_mbps", round1(s.receivedMbps))
                        .put("loss_pct", round2(s.lossPct))
                        .put("growth_ms", round1(s.growthMs))
                        .put("received", s.received)
                        .put("sent", s.sent));
            }
            return new JSONObject()
                    .put("transport", r.transport.wire)
                    .put("link_mbps", r.linkMbps)
                    .put("clean_mbps", r.cleanMbps)
                    .put("at_least", r.atLeast)
                    .put("host_limited", r.hostLimited)
                    .put("verdict", verdict(r).wire)
                    .put("tested_at", r.testedAtMs / 1000)
                    .put("steps", steps);
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    public static Result fromJson(JSONObject o) {
        if (o == null) return null;
        try {
            List<Step> steps = new ArrayList<>();
            JSONArray a = o.optJSONArray("steps");
            for (int i = 0; a != null && i < a.length(); i++) {
                JSONObject s = a.getJSONObject(i);
                steps.add(new Step(s.getInt("offered_mbps"), Outcome.of(s.optString("outcome")),
                        s.optDouble("received_mbps", 0), s.optDouble("loss_pct", 0), s.optDouble("growth_ms", 0),
                        s.optInt("received"), s.optInt("sent")));
            }
            int link = o.getInt("link_mbps");
            if (link <= 0) return null;
            return new Result(Transport.of(o.optString("transport")), o.getLong("tested_at") * 1000,
                    o.optInt("clean_mbps"), link, o.optBoolean("at_least"), o.optBoolean("host_limited"), steps);
        } catch (JSONException e) {
            return null;
        }
    }

    private static double round1(double v) {
        return Math.round(v * 10) / 10.0;
    }

    private static double round2(double v) {
        return Math.round(v * 100) / 100.0;
    }
}

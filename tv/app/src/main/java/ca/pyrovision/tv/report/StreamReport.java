package ca.pyrovision.tv.report;

import org.json.JSONException;
import org.json.JSONObject;

public final class StreamReport {
    static final int VERSION = 1;

    public String id;
    public long endedAtMs;
    public int seconds;
    public int height, fps;
    public String videoFormat;
    public String transport;
    public StutterAnalysis.Cause cause;
    public int troubleSeconds, windowSeconds;
    public float pcMs = Float.NaN, frameLossPct = Float.NaN, packetLossPct = Float.NaN,
            repairedPct = Float.NaN, jitterMs = Float.NaN, rttMs = Float.NaN, decodeMs = Float.NaN,
            notShownPct = Float.NaN;
    public float frameSendMs = Float.NaN;
    public int wifiMbps;
    public int rssiDbm = Integer.MIN_VALUE;
    public int refreshes = -1;
    public int stutters, bitrateCuts = -1, lowestKbps;
    public int freezes;
    public boolean noticeShown;

    private static void putF(JSONObject o, String k, float v) throws JSONException {
        if (StutterAnalysis.valid(v)) o.put(k, (double) v);
    }

    private static float getF(JSONObject o, String k) {
        if (!o.has(k)) return Float.NaN;
        double d = o.optDouble(k, Double.NaN);
        return d >= 0 && !Double.isInfinite(d) ? (float) d : Float.NaN;
    }

    public String toJson() {
        try {
            JSONObject o = new JSONObject();
            o.put("v", VERSION);
            o.put("id", id);
            o.put("endedAt", endedAtMs);
            o.put("seconds", seconds);
            o.put("height", height);
            o.put("fps", fps);
            if (videoFormat != null) o.put("format", videoFormat);
            if (transport != null) o.put("transport", transport);
            o.put("cause", cause.name());
            o.put("trouble", troubleSeconds);
            o.put("window", windowSeconds);
            putF(o, "pcMs", pcMs);
            putF(o, "frameLossPct", frameLossPct);
            putF(o, "packetLossPct", packetLossPct);
            putF(o, "repairedPct", repairedPct);
            putF(o, "jitterMs", jitterMs);
            putF(o, "rttMs", rttMs);
            putF(o, "decodeMs", decodeMs);
            putF(o, "frameSendMs", frameSendMs);
            putF(o, "notShownPct", notShownPct);
            if (wifiMbps > 0) o.put("wifiMbps", wifiMbps);
            if (rssiDbm != Integer.MIN_VALUE) o.put("rssiDbm", rssiDbm);
            if (refreshes >= 0) o.put("refreshes", refreshes);
            o.put("stutters", stutters);
            if (bitrateCuts >= 0) o.put("bitrateCuts", bitrateCuts);
            if (lowestKbps > 0) o.put("lowestKbps", lowestKbps);
            if (freezes > 0) o.put("freezes", freezes);
            o.put("noticeShown", noticeShown);
            return o.toString();
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    public static StreamReport fromJson(String s) {
        if (s == null) return null;
        try {
            JSONObject o = new JSONObject(s);
            if (o.optInt("v") != VERSION) return null;
            StreamReport r = new StreamReport();
            r.id = o.getString("id");
            r.cause = StutterAnalysis.Cause.valueOf(o.getString("cause"));
            r.endedAtMs = o.optLong("endedAt");
            r.seconds = o.optInt("seconds");
            r.height = o.optInt("height");
            r.fps = o.optInt("fps");
            r.videoFormat = o.has("format") ? o.getString("format") : null;
            r.transport = o.has("transport") ? o.getString("transport") : null;
            r.troubleSeconds = o.optInt("trouble");
            r.windowSeconds = o.optInt("window");
            r.pcMs = getF(o, "pcMs");
            r.frameLossPct = getF(o, "frameLossPct");
            r.packetLossPct = getF(o, "packetLossPct");
            r.repairedPct = getF(o, "repairedPct");
            r.jitterMs = getF(o, "jitterMs");
            r.rttMs = getF(o, "rttMs");
            r.decodeMs = getF(o, "decodeMs");
            r.frameSendMs = getF(o, "frameSendMs");
            r.notShownPct = getF(o, "notShownPct");
            r.wifiMbps = Math.max(0, o.optInt("wifiMbps", 0));
            r.rssiDbm = o.has("rssiDbm") ? o.getInt("rssiDbm") : Integer.MIN_VALUE;
            r.refreshes = o.has("refreshes") ? Math.max(-1, o.getInt("refreshes")) : -1;
            r.stutters = Math.max(0, o.optInt("stutters"));
            r.bitrateCuts = o.has("bitrateCuts") ? Math.max(-1, o.getInt("bitrateCuts")) : -1;
            r.lowestKbps = Math.max(0, o.optInt("lowestKbps", 0));
            r.freezes = Math.max(0, o.optInt("freezes", 0));
            r.noticeShown = o.optBoolean("noticeShown");
            return r;
        } catch (JSONException | IllegalArgumentException e) {
            return null;
        }
    }
}

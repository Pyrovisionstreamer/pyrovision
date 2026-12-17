package ca.pyrovision.tv.report;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Locale;

public final class ReportRows {
    private ReportRows() {}

    public enum Item {
        PC, LOSS, PACKETS, REPAIRED, JITTER, RTT, FRAME_SEND, WIFI_RATE, WIFI_SIGNAL, DECODE, NOT_SHOWN,
        REFRESHES, CUTS, LOW_BITRATE, STUTTERS
    }

    public enum Unit { MS, PCT, MBPS, DBM, COUNT, STUTTERS }

    public static final List<Item> MAIN = Collections.unmodifiableList(java.util.Arrays.asList(
            Item.PC, Item.LOSS, Item.JITTER, Item.FRAME_SEND, Item.DECODE, Item.NOT_SHOWN, Item.WIFI_RATE,
            Item.STUTTERS));

    public static final List<Item> DETAILS = Collections.unmodifiableList(java.util.Arrays.asList(Item.values()));

    public static final class Row {
        public final Item item;
        public final Unit unit;
        public final String number;
        public final int minutes;
        public final boolean cause;

        Row(Item item, Unit unit, String number, int minutes, boolean cause) {
            this.item = item;
            this.unit = unit;
            this.number = number;
            this.minutes = minutes;
            this.cause = cause;
        }
    }

    static String decimal(float v) {
        return v < 10f ? String.format(Locale.US, "%.1f", v) : String.format(Locale.US, "%.0f", v);
    }

    static String mbps(int kbps) {
        if (kbps >= 10_000 || kbps % 1000 == 0) return String.valueOf(Math.round(kbps / 1000.0));
        return String.format(Locale.US, "%.1f", kbps / 1000.0);
    }

    public static String gpuDecodeGoodMs(int fps) {
        return decimal(StutterAnalysis.GPU_DECODE_SHARE * 1000f / (fps > 0 ? fps : 60));
    }

    public static boolean backs(StutterAnalysis.Cause cause, Item item) {
        if (cause == null) return false;
        switch (cause) {
            case NETWORK: return item == Item.LOSS || item == Item.JITTER;
            case PC: return item == Item.PC;
            case DECODE: return item == Item.DECODE;
            case DISPLAY: return item == Item.NOT_SHOWN;
            case FREEZE: return item == Item.STUTTERS;
            default: return false;
        }
    }

    public static Row row(StreamReport r, Item item) {
        boolean c = backs(r.cause, item);
        switch (item) {
            case PC: return ms(item, r.pcMs, c);
            case LOSS: return pct(item, r.frameLossPct, c);
            case PACKETS: return pct(item, r.packetLossPct, c);
            case REPAIRED: return pct(item, r.repairedPct, c);
            case JITTER: return ms(item, r.jitterMs, c);
            case RTT: return ms(item, r.rttMs, c);
            case FRAME_SEND: return ms(item, r.frameSendMs, c);
            case DECODE: return ms(item, r.decodeMs, c);
            case NOT_SHOWN: return pct(item, r.notShownPct, c);
            case WIFI_RATE:
                return r.wifiMbps > 0 ? new Row(item, Unit.MBPS, String.valueOf(r.wifiMbps), 0, c) : null;
            case WIFI_SIGNAL:
                return StutterAnalysis.knownRssi(r.rssiDbm)
                        ? new Row(item, Unit.DBM, String.valueOf(r.rssiDbm), 0, c) : null;
            case REFRESHES:
                return r.refreshes >= 0 ? new Row(item, Unit.COUNT, String.valueOf(r.refreshes), 0, c) : null;
            case CUTS:
                return r.bitrateCuts >= 0 ? new Row(item, Unit.COUNT, String.valueOf(r.bitrateCuts), 0, c) : null;
            case LOW_BITRATE:
                return r.lowestKbps > 0 ? new Row(item, Unit.MBPS, mbps(r.lowestKbps), 0, c) : null;
            case STUTTERS:
                return r.seconds > 0 ? new Row(item, Unit.STUTTERS, String.valueOf(r.stutters),
                        Math.max(1, Math.round(r.seconds / 60f)), c) : null;
            default: return null;
        }
    }

    private static Row ms(Item item, float v, boolean c) {
        return StutterAnalysis.valid(v) ? new Row(item, Unit.MS, decimal(v), 0, c) : null;
    }

    private static Row pct(Item item, float v, boolean c) {
        return StutterAnalysis.valid(v) ? new Row(item, Unit.PCT, decimal(v), 0, c) : null;
    }

    public static List<Row> rows(StreamReport r, List<Item> items) {
        List<Row> out = new ArrayList<>();
        for (Item i : items) {
            Row row = row(r, i);
            if (row != null) out.add(row);
        }
        return out;
    }
}

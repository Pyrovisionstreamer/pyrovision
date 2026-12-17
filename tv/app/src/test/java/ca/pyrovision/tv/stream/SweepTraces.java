package ca.pyrovision.tv.stream;

import org.json.JSONObject;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.TreeMap;

final class SweepTraces {
    static final int[] LEVELS_MBPS = {20, 30, 40, 50, 60, 80, 100};

    static final class Row {
        final long t;
        final int encKbps;
        final double rtt, var, drop;

        Row(long t, int encKbps, double rtt, double var, double drop) {
            this.t = t;
            this.encKbps = encKbps;
            this.rtt = rtt;
            this.var = var;
            this.drop = drop;
        }
    }

    final TreeMap<Integer, List<Row>> levels = new TreeMap<>();

    static SweepTraces load() throws IOException, org.json.JSONException {
        SweepTraces s = new SweepTraces();
        for (int mbps : LEVELS_MBPS) {
            List<Row> rows = new ArrayList<>();
            for (String line : lines("firetv-hevc-sweep/hevc-" + mbps + ".jsonl")) {
                if (line.trim().isEmpty()) continue;
                JSONObject o = new JSONObject(line);
                rows.add(new Row(o.getLong("t"), o.getInt("enc_kbps"), o.getDouble("net"),
                        o.getDouble("netvar"), o.getDouble("drop")));
            }
            s.levels.put(mbps, rows);
        }
        return s;
    }

    private static List<String> lines(String resource) throws IOException {
        try (InputStream in = SweepTraces.class.getClassLoader().getResourceAsStream(resource)) {
            if (in == null) throw new AssertionError("missing test resource " + resource);
            try (BufferedReader r = new BufferedReader(new InputStreamReader(in, StandardCharsets.UTF_8))) {
                List<String> out = new ArrayList<>();
                for (String line; (line = r.readLine()) != null; ) out.add(line);
                return out;
            }
        }
    }

    Row draw(double effMbps, Random rng) {
        Map.Entry<Integer, List<Row>> lo = levels.floorEntry((int) Math.floor(effMbps));
        Map.Entry<Integer, List<Row>> hi = levels.ceilingEntry((int) Math.ceil(effMbps));
        if (lo == null) lo = levels.firstEntry();
        if (hi == null) {
            Row r = pick(levels.lastEntry().getValue(), rng);
            double f = effMbps / levels.lastKey();
            double drop = effMbps > 120 ? Math.min(30, (effMbps - 120) / 10) : 0;
            return new Row(r.t, r.encKbps, r.rtt * f, r.var * f, drop);
        }
        Map.Entry<Integer, List<Row>> use = lo;
        if (!lo.getKey().equals(hi.getKey())) {
            double pHi = (effMbps - lo.getKey()) / (hi.getKey() - lo.getKey());
            use = rng.nextDouble() < pHi ? hi : lo;
        }
        return pick(use.getValue(), rng);
    }

    private static Row pick(List<Row> rows, Random rng) {
        return rows.get(rng.nextInt(rows.size()));
    }
}

package ca.pyrovision.tv.pyrowave;

import java.util.LinkedHashMap;
import java.util.Locale;
import java.util.Map;

public final class PathChoice {
    private PathChoice() {}

    static final boolean TIMING_CAN_CHOOSE = false;

    static final double NEAR_TIE = 0.15;
    static final long NEAR_TIE_MIN_US = 250;

    public static final class PathResult {
        public final DecodePath path;
        public boolean finished;
        public boolean checked;
        public boolean correct;
        public double marginDb = Double.NaN;
        public String wrong;
        public long p95Us = -1;
        public long submitP95Us = -1;
        public boolean realFrame;
        public long frameBytes = -1;
        public String slow;
        public boolean retryable;
        public String agreement;

        public PathResult(DecodePath path) {
            this.path = path;
        }

        public static PathResult started(DecodePath path) {
            return new PathResult(path);
        }

        public boolean usable() {
            return finished && correct && slow == null && p95Us >= 0;
        }

        public String reason() {
            if (!finished) return path.label + " path did not finish (driver crash or hang?)";
            if (!correct) return path.label + " path decodes wrong: " + (wrong != null ? wrong : "?");
            if (slow != null) return path.label + " path " + slow;
            if (p95Us < 0) return path.label + " path reported no decode time";
            return null;
        }

        public String encode() {
            StringBuilder b = new StringBuilder();
            b.append("path=").append(path.label).append('\n');
            b.append("finished=").append(finished ? 1 : 0).append('\n');
            b.append("checked=").append(checked ? 1 : 0).append('\n');
            b.append("correct=").append(correct ? 1 : 0).append('\n');
            if (!Double.isNaN(marginDb)) b.append("marginDb=").append(String.format(Locale.ROOT, "%.2f", marginDb)).append('\n');
            if (wrong != null) b.append("wrong=").append(oneLine(wrong)).append('\n');
            b.append("p95Us=").append(p95Us).append('\n');
            if (submitP95Us >= 0) b.append("submitP95Us=").append(submitP95Us).append('\n');
            b.append("realFrame=").append(realFrame ? 1 : 0).append('\n');
            b.append("frameBytes=").append(frameBytes).append('\n');
            if (slow != null) b.append("slow=").append(oneLine(slow)).append('\n');
            b.append("retryable=").append(retryable ? 1 : 0).append('\n');
            if (agreement != null) b.append("agreement=").append(oneLine(agreement)).append('\n');
            return b.toString();
        }

        public static PathResult decode(String text) {
            if (text == null) return null;
            Map<String, String> m = lines(text);
            DecodePath p = DecodePath.of(m.get("path"));
            if (p == null) return null;
            PathResult r = new PathResult(p);
            r.finished = "1".equals(m.get("finished"));
            r.checked = "1".equals(m.get("checked"));
            r.correct = "1".equals(m.get("correct"));
            r.marginDb = parseDouble(m.get("marginDb"));
            r.wrong = m.get("wrong");
            r.p95Us = parseLong(m.get("p95Us"), -1);
            r.submitP95Us = parseLong(m.get("submitP95Us"), -1);
            r.realFrame = "1".equals(m.get("realFrame"));
            r.frameBytes = parseLong(m.get("frameBytes"), -1);
            r.slow = m.get("slow");
            r.retryable = "1".equals(m.get("retryable"));
            r.agreement = m.get("agreement");
            return r;
        }

        @Override
        public String toString() {
            String why = reason();
            return path.label + ": " + (why == null ? "ok" : why.substring(path.label.length() + 6))
                    + (Double.isNaN(marginDb) ? "" : String.format(Locale.ROOT, ", margin %.1f dB", marginDb))
                    + (p95Us > 0 ? String.format(Locale.ROOT, ", p95 %.2f ms (%s, %d bytes)", p95Us / 1000.0,
                            realFrame ? "real frame" : "empty frame", frameBytes) : "")
                    + (p95Us > 0 && submitP95Us > 0 ? String.format(Locale.ROOT, ", submission p95 %.2f ms", submitP95Us / 1000.0) : "")
                    + (agreement != null ? ", agreement " + agreement : "");
        }
    }

    public static final class RefCheck {
        public boolean ok;
        public String error;
        public boolean placeholder;
        public boolean badReference;
        public String device;
        public DecodePath hint;
        public DecodePath path;
        public String unmet;
        public boolean correct;
        public double marginDb = Double.NaN;
        public String fail;
        public String agreement;
        public String agreementError;
        public Map<String, String> all = new LinkedHashMap<>();
    }

    public static RefCheck parseReference(String text) {
        RefCheck c = new RefCheck();
        Map<String, String> g = lines(text);
        c.all = g;
        c.ok = "1".equals(g.get("ok"));
        c.error = g.get("error");
        c.placeholder = "placeholder".equals(g.get("reference"));
        c.badReference = "bad".equals(g.get("reference"));
        c.device = g.get("device");
        c.hint = DecodePath.of(g.get("hint"));
        c.path = DecodePath.of(g.get("path"));
        c.unmet = g.get("unmet");
        if (c.path != null) {
            String p = c.path.label + ".src.";
            c.correct = c.ok && "1".equals(g.get(p + "pass"));
            c.marginDb = parseDouble(g.get(p + "marginDb"));
            c.fail = g.get(p + "fail");
        }
        if (g.containsKey("agree.pass")) {
            c.agreement = "1".equals(g.get("agree.pass")) ? "agree" : g.getOrDefault("agree.loser", "?");
        }
        c.agreementError = g.get("agree.error");
        return c;
    }

    public static final class Choice {
        public final DecodePath path;
        public final String reason;
        public final boolean retryable;
        public final String summary;

        Choice(DecodePath path, String reason, boolean retryable, String summary) {
            this.path = path;
            this.reason = reason;
            this.retryable = retryable;
            this.summary = summary;
        }
    }

    public static Choice choose(DecodePath hint, PathResult hinted, PathResult other) {
        StringBuilder summary = new StringBuilder("hint ").append(hint.label);
        for (PathResult r : new PathResult[] {hinted, other}) {
            if (r != null) summary.append("; ").append(r);
        }
        if (hinted == null && other == null) return new Choice(null, "no decode path was tested", false, summary.toString());

        PathResult h = hinted != null && hinted.finished && hinted.correct ? hinted : null;
        PathResult o = other != null && other.finished && other.correct ? other : null;
        String loser = other != null ? other.agreement : null;
        if (h != null && o != null && loser != null && !"agree".equals(loser)) {
            if (loser.equals(h.path.label) && o.usable()) h = null;
            else if (loser.equals(o.path.label) && h.usable()) o = null;
        }
        PathResult chosen = null;
        String why = null;
        if (h != null && o != null && TIMING_CAN_CHOOSE && h.usable() && o.usable() && h.realFrame && o.realFrame) {
            long gain = h.p95Us - o.p95Us;
            chosen = gain >= NEAR_TIE_MIN_US && gain >= h.p95Us * NEAR_TIE ? o : h;
            why = "faster at 1080p, or the hint on a near tie";
        } else if (h != null) {
            chosen = h;
            why = "the library's hint; probe timings don't rank paths";
        } else if (o != null) {
            chosen = o;
            why = hinted != null && hinted.finished && hinted.correct ? "closer to the source than the hinted path"
                    : "the hinted path can't be used";
        }
        if (chosen != null && chosen.usable()) {
            summary.append("; chosen ").append(chosen.path.label).append(" (").append(why).append(")");
            return new Choice(chosen.path, null, false, summary.toString());
        }
        if (chosen != null) {
            summary.append("; ").append(chosen.path.label).append(" chosen (").append(why).append(") but not capable");
            return new Choice(null, chosen.reason(), chosen.retryable, summary.toString());
        }
        StringBuilder reasons = new StringBuilder();
        boolean retryable = false;
        for (PathResult r : new PathResult[] {hinted, other}) {
            if (r == null) continue;
            if (reasons.length() > 0) reasons.append("; ");
            reasons.append(r.reason());
            retryable |= r.finished && r.correct && r.retryable;
        }
        summary.append("; none chosen");
        return new Choice(null, reasons.toString(), retryable, summary.toString());
    }

    static Map<String, String> lines(String text) {
        Map<String, String> m = new LinkedHashMap<>();
        if (text == null) return m;
        for (String line : text.split("\n")) {
            int eq = line.indexOf('=');
            if (eq <= 0) continue;
            m.put(line.substring(0, eq).trim(), line.substring(eq + 1).trim());
        }
        return m;
    }

    private static String oneLine(String s) {
        return s.replace('\n', ' ');
    }

    private static double parseDouble(String s) {
        if (s == null) return Double.NaN;
        try {
            return Double.parseDouble(s.trim());
        } catch (NumberFormatException e) {
            return Double.NaN;
        }
    }

    private static long parseLong(String s, long def) {
        if (s == null) return def;
        try {
            return Long.parseLong(s.trim());
        } catch (NumberFormatException e) {
            return def;
        }
    }
}

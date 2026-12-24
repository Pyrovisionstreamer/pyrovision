package ca.pyrovision.tv.pyrowave;

import java.util.Locale;

public final class PyroModes {
    private PyroModes() {}

    public enum Tier {
        P1080(1920, 1080, "pyrowave", "1080p"),
        P1440(2560, 1440, "pyrowave@1440p", "1440p"),
        P2160(3840, 2160, "pyrowave@4k", "4K");

        public final int width, height;
        public final String codecKey;
        public final String label;

        Tier(int width, int height, String codecKey, String label) {
            this.width = width;
            this.height = height;
            this.codecKey = codecKey;
            this.label = label;
        }

        public long pixels() {
            return (long) width * height;
        }

        public Tier lower() {
            switch (this) {
                case P2160: return P1440;
                case P1440: return P1080;
                default: return null;
            }
        }
    }

    public static Tier tierFor(int width, int height) {
        long px = (long) width * height;
        for (Tier t : Tier.values()) {
            if (px <= t.pixels()) return t;
        }
        return null;
    }

    public static final int START_1080P_KBPS = 100_000;
    public static final int FLOOR_1080P_KBPS = 80_000;
    public static final int MAX_1080P60_KBPS = 220_000;
    public static final double START_BPP = 0.80, FLOOR_BPP = 0.64, MAX_BPP = 1.77;
    public static final int ENGINE_MAX_KBPS = 500_000;
    static final int ROUND_KBPS = 10_000;

    public static final class Limits {
        public final int startKbps, floorKbps, maxKbps;

        Limits(int startKbps, int floorKbps, int maxKbps) {
            this.startKbps = startKbps;
            this.floorKbps = floorKbps;
            this.maxKbps = maxKbps;
        }

        public boolean feasible() {
            return floorKbps <= ENGINE_MAX_KBPS;
        }

        @Override
        public String toString() {
            return "start " + startKbps + ", floor " + floorKbps + ", max " + maxKbps + " kbps";
        }
    }

    public static Limits limits(Tier tier, int fps) {
        int f = fps > 0 ? fps : 60;
        if (tier == Tier.P1080) {
            int max = (int) Math.max(FLOOR_1080P_KBPS, Math.min(ENGINE_MAX_KBPS, (long) MAX_1080P60_KBPS * f / 60));
            return new Limits(START_1080P_KBPS, FLOOR_1080P_KBPS, max);
        }
        double pixelRate = (double) tier.pixels() * f;
        int floor = round(FLOOR_BPP * pixelRate / 1000);
        int max = Math.min(ENGINE_MAX_KBPS, round(MAX_BPP * pixelRate / 1000));
        int start = Math.min(max, round(START_BPP * pixelRate / 1000));
        return new Limits(Math.max(floor, start), floor, Math.max(floor, max));
    }

    static int round(double kbps) {
        return (int) Math.round(kbps / ROUND_KBPS) * ROUND_KBPS;
    }

    public static final double DECODE_SHARE_LARGE = 0.6;

    public static boolean decodeFits(Tier tier, long p95Us, int fps) {
        if (tier == Tier.P1080) return true;
        if (p95Us <= 0) return false;
        int f = fps > 0 ? fps : 60;
        return p95Us <= 1_000_000.0 / f * DECODE_SHARE_LARGE;
    }

    public interface DecodeTimes {
        long p95Us(Tier tier);

        DecodeTimes NONE = t -> -1;
    }

    public interface Blocks {
        boolean blocked(Tier tier);

        Blocks NONE = t -> false;
    }

    public static final double LINK_SHARE = 0.8;

    public static int linkShareKbps(int linkMbps) {
        return (int) (linkMbps * 1000L * LINK_SHARE + 0.5);
    }

    public static boolean linkFits(Tier tier, int fps, int linkMbps) {
        if (linkMbps <= 0) return true;
        return limits(tier, fps).startKbps <= linkShareKbps(linkMbps);
    }

    public static int linkNeededMbps(Tier tier, int fps) {
        return (int) Math.ceil(limits(tier, fps).startKbps / (1000 * LINK_SHARE) - 1e-9);
    }

    public static final class Inputs {
        public int width = 1920, height = 1080, fps = 60;
        public boolean auto = true;
        public int displayWidth, displayHeight;
        public DecodeTimes decode = DecodeTimes.NONE;
        public Blocks blocks = Blocks.NONE;
        public int linkMbps;
        public int adapterMbps;
    }

    public static final class Choice {
        public final Tier tier;
        public final int width, height;
        public final String stepDown;

        Choice(Tier tier, int width, int height, String stepDown) {
            this.tier = tier;
            this.width = width;
            this.height = height;
            this.stepDown = stepDown;
        }

        @Override
        public String toString() {
            return width + "x" + height + " (" + tier.label + ")" + (stepDown != null ? ", stepped down: " + stepDown : "");
        }
    }

    public static Choice choose(Inputs in) {
        int w = in.width, h = in.height;
        Tier tier = tierFor(w, h);
        StringBuilder why = new StringBuilder();
        if (tier == null) {
            tier = Tier.P2160;
            w = tier.width;
            h = tier.height;
            note(why, in.width + "x" + in.height + " is larger than 4K");
        }
        while (tier != Tier.P1080) {
            String no = refuse(in, tier, w, h);
            if (no == null) break;
            note(why, tier.label + ": " + no);
            tier = tier.lower();
            w = tier.width;
            h = tier.height;
        }
        return new Choice(tier, w, h, why.length() > 0 ? why.toString() : null);
    }

    static String refuse(Inputs in, Tier tier, int w, int h) {
        int fps = in.fps > 0 ? in.fps : 60;
        Limits l = limits(tier, fps);
        if (!l.feasible()) {
            return "floor " + l.floorKbps / 1000 + " Mbps at " + fps + " fps is above the engine's "
                    + ENGINE_MAX_KBPS / 1000 + " Mbps";
        }
        if (in.adapterMbps > 0 && l.floorKbps > linkShareKbps(in.adapterMbps)) {
            return "floor " + l.floorKbps / 1000 + " Mbps is too much for a " + in.adapterMbps + " Mbps network port";
        }
        long p95 = in.decode.p95Us(tier);
        if (!decodeFits(tier, p95, fps)) {
            return p95 <= 0 ? "decode not measured or failed"
                    : String.format(Locale.ROOT, "decode p95 %.1f ms is over %.1f ms at %d fps",
                    p95 / 1000.0, 1000.0 / fps * DECODE_SHARE_LARGE, fps);
        }
        if (in.auto) {
            if (in.displayWidth > 0 && in.displayHeight > 0) {
                int dl = Math.max(in.displayWidth, in.displayHeight), ds = Math.min(in.displayWidth, in.displayHeight);
                int sl = Math.max(w, h), ss = Math.min(w, h);
                if (sl > dl || ss > ds) return "display is " + dl + "x" + ds;
            }
            if (in.blocks.blocked(tier)) return "failed on this network recently";
            if (!linkFits(tier, fps, in.linkMbps)) {
                return "the network test measured " + in.linkMbps + " Mbps, it needs " + linkNeededMbps(tier, fps);
            }
        }
        return null;
    }

    private static void note(StringBuilder sb, String s) {
        if (sb.length() > 0) sb.append("; ");
        sb.append(s);
    }

    public static Tier fallbackStep(Tier tier, boolean decodeBound) {
        if (tier == null || tier == Tier.P1080) return null;
        return decodeBound ? tier.lower() : Tier.P1080;
    }

    public static java.util.List<Tier> blockAfterFailure(Tier tier, boolean decodeBound) {
        java.util.List<Tier> out = new java.util.ArrayList<>();
        if (tier == null || tier == Tier.P1080) return out;
        if (decodeBound) {
            out.add(tier);
            return out;
        }
        for (Tier t = tier; t != null && t != Tier.P1080; t = t.lower()) out.add(t);
        return out;
    }

    public static int bestFps(Tier tier, DecodeTimes decode) {
        for (int fps : new int[]{60, 30}) {
            if (limits(tier, fps).feasible() && decodeFits(tier, decode.p95Us(tier), fps)) return fps;
        }
        return 0;
    }
}

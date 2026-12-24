package ca.pyrovision.tv.pyrowave;

import ca.pyrovision.tv.netcheck.NetTest;

public final class CodecPlanner {
    public static final String PREF_AUTO = "auto";
    public static final String PREF_HEVC = "forceh265";
    public static final String PREF_H264 = "neverh265";
    public static final String PREF_AV1 = "forceav1";
    public static final String PREF_PYROWAVE = "pyrowave";

    public static final int PYROWAVE_START_KBPS = PyroModes.START_1080P_KBPS;
    public static final int PYROWAVE_FLOOR_KBPS = PyroModes.FLOOR_1080P_KBPS;
    public static final int PYROWAVE_MAX_1080P_KBPS = PyroModes.MAX_1080P60_KBPS;

    public static final int LINK_CLAIM_FAST_MBPS = 600;
    public static final int LINK_CLAIM_SAFE_MBPS = 300;
    public static final int FAST_PACING_UP_TO_KBPS = 120_000;
    public static final int LINK_CLAIM_LARGE_MBPS = 1000;
    public static final int GIGABIT_CLEAN_MBPS = 800;

    public enum Codec { HEVC, H264, AV1, AUTO_MOONLIGHT, PYROWAVE }

    public static String label(Codec c) {
        switch (c) {
            case AV1: return "AV1";
            case H264: return "H.264";
            case PYROWAVE: return "PyroWave";
            default: return "HEVC";
        }
    }

    public static String announced(Codec c) {
        return c == Codec.H264 ? null : label(c);
    }

    public enum SizePick {
        NONE,
        NEW,
        KEPT,
        LOWERED;

        public static SizePick of(String name) {
            for (SizePick p : values()) {
                if (p.name().equals(name)) return p;
            }
            return NONE;
        }

        public SizePick afterRestart() {
            return this == NEW ? KEPT : this;
        }
    }

    /** The size and frame rate a stream is asked for. */
    public static final class Ask {
        public final int width, height, fps;
        public final boolean fpsFree;
        public final SizePick pick;

        public Ask(int width, int height, int fps, boolean fpsFree, SizePick pick) {
            this.width = width;
            this.height = height;
            this.fps = fps;
            this.fpsFree = fpsFree;
            this.pick = pick;
        }
    }

    public static final class Inputs implements Cloneable {
        public String preference = PREF_AUTO;
        // preference is the fallback's format after a fallback; this is about the one in Settings
        public boolean named;
        public boolean capable;
        public boolean ethernet;
        public boolean blockedHere;
        public boolean blockedOnPc;
        public boolean hostLacksPyroWave;
        public boolean desktopSource;
        public boolean desktopPyroWave;
        public int width = 1920, height = 1080, fps = 60;
        public boolean fpsFree;
        public SizePick sizePick = SizePick.NONE;
        // What a source change goes back to: the saved size and rate, without a card's
        public Ask fresh;
        public int displayWidth, displayHeight;
        public PyroModes.DecodeTimes decode = PyroModes.DecodeTimes.NONE;
        public DecodePath decodePath;
        public PyroModes.Blocks tierBlocks = PyroModes.Blocks.NONE;
        public int learnedCeilingKbps;
        public java.util.function.ToIntFunction<PyroModes.Tier> learnedCeilings;
        public int learnedPaceMbps;
        public int measuredLinkMbps;
        public int passedLinkMbps;
        public int adapterMbps;
        public boolean hostHevc = true;
        public boolean deviceHevc = true;

        public Inputs copy() {
            try {
                return (Inputs) super.clone();
            } catch (CloneNotSupportedException e) {
                throw new AssertionError(e);
            }
        }

        public Ask fresh() {
            return fresh != null ? fresh : new Ask(width, height, fps, fpsFree, sizePick);
        }

        public Inputs asking(Ask a) {
            Inputs in = copy();
            in.width = a.width;
            in.height = a.height;
            in.fps = a.fps;
            in.fpsFree = a.fpsFree;
            in.sizePick = a.pick;
            return in;
        }
    }

    public static final class Plan {
        public final Codec codec;
        public final Codec fallback;
        public final String reason;
        public final int linkClaimMbps;
        public final int paceMbps;
        public final int maxKbps, startKbps, floorKbps;
        public final PyroModes.Tier tier;
        public final int width, height, fps;
        public final String stepDown;
        public final boolean offForSize;
        public final DecodePath decodePath;

        Plan(Codec codec, String reason, int linkClaimMbps, int paceMbps, int maxKbps) {
            this(codec, codec, reason, linkClaimMbps, paceMbps, maxKbps, 0, 0, null, 0, 0, 0, null, null, false);
        }

        Plan(Codec codec, Codec fallback, String reason, int linkClaimMbps, int paceMbps, int maxKbps,
             int startKbps, int floorKbps, PyroModes.Tier tier, int width, int height, int fps, String stepDown,
             DecodePath decodePath, boolean offForSize) {
            this.decodePath = decodePath;
            this.codec = codec;
            this.fallback = fallback;
            this.reason = reason;
            this.linkClaimMbps = linkClaimMbps;
            this.paceMbps = paceMbps;
            this.maxKbps = maxKbps;
            this.startKbps = startKbps;
            this.floorKbps = floorKbps;
            this.tier = tier;
            this.width = width;
            this.height = height;
            this.fps = fps;
            this.stepDown = stepDown;
            this.offForSize = offForSize;
        }

        public boolean pyrowave() {
            return codec == Codec.PYROWAVE;
        }

        public String fallbackPreference() {
            return fallback == Codec.H264 ? PREF_H264 : PREF_HEVC;
        }

        @Override
        public String toString() {
            return codec + " (" + reason + ")" + (pyrowave() ? " (else " + fallback + ") at " + width + "x" + height + "@" + fps
                    + (stepDown != null ? " (stepped down: " + stepDown + ")" : "")
                    + ", link claim " + linkClaimMbps + " Mbps" + (paceMbps > 0 ? ", pace " + paceMbps + " Mbps" : "")
                    + ", start " + startKbps + ", floor " + floorKbps + ", max " + maxKbps + " kbps" : "");
        }
    }

    private CodecPlanner() {}

    public static Plan plan(Inputs in) {
        String pref = in.preference == null ? PREF_AUTO : in.preference;
        switch (pref) {
            case PREF_PYROWAVE:
                if (!in.capable) return withoutPyroWave(in, "PyroWave chosen, but this device can't decode it");
                if (in.hostLacksPyroWave) return withoutPyroWave(in, "PyroWave chosen, but the PC doesn't offer it");
                return pyrowave(in, false, in.ethernet ? "chosen in Settings" : "chosen in Settings (not on Ethernet)");
            case PREF_HEVC:
                return new Plan(Codec.HEVC, "chosen in Settings", 0, 0, 0);
            case PREF_H264:
                return new Plan(Codec.H264, "chosen in Settings", 0, 0, 0);
            case PREF_AV1:
                return new Plan(Codec.AV1, "chosen in Settings", 0, 0, 0);
            case PREF_AUTO:
            default:
                if (!in.capable) return withoutPyroWave(in, "Auto: this device can't decode PyroWave");
                if (in.hostLacksPyroWave) return withoutPyroWave(in, "Auto: the PC doesn't offer PyroWave");
                if (in.desktopSource && !in.desktopPyroWave) {
                    return withoutPyroWave(in, "Auto: PyroWave is for programs and games, not a whole display");
                }
                if (!in.ethernet) return withoutPyroWave(in, "Auto: PyroWave needs wired Ethernet");
                if (in.blockedHere) return withoutPyroWave(in, "Auto: PyroWave failed on this network recently");
                if (in.blockedOnPc) {
                    return withoutPyroWave(in, "Auto: the PC's PyroWave bitstream differed recently");
                }
                if (!PyroModes.linkFits(PyroModes.Tier.P1080, in.fps, in.measuredLinkMbps)) {
                    return withoutPyroWave(in, "Auto: the network test measured " + in.measuredLinkMbps
                            + " Mbps, PyroWave needs " + PyroModes.linkNeededMbps(PyroModes.Tier.P1080, in.fps));
                }
                return pyrowave(in, true, in.desktopSource
                        ? "Auto: a whole display, as HEVC didn't fit in the PC's graphics memory"
                        : "Auto: Ethernet and a capable GPU");
        }
    }

    public static boolean auto(String preference) {
        if (preference == null) return true;
        switch (preference) {
            case PREF_PYROWAVE:
            case PREF_HEVC:
            case PREF_H264:
            case PREF_AV1:
                return false;
            default:
                return true;
        }
    }

    public static Codec autoCodec(Inputs in) {
        return in.hostHevc && in.deviceHevc ? Codec.HEVC : Codec.H264;
    }

    private static Plan withoutPyroWave(Inputs in, String why) {
        return withoutPyroWave(in, why, false);
    }

    private static Plan withoutPyroWave(Inputs in, String why, boolean offForSize) {
        Codec c = autoCodec(in);
        return new Plan(c, c, c == Codec.H264 ? why + "; H.264: HEVC doesn't work on both ends" : why, 0, 0, 0,
                0, 0, null, 0, 0, 0, null, null, offForSize);
    }

    private static Plan pyrowave(Inputs in, boolean auto, String reason) {
        PyroModes.Inputs m = new PyroModes.Inputs();
        m.width = in.width;
        m.height = in.height;
        m.fps = in.fps;
        m.auto = auto;
        m.displayWidth = in.displayWidth;
        m.displayHeight = in.displayHeight;
        m.decode = in.decode != null ? in.decode : PyroModes.DecodeTimes.NONE;
        m.blocks = in.tierBlocks != null ? in.tierBlocks : PyroModes.Blocks.NONE;
        m.linkMbps = Math.max(0, in.measuredLinkMbps);
        m.adapterMbps = in.adapterMbps;
        PyroModes.Choice size = PyroModes.choose(m);
        if (!auto && in.sizePick != SizePick.NONE && in.fpsFree) {
            // A named format stays, so the frame rate nobody chose gives way
            for (int slower : new int[]{60, 30}) {
                if (size.stepDown == null || slower >= in.fps) continue;
                m.fps = slower;
                size = PyroModes.choose(m);
            }
            if (size.stepDown != null) {
                m.fps = in.fps;
                size = PyroModes.choose(m);
            }
        }
        if (auto && !in.desktopPyroWave) {
            if (in.sizePick == SizePick.LOWERED) {
                return withoutPyroWave(in, "lowered from a picked size PyroWave couldn't carry", true);
            }
            if (in.sizePick != SizePick.NONE && size.stepDown != null) {
                return withoutPyroWave(in, "size or frame rate picked in the menu; PyroWave " + size.stepDown, true);
            }
        }
        PyroModes.Limits limits = PyroModes.limits(size.tier, m.fps);
        int max = limits.maxKbps;
        int claim;
        if (size.tier == PyroModes.Tier.P1080) {
            int learned = in.learnedCeilings != null ? in.learnedCeilings.applyAsInt(size.tier) : in.learnedCeilingKbps;
            int expected = Math.max(PYROWAVE_START_KBPS, Math.min(max, learned));
            claim = expected <= FAST_PACING_UP_TO_KBPS ? LINK_CLAIM_FAST_MBPS : LINK_CLAIM_SAFE_MBPS;
            if (in.passedLinkMbps >= GIGABIT_CLEAN_MBPS) claim = Math.max(claim, in.passedLinkMbps);
        } else {
            claim = LINK_CLAIM_LARGE_MBPS;
        }
        if (in.measuredLinkMbps > 0) claim = Math.min(claim, in.measuredLinkMbps);
        if (in.adapterMbps > 0) claim = Math.min(claim, in.adapterMbps);
        max = Math.max(limits.floorKbps, Math.min(max, claim * 1000 * 8 / 10));
        if (in.learnedPaceMbps > 0) {
            max = Math.max(limits.floorKbps, Math.min(max, in.learnedPaceMbps * 1000 * 8 / 10));
        }
        int start = Math.min(limits.startKbps, max);
        return new Plan(Codec.PYROWAVE, autoCodec(in), reason, claim, Math.max(0, in.learnedPaceMbps), max, start,
                limits.floorKbps, size.tier, size.width, size.height, m.fps, size.stepDown, in.decodePath, false);
    }

    public static int maxKbps(int width, int height, int fps) {
        PyroModes.Tier t = PyroModes.tierFor(width, height);
        return PyroModes.limits(t != null ? t : PyroModes.Tier.P2160, fps).maxKbps;
    }

    public static int passedLinkMbps(NetTest.Result r) {
        if (r == null || r.transport != NetTest.Transport.ETHERNET || !r.atLeast || r.hostLimited
                || r.steps.isEmpty()) {
            return 0;
        }
        NetTest.Step last = r.steps.get(r.steps.size() - 1);
        boolean topClean = last.outcome == NetTest.Outcome.CLEAN && last.offeredMbps == r.cleanMbps;
        return topClean && r.cleanMbps >= GIGABIT_CLEAN_MBPS ? r.cleanMbps : 0;
    }

    public static int withPlannedFormats(Plan plan, int decoderFormats) {
        Codec base = plan.pyrowave() ? plan.fallback : plan.codec;
        int f = decoderFormats;
        if (base != Codec.AV1) f &= ~VIDEO_FORMAT_MASK_AV1;
        if (base == Codec.H264) f &= ~VIDEO_FORMAT_MASK_H265;
        return plan.pyrowave() ? f | VIDEO_FORMAT_PYROWAVE : f & ~VIDEO_FORMAT_MASK_PYROWAVE;
    }

    public static boolean hostLacksPyroWave(long serverCodecModes) {
        return serverCodecModes >= 0 && (serverCodecModes & SCM_PYROWAVE) == 0;
    }

    public static void hostCodecs(Inputs in, long serverCodecModes) {
        in.hostLacksPyroWave = hostLacksPyroWave(serverCodecModes);
        boolean known = serverCodecModes > 0;
        in.hostHevc = !known || (serverCodecModes & SCM_MASK_HEVC) != 0;
    }

    static final int VIDEO_FORMAT_PYROWAVE = 0x010000;
    static final int VIDEO_FORMAT_MASK_PYROWAVE = 0x0F0000;
    static final int VIDEO_FORMAT_MASK_H265 = 0x0F00;
    static final int VIDEO_FORMAT_MASK_AV1 = 0xF000;
    static final long SCM_PYROWAVE = 0x00800000L;
    static final long SCM_MASK_HEVC = 0x00000100L | 0x00000200L | 0x00080000L | 0x00100000L;
}

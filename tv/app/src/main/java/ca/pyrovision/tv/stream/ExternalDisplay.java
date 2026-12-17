package ca.pyrovision.tv.stream;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

public final class ExternalDisplay {
    private ExternalDisplay() {}

    public static final String PREF_KEY = "pyro_play_on_tv";
    public static final boolean PREF_DEFAULT = true;

    public static final int FLAG_SECURE = 1 << 1;
    public static final int FLAG_PRIVATE = 1 << 2;
    public static final int FLAG_PRESENTATION = 1 << 3;
    public static final int STATE_ON = 2;

    public static final class Info {
        public int id;
        public String name = "";
        public boolean isDefault;
        public int flags;
        public int state = STATE_ON;
        public String type;
        public final List<DisplayModes.Mode> modes = new ArrayList<>();
        public DisplayModes.Mode current;

        public boolean presentation() { return (flags & FLAG_PRESENTATION) != 0; }
        public boolean isPrivate() { return (flags & FLAG_PRIVATE) != 0; }
        public boolean secure() { return (flags & FLAG_SECURE) != 0; }

        long largestArea() {
            long a = 0;
            for (DisplayModes.Mode m : modes) a = Math.max(a, (long) m.width * m.height);
            return a;
        }

        @Override
        public String toString() {
            return String.format(Locale.ROOT, "%d \"%s\" %s%s%s, now %s, modes %s", id, name, type,
                    presentation() ? " presentation" : "", secure() ? " secure" : "", current, modes);
        }
    }

    public static final class Inputs {
        public boolean settingOn = PREF_DEFAULT;
        public boolean television;
        public boolean lostTvThisSession;
        public boolean allowOverlay;
        public final List<Info> displays = new ArrayList<>();
    }

    public static final class Decision {
        public final boolean external;
        public final Info display;
        public final String reason;

        Decision(boolean external, Info display, String reason) {
            this.external = external;
            this.display = display;
            this.reason = reason;
        }

        @Override
        public String toString() {
            return external ? "play on the TV: display " + display + " (" + reason + ")"
                    : "play on this screen (" + reason + ")";
        }
    }

    static Decision phone(String reason) {
        return new Decision(false, null, reason);
    }

    public static Decision decide(Inputs in) {
        if (in.television) return phone("a TV device");
        Info best = null;
        List<String> skipped = new ArrayList<>();
        for (Info d : in.displays) {
            if (d.isDefault) continue;
            String why = unusable(d, in.allowOverlay);
            if (why != null) {
                skipped.add(d.id + " " + why);
                continue;
            }
            if (best == null || d.largestArea() > best.largestArea()) best = d;
        }
        String skippedText = skipped.isEmpty() ? "" : "; skipped " + skipped;
        if (best == null) return phone("no external display" + skippedText);
        if (!in.settingOn) return phone("setting off, display " + best.id + " mirrors" + skippedText);
        if (in.lostTvThisSession) return phone("the TV was unplugged during this session" + skippedText);
        return new Decision(true, best, "wired " + best.type + skippedText);
    }

    static String unusable(Info d, boolean allowOverlay) {
        if (!d.presentation()) return "not a presentation display";
        if (d.isPrivate()) return "private";
        if (d.state != STATE_ON) return "not on";
        if (d.modes.isEmpty()) return "no modes";
        if ("EXTERNAL".equals(d.type)) return null;
        if ("OVERLAY".equals(d.type) && allowOverlay) return null;
        return "type " + d.type;
    }

    public static String typeFromDescription(String description) {
        if (description == null) return null;
        int i = description.indexOf(", type ");
        if (i < 0) return null;
        int start = i + 7, end = start;
        while (end < description.length() && Character.isLetter(description.charAt(end))) end++;
        return end > start ? description.substring(start, end).toUpperCase(Locale.ROOT) : null;
    }

    static boolean goodRate(float hz, int fps) {
        int r = Math.round(hz);
        return fps > 0 && r >= fps && r % fps <= 1;
    }

    static boolean exact(float hz) {
        return Math.abs(hz - Math.round(hz)) < 0.02f;
    }

    public static DisplayModes.Mode chooseMode(List<DisplayModes.Mode> modes, int fps, boolean preferHighest) {
        DisplayModes.Mode best = null;
        boolean bestGood = false;
        for (DisplayModes.Mode m : modes) {
            if (m.width > 4096) continue;
            boolean good = goodRate(m.hz, fps);
            if (best == null || better(m, good, best, bestGood, preferHighest)) {
                best = m;
                bestGood = good;
            }
        }
        return best;
    }

    private static boolean better(DisplayModes.Mode m, boolean good, DisplayModes.Mode b, boolean bGood,
                                  boolean preferHighest) {
        if (good != bGood) return good;
        long am = (long) m.width * m.height, ab = (long) b.width * b.height;
        if (am != ab) return am > ab;
        int rm = Math.round(m.hz), rb = Math.round(b.hz);
        if (rm != rb) return (preferHighest || !good) ? rm > rb : rm < rb;
        return exact(m.hz) && !exact(b.hz);
    }

    public static int[] planningSize(Info tv, int fps) {
        DisplayModes.Mode m = tv != null ? chooseMode(tv.modes, fps, true) : null;
        if (m == null) return new int[]{0, 0};
        return new int[]{Math.max(m.width, m.height), Math.min(m.width, m.height)};
    }

    public static int[] streamSize(int width, int height, boolean nativeSetting, DisplayModes.Mode tvMode) {
        if (!nativeSetting || tvMode == null) return new int[]{width, height};
        int w = Math.max(tvMode.width, tvMode.height), h = Math.min(tvMode.width, tvMode.height);
        if (w > 3840 || h > 2160) {
            w = 3840;
            h = 2160;
        }
        return new int[]{w, h};
    }
}

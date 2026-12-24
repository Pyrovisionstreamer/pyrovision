package ca.pyrovision.tv.stream;

import ca.pyrovision.tv.settings.Prefs;

public final class LinkModes {
    private LinkModes() {}

    public static final String AUTO = "auto";
    public static final int FLOOR_FPS = 60;
    public static final int FLOOR_HEIGHT = 1080;
    public static final long CLIMB_AFTER_CLEAN_MS = 600_000;
    static final int CLIMB_MAX_DOUBLINGS = 5;
    public static final long POPUP_EVERY_MS = 600_000;
    public static final double CHANGE_FRACTION = 0.25;
    static final int MIN_START_KBPS = 10000;

    public static final class Mode {
        public final int width, height, fps;

        public Mode(int width, int height, int fps) {
            this.width = width;
            this.height = height;
            this.fps = fps;
        }

        public long pixelRate() {
            return (long) width * height * fps;
        }

        public String size() {
            return height == 2160 ? "4K" : height + "p";
        }

        public String label() {
            return size() + " · " + fps + " fps";
        }

        public String shortLabel() {
            return size() + fps;
        }

        public String wire() {
            return width + "x" + height + "x" + fps;
        }

        public static Mode parse(String s) {
            if (s == null) return null;
            String[] p = s.split("x");
            if (p.length != 3) return null;
            try {
                Mode m = new Mode(Integer.parseInt(p[0]), Integer.parseInt(p[1]), Integer.parseInt(p[2]));
                return m.width > 0 && m.height > 0 && m.fps > 0 ? m : null;
            } catch (NumberFormatException e) {
                return null;
            }
        }

        @Override
        public boolean equals(Object o) {
            return o instanceof Mode && ((Mode) o).width == width && ((Mode) o).height == height && ((Mode) o).fps == fps;
        }

        @Override
        public int hashCode() {
            return (width * 31 + height) * 31 + fps;
        }

        @Override
        public String toString() {
            return width + "x" + height + "@" + fps;
        }
    }

    public static final Mode DEFAULT = new Mode(1920, 1080, 60);

    static final long[][] TABLE = {
            {180, 0},
            {90, 3840L * 2160 * 60},
            {45, 2560L * 1440 * 60},
            {0, 1920L * 1080 * 60},
    };

    public static long maxPixelRate(int linkMbps) {
        if (linkMbps <= 0) return 0;
        return TABLE[row(linkMbps)][1];
    }

    static int row(int linkMbps) {
        if (linkMbps <= 0) return 0;
        for (int i = 0; i < TABLE.length; i++) {
            if (linkMbps >= TABLE[i][0]) return i;
        }
        return TABLE.length - 1;
    }

    static boolean fits(Mode m, long max) {
        return max == 0 || m.pixelRate() <= max;
    }

    static Mode atHeight(Mode m, int h, int fps) {
        int w = (int) Math.round((double) m.width * h / m.height) & ~1;
        return new Mode(w, h, fps);
    }

    public static Mode recommend(Mode top, int linkMbps) {
        return recommend(top, linkMbps, true, true);
    }

    public static Mode recommend(Mode top, int linkMbps, boolean fpsFree, boolean sizeFree) {
        long max = maxPixelRate(linkMbps);
        if (fits(top, max)) return top;
        int fps = top.fps;
        if (fpsFree && top.fps > FLOOR_FPS) {
            for (int f : new int[]{120, 90}) {
                if (f < top.fps && f > FLOOR_FPS && fits(new Mode(top.width, top.height, f), max)) {
                    return new Mode(top.width, top.height, f);
                }
            }
            fps = FLOOR_FPS;
        }
        Mode m = new Mode(top.width, top.height, fps);
        if (fits(m, max) || !sizeFree) return m;
        for (int h : new int[]{2160, 1440, 1080}) {
            if (h >= top.height) continue;
            Mode smaller = atHeight(top, h, fps);
            if (fits(smaller, max) || h <= FLOOR_HEIGHT) return smaller;
        }
        return m;
    }

    public static int recommendedStartKbps(int linkMbps, int defaultKbps, Mode mode) {
        if (linkMbps <= 0 || row(linkMbps) < TABLE.length - 1) return defaultKbps;
        if (mode != null && (mode.height > FLOOR_HEIGHT || mode.fps > FLOOR_FPS)) return defaultKbps;
        int share = (int) (linkMbps * 1000L * 6 / 10) / 1000 * 1000;
        return Math.min(defaultKbps, Math.max(MIN_START_KBPS, share));
    }

    public static int testLinkMbps(boolean ethernet, boolean atLeast, int measuredMbps) {
        if (ethernet) return atLeast ? 0 : Math.max(1, measuredMbps);
        return Math.max(1, measuredMbps);
    }

    public static boolean changedALot(int storedMbps, int newMbps) {
        if (storedMbps < 0) return true;
        if (storedMbps == 0 || newMbps <= 0) return (storedMbps == 0) != (newMbps <= 0);
        if (Math.abs(newMbps - storedMbps) > storedMbps * CHANGE_FRACTION) return true;
        return row(storedMbps) != row(newMbps);
    }

    public static Mode stepDown(Mode cur) {
        return stepDown(cur, true, true);
    }

    public static Mode stepDown(Mode cur, boolean fpsFree, boolean sizeFree) {
        if (fpsFree && cur.fps > FLOOR_FPS) return new Mode(cur.width, cur.height, FLOOR_FPS);
        if (sizeFree) {
            for (int h : new int[]{1440, 1080}) {
                if (h < cur.height) return atHeight(cur, h, cur.fps);
            }
        }
        return null;
    }

    public static Mode stepUp(Mode cur, Mode ceiling) {
        Mode up = null;
        if (cur.height < ceiling.height) {
            for (int h : new int[]{1440, 2160}) {
                if (h > cur.height && h <= ceiling.height) {
                    up = atHeight(cur, h, cur.fps);
                    break;
                }
            }
            if (up == null) up = atHeight(cur, ceiling.height, cur.fps);
        } else if (cur.fps < ceiling.fps) {
            up = new Mode(cur.width, cur.height, ceiling.fps);
        }
        if (up != null && up.pixelRate() > ceiling.pixelRate()) return ceiling;
        return up;
    }

    public static Mode min(Mode a, Mode b) {
        if (a == null) return b;
        if (b == null) return a;
        return b.pixelRate() < a.pixelRate() ? b : a;
    }

    public static int hintKbps(int currentKbps, Mode from, Mode to, int defaultKbps) {
        if (currentKbps <= 0 || from == null || to == null || from.pixelRate() <= 0) return 0;
        long scaled = currentKbps * to.pixelRate() / from.pixelRate();
        int kbps = (int) Math.max(MIN_START_KBPS, Math.min(defaultKbps, scaled));
        return Math.round(kbps / 500f) * 500;
    }

    public static boolean popupAllowed(long lastShownMs, long nowMs) {
        return lastShownMs <= 0 || nowMs - lastShownMs >= POPUP_EVERY_MS || nowMs < lastShownMs;
    }

    public static long climbWaitMs(int failedClimbs) {
        return CLIMB_AFTER_CLEAN_MS << Math.max(0, Math.min(failedClimbs, CLIMB_MAX_DOUBLINGS));
    }

    public static final class Inputs {
        public Mode configured = DEFAULT;
        public boolean autoSize, autoFps;
        public Mode deviceTop;
        /** An automatic frame rate at a chosen size, which the decoder decides; 0 without one. */
        public int fpsAtSize;
        public int linkMbps = -1;
        public Mode lowered;
        public Mode requested;
        public boolean requestedFpsFree;
    }

    public static final class Choice {
        public final Mode mode;
        public final Mode ceiling;
        public final boolean lowered;

        Choice(Mode mode, Mode ceiling, boolean lowered) {
            this.mode = mode;
            this.ceiling = ceiling;
            this.lowered = lowered;
        }
    }

    public static Choice choose(Inputs in) {
        Mode device = in.deviceTop != null ? in.deviceTop : DEFAULT;
        if (in.linkMbps < 0) device = min(device, DEFAULT);
        Mode top = new Mode(in.autoSize ? device.width : in.configured.width,
                in.autoSize ? device.height : in.configured.height,
                !in.autoFps ? in.configured.fps : in.fpsAtSize > 0 ? in.fpsAtSize : device.fps);
        Mode ceiling = in.linkMbps >= 0 ? recommend(top, in.linkMbps, in.autoFps, in.autoSize) : top;
        if (in.requested != null) {
            Mode requested = in.requestedFpsFree && in.linkMbps >= 0
                    ? recommend(in.requested, in.linkMbps, true, false) : in.requested;
            return new Choice(requested, ceiling, requested.pixelRate() < ceiling.pixelRate());
        }
        Mode mode = ceiling;
        if (in.lowered != null) {
            int w = mode.width, h = mode.height, f = mode.fps;
            if (in.autoSize && in.lowered.height < h) {
                Mode smaller = atHeight(mode, in.lowered.height, f);
                w = smaller.width;
                h = smaller.height;
            }
            if (in.autoFps && in.lowered.fps < f) f = in.lowered.fps;
            mode = new Mode(w, h, f);
        }
        return new Choice(mode, ceiling, mode.pixelRate() < ceiling.pixelRate());
    }

    /** What an automatic size gives beside the saved frame rate. Sets the rows of {@code in}. */
    public static Mode automaticSize(Inputs in, String savedFps) {
        in.autoSize = true;
        in.autoFps = AUTO.equals(savedFps);
        if (!in.autoFps) in.configured = new Mode(DEFAULT.width, DEFAULT.height, Integer.parseInt(savedFps));
        return choose(in).mode;
    }

    /** What an automatic frame rate gives beside the saved size. Sets the rows of {@code in}. */
    public static Mode automaticFps(Inputs in, String savedSize) {
        in.autoFps = true;
        in.autoSize = AUTO.equals(savedSize);
        if (!in.autoSize) {
            String[] wh = savedSize.split("x");
            in.configured = new Mode(Integer.parseInt(wh[0]), Integer.parseInt(wh[1]), DEFAULT.fps);
        }
        return choose(in).mode;
    }

    /** Whether the measured link or an earlier step-down gives a smaller mode than without them. */
    static boolean linkLimits(Inputs in) {
        Inputs free = new Inputs();
        free.configured = in.configured;
        free.autoSize = in.autoSize;
        free.autoFps = in.autoFps;
        free.deviceTop = in.deviceTop;
        free.fpsAtSize = in.fpsAtSize;
        free.linkMbps = Math.min(in.linkMbps, 0);
        free.requested = in.requested;
        free.requestedFpsFree = in.requestedFpsFree;
        return choose(in).mode.pixelRate() < choose(free).mode.pixelRate();
    }

    public static Mode atFps(Mode m, java.util.function.Predicate<Mode> decodes) {
        if (decodes.test(m)) return m;
        for (int fps : new int[]{90, 60, 30}) {
            Mode slower = new Mode(m.width, m.height, fps);
            if (fps < m.fps && decodes.test(slower)) return slower;
        }
        return m;
    }

    /** The frame rates to choose from on a screen; 0 Hz is an unknown one. */
    public static java.util.Set<Integer> frameRates(float maxHz, boolean unlocked) {
        java.util.Set<Integer> rates = new java.util.LinkedHashSet<>(java.util.Arrays.asList(30, 60));
        boolean all = unlocked || maxHz <= 0;
        if (all || maxHz >= 88) rates.add(90);
        if (all || maxHz >= 118) rates.add(120);
        if (maxHz > 0) rates.add(Math.round(maxHz));
        return rates;
    }

    public static Mode deviceTop(int panelLong, int panelShort, float maxHz) {
        int fps = maxHz >= 118 ? 120 : 60;
        if (panelLong >= 3840 && panelShort >= 2160) return new Mode(3840, 2160, fps);
        if (panelLong >= 2560 && panelShort >= 1440) return new Mode(2560, 1440, fps);
        return new Mode(1920, 1080, fps);
    }

    public static final String AUTO_MIGRATED_PREF = "pyro_mode_auto_migrated";
    public static final String USER_CHOSE_PREF = "pyro_mode_user_chosen";

    public static String[] migrateToAuto(boolean migrated, boolean userChose, String resolution, String fps) {
        if (migrated || userChose) return new String[]{resolution, fps};
        return new String[]{AUTO, AUTO};
    }

    public static final class Store {
        public static final String FILE = "pyro_link_modes";
        static final long CLIMB_FAILS_WITHIN_MS = 86_400_000L;
        private final Prefs prefs;

        public Store(Prefs prefs) {
            this.prefs = prefs;
        }

        public int recommendationMbps(String key) {
            return prefs.getInt("rec." + key, -1);
        }

        public boolean onNetworkTest(String key, int limitMbps) {
            if (!changedALot(recommendationMbps(key), Math.max(0, limitMbps))) return false;
            prefs.putInt("rec." + key, Math.max(0, limitMbps));
            prefs.remove("low." + key);
            prefs.remove("fails." + key);
            prefs.remove("climbed." + key);
            return true;
        }

        public void followAdapter(String key, int linkMbps) {
            if (linkMbps <= 0) return;
            int rec = recommendationMbps(key);
            if (rec < 0 || row(rec) != row(linkMbps)) prefs.putInt("rec." + key, linkMbps);
        }

        public Mode lowered(String key) {
            String v = prefs.getString("low." + key, null);
            if (v == null) return null;
            int at = v.indexOf('@');
            int epoch = at < 0 ? 0 : parseInt(v.substring(at + 1));
            if (epoch != prefs.getInt("epoch", 0)) return null;
            return Mode.parse(at < 0 ? v : v.substring(0, at));
        }

        public void lower(String key, Mode m, int hintKbps, long nowMs) {
            long climbed = parseLong(prefs.getString("climbed." + key, "0"));
            if (climbed > 0 && nowMs - climbed < CLIMB_FAILS_WITHIN_MS) {
                prefs.putInt("fails." + key, failedClimbs(key) + 1);
            }
            prefs.remove("climbed." + key);
            prefs.putString("low." + key, m.wire() + "@" + prefs.getInt("epoch", 0));
            putHint(key, hintKbps);
        }

        private void putHint(String key, int hintKbps) {
            if (hintKbps > 0) prefs.putString("hint." + key, hintKbps + "@" + prefs.getInt("epoch", 0));
        }

        public int failedClimbs(String key) {
            return prefs.getInt("fails." + key, 0);
        }

        public Mode climb(String key, Mode ceiling, int hintKbps, long nowMs) {
            Mode cur = lowered(key);
            if (cur == null) return null;
            prefs.putString("climbed." + key, Long.toString(nowMs));
            putHint(key, hintKbps);
            Mode up = stepUp(cur, ceiling);
            if (up == null || !(up.pixelRate() < ceiling.pixelRate())) {
                prefs.remove("low." + key);
                return ceiling;
            }
            prefs.putString("low." + key, up.wire() + "@" + prefs.getInt("epoch", 0));
            return up;
        }

        public int takeHint(String key) {
            String v = prefs.getString("hint." + key, null);
            if (v == null) return 0;
            prefs.remove("hint." + key);
            int at = v.indexOf('@');
            if (at < 0 || parseInt(v.substring(at + 1)) != prefs.getInt("epoch", 0)) return 0;
            return Math.max(0, parseInt(v.substring(0, at)));
        }

        public void hint(String key, int hintKbps) {
            putHint(key, hintKbps);
        }

        public void troubled(String key) {
            prefs.putInt("trouble." + key, troubleStreams(key) + 1);
        }

        public int troubleStreams(String key) {
            return prefs.getInt("trouble." + key, 0);
        }

        public void tested(String key, int adapterMbps) {
            prefs.remove("trouble." + key);
            prefs.putInt("adapter." + key, Math.max(0, adapterMbps));
        }

        public boolean adapterChanged(String key, int adapterMbps) {
            int then = prefs.getInt("adapter." + key, 0);
            return then > 0 && adapterMbps > 0 && then != adapterMbps;
        }

        public void clearAll() {
            prefs.putInt("epoch", prefs.getInt("epoch", 0) + 1);
        }

        public Mode lastMode(String key) {
            return Mode.parse(prefs.getString("last." + key, null));
        }

        public void streamed(String key, Mode m) {
            prefs.putString("last." + key, m.wire());
        }

        public long popupShownMs(String kind) {
            return parseLong(prefs.getString("popup." + kind, "0"));
        }

        public void popupShown(String kind, long nowMs) {
            prefs.putString("popup." + kind, Long.toString(nowMs));
        }

        public int move(String oldKey, String key) {
            int moved = 0;
            for (String p : new String[]{"low.", "last.", "climbed.", "hint."}) {
                moved += NetworkKey.moveString(prefs, p + oldKey, p + key);
            }
            for (String p : new String[]{"rec.", "fails."}) {
                if (!prefs.contains(p + oldKey)) continue;
                if (!prefs.contains(p + key)) prefs.putInt(p + key, prefs.getInt(p + oldKey, 0));
                prefs.remove(p + oldKey);
                moved++;
            }
            return moved;
        }

        private static int parseInt(String s) {
            try {
                return Integer.parseInt(s);
            } catch (NumberFormatException e) {
                return -1;
            }
        }

        private static long parseLong(String s) {
            try {
                return Long.parseLong(s);
            } catch (NumberFormatException e) {
                return 0;
            }
        }
    }
}

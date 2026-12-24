package ca.pyrovision.tv.pyrowave;

import ca.pyrovision.tv.settings.Prefs;

public final class ProbeStore {
    public static final String FILE = "pyro_pyrowave";
    static final String K_KEY = "key";
    static final String K_STATE = "state";
    static final String K_REASON = "reason";
    static final String K_DETAIL = "detail";
    static final String K_RENDERER = "renderer_starting";
    static final String K_RENDERER_PATH = "renderer_path";
    static final String K_STRIKE_PATH = "renderer_strike_path";
    static final String K_STRIKES = "renderer_strikes";
    static final String K_STRIKE_REASON = "renderer_strike_reason";
    static final String K_ATTEMPTS = "attempts";
    static final String K_RETRYABLE = "retryable";
    static final String K_DECODE = "decode_p95_us_";
    static final String K_OPEN = "open_";
    static final String K_REMEASURED = "remeasured";
    static final String K_SIZES_RUNNING = "sizes_running";
    static final String K_HINT = "hint";
    static final String K_PATH = "path_";
    static final String K_SKIP = "skip_path";
    static final String K_SKIP_KEY = "skip_path_key";
    static final String K_SKIP_REASON = "skip_path_reason";
    static final String SKIP_PROBE = "probe";
    static final String SKIP_STREAMS = "streams";
    static final String HINTED = "hint";
    static final String K_HANGS = "hangs";
    static final String K_CHOSEN = "decode_path";
    public static final int MAX_ATTEMPTS = 2;
    static final int MAX_REMEASURED = 3;

    static final String CHECK_UNFINISHED = "the GPU check did not finish (driver crash?)";
    static final String DIED_IN_RENDERER = "a PyroWave stream ended in the renderer";
    static final String RENDERER_FAILED = "the PyroWave renderer failed during a stream";
    static final String RENDERER_DID_NOT_START = "the PyroWave renderer could not start";
    static final String NO_REFERENCE = "no reference frame in this build";

    static final String RUNNING = "running";
    static final String PASS = "pass";
    static final String FAIL = "fail";

    public enum State { UNKNOWN, PASS, FAIL }

    public static final class Verdict {
        public final State state;
        public final String reason;
        public final String detail;
        public final boolean recheck;
        public final boolean slow;

        public boolean unfinished() {
            return state == State.UNKNOWN || CHECK_UNFINISHED.equals(reason);
        }

        /** The check passed once, then streams failed. */
        public boolean stoppedStreaming() {
            return state == State.FAIL && (DIED_IN_RENDERER.equals(reason) || RENDERER_FAILED.equals(reason)
                    || RENDERER_DID_NOT_START.equals(reason));
        }

        Verdict(State state, String reason, String detail) {
            this(state, reason, detail, false);
        }

        Verdict(State state, String reason, String detail, boolean recheck) {
            this(state, reason, detail, recheck, false);
        }

        Verdict(State state, String reason, String detail, boolean recheck, boolean slow) {
            this.state = state;
            this.reason = reason;
            this.detail = detail;
            this.recheck = recheck;
            this.slow = slow;
        }

        public boolean capable() {
            return state == State.PASS;
        }

        @Override
        public String toString() {
            return state + (reason != null ? " (" + reason + ")" : "") + (detail != null ? " [" + detail + "]" : "");
        }
    }

    private final Prefs prefs;

    public ProbeStore(Prefs prefs) {
        this.prefs = prefs;
    }

    public Verdict get(String key) {
        if (!key.equals(prefs.getString(K_KEY, null))) return new Verdict(State.UNKNOWN, null, null);
        String state = prefs.getString(K_STATE, null);
        String reason = prefs.getString(K_REASON, null);
        String detail = prefs.getString(K_DETAIL, null);
        boolean retryable = prefs.getBoolean(K_RETRYABLE, false);
        boolean again = prefs.getInt(K_ATTEMPTS, 0) < MAX_ATTEMPTS;
        if (RUNNING.equals(state)) {
            again = prefs.getInt(K_ATTEMPTS, 0) < MAX_ATTEMPTS + Math.min(1, prefs.getInt(K_HANGS, 0));
            PathChoice.Choice c = storedChoice();
            if (c == null) {
                if (again) return new Verdict(State.UNKNOWN, null, null);
                return new Verdict(State.FAIL, CHECK_UNFINISHED, detail);
            }
            state = c.path != null ? PASS : FAIL;
            reason = c.reason;
            detail = detail != null ? detail + "; " + c.summary : c.summary;
            retryable = c.retryable;
        }
        if (PASS.equals(state)) {
            boolean died = diedOnChosen();
            if (strikesOnChosen() >= MAX_ATTEMPTS) {
                if (alternative() != null) return new Verdict(State.PASS, null, detail);
                String why = died ? DIED_IN_RENDERER : prefs.getString(K_STRIKE_REASON, DIED_IN_RENDERER);
                return new Verdict(State.FAIL, why, detail, true);
            }
            return new Verdict(State.PASS, null, detail);
        }
        if (FAIL.equals(state)) {
            if ((again && retryable) || NO_REFERENCE.equals(reason)) return new Verdict(State.UNKNOWN, null, null);
            boolean renderer = RENDERER_FAILED.equals(reason) || RENDERER_DID_NOT_START.equals(reason);
            return new Verdict(State.FAIL, reason, detail, renderer || retryable, retryable && !renderer);
        }
        return new Verdict(State.UNKNOWN, null, null);
    }

    String[] nextSkip(String key) {
        boolean same = key.equals(prefs.getString(K_KEY, null));
        boolean kept = key.equals(prefs.getString(K_SKIP_KEY, null));
        String skip = kept ? prefs.getString(K_SKIP, null) : null;
        String why = kept ? skipReason() : null;
        for (DecodePath p : DecodePath.values()) {
            PathChoice.PathResult r = same ? PathChoice.PathResult.decode(prefs.getString(K_PATH + p.label, null)) : null;
            if (r != null && !r.finished) {
                skip = p.label;
                why = SKIP_PROBE;
            }
        }
        return new String[] {skip, why};
    }

    private String[] skipLeftByClear() {
        String skipKey = prefs.getString(K_SKIP_KEY, null);
        String label = prefs.getString(K_SKIP, null);
        String why = label != null ? skipReason() : null;
        if (SKIP_STREAMS.equals(why)) skipKey = label = why = null;
        String key = prefs.getString(K_KEY, null);
        for (DecodePath p : DecodePath.values()) {
            PathChoice.PathResult r = PathChoice.PathResult.decode(prefs.getString(K_PATH + p.label, null));
            if (key != null && r != null && !r.finished) {
                skipKey = key;
                label = p.label;
                why = SKIP_PROBE;
            }
        }
        return new String[] {skipKey, label, why};
    }

    String[] nextSkipAfterClear(String key) {
        String[] left = skipLeftByClear();
        return key.equals(left[0]) && left[1] != null ? new String[] {left[1], left[2]} : new String[] {null, null};
    }

    public DecodePath nextSkipPathAfterClear(String key) {
        return DecodePath.of(nextSkipAfterClear(key)[0]);
    }

    public boolean beginRun(String key, boolean fresh, java.util.function.Predicate<DecodePath> start) {
        DecodePath skip = fresh ? nextSkipPathAfterClear(key) : nextSkipPath(key);
        if (!start.test(skip)) return false;
        begin(key, fresh);
        return true;
    }

    public DecodePath nextSkipPath(String key) {
        return DecodePath.of(nextSkip(key)[0]);
    }

    public void markRunning(String key) {
        begin(key, false);
    }

    private void begin(String key, boolean fresh) {
        boolean same = !fresh && key.equals(prefs.getString(K_KEY, null));
        int attempts = same ? prefs.getInt(K_ATTEMPTS, 0) : 0;
        String[] next = fresh ? nextSkipAfterClear(key) : nextSkip(key);
        prefs.putString(K_STATE, RUNNING);
        prefs.putInt(K_ATTEMPTS, attempts + 1);
        prefs.remove(K_HINT);
        if (!same) {
            clearPaths();
            prefs.remove(K_HANGS);
        }
        if (!key.equals(prefs.getString(K_KEY, null))) prefs.remove(K_REMEASURED);
        prefs.putString(K_KEY, key);
        prefs.remove(K_RETRYABLE);
        prefs.remove(K_REASON);
        prefs.remove(K_DETAIL);
        clearRenderer();
        clearPaths();
        if (next[0] != null) setSkip(key, next[0], next[1]);
        else removeSkip();
    }

    private void setSkip(String key, String label, String why) {
        prefs.putString(K_SKIP, label);
        prefs.putString(K_SKIP_KEY, key);
        prefs.putString(K_SKIP_REASON, why);
    }

    private void removeSkip() {
        prefs.remove(K_SKIP);
        prefs.remove(K_SKIP_KEY);
        prefs.remove(K_SKIP_REASON);
    }

    public void hang(String key, int pathCode) {
        if (!running(key)) return;
        DecodePath hint = DecodePath.of(prefs.getString(K_HINT, null));
        if (pathCode == PyroWaveNative.PATH_HINT || hint == null || pathCode == hint.code) {
            prefs.putInt(K_HANGS, prefs.getInt(K_HANGS, 0) + 1);
        }
    }

    public DecodePath skipPath() {
        String key = prefs.getString(K_KEY, null);
        if (key == null || !key.equals(prefs.getString(K_SKIP_KEY, null))) return null;
        return DecodePath.of(prefs.getString(K_SKIP, null));
    }

    public void pathStarted(String key, DecodePath path) {
        if (!running(key)) return;
        prefs.putString(K_PATH + path.label, PathChoice.PathResult.started(path).encode());
    }

    public void recordPath(String key, DecodePath hint, PathChoice.PathResult result, String detail) {
        if (!running(key)) return;
        prefs.putString(K_HINT, hint.label);
        prefs.putString(K_PATH + result.path.label, result.encode());
        if (result.finished) liftProbeSkip(key, result.path);
        if (detail != null && !prefs.contains(K_DETAIL)) prefs.putString(K_DETAIL, detail);
    }

    public void liftProbeSkip(String key, DecodePath path) {
        if (key.equals(prefs.getString(K_KEY, null)) && SKIP_PROBE.equals(skipReason())
                && path.label.equals(prefs.getString(K_SKIP, null)) && key.equals(prefs.getString(K_SKIP_KEY, null))) {
            removeSkip();
        }
    }

    public PathChoice.Choice finishPaths(String key) {
        if (!running(key)) return null;
        PathChoice.Choice c = storedChoice();
        if (c == null) return null;
        String device = prefs.getString(K_DETAIL, null);
        verdict(key, c.path != null, c.reason, device != null ? device + "; " + c.summary : c.summary, c.retryable,
                c.path, false);
        return c;
    }

    public DecodePath decodePath(String key) {
        if (!get(key).capable()) return null;
        DecodePath alt = alternative();
        if (alt != null) return alt;
        return chosen();
    }

    private DecodePath chosen() {
        if (!RUNNING.equals(prefs.getString(K_STATE, null))) {
            DecodePath p = DecodePath.of(prefs.getString(K_CHOSEN, null));
            if (p != null) return p;
        }
        PathChoice.Choice c = storedChoice();
        return c != null ? c.path : null;
    }

    private DecodePath alternative() {
        if (strikesOnChosen() < MAX_ATTEMPTS) return null;
        return choiceWithout(chosen());
    }

    String streamLabel(DecodePath path) {
        if (path != null) return path.label;
        String hint = prefs.getString(K_HINT, null);
        return DecodePath.of(hint) != null ? hint : HINTED;
    }

    public static final class Snapshot {
        public final boolean capable;
        public final DecodePath path;
        public final PyroModes.DecodeTimes decode;

        Snapshot(boolean capable, DecodePath path, PyroModes.DecodeTimes decode) {
            this.capable = capable;
            this.path = path;
            this.decode = decode;
        }
    }

    public Snapshot snapshot(String key) {
        if (!get(key).capable()) return new Snapshot(false, null, PyroModes.DecodeTimes.NONE);
        DecodePath path = decodePath(key);
        if (path == null) path = DecodePath.of(prefs.getString(K_HINT, null));
        if (path == null) return new Snapshot(false, null, PyroModes.DecodeTimes.NONE);
        return new Snapshot(true, path, decodeTimes(key, path));
    }

    private String chosenLabel() {
        return streamLabel(chosen());
    }

    private boolean diedOnChosen() {
        return prefs.getBoolean(K_RENDERER, false) && chosenLabel().equals(prefs.getString(K_RENDERER_PATH, null));
    }

    private int strikesOnChosen() {
        return prefs.getInt(strikesKey(chosenLabel()), 0) + (diedOnChosen() ? 1 : 0);
    }

    static String strikesKey(String pathLabel) {
        return K_STRIKES + "_" + pathLabel;
    }

    private String skipReason() {
        return prefs.getString(K_SKIP_REASON, SKIP_STREAMS);
    }

    private void clearStrikes() {
        prefs.remove(K_STRIKES);
        prefs.remove(K_STRIKE_PATH);
        prefs.remove(K_STRIKE_REASON);
        for (DecodePath p : DecodePath.values()) prefs.remove(strikesKey(p.label));
        prefs.remove(strikesKey(HINTED));
    }

    private DecodePath choiceWithout(DecodePath dropped) {
        DecodePath hint = DecodePath.of(prefs.getString(K_HINT, null));
        if (dropped == null || hint == null || dropped == hint) return null;
        PathChoice.Choice c = storedChoice(dropped);
        return c != null && c.path != dropped ? c.path : null;
    }

    private boolean dropChosenPath(String reason) {
        DecodePath dropped = chosen();
        DecodePath next = choiceWithout(dropped);
        if (next == null) return false;
        String key = prefs.getString(K_KEY, null);
        setSkip(key, dropped.label, SKIP_STREAMS);
        prefs.putString(K_CHOSEN, next.label);
        String detail = prefs.getString(K_DETAIL, null);
        prefs.putString(K_DETAIL, (detail != null ? detail + "; " : "") + dropped.label + " path dropped after streams failed on it ("
                + reason + "), now " + next.label);
        if (RUNNING.equals(prefs.getString(K_STATE, null))) {
            verdict(key, true, null, prefs.getString(K_DETAIL, null), false, next, false);
        }
        clearStrikes();
        return true;
    }

    private boolean running(String key) {
        return key.equals(prefs.getString(K_KEY, null)) && RUNNING.equals(prefs.getString(K_STATE, null));
    }

    private PathChoice.Choice storedChoice() {
        return storedChoice(null);
    }

    private PathChoice.Choice storedChoice(DecodePath dropped) {
        DecodePath hint = DecodePath.of(prefs.getString(K_HINT, null));
        if (hint == null) return null;
        PathChoice.PathResult hinted = PathChoice.PathResult.decode(prefs.getString(K_PATH + hint.label, null));
        PathChoice.PathResult other = PathChoice.PathResult.decode(prefs.getString(K_PATH + hint.other().label, null));
        if (hinted == null) return null;
        DecodePath skip = SKIP_STREAMS.equals(skipReason()) ? skipPath() : null;
        if (other != null && (other.path == dropped || other.path == skip) && other.usable()) {
            other.correct = false;
            other.wrong = "dropped after streams failed on it";
        }
        return PathChoice.choose(hint, hinted, other);
    }

    private void clearPaths() {
        prefs.remove(K_HINT);
        prefs.remove(K_CHOSEN);
        for (DecodePath p : DecodePath.values()) prefs.remove(K_PATH + p.label);
        clearSizes();
    }

    static String sizeKey(DecodePath path, PyroModes.Tier tier) {
        return K_DECODE + path.label + "_" + tier.width + "x" + tier.height;
    }

    public void recordDecode(DecodePath path, PyroModes.Tier tier, long p95Us) {
        prefs.putInt(sizeKey(path, tier), (int) Math.max(-1, Math.min(Integer.MAX_VALUE, p95Us)));
    }

    /** Of a disturbed check only a pass counts: a slow size is measured again later. */
    void recordDecode(DecodePath path, PyroModes.Tier tier, long p95Us, boolean disturbed) {
        recordDecode(path, tier, p95Us);
        String open = K_OPEN + sizeKey(path, tier);
        if (disturbed && !PyroModes.decodeFits(tier, p95Us, 120)) prefs.putInt(open, 1);
        else prefs.remove(open);
    }

    java.util.List<PyroModes.Tier> openSizes(String key) {
        java.util.List<PyroModes.Tier> open = new java.util.ArrayList<>();
        DecodePath path = get(key).capable() ? decodePath(key) : null;
        if (path == null || prefs.getInt(K_REMEASURED, 0) >= MAX_REMEASURED) return open;
        for (PyroModes.Tier t : PyroCapability.SIZE_TESTS) {
            if (prefs.contains(K_OPEN + sizeKey(path, t))) open.add(t);
        }
        return open;
    }

    boolean slowSizeClosed(String key, int fps) {
        if (!get(key).capable()) return false;
        java.util.List<PyroModes.Tier> open = openSizes(key);
        PyroModes.DecodeTimes times = decodeTimes(key);
        for (PyroModes.Tier t : PyroCapability.SIZE_TESTS) {
            if (!open.contains(t) && !PyroModes.decodeFits(t, times.p95Us(t), fps)) return true;
        }
        return false;
    }

    /** Counted before the run, so one that crashes counts too. */
    void remeasureStarted() {
        prefs.putInt(K_REMEASURED, prefs.getInt(K_REMEASURED, 0) + 1);
    }

    public PyroModes.DecodeTimes decodeTimes(String key) {
        return decodeTimes(key, decodePath(key));
    }

    public PyroModes.DecodeTimes decodeTimes(String key, DecodePath path) {
        if (path == null || !get(key).capable()) return PyroModes.DecodeTimes.NONE;
        return tier -> tier == PyroModes.Tier.P1080 ? -1 : prefs.getInt(sizeKey(path, tier), -1);
    }

    private void clearSizes() {
        prefs.remove(K_SIZES_RUNNING);
        for (PyroModes.Tier t : PyroModes.Tier.values()) {
            prefs.remove(K_DECODE + t.width + "x" + t.height);
            for (DecodePath p : DecodePath.values()) {
                prefs.remove(sizeKey(p, t));
                prefs.remove(K_OPEN + sizeKey(p, t));
            }
        }
    }

    public void record(String key, boolean pass, String reason, String detail) {
        record(key, pass, reason, detail, false);
    }

    public void record(String key, boolean pass, String reason, String detail, boolean retryable) {
        verdict(key, pass, reason, detail, retryable, null, true);
    }

    private void verdict(String key, boolean pass, String reason, String detail, boolean retryable, DecodePath chosen,
                         boolean resetRenderer) {
        if (!key.equals(prefs.getString(K_KEY, null))) {
            prefs.remove(K_ATTEMPTS);
            clearPaths();
        } else if (NO_REFERENCE.equals(reason)) {
            prefs.putInt(K_ATTEMPTS, Math.max(0, prefs.getInt(K_ATTEMPTS, 0) - 1));
        }
        if (chosen != null) prefs.putString(K_CHOSEN, chosen.label);
        else prefs.remove(K_CHOSEN);
        if (retryable && !pass) prefs.putBoolean(K_RETRYABLE, true);
        else prefs.remove(K_RETRYABLE);
        prefs.putString(K_KEY, key);
        prefs.putString(K_STATE, pass ? PASS : FAIL);
        if (reason != null) prefs.putString(K_REASON, reason);
        else prefs.remove(K_REASON);
        if (detail != null) prefs.putString(K_DETAIL, detail);
        else prefs.remove(K_DETAIL);
        if (resetRenderer) clearRenderer();
    }

    /** A check that timed the GPU beside a stream doesn't use up its tries. */
    void slowWhileDisturbed(String key) {
        if (!key.equals(prefs.getString(K_KEY, null)) || !FAIL.equals(prefs.getString(K_STATE, null))
                || !prefs.getBoolean(K_RETRYABLE, false)
                || prefs.getInt(K_REMEASURED, 0) >= MAX_REMEASURED) return;
        remeasureStarted();
        prefs.putInt(K_ATTEMPTS, Math.max(0, Math.min(prefs.getInt(K_ATTEMPTS, 0), MAX_ATTEMPTS) - 1));
    }

    public void rendererDidNotStart(String key, DecodePath path) {
        prefs.remove(K_RENDERER);
        prefs.remove(K_RENDERER_PATH);
        if (key.equals(prefs.getString(K_KEY, null)) && get(key).capable() && !streamLabel(path).equals(chosenLabel())) {
            DecodePath hint = DecodePath.of(prefs.getString(K_HINT, null));
            if (path != null && path != hint) setSkip(key, path.label, SKIP_STREAMS);
            else strike(streamLabel(path), RENDERER_DID_NOT_START);
            return;
        }
        if (key.equals(prefs.getString(K_KEY, null)) && get(key).capable() && dropChosenPath(RENDERER_DID_NOT_START)) return;
        record(key, false, RENDERER_DID_NOT_START, null);
    }

    public void rendererStarting(DecodePath path) {
        if (prefs.getBoolean(K_RENDERER, false)) {
            strike(prefs.getString(K_RENDERER_PATH, HINTED), DIED_IN_RENDERER);
        }
        prefs.putBoolean(K_RENDERER, true);
        prefs.putString(K_RENDERER_PATH, streamLabel(path));
    }

    public void rendererStarting() {
        String key = prefs.getString(K_KEY, null);
        rendererStarting(key != null ? decodePath(key) : null);
    }

    DecodePath streamPath() {
        return prefs.getBoolean(K_RENDERER, false) ? DecodePath.of(prefs.getString(K_RENDERER_PATH, null)) : null;
    }

    public void rendererOk() {
        prefs.remove(K_RENDERER);
        prefs.remove(K_RENDERER_PATH);
    }

    public void rendererFailed(String key, DecodePath path, String reason) {
        if (!key.equals(prefs.getString(K_KEY, null))) return;
        strike(streamLabel(path), reason);
        prefs.remove(K_RENDERER);
        prefs.remove(K_RENDERER_PATH);
    }

    private void strike(String pathLabel, String reason) {
        int strikes = prefs.getInt(strikesKey(pathLabel), 0) + 1;
        prefs.putInt(strikesKey(pathLabel), strikes);
        prefs.putString(K_STRIKE_REASON, reason);
        if (strikes >= MAX_ATTEMPTS && pathLabel.equals(chosenLabel())) dropChosenPath(reason);
    }

    private void clearRenderer() {
        prefs.remove(K_RENDERER);
        prefs.remove(K_RENDERER_PATH);
        clearStrikes();
    }

    public void clear() {
        String[] left = skipLeftByClear();
        if (left[1] != null) setSkip(left[0], left[1], left[2]);
        else removeSkip();
        prefs.remove(K_KEY);
        prefs.remove(K_STATE);
        prefs.remove(K_REASON);
        prefs.remove(K_DETAIL);
        prefs.remove(K_ATTEMPTS);
        prefs.remove(K_RETRYABLE);
        prefs.remove(K_HANGS);
        clearRenderer();
        clearPaths();
    }
}

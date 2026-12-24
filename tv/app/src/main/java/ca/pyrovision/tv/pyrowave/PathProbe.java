package ca.pyrovision.tv.pyrowave;

import java.util.Locale;

public final class PathProbe {
    public interface Gpu {
        String checkReference(int path, int comparePath);

        String selfTest(int width, int height, int iterations, int path);
    }

    public interface Sink {
        void pathStarted(DecodePath path);

        void pathResult(DecodePath hint, PathChoice.PathResult result);

        boolean flush();

        void size(DecodePath path, PyroModes.Tier tier, long p95Us, String detail);

        void log(String line);
    }

    public static final class Outcome {
        public DecodePath hint;
        public PathChoice.PathResult hinted;
        public PathChoice.PathResult other;
        public String failure;
        public String device;

        public PathChoice.Choice choice() {
            return hint == null ? null : PathChoice.choose(hint, hinted, other);
        }
    }

    private final Gpu gpu;
    private final Sink sink;

    public PathProbe(Gpu gpu, Sink sink) {
        this.gpu = gpu;
        this.sink = sink;
    }

    public Outcome run(DecodePath skip) {
        Outcome out = new Outcome();
        String text = gpu.checkReference(PyroWaveNative.PATH_HINT, PyroWaveNative.PATH_NONE);
        PathChoice.RefCheck first = PathChoice.parseReference(text);
        logLines(text);
        out.device = first.device;
        if (first.placeholder) {
            out.failure = ProbeStore.NO_REFERENCE;
            return out;
        }
        if (first.badReference) {
            out.failure = "the reference frame does not decode (" + first.error + ")";
            return out;
        }
        if (first.hint == null || first.path == null) {
            out.failure = "self-test failed: " + (first.error != null ? first.error : "no decode path");
            return out;
        }
        out.hint = first.hint;
        out.hinted = finish(first.path, first);
        sink.pathResult(out.hint, out.hinted);
        if (out.hinted.usable()) sizes(out.hinted.path, PyroCapability.SIZE_TESTS);

        DecodePath other = first.path.other();
        if (other == skip) {
            sink.log("Pyrovision: PyroWave " + other.label + " path not tested: it ended an earlier check or failed in streams");
            return out;
        }
        if (!sink.flush()) {
            sink.log("Pyrovision: PyroWave " + other.label + " path not tested: the hinted path's result was not confirmed stored");
            return out;
        }
        sink.log("Pyrovision: PyroWave check: hinted results confirmed stored, testing the " + other.label + " path");
        sink.pathStarted(other);
        int compare = out.hinted.checked ? first.path.code : PyroWaveNative.PATH_NONE;
        text = gpu.checkReference(other.code, compare);
        logLines(text);
        PathChoice.RefCheck second = PathChoice.parseReference(text);
        if (second.badReference) {
            second.ok = false;
            second.error = "the decoder refused the reference bitstream";
        }
        out.other = finish(other, second);
        if (out.other.usable()) sizes(out.other.path, PyroCapability.SIZE_TESTS);
        sink.pathResult(out.hint, out.other);
        return out;
    }

    private PathChoice.PathResult finish(DecodePath path, PathChoice.RefCheck check) {
        PathChoice.PathResult r = new PathChoice.PathResult(path);
        r.finished = true;
        r.agreement = check.agreement;
        if (check.path == null) {
            r.wrong = check.error != null ? check.error : "no result";
            return r;
        }
        if (check.path != path) {
            r.wrong = "the " + check.path.label + " path ran instead";
            return r;
        }
        if (check.unmet != null) {
            r.wrong = "can't run here: " + check.unmet;
            return r;
        }
        if (!check.ok) {
            r.wrong = check.error != null ? check.error : "reference check failed";
            return r;
        }
        r.checked = true;
        r.correct = check.correct;
        r.marginDb = check.marginDb;
        if (!r.correct) {
            r.wrong = check.fail != null ? check.fail : "below the levels";
            return r;
        }
        PyroCapability.SelfTest test = PyroCapability.parseSelfTest(gpu.selfTest(PyroCapability.SELF_TEST_WIDTH,
                PyroCapability.SELF_TEST_HEIGHT, PyroCapability.SELF_TEST_ITERATIONS, path.code));
        String reason = PyroCapability.judgeSelfTest(test);
        if (reason == null && test.path != path) {
            reason = "timed the " + (test.path != null ? test.path.label : "unknown") + " path instead";
        }
        sink.log("Pyrovision: PyroWave " + path.label + " path 1080p: " + test + " (" + timingNote(test) + ")");
        r.p95Us = test.p95Us;
        r.submitP95Us = test.submitP95Us;
        r.realFrame = test.encoder;
        r.frameBytes = test.frameBytes;
        r.slow = reason;
        r.retryable = PyroCapability.isTimingFailure(test);
        return r;
    }

    static String timingNote(PyroCapability.SelfTest t) {
        return "decode timed as a stream submits it: with the conversion pass, paced at 60 fps"
                + (t.encoder ? "" : "; an empty frame, which reads below a real frame")
                + (PyroCapability.emptyFrameOnOldVulkan(t) ? ", so on Vulkan below 1.3 no size above 1080p uses it" : "")
                + (t.capped ? "; the time budget cut the timed decodes short" : "");
    }

    void sizes(DecodePath path, PyroModes.Tier... tiers) {
        for (PyroModes.Tier tier : tiers) {
            PyroCapability.SelfTest last = PyroCapability.parseSelfTest(gpu.selfTest(tier.width, tier.height,
                    PyroCapability.SELF_TEST_ITERATIONS, path.code));
            long best = PyroCapability.sizeResult(last);
            if (last.path != path || best <= 0) best = -1;
            sink.log(String.format(Locale.ROOT, "Pyrovision: PyroWave %s path %dx%d decode p95 %d us (%s; %s)", path.label,
                    tier.width, tier.height, best, last, timingNote(last)));
            String why = best > 0 ? null : last.path == path ? PyroCapability.sizeRefusal(last) : "decoded on another path";
            sink.size(path, tier, best, why != null ? why + "; " + last : String.valueOf(last));
        }
    }

    private void logLines(String text) {
        if (text != null) sink.log("Pyrovision: PyroWave reference check:\n" + text.trim());
    }
}

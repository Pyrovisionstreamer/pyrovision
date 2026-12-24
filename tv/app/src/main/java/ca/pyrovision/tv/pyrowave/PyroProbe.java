package ca.pyrovision.tv.pyrowave;

import android.annotation.SuppressLint;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;
import android.os.ResultReceiver;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;
import ca.pyrovision.tv.settings.Prefs;

public final class PyroProbe {
    private PyroProbe() {}

    private static final CheckWaiters<java.util.function.Consumer<ProbeStore.Verdict>> waiters = new CheckWaiters<>();
    private static final long RUNNING_MAX_MS = 120_000;
    private static Context appContext;
    private static int liveRun;
    private static final Runnable runningExpired = () -> {
        if (appContext != null) callWaiters(appContext, liveRun);
    };

    public static void recheck(Context context, java.util.function.Consumer<ProbeStore.Verdict> done) {
        Context app = context.getApplicationContext();
        if (waiters.attach(done)) {
            LimeLog.info("Pyrovision: PyroWave check again: the running check's verdict");
            return;
        }
        startCheck(app, done, true);
    }

    private static void callWaiters(Context app, int run) {
        main().removeCallbacks(runningExpired);
        alive = null;
        java.util.List<java.util.function.Consumer<ProbeStore.Verdict>> list = waiters.end(run);
        if (list.isEmpty()) return;
        ProbeStore.Verdict v = verdict(app);
        for (java.util.function.Consumer<ProbeStore.Verdict> c : list) c.accept(v);
    }

    public static String cacheKey(Context context) {
        return PyroCapability.cacheKey(Build.FINGERPRINT, versionCode(context), MoonBridge.PYROWAVE_BITSTREAM_ID,
                libraryId(context));
    }

    private static volatile String libraryId;
    static final String K_LIBRARY_ID = "library_id";
    static final String K_LIBRARY_INSTALL = "library_id_install";

    static String libraryId(Context context) {
        String id = libraryId;
        if (id != null) return id;
        synchronized (PyroProbe.class) {
            if (libraryId != null) return libraryId;
            Context app = context.getApplicationContext();
            SharedPreferences prefs = app.getSharedPreferences(ProbeStore.FILE, Context.MODE_PRIVATE);
            long installed = 0;
            try {
                installed = app.getPackageManager().getPackageInfo(app.getPackageName(), 0).lastUpdateTime;
            } catch (PackageManager.NameNotFoundException ignored) {
            }
            id = installed != 0 && prefs.getLong(K_LIBRARY_INSTALL, 0) == installed ? prefs.getString(K_LIBRARY_ID, null) : null;
            if (id == null) {
                android.content.pm.ApplicationInfo ai = app.getApplicationInfo();
                java.util.List<String> apks = new java.util.ArrayList<>();
                apks.add(ai.sourceDir);
                if (ai.splitSourceDirs != null) apks.addAll(java.util.Arrays.asList(ai.splitSourceDirs));
                String[] abis = Process.is64Bit() ? Build.SUPPORTED_64_BIT_ABIS : Build.SUPPORTED_32_BIT_ABIS;
                id = libraryIdIn(apks, abis);
                if (installed != 0) prefs.edit().putLong(K_LIBRARY_INSTALL, installed).putString(K_LIBRARY_ID, id).apply();
                LimeLog.info("Pyrovision: PyroWave decoder library " + id);
            }
            libraryId = id;
            return id;
        }
    }

    static String libraryIdIn(java.util.List<String> apks, String[] abis) {
        for (String abi : abis) {
            String shared = entryId(apks, "lib/" + abi + "/libpyrowave-shared.so");
            if (shared != null) {
                String renderer = entryId(apks, "lib/" + abi + "/libpyrowave-renderer.so");
                return shared + "+" + (renderer != null ? renderer : "none");
            }
        }
        return "none";
    }

    private static String entryId(java.util.List<String> apks, String name) {
        for (String apk : apks) {
            if (apk == null) continue;
            try (java.util.zip.ZipFile zip = new java.util.zip.ZipFile(apk)) {
                java.util.zip.ZipEntry e = zip.getEntry(name);
                if (e != null && e.getCrc() >= 0) return libraryId(e.getCrc(), e.getSize());
            } catch (java.io.IOException ignored) {
            }
        }
        return null;
    }

    static String libraryId(long crc, long size) {
        return String.format(java.util.Locale.ROOT, "%08x-%d", crc, size);
    }

    public static ProbeStore store(Context context) {
        return new ProbeStore(new CommitPrefs(context.getApplicationContext()
                .getSharedPreferences(ProbeStore.FILE, Context.MODE_PRIVATE)));
    }

    public static ProbeStore.Verdict verdict(Context context) {
        return store(context).get(cacheKey(context));
    }

    public static boolean running() {
        return waiters.live();
    }

    public static boolean capable(Context context) {
        return verdict(context).capable();
    }

    public static ProbeStore.Snapshot snapshot(Context context) {
        return store(context).snapshot(cacheKey(context));
    }

    public static DecodePath decodePath(Context context) {
        return store(context).decodePath(cacheKey(context));
    }

    public static PyroModes.DecodeTimes decodeTimes(Context context) {
        return store(context).decodeTimes(cacheKey(context));
    }

    public static PyroModes.DecodeTimes decodeTimes(Context context, DecodePath path) {
        return store(context).decodeTimes(cacheKey(context), path);
    }

    /** A size stays off at this rate and no further measurement is due. */
    public static boolean slowSizeClosed(Context context, int fps) {
        return !running() && store(context).slowSizeClosed(cacheKey(context), fps);
    }

    public static void ensure(Context context, java.util.function.Consumer<ProbeStore.Verdict> done) {
        final Context app = context.getApplicationContext();
        ProbeStore.Verdict v = store(app).get(cacheKey(app));
        if (v.state != ProbeStore.State.UNKNOWN) {
            if (done != null) done.accept(v);
            return;
        }
        if (waiters.attach(done)) return;
        startCheck(app, done, false);
    }

    private static final long LAUNCH_WAIT_MS = 15_000;

    /** A chosen PyroWave needs the verdict before the stream starts; every other start doesn't. */
    public static boolean launchWaits(Context context, long serverCodecModes) {
        return launchWaits(android.preference.PreferenceManager.getDefaultSharedPreferences(context).getString(
                ca.pyrovision.tv.core.preferences.PreferenceConfiguration.VIDEO_FORMAT_PREF_STRING, CodecPlanner.PREF_AUTO),
                serverCodecModes, verdict(context));
    }

    static boolean launchWaits(String format, long serverCodecModes, ProbeStore.Verdict v) {
        return CodecPlanner.PREF_PYROWAVE.equals(format) && !CodecPlanner.hostLacksPyroWave(serverCodecModes)
                && v.state == ProbeStore.State.UNKNOWN;
    }

    /** Runs then once, at the verdict or when the check runs long, unless wanted ends first. */
    public static void beforeLaunch(Context context, java.util.function.BooleanSupplier wanted, Runnable then) {
        firstOf(done -> ensure(context, done), once -> main().postDelayed(once, LAUNCH_WAIT_MS), wanted, then);
    }

    static void firstOf(java.util.function.Consumer<java.util.function.Consumer<ProbeStore.Verdict>> check,
                        java.util.function.Consumer<Runnable> limit,
                        java.util.function.BooleanSupplier wanted, Runnable then) {
        boolean[] ran = {false};
        Runnable once = () -> {
            if (ran[0] || !wanted.getAsBoolean()) return;
            ran[0] = true;
            then.run();
        };
        check.accept(v -> {
            // ProbeStore grants a check that died or ran slow one more try
            if (v.state == ProbeStore.State.UNKNOWN && !ran[0] && wanted.getAsBoolean()) check.accept(w -> once.run());
            else once.run();
        });
        if (!ran[0]) limit.accept(once);
    }

    private static void startCheck(final Context app, java.util.function.Consumer<ProbeStore.Verdict> done, boolean fresh) {
        final String key = cacheKey(app);
        final ProbeStore store = store(app);
        String why = PyroCapability.level0(Process.is64Bit());
        if (why == null) {
            why = PyroCapability.level1(app.getPackageManager().hasSystemFeature(
                    PackageManager.FEATURE_VULKAN_HARDWARE_VERSION, PyroCapability.VULKAN_1_1));
        }
        if (why != null) {
            if (fresh) store.clear();
            store.record(key, false, why, null);
            LimeLog.info("Pyrovision: PyroWave not available: " + why);
            if (done != null) done.accept(store.get(key));
            return;
        }

        final DecodePath skip = fresh ? store.nextSkipPathAfterClear(key) : store.nextSkipPath(key);
        final int[] run = new int[1];
        LimeLog.info("Pyrovision: checking the GPU for PyroWave (" + key + ")"
                + (skip != null ? ", without the " + skip.label + " path (it ended the last check)" : ""));
        ResultReceiver receiver = new ResultReceiver(new Handler(Looper.getMainLooper())) {
            @Override
            protected void onReceiveResult(int resultCode, Bundle data) {
                if (data != null) data.setClassLoader(PyroProbe.class.getClassLoader());
                if (!waiters.current(run[0])) {
                    if (resultCode == PyroProbeService.CODE_PATH && data != null) {
                        PathChoice.PathResult r = PathChoice.PathResult.decode(data.getString(PyroProbeService.RESULT_PATH_RESULT));
                        if (r != null && r.finished) store.liftProbeSkip(key, r.path);
                    }
                    return;
                }
                if (resultCode == PyroProbeService.CODE_ALIVE) {
                    onDeath(data != null ? data.getBinder(PyroProbeService.RESULT_ALIVE) : null, () -> {
                        if (waiters.current(run[0])) callWaiters(app, run[0]);
                    });
                    return;
                }
                if (resultCode == PyroProbeService.CODE_JOINED) {
                    disturb();
                    return;
                }
                if (resultCode != PyroProbeService.CODE_VERDICT) {
                    try {
                        progress(store, key, resultCode, data);
                    } catch (RuntimeException e) {
                        LimeLog.warning("Pyrovision: PyroWave check: bad result " + resultCode + ": " + e);
                    }
                    return;
                }
                if (data != null && data.getBoolean(PyroProbeService.RESULT_SIZES_ONLY)) {
                    callWaiters(app, run[0]);
                    return;
                }
                String reason;
                if (data != null && data.getBoolean(PyroProbeService.RESULT_FROM_PATHS)) {
                    PathChoice.Choice c = store.finishPaths(key);
                    reason = c != null ? c.reason : "settled elsewhere";
                } else {
                    reason = data != null ? data.getString(PyroProbeService.RESULT_REASON) : "no result";
                    String detail = data != null ? data.getString(PyroProbeService.RESULT_DETAIL) : null;
                    store.record(key, false, reason, detail, data != null && data.getBoolean(PyroProbeService.RESULT_RETRYABLE));
                }
                if (disturbed) store.slowWhileDisturbed(key);
                ProbeStore.Verdict v = store.get(key);
                DecodePath path = store.decodePath(key);
                LimeLog.info("Pyrovision: PyroWave " + (v.capable() ? "available on the " + (path != null ? path.label : "hinted")
                        + " path" : "not available: " + (v.reason != null ? v.reason : reason))
                        + (v.detail != null ? " [" + v.detail + "]" : ""));
                callWaiters(app, run[0]);
            }
        };
        Intent i = new Intent(app, PyroProbeService.class);
        i.putExtra(PyroProbeService.EXTRA_RECEIVER, receiver);
        if (skip != null) i.putExtra(PyroProbeService.EXTRA_SKIP_PATH, skip.label);
        boolean started = store.beginRun(key, fresh, unused -> {
            try {
                app.startService(i);
                return true;
            } catch (RuntimeException e) {
                LimeLog.warning("Pyrovision: PyroWave check not started: " + e);
                return false;
            }
        });
        if (!started) {
            if (done != null) done.accept(store.get(key));
            return;
        }
        run[0] = runStarted(app, done);
    }

    private static int runStarted(Context app, java.util.function.Consumer<ProbeStore.Verdict> done) {
        disturbed = streams > 0;
        appContext = app;
        liveRun = waiters.start(done);
        main().removeCallbacks(runningExpired);
        main().postDelayed(runningExpired, RUNNING_MAX_MS);
        return liveRun;
    }

    private static int streams;
    static boolean disturbed;

    /** Main thread: something may slow a check running now, so only its passes count. */
    public static void disturb() {
        disturbed = true;
    }

    public static void streamStarts() {
        streams++;
        disturb();
    }

    public static void streamEnds() {
        streams = Math.max(0, streams - 1);
    }

    /** Settles what a disturbed check left open. Call it only while Home is in front. */
    public static void whenIdle(Context context) {
        if (streams > 0 || running()) return;
        final Context app = context.getApplicationContext();
        final ProbeStore store = store(app);
        final String key = cacheKey(app);
        java.util.List<PyroModes.Tier> open = store.openSizes(key);
        if (open.isEmpty()) {
            ensure(app, null);
            return;
        }
        final DecodePath path = store.decodePath(key);
        final int[] run = new int[1];
        ResultReceiver receiver = new ResultReceiver(new Handler(Looper.getMainLooper())) {
            @Override
            protected void onReceiveResult(int resultCode, Bundle data) {
                if (data == null || !waiters.current(run[0])) return;
                Runnable end = () -> {
                    if (waiters.current(run[0])) callWaiters(app, run[0]);
                };
                if (resultCode == PyroProbeService.CODE_ALIVE) onDeath(data.getBinder(PyroProbeService.RESULT_ALIVE), end);
                else if (resultCode == PyroProbeService.CODE_JOINED) disturb();
                else if (resultCode == PyroProbeService.CODE_SIZE) progress(store, key, resultCode, data);
                else if (resultCode == PyroProbeService.CODE_VERDICT) end.run();
            }
        };
        Intent i = new Intent(app, PyroProbeService.class);
        i.putExtra(PyroProbeService.EXTRA_RECEIVER, receiver);
        i.putExtra(PyroProbeService.EXTRA_SIZES_PATH, path.label);
        i.putExtra(PyroProbeService.EXTRA_SIZES, open.stream().map(Enum::name).toArray(String[]::new));
        try {
            app.startService(i);
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: PyroWave sizes not measured again: " + e);
            return;
        }
        LimeLog.info("Pyrovision: measuring PyroWave sizes again undisturbed: " + open);
        store.remeasureStarted();
        run[0] = runStarted(app, null);
    }

    // Android drops a death notice once nothing references its Binder
    static android.os.IBinder alive;

    /** A check that crashed or hung ends its process without a verdict. */
    static void onDeath(android.os.IBinder process, Runnable then) {
        alive = process;
        if (process == null) return;
        try {
            process.linkToDeath(() -> main().post(then), 0);
        } catch (android.os.RemoteException e) {
            main().post(then);
        }
    }

    static void progress(ProbeStore store, String key, int code, Bundle data) {
        if (code == PyroProbeService.CODE_FLUSH) {
            ResultReceiver ack = data.getParcelable(PyroProbeService.RESULT_ACK);
            if (ack != null) {
                ack.send(0, null);
                LimeLog.info("Pyrovision: PyroWave check: results stored, confirmed");
            } else {
                LimeLog.warning("Pyrovision: PyroWave check: bad result " + code + ": no ack receiver");
            }
        } else if (code == PyroProbeService.CODE_HANG) {
            store.hang(key, data.getInt(PyroProbeService.RESULT_PATH_CODE, PyroWaveNative.PATH_HINT));
            LimeLog.warning("Pyrovision: PyroWave check hung in " + data.getString(PyroProbeService.RESULT_REASON));
        } else if (code == PyroProbeService.CODE_PATH_START) {
            DecodePath path = DecodePath.of(data.getString(PyroProbeService.RESULT_PATH));
            if (path != null) store.pathStarted(key, path);
        } else if (code == PyroProbeService.CODE_PATH) {
            DecodePath hint = DecodePath.of(data.getString(PyroProbeService.RESULT_HINT));
            PathChoice.PathResult r = PathChoice.PathResult.decode(data.getString(PyroProbeService.RESULT_PATH_RESULT));
            if (hint != null && r != null) {
                store.recordPath(key, hint, r, data.getString(PyroProbeService.RESULT_DETAIL));
                LimeLog.info("Pyrovision: PyroWave " + r + " (upstream's hint: " + hint.label + ")");
            }
        } else if (code == PyroProbeService.CODE_SIZE) {
            DecodePath path = DecodePath.of(data.getString(PyroProbeService.RESULT_PATH));
            PyroModes.Tier tier = PyroModes.Tier.valueOf(data.getString(PyroProbeService.RESULT_TIER));
            long p95 = data.getLong(PyroProbeService.RESULT_P95_US, -1);
            if (path != null) store.recordDecode(path, tier, p95, disturbed);
            LimeLog.info("Pyrovision: PyroWave " + (path != null ? path.label : "?") + " path " + tier.label + " decode p95 "
                    + (p95 > 0 ? p95 + " us" : "not used") + " [" + data.getString(PyroProbeService.RESULT_DETAIL) + "]");
        }
    }

    private static Handler main;

    private static Handler main() {
        if (main == null) main = new Handler(Looper.getMainLooper());
        return main;
    }


    private static long versionCode(Context context) {
        try {
            PackageInfo info = context.getPackageManager().getPackageInfo(context.getPackageName(), 0);
            return info.getLongVersionCode();
        } catch (PackageManager.NameNotFoundException e) {
            return 0;
        }
    }

    static final class CommitPrefs implements Prefs {
        private final SharedPreferences p;

        CommitPrefs(SharedPreferences p) {
            this.p = p;
        }

        @Override public boolean contains(String key) { return p.contains(key); }
        @Override public String getString(String key, String def) { return p.getString(key, def); }
        @Override public int getInt(String key, int def) { return p.getInt(key, def); }
        @Override public boolean getBoolean(String key, boolean def) { return p.getBoolean(key, def); }
        @SuppressLint("ApplySharedPref")
        @Override public void putString(String key, String value) { p.edit().putString(key, value).commit(); }
        @SuppressLint("ApplySharedPref")
        @Override public void putInt(String key, int value) { p.edit().putInt(key, value).commit(); }
        @SuppressLint("ApplySharedPref")
        @Override public void putBoolean(String key, boolean value) { p.edit().putBoolean(key, value).commit(); }
        @SuppressLint("ApplySharedPref")
        @Override public void remove(String key) { p.edit().remove(key).commit(); }
    }
}

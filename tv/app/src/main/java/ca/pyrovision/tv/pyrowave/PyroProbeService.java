package ca.pyrovision.tv.pyrowave;

import android.app.Service;
import android.content.Intent;
import android.os.Binder;
import android.os.Bundle;
import android.os.IBinder;
import android.os.Parcel;
import android.os.Process;
import android.os.ResultReceiver;
import android.util.Log;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;

public final class PyroProbeService extends Service {
    static final String EXTRA_RECEIVER = "ca.pyrovision.tv.pyrowave.Receiver";
    static final String EXTRA_SIZES_PATH = "ca.pyrovision.tv.pyrowave.SizesPath";
    static final String EXTRA_SIZES = "ca.pyrovision.tv.pyrowave.Sizes";
    static final String RESULT_SIZES_ONLY = "sizesOnly";
    static final String EXTRA_SKIP_PATH = "ca.pyrovision.tv.pyrowave.SkipPath";
    static final String RESULT_PASS = "pass";
    static final String RESULT_REASON = "reason";
    static final String RESULT_DETAIL = "detail";
    static final String RESULT_RETRYABLE = "retryable";
    static final String RESULT_FROM_PATHS = "fromPaths";
    static final String RESULT_TIER = "tier";
    static final String RESULT_P95_US = "p95us";
    static final String RESULT_PATH = "path";
    static final String RESULT_HINT = "hint";
    static final String RESULT_PATH_RESULT = "pathResult";
    static final String RESULT_ACK = "ack";
    static final String RESULT_ALIVE = "alive";
    static final String RESULT_PATH_CODE = "pathCode";
    static final int CODE_VERDICT = 0, CODE_SIZE = 1, CODE_PATH = 3, CODE_PATH_START = 4, CODE_FLUSH = 5, CODE_HANG = 6, CODE_ALIVE = 7, CODE_JOINED = 8;
    static final long STEP_TIMEOUT_MS = 30_000;
    static final long FLUSH_TIMEOUT_MS = 10_000;

    private static final Object LOCK = new Object();
    private static final IBinder ALIVE = new Binder();
    private static boolean active;
    private static int lastStartId;
    private static final List<ResultReceiver> receivers = new ArrayList<>();
    private static final List<Object[]> sent = new ArrayList<>();

    static void broadcast(int code, Bundle b) {
        synchronized (LOCK) {
            sent.add(new Object[] {code, b});
            for (ResultReceiver r : receivers) r.send(code, b);
        }
    }
    private static final String TAG = "LimeLog";

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        final ResultReceiver receiver = intent != null ? intent.getParcelableExtra(EXTRA_RECEIVER) : null;
        final DecodePath skip = intent != null ? DecodePath.of(intent.getStringExtra(EXTRA_SKIP_PATH)) : null;
        final DecodePath sizesPath = intent != null ? DecodePath.of(intent.getStringExtra(EXTRA_SIZES_PATH)) : null;
        final String[] sizes = intent != null ? intent.getStringArrayExtra(EXTRA_SIZES) : null;
        synchronized (LOCK) {
            lastStartId = startId;
            if (active) {
                Log.i(TAG, "Pyrovision: PyroWave check already running: joined");
                if (receiver != null) {
                    // whoever started this check is gone, and with it what ran beside it
                    receiver.send(CODE_JOINED, new Bundle());
                    for (Object[] m : sent) receiver.send((Integer) m[0], (Bundle) m[1]);
                    receivers.add(receiver);
                }
                return START_NOT_STICKY;
            }
            active = true;
            receivers.clear();
            sent.clear();
            if (receiver != null) receivers.add(receiver);
        }
        Bundle alive = new Bundle();
        alive.putBinder(RESULT_ALIVE, ALIVE);
        broadcast(CODE_ALIVE, alive);
        new Thread(() -> {
            Bundle result = run(skip, sizesPath, sizes);
            Log.i(TAG, "Pyrovision: PyroWave check: " + (result.getBoolean(RESULT_FROM_PATHS) || result.getBoolean(RESULT_SIZES_ONLY)
                    ? "done"
                    : "failed: " + result.getString(RESULT_REASON) + " [" + result.getString(RESULT_DETAIL) + "]"));
            int stopId;
            synchronized (LOCK) {
                broadcast(CODE_VERDICT, result);
                active = false;
                receivers.clear();
                sent.clear();
                stopId = lastStartId;
            }
            stopSelfResult(stopId);
        }, "PyroWaveProbe").start();
        return START_NOT_STICKY;
    }

    private static Bundle run(DecodePath skip, DecodePath sizesPath, String[] sizes) {
        Bundle b = new Bundle();
        if (!PyroWaveNative.load()) {
            return fail(b, "the PyroWave library does not load here", null);
        }
        String dump = PyroWaveNative.nativeProbe();
        PyroCapability.Dump parsed = PyroCapability.parseDump(dump);
        String[] why = new String[1];
        PyroCapability.Device device = PyroCapability.capableDevice(parsed, why);
        if (device == null) {
            return fail(b, why[0], dump.replace('\n', ' '));
        }
        Log.i(TAG, "Pyrovision: PyroWave device " + PyroCapability.usedSummary(device));
        final String identity = device.identity();
        ScheduledExecutorService watchdog = Executors.newSingleThreadScheduledExecutor();
        try {
            PathProbe probe = new PathProbe(new WatchedGpu(watchdog), new PathProbe.Sink() {
                @Override
                public void pathStarted(DecodePath path) {
                    Bundle s = new Bundle();
                    s.putString(RESULT_PATH, path.label);
                    broadcast(CODE_PATH_START, s);
                }

                @Override
                public boolean flush() {
                    final CountDownLatch stored = new CountDownLatch(1);
                    Bundle s = new Bundle();
                    s.putParcelable(RESULT_ACK, plain(new ResultReceiver(null) {
                        @Override
                        protected void onReceiveResult(int code, Bundle data) {
                            stored.countDown();
                        }
                    }));
                    broadcast(CODE_FLUSH, s);
                    try {
                        return stored.await(FLUSH_TIMEOUT_MS, TimeUnit.MILLISECONDS);
                    } catch (InterruptedException e) {
                        Thread.currentThread().interrupt();
                        return false;
                    }
                }

                @Override
                public void pathResult(DecodePath hint, PathChoice.PathResult r) {
                    Log.i(TAG, "Pyrovision: PyroWave " + r);
                    Bundle s = new Bundle();
                    s.putString(RESULT_HINT, hint.label);
                    s.putString(RESULT_PATH_RESULT, r.encode());
                    s.putString(RESULT_DETAIL, identity);
                    broadcast(CODE_PATH, s);
                }

                @Override
                public void size(DecodePath path, PyroModes.Tier tier, long p95Us, String detail) {
                    Bundle s = new Bundle();
                    s.putString(RESULT_PATH, path.label);
                    s.putString(RESULT_TIER, tier.name());
                    s.putLong(RESULT_P95_US, p95Us);
                    s.putString(RESULT_DETAIL, detail);
                    broadcast(CODE_SIZE, s);
                }

                @Override
                public void log(String line) {
                    Log.i(TAG, line);
                }
            });
            if (sizesPath != null && sizes != null) {
                for (String tier : sizes) probe.sizes(sizesPath, PyroModes.Tier.valueOf(tier));
                b.putBoolean(RESULT_SIZES_ONLY, true);
                return b;
            }
            PathProbe.Outcome out = probe.run(skip);
            if (out.failure != null) {
                return fail(b, out.failure, identity);
            }
            PathChoice.Choice c = out.choice();
            Log.i(TAG, "Pyrovision: PyroWave paths on " + identity + ": " + c.summary
                    + (c.reason != null ? " (" + c.reason + ")" : ""));
            b.putBoolean(RESULT_FROM_PATHS, true);
            return b;
        } finally {
            watchdog.shutdownNow();
        }
    }

    static ResultReceiver plain(ResultReceiver r) {
        Parcel p = Parcel.obtain();
        try {
            r.writeToParcel(p, 0);
            p.setDataPosition(0);
            return ResultReceiver.CREATOR.createFromParcel(p);
        } finally {
            p.recycle();
        }
    }

    private static final class WatchedGpu implements PathProbe.Gpu {
        private final ScheduledExecutorService watchdog;

        WatchedGpu(ScheduledExecutorService watchdog) {
            this.watchdog = watchdog;
        }

        private ScheduledFuture<?> arm(String what, int path, long ms) {
            return watchdog.schedule(() -> {
                Log.e(TAG, "Pyrovision: PyroWave " + what + " did not return in " + ms + " ms: ending the check process");
                Bundle b = new Bundle();
                b.putString(RESULT_REASON, what);
                b.putInt(RESULT_PATH_CODE, path);
                broadcast(CODE_HANG, b);
                Process.killProcess(Process.myPid());
            }, ms, TimeUnit.MILLISECONDS);
        }

        @Override
        public String checkReference(int path, int comparePath) {
            boolean twice = comparePath == DecodePath.COMPUTE.code || comparePath == DecodePath.FRAGMENT.code;
            ScheduledFuture<?> timer = arm("reference check (path " + path + ")", path, twice ? 2 * STEP_TIMEOUT_MS : STEP_TIMEOUT_MS);
            try {
                return PyroWaveNative.nativeCheckReference(path, comparePath);
            } finally {
                timer.cancel(false);
            }
        }

        @Override
        public String selfTest(int width, int height, int iterations, int path) {
            ScheduledFuture<?> timer = arm(width + "x" + height + " self-test (path " + path + ")", path, STEP_TIMEOUT_MS);
            try {
                return PyroWaveNative.nativeSelfTest(width, height, iterations, path);
            } finally {
                timer.cancel(false);
            }
        }
    }

    private static Bundle fail(Bundle b, String reason, String detail) {
        b.putBoolean(RESULT_PASS, false);
        b.putString(RESULT_REASON, reason);
        b.putString(RESULT_DETAIL, detail);
        return b;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}

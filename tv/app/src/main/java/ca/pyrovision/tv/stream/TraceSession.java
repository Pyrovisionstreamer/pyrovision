package ca.pyrovision.tv.stream;

import android.content.Context;
import android.os.Build;
import android.preference.PreferenceManager;

import java.io.BufferedWriter;
import java.io.File;
import java.io.FileOutputStream;
import java.io.OutputStreamWriter;
import java.io.Writer;
import java.nio.charset.StandardCharsets;
import java.text.SimpleDateFormat;
import java.util.Date;
import java.util.Locale;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.binding.video.MediaCodecDecoderRenderer;
import ca.pyrovision.tv.link.LinkClient;
import ca.pyrovision.tv.link.LinkException;
import ca.pyrovision.tv.link.LinkManager;

public final class TraceSession {
    public static final String PREF_KEY = "pyro_frame_trace";
    public static final String FLAG_FILE = "frametrace.enable";
    static final int BURST = 10;
    static final long EVERY_S = 10;

    private final Context context;
    private final FrameTrace trace = new FrameTrace();
    private final long startedMs = System.currentTimeMillis();
    private ScheduledFuture<?> clockTask;
    private volatile boolean hostTimeUnsupported;

    private TraceSession(Context context) {
        this.context = context.getApplicationContext();
    }

    public static boolean enabled(Context context) {
        if (PreferenceManager.getDefaultSharedPreferences(context).getBoolean(PREF_KEY, false)) return true;
        File dir = context.getExternalFilesDir(null);
        return dir != null && new File(dir, FLAG_FILE).isFile();
    }

    public static TraceSession start(Context context, MediaCodecDecoderRenderer renderer, boolean linked) {
        TraceSession s = new TraceSession(context);
        renderer.setFrameTrace(s.trace);
        long a = System.nanoTime();
        long li = ca.pyrovision.tv.core.nvstream.jni.MoonBridge.getMicroseconds();
        long b = System.nanoTime();
        s.trace.addClockPair(li, a + (b - a) / 2);
        if (linked) {
            LinkManager link = LinkManager.get(context);
            ScheduledExecutorService worker = link.worker();
            s.clockTask = worker.scheduleWithFixedDelay(() -> s.syncBurst(link), 0, EVERY_S, TimeUnit.SECONDS);
        }
        LimeLog.info("Pyrovision: frame trace on" + (linked ? " (clock sync over the link)" : " (no link: no PC clock)"));
        return s;
    }

    private void syncBurst(LinkManager link) {
        if (hostTimeUnsupported) return;
        LinkClient c = link.client();
        if (c == null) return;
        for (int i = 0; i < BURST; i++) {
            try {
                long[] t = c.time();
                trace.addHostTime(t[0], t[1], t[2], t[3]);
            } catch (LinkException e) {
                if (e.isNotFound()) {
                    LimeLog.warning("Pyrovision: the host has no GET /v1/time (link before v1.6): the trace has no PC clock");
                    hostTimeUnsupported = true;
                }
                return;
            } catch (Exception e) {
                return;
            }
        }
    }

    public void finish(String meta) {
        if (clockTask != null) clockTask.cancel(false);
        final String fullMeta = "device=" + Build.MANUFACTURER + "/" + Build.MODEL + " sdk=" + Build.VERSION.SDK_INT
                + (meta == null ? "" : " " + meta);
        new Thread(() -> write(fullMeta), "FrameTrace writer").start();
    }

    private void write(String meta) {
        File dir = context.getExternalFilesDir(null);
        if (dir == null) {
            LimeLog.warning("Pyrovision: frame trace not written: no external files directory");
            return;
        }
        String name = "frametrace-" + new SimpleDateFormat("yyyyMMdd-HHmmss", Locale.ROOT).format(new Date(startedMs)) + ".csv";
        File f = new File(dir, name);
        FrameTrace copy = trace.snapshot();
        try (Writer w = new BufferedWriter(new OutputStreamWriter(new FileOutputStream(f), StandardCharsets.UTF_8))) {
            copy.writeCsv(w, meta);
        } catch (Exception e) {
            LimeLog.warning("Pyrovision: frame trace not written: " + e);
            return;
        }
        LimeLog.info("Pyrovision: frame trace " + f.getAbsolutePath() + ": " + copy.summary());
    }
}

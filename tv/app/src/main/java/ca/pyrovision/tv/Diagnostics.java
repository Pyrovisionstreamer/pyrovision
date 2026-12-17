package ca.pyrovision.tv;

import android.content.Context;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.text.SimpleDateFormat;
import java.util.Date;
import java.util.Locale;
import java.util.TimeZone;

import ca.pyrovision.tv.core.LimeLog;

public final class Diagnostics {
    private Diagnostics() {}

    public static final String FILE_NAME = "pyrovision-events.log";
    static final int MAX_BYTES = 64 * 1024;

    private static final java.util.concurrent.ExecutorService WRITER =
            java.util.concurrent.Executors.newSingleThreadExecutor(r -> {
                Thread t = new Thread(r, "pyro-diagnostics");
                t.setDaemon(true);
                return t;
            });

    public static void note(Context context, String event) {
        final Context app = context.getApplicationContext() != null ? context.getApplicationContext() : context;
        final long now = System.currentTimeMillis();
        LimeLog.warning("Pyrovision: " + event);
        try {
            WRITER.execute(() -> {
                String line = line(now, event + " (free storage " + freeMb(app) + " MB)");
                try {
                    File dir = app.getExternalFilesDir(null);
                    if (dir == null) {
                        return;
                    }
                    append(new File(dir, FILE_NAME), line);
                } catch (RuntimeException | IOException e) {
                    LimeLog.warning("Pyrovision: couldn't write " + FILE_NAME + ": " + e);
                }
            });
        } catch (java.util.concurrent.RejectedExecutionException e) {
        }
    }

    public static long freeMb(Context context) {
        try {
            return context.getFilesDir().getUsableSpace() / (1024 * 1024);
        } catch (RuntimeException e) {
            return -1;
        }
    }

    static String line(long epochMs, String event) {
        SimpleDateFormat f = new SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss'Z'", Locale.ROOT);
        f.setTimeZone(TimeZone.getTimeZone("UTC"));
        return f.format(new Date(epochMs)) + " " + event.replace('\n', ' ');
    }

    static synchronized void append(File f, String line) throws IOException {
        if (f.length() > MAX_BYTES) {
            byte[] all = AtomicFiles.read(f).bytes;
            if (all != null) {
                int from = all.length - MAX_BYTES / 2;
                while (from < all.length && all[from - 1] != '\n') from++;
                byte[] keep = new byte[all.length - from];
                System.arraycopy(all, from, keep, 0, keep.length);
                AtomicFiles.write(f, keep);
            }
        }
        try (FileOutputStream out = new FileOutputStream(f, true)) {
            out.write((line + "\n").getBytes(StandardCharsets.UTF_8));
        }
    }
}

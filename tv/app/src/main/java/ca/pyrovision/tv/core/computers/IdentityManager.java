package ca.pyrovision.tv.core.computers;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.Locale;
import java.util.Random;

import ca.pyrovision.tv.AtomicFiles;
import ca.pyrovision.tv.core.LimeLog;

import android.content.Context;

public class IdentityManager {
    private static final String UNIQUE_ID_FILE_NAME = "uniqueid";
    private static final int UID_SIZE_IN_BYTES = 8;

    private String uniqueId;

    interface Notes {
        void note(String event);
    }

    public IdentityManager(Context c) {
        Context app = c.getApplicationContext() != null ? c.getApplicationContext() : c;
        File aside = null;
        try {
            aside = c.getNoBackupFilesDir();
            AtomicFiles.moveAsideCopies(c.getFilesDir(), aside,
                    java.util.Collections.singletonList(UNIQUE_ID_FILE_NAME));
        } catch (RuntimeException e) {
        }
        uniqueId = resolve(new File(c.getFilesDir(), UNIQUE_ID_FILE_NAME),
                event -> ca.pyrovision.tv.Diagnostics.note(app, event), new Random(), 20, aside);

        LimeLog.info("UID is now: "+uniqueId);
    }

    public String getUniqueId() {
        return uniqueId;
    }

    static String resolve(File f, Notes notes, Random random, long retryWaitMs) {
        return resolve(f, notes, random, retryWaitMs, null);
    }

    static String resolve(File f, Notes notes, Random random, long retryWaitMs, File asideDir) {
        LimeLog.info("Reading UID from disk");
        AtomicFiles.Read r = AtomicFiles.read(f);
        if (r.status == AtomicFiles.Status.UNREADABLE) {
            sleep(retryWaitMs);
            r = AtomicFiles.read(f);
        }
        switch (r.status) {
            case OK: {
                String uid = valid(r.bytes);
                if (uid != null) {
                    return uid;
                }
                notes.note("the UID file holds no UID (" + r.bytes.length + " bytes); kept as .bad, making a new one");
                if (AtomicFiles.setAside(f, System.currentTimeMillis(), asideDir) == null) {
                    notes.note("the UID file couldn't be set aside; this run uses a UID it doesn't save");
                    return newUid(random);
                }
                return generateNewUniqueId(f, notes, random);
            }
            case UNREADABLE:
                notes.note("the UID file couldn't be read; kept as it is, this run uses a UID it doesn't save: "
                        + r.error.getClass().getName() + ": " + r.error.getMessage());
                return newUid(random);
            case MISSING:
            default:
                LimeLog.info("No UID file found");
                return generateNewUniqueId(f, notes, random);
        }
    }

    static String valid(byte[] bytes) {
        if (bytes == null || bytes.length < UID_SIZE_IN_BYTES * 2) {
            return null;
        }
        String uid = new String(bytes, 0, UID_SIZE_IN_BYTES * 2, StandardCharsets.US_ASCII);
        for (int i = 0; i < uid.length(); i++) {
            if (Character.digit(uid.charAt(i), 16) < 0) {
                return null;
            }
        }
        return uid;
    }

    private static String newUid(Random random) {
        return String.format((Locale)null, "%016x", random.nextLong());
    }

    private static String generateNewUniqueId(File f, Notes notes, Random random) {
        LimeLog.info("Generating new UID");
        String uidStr = newUid(random);

        try {
            AtomicFiles.write(f, uidStr.getBytes(StandardCharsets.US_ASCII));
            LimeLog.info("UID written to disk");
        } catch (IOException e) {
            notes.note("the new UID couldn't be written: " + e);
        }

        return uidStr;
    }

    private static void sleep(long ms) {
        try {
            Thread.sleep(ms);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }
}

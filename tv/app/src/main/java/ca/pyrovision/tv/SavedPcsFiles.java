package ca.pyrovision.tv;

import java.io.File;
import java.io.IOException;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

public final class SavedPcsFiles {
    static final String[] SUFFIXES = {"", "-journal", "-wal", "-shm"};
    static final String[] EVIDENCE_SUFFIXES = {"-journal", "-wal"};

    public interface Log {
        void line(String event);
    }

    private final File db;
    private final Log log;
    private final Map<String, File> movedAside = new HashMap<>();
    private final Set<String> thereBefore = new HashSet<>();

    public SavedPcsFiles(File db, Log log) {
        this.db = db;
        this.log = log;
    }

    File file(String suffix) {
        return new File(db.getPath() + suffix);
    }

    public boolean setAside(long nowMs) {
        movedAside.clear();
        thereBefore.clear();
        List<File> files = new ArrayList<>();
        for (String suffix : SUFFIXES) {
            File f = file(suffix);
            if (AtomicFiles.stat(f).status != AtomicFiles.Status.MISSING) {
                thereBefore.add(suffix);
            }
            files.add(f);
        }
        Map<File, File> moved = AtomicFiles.setAsideEvent(files, nowMs);
        for (int i = 0; i < SUFFIXES.length; i++) {
            File aside = moved.get(files.get(i));
            if (aside != null) {
                log.line("kept " + files.get(i).getName() + " as " + aside.getName());
                movedAside.put(SUFFIXES[i], aside);
            }
        }
        if (!movedAside.isEmpty() && movedAside.size() < thereBefore.size()) {
            log.line(db.getName() + " set aside only in part: " + movedAside.values() + "; putting it back");
            restore();
            if (movedAside.containsKey("")) {
                log.line(db.getName() + " stays set aside as " + movedAside.get("").getName()
                        + " (it won't go back); a fresh one is made beside the journal files left in place");
                return true;
            }
            return false;
        }
        return movedAside.containsKey("");
    }

    public void restore() {
        for (String suffix : SUFFIXES) {
            File f = file(suffix);
            File aside = movedAside.get(suffix);
            if (aside != null) {
                if (AtomicFiles.restore(aside, f)) {
                    movedAside.remove(suffix);
                } else {
                    log.line(aside.getName() + " couldn't go back to " + f.getName());
                }
            } else if (!suffix.isEmpty() && !thereBefore.contains(suffix)) {
                //noinspection ResultOfMethodCallIgnored
                f.delete();
            }
        }
    }

    public boolean keepEvidence() {
        try {
            copy(file(""), file(".before-reindex"));
            for (String suffix : EVIDENCE_SUFFIXES) {
                File from = file(suffix);
                File to = file(".before-reindex" + suffix);
                if (AtomicFiles.stat(from).status == AtomicFiles.Status.MISSING) {
                    //noinspection ResultOfMethodCallIgnored
                    to.delete();
                } else {
                    copy(from, to);
                }
            }
            return true;
        } catch (IOException e) {
            //noinspection ResultOfMethodCallIgnored
            file(".before-reindex").delete();
            for (String suffix : EVIDENCE_SUFFIXES) {
                //noinspection ResultOfMethodCallIgnored
                file(".before-reindex" + suffix).delete();
            }
            log.line(db.getName() + ": no copy before REINDEX (" + e.getMessage() + "); not run, no copies kept");
            return false;
        }
    }

    private static void copy(File from, File to) throws IOException {
        AtomicFiles.Read r = AtomicFiles.read(from);
        if (r.status != AtomicFiles.Status.OK) {
            throw r.error != null ? r.error : new IOException(from.getName() + " " + r.status);
        }
        AtomicFiles.write(to, r.bytes);
    }
}

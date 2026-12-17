package ca.pyrovision.tv;

public final class SavedPcsDb {
    private SavedPcsDb() {}

    public enum Kind {
        CORRUPT,
        FULL,
        OTHER
    }

    public enum Step {
        RETRY,
        SET_ASIDE,
        IN_MEMORY
    }

    static final int TRIES = 3;
    static final long RETRY_WAIT_MS = 200;

    public static Step afterError(Kind kind, boolean confirmedCorrupt, int attempt, boolean setAsideDone) {
        if (setAsideDone) return Step.IN_MEMORY;
        if (kind == Kind.CORRUPT && confirmedCorrupt) return Step.SET_ASIDE;
        return attempt < TRIES ? Step.RETRY : Step.IN_MEMORY;
    }

    public enum QueryStep {
        REOPEN_FRESH,
        NOTHING_THIS_TIME
    }

    public static QueryStep onQueryError(Kind kind) {
        return kind == Kind.CORRUPT ? QueryStep.REOPEN_FRESH : QueryStep.NOTHING_THIS_TIME;
    }

    public enum Check {
        OK,
        INDEX_ONLY,
        CORRUPT
    }

    public static Check classifyIntegrity(java.util.List<String> rows) {
        if (rows == null || rows.isEmpty()) return Check.CORRUPT;
        if (rows.size() == 1 && "ok".equalsIgnoreCase(rows.get(0).trim())) return Check.OK;
        for (String row : rows) {
            String r = row == null ? "" : row.toLowerCase(java.util.Locale.ROOT);
            boolean index = r.contains(" missing from index ") || r.startsWith("wrong # of entries in index ")
                    || r.startsWith("non-unique entry in index ");
            if (!index) return Check.CORRUPT;
        }
        return Check.INDEX_ONLY;
    }

    public enum Reindex {
        HEALED,
        STILL_CORRUPT,
        COULD_NOT_RUN
    }

    private static final java.util.Set<String> COULD_NOT_RUN_CLASSES = new java.util.HashSet<>(java.util.Arrays.asList(
            "android.database.sqlite.SQLiteDatabaseLockedException",
            "android.database.sqlite.SQLiteTableLockedException",
            "android.database.sqlite.SQLiteFullException",
            "android.database.sqlite.SQLiteDiskIOException",
            "android.database.sqlite.SQLiteCantOpenDatabaseException",
            "android.database.sqlite.SQLiteReadOnlyDatabaseException",
            "android.database.sqlite.SQLiteAccessPermException",
            "android.database.sqlite.SQLiteOutOfMemoryException"));
    private static final int[] COULD_NOT_RUN_CODES = {3, 5, 6, 7, 8, 10, 13, 14};

    public static Reindex reindexFailure(String exceptionClass, String message) {
        if (COULD_NOT_RUN_CLASSES.contains(exceptionClass)) return Reindex.COULD_NOT_RUN;
        if ("android.database.sqlite.SQLiteException".equals(exceptionClass) && message != null) {
            java.util.regex.Matcher m = java.util.regex.Pattern.compile("\\(code (\\d{1,9})").matcher(message);
            if (m.find()) {
                int primary = Integer.parseInt(m.group(1)) & 0xff;
                for (int code : COULD_NOT_RUN_CODES) {
                    if (code == primary) return Reindex.COULD_NOT_RUN;
                }
            }
        }
        return Reindex.STILL_CORRUPT;
    }

    public static Reindex reindexFailure(Throwable e) {
        Throwable judged = e;
        int depth = 0;
        for (Throwable t = e; t != null && depth < 16; t = t.getCause(), depth++) {
            if (t.getClass().getName().startsWith("android.database.sqlite.")) judged = t;
        }
        return reindexFailure(judged.getClass().getName(), judged.getMessage());
    }

    public static Check repair(Env env) {
        Check c = env.check();
        if (c != Check.INDEX_ONLY) return c;
        Reindex r = env.reindex();
        env.log("computers4.db: index damage only; REINDEX: " + r);
        switch (r) {
            case HEALED:
                return Check.OK;
            case STILL_CORRUPT:
                return Check.CORRUPT;
            default:
                return Check.INDEX_ONLY;
        }
    }

    public interface Opener<T> {
        T open();
    }

    public interface Env {
        Kind kind(RuntimeException e);

        Check check();

        Reindex reindex();

        long nowMs();

        boolean setAside();

        void restore();

        void sleep(long ms);

        void log(String event);
    }

    public static final class Result<T> {
        public final T db;
        public final boolean inMemory;

        Result(T db, boolean inMemory) {
            this.db = db;
            this.inMemory = inMemory;
        }
    }

    public static <T> Result<T> open(Opener<T> file, Opener<T> memory, Env env) {
        return open(file, memory, env, false);
    }

    static <T> Result<T> open(Opener<T> file, Opener<T> memory, Env env, boolean alreadySetAside) {
        boolean setAside = alreadySetAside;
        for (int attempt = 1; ; attempt++) {
            try {
                return new Result<>(file.open(), false);
            } catch (RuntimeException e) {
                Kind kind = env.kind(e);
                Check checked = kind == Kind.CORRUPT && !setAside ? repair(env) : null;
                boolean confirmed = checked == Check.CORRUPT;
                Step step = afterError(kind, confirmed, attempt, setAside);
                env.log("computers4.db didn't open (try " + attempt + ", " + kind
                        + (checked != null ? ", the check says " + checked : "")
                        + (setAside ? ", the fresh file" : "") + "): "
                        + e.getClass().getName() + ": " + e.getMessage() + "; " + step);
                if (step == Step.RETRY) {
                    env.sleep(RETRY_WAIT_MS);
                    continue;
                }
                if (step == Step.SET_ASIDE) {
                    if (env.setAside()) {
                        setAside = true;
                        continue;
                    }
                    env.log("computers4.db couldn't be renamed aside; it stays as it is");
                }
                if (setAside) {
                    env.restore();
                    env.log("computers4.db: the set-aside file is back in place");
                }
                env.log("computers4.db stays as it is; this run keeps its PCs in memory only");
                return new Result<>(memory.open(), true);
            }
        }
    }

    public interface Ops<T> extends Env {
        T openFile();

        T openMemory();

        boolean isOpen(T db);

        void close(T db);
    }

    public static final class Owner<T> {
        private final Ops<T> ops;
        private T db;
        private boolean inMemory;
        private int users;

        public Owner(Ops<T> ops) {
            this.ops = ops;
        }

        public synchronized T acquire() {
            T d = openIfNeeded();
            users++;
            return d;
        }

        public synchronized T current() {
            if (users <= 0) throw new IllegalStateException("the saved-PC database isn't held");
            return openIfNeeded();
        }

        public synchronized void release() {
            if (users <= 0) return;
            if (--users == 0 && db != null) {
                ops.close(db);
                db = null;
            }
        }

        public synchronized boolean inMemory() {
            return db != null && inMemory;
        }

        public synchronized QueryStep queryFailed(T failed, RuntimeException e) {
            Kind kind = ops.kind(e);
            QueryStep step = onQueryError(kind);
            long now = ops.nowMs();
            if (step != QueryStep.REOPEN_FRESH || failed == null || failed != db || inMemory) {
                note("computers4.db query failed (" + kind + "): " + e.getClass().getName() + ": " + e.getMessage(), now);
                return step;
            }
            if (keptAt >= 0 && now - keptAt < KEPT_MS) {
                note("computers4.db query failed as corrupt, but its check said ok; kept as it is", now);
                return QueryStep.NOTHING_THIS_TIME;
            }
            note("computers4.db query failed (" + kind + "): " + e.getClass().getName() + ": " + e.getMessage()
                    + "; checking it", now);
            ops.close(db);
            db = null;
            Check c = repair(ops);
            if (c == Check.CORRUPT) {
                keptAt = -1;
                if (ops.setAside()) {
                    asideByQuery = true;
                } else {
                    note("computers4.db couldn't be renamed aside; it stays as it is", now);
                }
            } else {
                keptAt = now;
                note("computers4.db: its check says " + c + "; kept, opened again on the next use", now);
            }
            return step;
        }

        static final long KEPT_MS = 10 * 60_000L;
        private long keptAt = -1;
        private boolean asideByQuery;
        private String lastNote;
        private long lastNoteAt = -1;
        private int notesSince;

        private void note(String line, long now) {
            notesSince++;
            if (line.equals(lastNote) && lastNoteAt >= 0 && now - lastNoteAt < KEPT_MS) return;
            ops.log(line + (notesSince > 1 ? " (" + notesSince + " times since the last line)" : ""));
            lastNote = line;
            lastNoteAt = now;
            notesSince = 0;
        }

        private T openIfNeeded() {
            if (db == null || !ops.isOpen(db)) {
                Result<T> r = SavedPcsDb.open(ops::openFile, ops::openMemory, ops, asideByQuery);
                asideByQuery = false;
                db = r.db;
                inMemory = r.inMemory;
            }
            return db;
        }
    }
}

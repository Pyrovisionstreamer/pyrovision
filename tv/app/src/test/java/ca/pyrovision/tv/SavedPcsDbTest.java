package ca.pyrovision.tv;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;

import static ca.pyrovision.tv.SavedPcsDb.Kind.CORRUPT;
import static ca.pyrovision.tv.SavedPcsDb.Kind.FULL;
import static ca.pyrovision.tv.SavedPcsDb.Kind.OTHER;
import static ca.pyrovision.tv.SavedPcsDb.Step.IN_MEMORY;
import static ca.pyrovision.tv.SavedPcsDb.Step.RETRY;
import static ca.pyrovision.tv.SavedPcsDb.Step.SET_ASIDE;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class SavedPcsDbTest {
    @Test
    public void policy() {
        assertEquals(SET_ASIDE, SavedPcsDb.afterError(CORRUPT, true, 1, false));
        assertEquals(RETRY, SavedPcsDb.afterError(CORRUPT, false, 1, false));
        assertEquals(IN_MEMORY, SavedPcsDb.afterError(CORRUPT, false, 3, false));
        for (SavedPcsDb.Kind k : new SavedPcsDb.Kind[]{OTHER, FULL}) {
            assertEquals(RETRY, SavedPcsDb.afterError(k, false, 1, false));
            assertEquals(RETRY, SavedPcsDb.afterError(k, false, 2, false));
            assertEquals(IN_MEMORY, SavedPcsDb.afterError(k, false, 3, false));
        }
        assertEquals(IN_MEMORY, SavedPcsDb.afterError(OTHER, false, 2, true));
        assertEquals(IN_MEMORY, SavedPcsDb.afterError(CORRUPT, true, 2, true));
    }

    @Test
    public void integrityCheckRows() {
        assertEquals(SavedPcsDb.Check.OK, SavedPcsDb.classifyIntegrity(java.util.Arrays.asList("ok")));
        assertEquals(SavedPcsDb.Check.INDEX_ONLY, SavedPcsDb.classifyIntegrity(java.util.Arrays.asList(
                "row 1 missing from index sqlite_autoindex_Computers_1")));
        assertEquals(SavedPcsDb.Check.INDEX_ONLY, SavedPcsDb.classifyIntegrity(java.util.Arrays.asList(
                "wrong # of entries in index sqlite_autoindex_Computers_1",
                "non-unique entry in index sqlite_autoindex_Computers_1")));
        assertEquals(SavedPcsDb.Check.CORRUPT, SavedPcsDb.classifyIntegrity(java.util.Arrays.asList(
                "*** in database main ***\nPage 3: btreeInitPage() returns error code 11")));
        assertEquals(SavedPcsDb.Check.CORRUPT, SavedPcsDb.classifyIntegrity(java.util.Arrays.asList(
                "row 1 missing from index sqlite_autoindex_Computers_1", "Page 2 is never used")));
        assertEquals(SavedPcsDb.Check.CORRUPT, SavedPcsDb.classifyIntegrity(java.util.Collections.emptyList()));
    }

    static final class Checks implements SavedPcsDb.Env {
        final java.util.ArrayDeque<SavedPcsDb.Check> answers = new java.util.ArrayDeque<>();
        int reindexes;
        SavedPcsDb.Reindex reindex = SavedPcsDb.Reindex.HEALED;
        final List<String> log = new ArrayList<>();

        @Override public SavedPcsDb.Kind kind(RuntimeException e) { return CORRUPT; }
        @Override public SavedPcsDb.Check check() { return answers.isEmpty() ? SavedPcsDb.Check.OK : answers.poll(); }
        @Override public SavedPcsDb.Reindex reindex() { reindexes++; return reindex; }
        @Override public boolean setAside() { return true; }
        @Override public void restore() {}
        @Override public void sleep(long ms) {}
        @Override public long nowMs() { return 0; }
        @Override public void log(String event) { log.add(event); }
    }

    @Test
    public void indexDamageIsReindexedAndKept() {
        Checks c = new Checks();
        c.answers.add(SavedPcsDb.Check.INDEX_ONLY);
        assertEquals(SavedPcsDb.Check.OK, SavedPcsDb.repair(c));
        assertEquals(1, c.reindexes);
    }

    @Test
    public void indexDamageThatStaysAndTableDamageAreSetAside() {
        Checks c = new Checks();
        c.answers.add(SavedPcsDb.Check.INDEX_ONLY);
        c.reindex = SavedPcsDb.Reindex.STILL_CORRUPT;
        assertEquals(SavedPcsDb.Check.CORRUPT, SavedPcsDb.repair(c));
        Checks t = new Checks();
        t.answers.add(SavedPcsDb.Check.CORRUPT);
        assertEquals(SavedPcsDb.Check.CORRUPT, SavedPcsDb.repair(t));
        assertEquals(0, t.reindexes);
    }

    @Test
    public void onlyTheAllowListCouldntRun() {
        String sql = "android.database.sqlite.";
        for (String c : new String[]{"SQLiteDatabaseLockedException", "SQLiteTableLockedException",
                "SQLiteFullException", "SQLiteDiskIOException", "SQLiteCantOpenDatabaseException",
                "SQLiteReadOnlyDatabaseException", "SQLiteAccessPermException"}) {
            assertEquals(c, SavedPcsDb.Reindex.COULD_NOT_RUN, SavedPcsDb.reindexFailure(sql + c, "x"));
        }
        assertEquals(SavedPcsDb.Reindex.COULD_NOT_RUN, SavedPcsDb.reindexFailure(sql + "SQLiteException",
                "database is locked (code 5 SQLITE_BUSY)"));
        assertEquals(SavedPcsDb.Reindex.COULD_NOT_RUN, SavedPcsDb.reindexFailure(sql + "SQLiteException",
                "disk I/O error (code 266)"));
        assertEquals(SavedPcsDb.Reindex.STILL_CORRUPT, SavedPcsDb.reindexFailure(sql + "SQLiteConstraintException",
                "UNIQUE constraint failed: Computers.UUID (code 1555 SQLITE_CONSTRAINT_PRIMARYKEY)"));
        assertEquals(SavedPcsDb.Reindex.STILL_CORRUPT, SavedPcsDb.reindexFailure(sql + "SQLiteException",
                "UNIQUE constraint failed: Computers.UUID (code 1555 SQLITE_CONSTRAINT_PRIMARYKEY)"));
        assertEquals(SavedPcsDb.Reindex.STILL_CORRUPT, SavedPcsDb.reindexFailure(sql + "SQLiteException", null));
        assertEquals(SavedPcsDb.Reindex.STILL_CORRUPT,
                SavedPcsDb.reindexFailure("java.lang.IllegalStateException", "(code 5)"));
        assertEquals(SavedPcsDb.Reindex.COULD_NOT_RUN, SavedPcsDb.reindexFailure(sql + "SQLiteOutOfMemoryException", null));
        assertEquals(SavedPcsDb.Reindex.COULD_NOT_RUN, SavedPcsDb.reindexFailure(sql + "SQLiteException",
                "out of memory (code 7 SQLITE_NOMEM)"));
        assertEquals(SavedPcsDb.Reindex.STILL_CORRUPT, SavedPcsDb.reindexFailure(sql + "SQLiteException",
                "(code 99999999999999999999)"));
    }

    private static RuntimeException localeStep(RuntimeException cause) {
        RuntimeException e = new android.database.sqlite.SQLiteException(
                "Failed to change locale for db '/data/data/ca.pyrovision.tv/databases/computers4.db' to 'en_US'.");
        e.initCause(cause);
        return e;
    }

    @Test
    public void theLocaleStepsWrapperIsJudgedByWhatItWraps() {
        assertEquals(SavedPcsDb.Reindex.COULD_NOT_RUN,
                SavedPcsDb.reindexFailure(localeStep(new android.database.sqlite.SQLiteDiskIOException("disk I/O error"))));
        assertEquals(SavedPcsDb.Reindex.COULD_NOT_RUN,
                SavedPcsDb.reindexFailure(localeStep(new android.database.sqlite.SQLiteDatabaseLockedException("database is locked"))));
        assertEquals(SavedPcsDb.Reindex.STILL_CORRUPT,
                SavedPcsDb.reindexFailure(localeStep(new android.database.sqlite.SQLiteConstraintException("UNIQUE constraint failed"))));
        assertEquals(SavedPcsDb.Reindex.STILL_CORRUPT,
                SavedPcsDb.reindexFailure(localeStep(new IllegalStateException("x"))));
        assertEquals(SavedPcsDb.Reindex.COULD_NOT_RUN,
                SavedPcsDb.reindexFailure(new android.database.sqlite.SQLiteFullException("database or disk is full")));
    }

    @Test
    public void aReindexThatCouldntRunKeepsTheFile() {
        Checks c = new Checks();
        c.answers.add(SavedPcsDb.Check.INDEX_ONLY);
        c.reindex = SavedPcsDb.Reindex.COULD_NOT_RUN;
        assertEquals(SavedPcsDb.Check.INDEX_ONLY, SavedPcsDb.repair(c));
        assertEquals(SavedPcsDb.Step.RETRY, SavedPcsDb.afterError(SavedPcsDb.Kind.CORRUPT, false, 1, false));
    }

    @Test
    public void aQueryOnACorruptDatabaseOpensAFreshOne() {
        assertEquals(SavedPcsDb.QueryStep.REOPEN_FRESH, SavedPcsDb.onQueryError(CORRUPT));
        assertEquals(SavedPcsDb.QueryStep.NOTHING_THIS_TIME, SavedPcsDb.onQueryError(OTHER));
        assertEquals(SavedPcsDb.QueryStep.NOTHING_THIS_TIME, SavedPcsDb.onQueryError(FULL));
    }

    static final class Corrupt extends RuntimeException {
        Corrupt() { super("database disk image is malformed (code 11)"); }
    }

    static final class Full extends RuntimeException {
        Full() { super("database or disk is full (code 13)"); }
    }

    static final class Locked extends RuntimeException {
        Locked() { super("database is locked (code 5)"); }
    }

    static final class Fake implements SavedPcsDb.Env {
        final List<RuntimeException> failures = new ArrayList<>();
        final List<String> log = new ArrayList<>();
        int opens, asides, restores, sleeps;
        boolean asideWorks = true;
        boolean corruptReadOnly = true;
        String fileContent = "paired PC";
        String asideContent;

        String open() {
            opens++;
            if (!failures.isEmpty()) throw failures.remove(0);
            return fileContent;
        }

        @Override public SavedPcsDb.Kind kind(RuntimeException e) {
            return e instanceof Corrupt ? CORRUPT : e instanceof Full ? FULL : OTHER;
        }

        @Override public SavedPcsDb.Check check() {
            return corruptReadOnly ? SavedPcsDb.Check.CORRUPT : SavedPcsDb.Check.OK;
        }
        @Override public SavedPcsDb.Reindex reindex() { return SavedPcsDb.Reindex.HEALED; }
        @Override public long nowMs() { return 0; }

        @Override public boolean setAside() {
            if (!asideWorks) return false;
            asides++;
            asideContent = fileContent;
            fileContent = "fresh";
            return true;
        }

        @Override public void restore() {
            restores++;
            fileContent = asideContent;
            asideContent = null;
        }

        @Override public void sleep(long ms) { sleeps++; }

        @Override public void log(String event) { log.add(event); }

        SavedPcsDb.Result<String> run() {
            return SavedPcsDb.open(this::open, () -> "memory", this);
        }
    }

    @Test
    public void aGoodFileOpensWithNothingLogged() {
        Fake f = new Fake();
        SavedPcsDb.Result<String> r = f.run();
        assertEquals("paired PC", r.db);
        assertFalse(r.inMemory);
        assertTrue(f.log.isEmpty());
    }

    @Test
    public void aLockedFileThatClearsKeepsThePairing() {
        Fake f = new Fake();
        f.failures.add(new Locked());
        f.failures.add(new Locked());
        SavedPcsDb.Result<String> r = f.run();
        assertEquals("paired PC", r.db);
        assertEquals(3, f.opens);
        assertEquals(2, f.sleeps);
        assertEquals(0, f.asides);
        assertEquals(2, f.log.size());
        assertTrue(f.log.get(0), f.log.get(0).contains(Locked.class.getName()));
        assertTrue(f.log.get(0), f.log.get(0).contains("database is locked"));
    }

    @Test
    public void aConfirmedCorruptFileIsSetAsideAndAFreshOneCreated() {
        Fake f = new Fake();
        f.failures.add(new Corrupt());
        SavedPcsDb.Result<String> r = f.run();
        assertEquals("fresh", r.db);
        assertFalse(r.inMemory);
        assertEquals(1, f.asides);
        assertEquals("paired PC", f.asideContent);
        assertTrue(f.log.get(0), f.log.get(0).contains("CORRUPT") && f.log.get(0).contains("malformed")
                && f.log.get(0).contains("the check says CORRUPT"));
    }

    @Test
    public void corruptButNotConfirmedStaysInPlace() {
        Fake f = new Fake();
        f.corruptReadOnly = false;
        for (int i = 0; i < 5; i++) f.failures.add(new Corrupt());
        SavedPcsDb.Result<String> r = f.run();
        assertTrue(r.inMemory);
        assertEquals(0, f.asides);
        assertEquals("paired PC", f.fileContent);
    }

    @Test
    public void anErrorThatStaysLeavesTheFileInPlace() {
        Fake f = new Fake();
        for (int i = 0; i < 5; i++) f.failures.add(new Locked());
        SavedPcsDb.Result<String> r = f.run();
        assertEquals("memory", r.db);
        assertTrue(r.inMemory);
        assertEquals(3, f.opens);
        assertEquals(0, f.asides);
        assertEquals("paired PC", f.fileContent);
    }

    @Test
    public void aFullDiskLeavesTheFileWhereItIs() {
        Fake f = new Fake();
        for (int i = 0; i < 5; i++) f.failures.add(new Full());
        SavedPcsDb.Result<String> r = f.run();
        assertEquals("memory", r.db);
        assertTrue(r.inMemory);
        assertEquals(3, f.opens);
        assertEquals(0, f.asides);
        assertEquals("paired PC", f.fileContent);
    }

    @Test
    public void aFreshFileThatFailsTooPutsTheOldOneBack() {
        Fake f = new Fake();
        f.failures.add(new Corrupt());
        f.failures.add(new Locked());
        SavedPcsDb.Result<String> r = f.run();
        assertTrue(r.inMemory);
        assertEquals(1, f.asides);
        assertEquals(1, f.restores);
        assertEquals("paired PC", f.fileContent);
    }

    @Test
    public void aSetAsideThatFailsLeavesTheFile() {
        Fake f = new Fake();
        f.asideWorks = false;
        f.failures.add(new Corrupt());
        SavedPcsDb.Result<String> r = f.run();
        assertTrue(r.inMemory);
        assertEquals("paired PC", f.fileContent);
        assertEquals(0, f.restores);
        assertTrue(String.join("|", f.log), f.log.get(f.log.size() - 1).contains("in memory"));
    }
}

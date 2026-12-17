package ca.pyrovision.tv;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotSame;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

public class SavedPcsDbOwnerTest {
    static final class Corrupt extends RuntimeException {
        Corrupt() { super("database disk image is malformed (code 11)"); }
    }

    static final class Db {
        final String content;
        boolean open = true;

        Db(String content) { this.content = content; }
    }

    static class Fake implements SavedPcsDb.Ops<Db> {
        String file = "paired PC";
        String aside;
        int corruptOpens;
        boolean corruptOnDisk;
        int opens, closes, asides, handlerCalls;
        final List<String> log = new ArrayList<>();
        final List<Db> made = new ArrayList<>();

        @Override public Db openFile() {
            opens++;
            if ("fresh".equals(file) && freshOpenFailures > 0) {
                freshOpenFailures--;
                throw new IllegalStateException("disk full");
            }
            if (corruptOpens > 0) {
                corruptOpens--;
                handlerCalls++;
                throw new Corrupt();
            }
            Db d = new Db(file);
            made.add(d);
            return d;
        }

        @Override public Db openMemory() { Db d = new Db("memory"); made.add(d); return d; }
        @Override public boolean isOpen(Db db) { return db.open; }
        @Override public void close(Db db) { db.open = false; closes++; }
        @Override public SavedPcsDb.Kind kind(RuntimeException e) {
            return e instanceof Corrupt ? SavedPcsDb.Kind.CORRUPT : SavedPcsDb.Kind.OTHER;
        }
        SavedPcsDb.Check onDisk;
        boolean reindexHeals = true;
        boolean reindexBusy;
        int freshOpenFailures;
        int reindexes, checks;
        long now;
        @Override public SavedPcsDb.Check check() {
            checks++;
            if (onDisk != null) return onDisk;
            return corruptOnDisk ? SavedPcsDb.Check.CORRUPT : SavedPcsDb.Check.OK;
        }
        @Override public SavedPcsDb.Reindex reindex() {
            reindexes++;
            if (reindexBusy) return SavedPcsDb.Reindex.COULD_NOT_RUN;
            if (reindexHeals && onDisk == SavedPcsDb.Check.INDEX_ONLY) onDisk = SavedPcsDb.Check.OK;
            return onDisk == SavedPcsDb.Check.OK ? SavedPcsDb.Reindex.HEALED : SavedPcsDb.Reindex.STILL_CORRUPT;
        }
        @Override public long nowMs() { return now; }
        @Override public boolean setAside() { asides++; aside = file; file = "fresh"; corruptOnDisk = false; return true; }
        @Override public void restore() { file = aside; aside = null; }
        @Override public void sleep(long ms) {}
        @Override public void log(String event) { log.add(event); }
    }

    @Test
    public void corruptionFoundWhileOpeningIsDecidedByTheOwnerOnly() {
        Fake f = new Fake();
        f.corruptOpens = 1;
        f.corruptOnDisk = true;
        SavedPcsDb.Owner<Db> owner = new SavedPcsDb.Owner<>(f);
        Db d = owner.acquire();
        assertEquals(1, f.handlerCalls);
        assertEquals("fresh", d.content);
        assertTrue(d.open);
        assertEquals(1, f.asides);
        assertEquals("paired PC", f.aside);
        assertFalse(owner.inMemory());
        assertSame(d, owner.current());
    }

    @Test
    public void oneConnectionSharedAndClosedWithTheLastUser() {
        Fake f = new Fake();
        SavedPcsDb.Owner<Db> owner = new SavedPcsDb.Owner<>(f);
        Db a = owner.acquire();
        Db b = owner.acquire();
        assertSame(a, b);
        assertEquals(1, f.opens);
        owner.release();
        assertTrue(a.open);
        owner.release();
        assertFalse(a.open);
        owner.release();
        assertEquals(1, f.closes);
        try {
            owner.current();
            fail("a released owner must not open again for nobody");
        } catch (IllegalStateException expected) {
        }
    }

    @Test
    public void aQueryOnACorruptDatabaseSetsItAsideAndTheNextUseOpensFresh() {
        Fake f = new Fake();
        SavedPcsDb.Owner<Db> owner = new SavedPcsDb.Owner<>(f);
        Db d = owner.acquire();
        f.corruptOnDisk = true;
        assertEquals(SavedPcsDb.QueryStep.REOPEN_FRESH, owner.queryFailed(d, new Corrupt()));
        assertFalse(d.open);
        assertEquals(1, f.asides);
        Db fresh = owner.current();
        assertNotSame(d, fresh);
        assertEquals("fresh", fresh.content);
    }

    @Test
    public void aStaleConnectionsFailureLeavesTheNewOneAlone() {
        Fake f = new Fake();
        SavedPcsDb.Owner<Db> owner = new SavedPcsDb.Owner<>(f);
        Db old = owner.acquire();
        f.corruptOnDisk = true;
        owner.queryFailed(old, new Corrupt());
        Db now = owner.current();
        owner.queryFailed(old, new Corrupt());
        assertTrue(now.open);
        assertSame(now, owner.current());
        assertEquals(1, f.asides);
    }

    @Test
    public void indexOnlyDamageIsRepairedAndThePairingKept() {
        Fake f = new Fake();
        SavedPcsDb.Owner<Db> owner = new SavedPcsDb.Owner<>(f);
        Db d = owner.acquire();
        f.onDisk = SavedPcsDb.Check.INDEX_ONLY;
        owner.queryFailed(d, new Corrupt());
        assertEquals(1, f.reindexes);
        assertEquals(0, f.asides);
        assertEquals("paired PC", owner.current().content);
    }

    @Test
    public void aReindexThatCouldntRunKeepsTheFileAndTriesLater() {
        Fake f = new Fake();
        SavedPcsDb.Owner<Db> owner = new SavedPcsDb.Owner<>(f);
        Db d = owner.acquire();
        f.onDisk = SavedPcsDb.Check.INDEX_ONLY;
        f.reindexBusy = true;
        owner.queryFailed(d, new Corrupt());
        assertEquals(1, f.reindexes);
        assertEquals(0, f.asides);
        Db again = owner.current();
        assertEquals("paired PC", again.content);
        owner.queryFailed(again, new Corrupt());
        assertEquals(1, f.reindexes);
        f.reindexBusy = false;
        f.now += SavedPcsDb.Owner.KEPT_MS;
        owner.queryFailed(again, new Corrupt());
        assertEquals(2, f.reindexes);
        assertEquals(0, f.asides);
        assertEquals("paired PC", owner.current().content);
    }

    @Test
    public void aQuerysSetAsideGoesBackIfTheFreshFileWontOpen() {
        Fake f = new Fake();
        SavedPcsDb.Owner<Db> owner = new SavedPcsDb.Owner<>(f);
        Db d = owner.acquire();
        f.onDisk = SavedPcsDb.Check.CORRUPT;
        f.freshOpenFailures = 1;
        owner.queryFailed(d, new Corrupt());
        assertEquals(1, f.asides);
        Db next = owner.current();
        assertEquals("memory", next.content);
        assertTrue(owner.inMemory());
        assertEquals("paired PC", f.file);
        assertEquals(null, f.aside);
    }

    @Test
    public void aDuplicateUuidIsSetAsideNotRetriedForGood() {
        Fake f = new Fake() {
            @Override public SavedPcsDb.Reindex reindex() {
                reindexes++;
                return SavedPcsDb.reindexFailure("android.database.sqlite.SQLiteConstraintException",
                        "UNIQUE constraint failed: Computers.UUID (code 1555 SQLITE_CONSTRAINT_PRIMARYKEY)");
            }
        };
        f.onDisk = SavedPcsDb.Check.INDEX_ONLY;
        SavedPcsDb.Owner<Db> owner = new SavedPcsDb.Owner<>(f);
        owner.acquire();
        int failedLookups = 0;
        for (long t = 0; t < 2 * 60 * 60_000L; t += 5000) {
            f.now = t;
            Db d = owner.current();
            if ("paired PC".equals(d.content)) {
                failedLookups++;
                owner.queryFailed(d, new Corrupt());
            }
        }
        assertEquals(1, f.reindexes);
        assertEquals(1, f.asides);
        assertEquals(1, failedLookups);
        assertEquals("fresh", owner.current().content);
    }

    @Test
    public void tableDamageIsSetAside() {
        Fake f = new Fake();
        SavedPcsDb.Owner<Db> owner = new SavedPcsDb.Owner<>(f);
        Db d = owner.acquire();
        f.onDisk = SavedPcsDb.Check.CORRUPT;
        owner.queryFailed(d, new Corrupt());
        assertEquals(0, f.reindexes);
        assertEquals(1, f.asides);
        assertEquals("fresh", owner.current().content);
    }

    @Test
    public void aFileThatChecksFineIsNotRecheckedOnEveryQuery() {
        Fake f = new Fake();
        SavedPcsDb.Owner<Db> owner = new SavedPcsDb.Owner<>(f);
        Db d = owner.acquire();
        f.onDisk = SavedPcsDb.Check.OK;
        owner.queryFailed(d, new Corrupt());
        assertEquals(1, f.checks);
        Db again = owner.current();
        int logged = f.log.size();
        for (int i = 0; i < 50; i++) {
            f.now += 1000;
            assertEquals(SavedPcsDb.QueryStep.NOTHING_THIS_TIME, owner.queryFailed(again, new Corrupt()));
        }
        assertEquals(1, f.checks);
        assertTrue(again.open);
        assertTrue(f.log.size() - logged <= 1);
        f.now += SavedPcsDb.Owner.KEPT_MS;
        owner.queryFailed(again, new Corrupt());
        assertEquals(2, f.checks);
    }

    @Test
    public void notCorruptReadOnlyIsKeptAndOpenedAgain() {
        Fake f = new Fake();
        SavedPcsDb.Owner<Db> owner = new SavedPcsDb.Owner<>(f);
        Db d = owner.acquire();
        f.corruptOnDisk = false;
        owner.queryFailed(d, new Corrupt());
        assertEquals(0, f.asides);
        assertEquals("paired PC", owner.current().content);
    }

    @Test
    public void otherQueryErrorsChangeNothing() {
        Fake f = new Fake();
        SavedPcsDb.Owner<Db> owner = new SavedPcsDb.Owner<>(f);
        Db d = owner.acquire();
        assertEquals(SavedPcsDb.QueryStep.NOTHING_THIS_TIME, owner.queryFailed(d, new IllegalStateException("locked")));
        assertTrue(d.open);
        assertSame(d, owner.current());
    }
}

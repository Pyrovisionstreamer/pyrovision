package ca.pyrovision.tv;

import org.junit.After;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class SavedPcsFilesTest {
    @Rule
    public TemporaryFolder tmp = new TemporaryFolder();

    private final List<String> log = new ArrayList<>();

    private static byte[] b(String s) {
        return s.getBytes(StandardCharsets.UTF_8);
    }

    @After
    public void renamerBack() {
        AtomicFiles.renamer = File::renameTo;
    }

    private List<String> names() {
        String[] n = tmp.getRoot().list();
        List<String> l = new ArrayList<>(Arrays.asList(n));
        java.util.Collections.sort(l);
        return l;
    }

    @Test
    public void aPartialSetAsideIsPutBackAndFails() throws IOException {
        File db = new File(tmp.getRoot(), "computers4.db");
        File journal = new File(tmp.getRoot(), "computers4.db-journal");
        AtomicFiles.write(db, b("db"));
        AtomicFiles.write(journal, b("journal"));
        boolean[] dbMovedOnce = {false};
        int[] backTries = {0};
        AtomicFiles.renamer = (from, to) -> {
            if (from.equals(journal)) return false;
            if (from.equals(db)) {
                dbMovedOnce[0] = true;
                return from.renameTo(to);
            }
            return ++backTries[0] > 1 && from.renameTo(to);
        };
        SavedPcsFiles files = new SavedPcsFiles(db, log::add);
        assertFalse(files.setAside(100));
        assertTrue(dbMovedOnce[0]);
        assertArrayEquals(b("db"), AtomicFiles.read(db).bytes);
        assertArrayEquals(b("journal"), AtomicFiles.read(journal).bytes);
        assertEquals(Arrays.asList("computers4.db", "computers4.db-journal"), names());
        assertTrue(log.toString(), log.toString().contains("set aside only in part"));
    }

    @Test
    public void aDatabaseThatWontGoBackStaysSetAside() throws IOException {
        File db = new File(tmp.getRoot(), "computers4.db");
        File journal = new File(tmp.getRoot(), "computers4.db-journal");
        AtomicFiles.write(db, b("db"));
        AtomicFiles.write(journal, b("journal"));
        AtomicFiles.renamer = (from, to) -> from.equals(db) && from.renameTo(to);
        SavedPcsFiles files = new SavedPcsFiles(db, log::add);
        assertTrue(files.setAside(100));
        assertEquals(Arrays.asList("computers4.db-journal", "computers4.db.bad-1-100"), names());
        assertTrue(log.toString(), log.toString().contains("stays set aside as computers4.db.bad-1-100"));
        AtomicFiles.renamer = File::renameTo;
        files.restore();
        assertEquals(Arrays.asList("computers4.db", "computers4.db-journal"), names());
        assertArrayEquals(b("db"), AtomicFiles.read(db).bytes);
    }

    @Test
    public void aFailedEvidenceCopyLeavesNoMixedSet() throws IOException {
        File db = new File(tmp.getRoot(), "computers4.db");
        AtomicFiles.write(db, b("db 2"));
        AtomicFiles.write(new File(tmp.getRoot(), "computers4.db.before-reindex"), b("db 1"));
        AtomicFiles.write(new File(tmp.getRoot(), "computers4.db.before-reindex-journal"), b("journal 1"));
        AtomicFiles.write(new File(tmp.getRoot(), "computers4.db-journal"), b("journal 2"));
        assertTrue(new File(tmp.getRoot(), "computers4.db-wal").mkdir());
        SavedPcsFiles files = new SavedPcsFiles(db, log::add);
        assertFalse(files.keepEvidence());
        assertEquals(Arrays.asList("computers4.db", "computers4.db-journal", "computers4.db-wal"), names());
    }

    @Test
    public void aWholeSetAsideAndItsRestore() throws IOException {
        File db = new File(tmp.getRoot(), "computers4.db");
        File wal = new File(tmp.getRoot(), "computers4.db-wal");
        AtomicFiles.write(db, b("db"));
        AtomicFiles.write(wal, b("wal"));
        SavedPcsFiles files = new SavedPcsFiles(db, log::add);
        assertTrue(files.setAside(100));
        assertEquals(Arrays.asList("computers4.db-wal.bad-1-100", "computers4.db.bad-1-100"), names());
        AtomicFiles.write(db, b("fresh"));
        AtomicFiles.write(new File(tmp.getRoot(), "computers4.db-journal"), b("fresh journal"));
        files.restore();
        assertEquals(Arrays.asList("computers4.db", "computers4.db-wal"), names());
        assertArrayEquals(b("db"), AtomicFiles.read(db).bytes);
        assertArrayEquals(b("wal"), AtomicFiles.read(wal).bytes);
    }

    @Test
    public void theEvidenceCopyTakesTheJournals() throws IOException {
        File db = new File(tmp.getRoot(), "computers4.db");
        AtomicFiles.write(db, b("db 1"));
        AtomicFiles.write(new File(tmp.getRoot(), "computers4.db-wal"), b("wal 1"));
        AtomicFiles.write(new File(tmp.getRoot(), "computers4.db-journal"), b("journal 1"));
        SavedPcsFiles files = new SavedPcsFiles(db, log::add);
        assertTrue(files.keepEvidence());
        assertArrayEquals(b("db 1"), AtomicFiles.read(new File(tmp.getRoot(), "computers4.db.before-reindex")).bytes);
        assertArrayEquals(b("wal 1"), AtomicFiles.read(new File(tmp.getRoot(), "computers4.db.before-reindex-wal")).bytes);
        assertArrayEquals(b("journal 1"),
                AtomicFiles.read(new File(tmp.getRoot(), "computers4.db.before-reindex-journal")).bytes);
        AtomicFiles.write(db, b("db 2"));
        assertTrue(new File(tmp.getRoot(), "computers4.db-wal").delete());
        assertTrue(new File(tmp.getRoot(), "computers4.db-journal").delete());
        assertTrue(files.keepEvidence());
        assertArrayEquals(b("db 2"), AtomicFiles.read(new File(tmp.getRoot(), "computers4.db.before-reindex")).bytes);
        assertEquals(Arrays.asList("computers4.db", "computers4.db.before-reindex"), names());
    }
}

package ca.pyrovision.tv;

import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.List;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

public class AtomicFilesTest {
    @Rule
    public TemporaryFolder tmp = new TemporaryFolder();

    private static byte[] b(String s) {
        return s.getBytes(StandardCharsets.UTF_8);
    }

    @Test
    public void writeReplacesInOneStepAndLeavesNoTemporaryFile() throws IOException {
        File f = new File(tmp.getRoot(), "client.key");
        AtomicFiles.write(f, b("first"));
        assertArrayEquals(b("first"), AtomicFiles.read(f).bytes);
        AtomicFiles.write(f, b("second, longer"));
        AtomicFiles.Read r = AtomicFiles.read(f);
        assertEquals(AtomicFiles.Status.OK, r.status);
        assertArrayEquals(b("second, longer"), r.bytes);
        assertEquals(Arrays.asList("client.key"), Arrays.asList(tmp.getRoot().list()));
    }

    @Test
    public void aFailedWriteLeavesTheOldFile() throws IOException {
        File f = new File(tmp.getRoot(), "uniqueid");
        AtomicFiles.write(f, b("0123456789abcdef"));
        assertTrue(new File(tmp.getRoot(), "uniqueid.tmp").mkdir());
        try {
            AtomicFiles.write(f, b("ffffffffffffffff"));
        } catch (IOException expected) {
        }
        assertArrayEquals(b("0123456789abcdef"), AtomicFiles.read(f).bytes);
    }

    @Test
    public void readTellsMissingFromUnreadable() throws IOException {
        File missing = new File(tmp.getRoot(), "client.crt");
        AtomicFiles.Read r = AtomicFiles.read(missing);
        assertEquals(AtomicFiles.Status.MISSING, r.status);
        assertNull(r.bytes);

        File unreadable = tmp.newFolder("client.key");
        r = AtomicFiles.read(unreadable);
        assertEquals(AtomicFiles.Status.UNREADABLE, r.status);
        assertNotNull(r.error);
        assertTrue(unreadable.exists());

        File empty = tmp.newFile("empty");
        r = AtomicFiles.read(empty);
        assertEquals(AtomicFiles.Status.OK, r.status);
        assertEquals(0, r.bytes.length);
    }

    @Test
    public void readsMoreThanOneBuffer() throws IOException {
        byte[] big = new byte[10_000];
        for (int i = 0; i < big.length; i++) big[i] = (byte) i;
        File f = new File(tmp.getRoot(), "big");
        AtomicFiles.write(f, big);
        assertArrayEquals(big, AtomicFiles.read(f).bytes);
    }

    @Test
    public void setAsideKeepsTheOldestAndTheNewestCopy() throws IOException {
        File db = new File(tmp.getRoot(), "computers4.db");
        File last = null;
        for (long t : new long[]{1000, 2000, 3000}) {
            AtomicFiles.write(db, b("v" + t));
            last = AtomicFiles.setAside(db, t);
            assertNotNull(last);
            assertFalse(db.exists());
        }
        AtomicFiles.write(new File(tmp.getRoot(), "computers4.db-journal.bad-1-1500"), b("j"));
        List<String> names = Arrays.asList(tmp.getRoot().list());
        assertTrue(names.toString(), names.contains("computers4.db.bad-1-1000"));
        assertTrue(names.toString(), names.contains("computers4.db.bad-3-3000"));
        assertFalse(names.toString(), names.contains("computers4.db.bad-2-2000"));
        assertTrue(names.toString(), names.contains("computers4.db-journal.bad-1-1500"));
        assertArrayEquals(b("v1000"), AtomicFiles.read(new File(tmp.getRoot(), "computers4.db.bad-1-1000")).bytes);
        assertTrue(last.exists());
    }

    @Test
    public void aClockSteppedBackDeletesNeitherTheOldestNorTheNewCopy() throws IOException {
        File db = new File(tmp.getRoot(), "computers4.db");
        File[] made = new File[3];
        long[] times = {1000, 3000, 2000};
        for (int i = 0; i < 3; i++) {
            AtomicFiles.write(db, b("v" + i));
            made[i] = AtomicFiles.setAside(db, times[i]);
        }
        assertTrue(made[0].exists());
        assertTrue(made[2].exists());
        assertFalse(made[1].exists());
        assertArrayEquals(b("v0"), AtomicFiles.read(made[0]).bytes);
        assertArrayEquals(b("v2"), AtomicFiles.read(made[2]).bytes);
    }

    @Test
    public void restorePutsACopyBack() throws IOException {
        File db = new File(tmp.getRoot(), "computers4.db");
        AtomicFiles.write(db, b("paired"));
        File aside = AtomicFiles.setAside(db, 7);
        AtomicFiles.write(db, b("fresh"));
        assertTrue(AtomicFiles.restore(aside, db));
        assertArrayEquals(b("paired"), AtomicFiles.read(db).bytes);
        assertFalse(aside.exists());
    }

    @Test
    public void oneEventOneSequenceNumberAndThePairsKept() throws IOException {
        File db = new File(tmp.getRoot(), "computers4.db");
        File wal = new File(tmp.getRoot(), "computers4.db-wal");
        java.util.List<File> both = Arrays.asList(db, wal);
        for (long t : new long[]{100, 200, 300}) {
            AtomicFiles.write(db, b("db" + t));
            if (t != 200) AtomicFiles.write(wal, b("wal" + t));
            java.util.Map<File, File> moved = AtomicFiles.setAsideEvent(both, t);
            assertTrue(moved.containsKey(db));
        }
        List<String> names = Arrays.asList(tmp.getRoot().list());
        assertTrue(names.toString(), names.contains("computers4.db.bad-1-100"));
        assertTrue(names.toString(), names.contains("computers4.db-wal.bad-1-100"));
        assertTrue(names.toString(), names.contains("computers4.db.bad-3-300"));
        assertTrue(names.toString(), names.contains("computers4.db-wal.bad-3-300"));
        assertFalse(names.toString(), names.contains("computers4.db.bad-2-200"));
        assertEquals(names.toString(), 4, names.size());
    }

    @Test
    public void allOrNothing() throws IOException {
        File db = new File(tmp.getRoot(), "computers4.db");
        File wal = new File(tmp.getRoot(), "computers4.db-wal");
        AtomicFiles.write(db, b("db"));
        AtomicFiles.write(wal, b("wal"));
        AtomicFiles.renamer = (from, to) -> !from.equals(wal) && from.renameTo(to);
        try {
            assertTrue(AtomicFiles.setAsideEvent(Arrays.asList(db, wal), 100).isEmpty());
        } finally {
            AtomicFiles.renamer = File::renameTo;
        }
        assertArrayEquals(b("db"), AtomicFiles.read(db).bytes);
        assertArrayEquals(b("wal"), AtomicFiles.read(wal).bytes);
        assertEquals(Arrays.asList(tmp.getRoot().list()).toString(), 2, tmp.getRoot().list().length);
    }

    @Test
    public void aFileThatWontGoBackIsReported() throws IOException {
        File db = new File(tmp.getRoot(), "computers4.db");
        File wal = new File(tmp.getRoot(), "computers4.db-wal");
        AtomicFiles.write(db, b("db"));
        AtomicFiles.write(wal, b("wal"));
        AtomicFiles.renamer = (from, to) -> from.equals(db) && from.renameTo(to);
        java.util.Map<File, File> still;
        try {
            still = AtomicFiles.setAsideEvent(Arrays.asList(db, wal), 100);
        } finally {
            AtomicFiles.renamer = File::renameTo;
        }
        assertEquals(1, still.size());
        assertEquals("computers4.db.bad-1-100", still.get(db).getName());
        assertArrayEquals(b("db"), AtomicFiles.read(still.get(db)).bytes);
    }

    @Test
    public void namesAndSequences() {
        assertEquals("client.crt.bad-4-5", AtomicFiles.asideName("client.crt", 4, 5));
        assertEquals(3, AtomicFiles.nextSeq(new String[]{"a.bad-1-9", "a.bad-2-1", "b.bad-7-1", "a.bad-x-1"}, "a"));
        assertEquals(1, AtomicFiles.nextSeq(null, "a"));
        assertEquals(2, AtomicFiles.seqOf("computers4.db.bad-2-1", "computers4.db"));
        assertEquals(-1, AtomicFiles.seqOf("computers4.db-journal.bad-2-1", "computers4.db"));
        assertEquals(-1, AtomicFiles.seqOf("computers4.db.bad-", "computers4.db"));
    }

    @Test
    public void aFileBehindADeniedFolderIsUnreadableNotMissing() throws IOException {
        File dir = tmp.newFolder("files");
        File key = new File(dir, "client.key");
        AtomicFiles.write(key, b("key"));
        assertTrue(dir.setExecutable(false, false));
        try {
            org.junit.Assume.assumeFalse("running as root", key.exists());
            assertEquals(AtomicFiles.Status.UNREADABLE, AtomicFiles.read(key).status);
            assertEquals(AtomicFiles.Status.UNREADABLE, AtomicFiles.stat(key).status);
        } finally {
            assertTrue(dir.setExecutable(true, false));
        }
        assertEquals(AtomicFiles.Status.OK, AtomicFiles.read(key).status);
    }
}

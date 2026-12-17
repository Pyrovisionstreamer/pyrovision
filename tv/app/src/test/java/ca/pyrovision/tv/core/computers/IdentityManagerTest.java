package ca.pyrovision.tv.core.computers;

import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Random;

import ca.pyrovision.tv.AtomicFiles;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertTrue;

public class IdentityManagerTest {
    @Rule
    public TemporaryFolder tmp = new TemporaryFolder();

    private final List<String> notes = new ArrayList<>();

    private String resolve(File f) {
        return IdentityManager.resolve(f, notes::add, new Random(7), 0);
    }

    private static String read(File f) {
        return new String(AtomicFiles.read(f).bytes, StandardCharsets.US_ASCII);
    }

    @Test
    public void aStoredUidIsKept() throws IOException {
        File f = new File(tmp.getRoot(), "uniqueid");
        AtomicFiles.write(f, "a3227529c0ffee01".getBytes(StandardCharsets.US_ASCII));
        assertEquals("a3227529c0ffee01", resolve(f));
        assertEquals("a3227529c0ffee01", read(f));
        assertTrue(notes.isEmpty());
    }

    @Test
    public void aMissingUidIsMadeAndWritten() {
        File f = new File(tmp.getRoot(), "uniqueid");
        String uid = resolve(f);
        assertEquals(16, uid.length());
        assertEquals(uid, read(f));
        assertEquals(Arrays.asList("uniqueid"), Arrays.asList(tmp.getRoot().list()));
    }

    @Test
    public void anUnreadableUidFileIsLeftAlone() throws IOException {
        File f = tmp.newFolder("uniqueid");
        String uid = resolve(f);
        assertEquals(16, uid.length());
        assertTrue(f.isDirectory());
        assertEquals(Arrays.asList("uniqueid"), Arrays.asList(tmp.getRoot().list()));
        assertEquals(1, notes.size());
        assertTrue(notes.get(0), notes.get(0).contains("couldn't be read"));
    }

    @Test
    public void aUidFileWithoutAUidIsSetAsideNotDeleted() throws IOException {
        File f = new File(tmp.getRoot(), "uniqueid");
        AtomicFiles.write(f, "a322".getBytes(StandardCharsets.US_ASCII));
        String uid = resolve(f);
        assertEquals(uid, read(f));
        List<String> names = Arrays.asList(tmp.getRoot().list());
        assertEquals(names.toString(), 2, names.size());
        String aside = names.get(0).equals("uniqueid") ? names.get(1) : names.get(0);
        assertTrue(aside, aside.startsWith("uniqueid.bad-"));
        assertEquals("a322", read(new File(tmp.getRoot(), aside)));
        assertNotEquals("a322", uid);
    }

    @Test
    public void validUids() {
        assertEquals("0123456789abcdef", IdentityManager.valid("0123456789abcdef".getBytes(StandardCharsets.US_ASCII)));
        assertEquals("0123456789ABCDEF", IdentityManager.valid("0123456789ABCDEF\n".getBytes(StandardCharsets.US_ASCII)));
        assertEquals(null, IdentityManager.valid("0123456789abcdeg".getBytes(StandardCharsets.US_ASCII)));
        assertEquals(null, IdentityManager.valid(new byte[0]));
    }
}

package ca.pyrovision.tv;

import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.File;
import java.nio.charset.StandardCharsets;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

public class DiagnosticsTest {
    @Rule
    public TemporaryFolder tmp = new TemporaryFolder();

    @Test
    public void oneUtcLinePerEvent() {
        assertEquals("1970-01-01T00:00:01Z computers4.db didn't open x",
                Diagnostics.line(1000, "computers4.db didn't open\nx"));
    }

    @Test
    public void theFileKeepsItsNewestLines() throws Exception {
        File f = new File(tmp.getRoot(), Diagnostics.FILE_NAME);
        StringBuilder line = new StringBuilder();
        for (int i = 0; i < 100; i++) line.append('x');
        for (int i = 0; i < 2000; i++) Diagnostics.append(f, i + " " + line);
        assertTrue(f.length() <= Diagnostics.MAX_BYTES + 200);
        String text = new String(AtomicFiles.read(f).bytes, StandardCharsets.UTF_8);
        assertTrue(text.endsWith("1999 " + line + "\n"));
        assertTrue(text.substring(0, text.indexOf(' ')).matches("\\d+"));
    }
}

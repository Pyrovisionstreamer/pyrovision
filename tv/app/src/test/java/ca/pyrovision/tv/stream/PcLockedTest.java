package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

public class PcLockedTest {
    @Test
    public void only412IsTheLock() {
        assertTrue(PcLocked.launchRefused(412));
        for (int code : new int[]{200, 400, 401, 403, 404, 409, 410, 418, 423, 429, 500, 503, 507, 0, -1}) {
            assertFalse(String.valueOf(code), PcLocked.launchRefused(code));
        }
        assertFalse(GpuMemory.launchRefused(PcLocked.LAUNCH_REFUSED));
        assertTrue(StreamRecovery.resumeRefusal(PcLocked.LAUNCH_REFUSED, "The PC is locked. Unlock it at the PC to stream.")
                == StreamRecovery.ResumeRefusal.OTHER);
    }

    @Test
    public void aLockIsNoTransientStartFailure() {
        assertFalse(StreamRecovery.transientStart("app", 0, PcLocked.LAUNCH_REFUSED));
    }

    @Test
    public void theDialogsWords() throws Exception {
        String xml = read("res/values/pyro_strings.xml");
        assertTrue(xml.contains("<string name=\"pyro_pc_locked_title\">Unlock the PC to stream</string>"));
        assertTrue(xml.contains("<string name=\"pyro_pc_locked_msg\">The PC is locked. Unlock it at the PC, then start"
                + " the stream again.</string>"));
    }

    @Test
    public void theStartAndGameUseIt() throws Exception {
        String conn = read("java/ca/pyrovision/tv/core/nvstream/NvConnection.java");
        assertTrue(conn.contains("ca.pyrovision.tv.stream.PcLocked.launchRefused(e.getErrorCode())"));
        assertTrue(conn.contains("listener.pcLockedRefused(e.getErrorMessage());"));
        assertTrue(conn.contains("startRefused(appName, resumeOnly, e, context.connListener);"));
        String game = read("java/ca/pyrovision/tv/core/Game.java");
        assertTrue(game.contains("ca.pyrovision.tv.stream.PcLocked.launchRefused(errorCode)"));
        assertTrue(game.contains("getString(R.string.pyro_pc_locked_title)"));
        assertTrue(game.contains("getString(R.string.pyro_pc_locked_msg)"));
        assertTrue(game.contains("getString(R.string.pyro_pc_locked_msg), false, this::finish);"));
        assertTrue(game.contains("pyroGpuMemoryFailed || pyroPcLocked || isFinishing()"));
    }

    private static String read(String path) throws Exception {
        for (String p : new String[]{"src/main", "app/src/main", "tv/app/src/main"}) {
            File f = new File(p, path);
            if (f.isFile()) return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
        }
        throw new AssertionError("can't find " + path + " from " + new File(".").getAbsolutePath());
    }
}

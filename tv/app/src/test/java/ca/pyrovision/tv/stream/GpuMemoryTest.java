package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;

public class GpuMemoryTest {
    static final String HOST_507 = "Not enough graphics memory on the PC: about 412 MB free, a stream needs"
            + " about 600 MB. Lower the game's texture quality or close other programs, then try again.";

    @Test
    public void theTerminationArrivesAsANegativeInt() {
        assertEquals(-2147024882, (int) 0x8007000EL);
        assertTrue(GpuMemory.terminated(-2147024882));
        assertTrue(GpuMemory.terminated(GpuMemory.TERMINATED));
    }

    @Test
    public void otherTerminationsAreNot() {
        assertFalse(GpuMemory.terminated((int) 0x8007000FL));
        assertFalse(GpuMemory.terminated((int) 0x0007000EL));
        assertFalse(GpuMemory.terminated((int) 0x800e9403L));
        assertFalse(GpuMemory.terminated(MoonBridge.ML_ERROR_GRACEFUL_TERMINATION));
        assertFalse(GpuMemory.terminated(MoonBridge.ML_ERROR_NO_VIDEO_TRAFFIC));
        assertFalse(GpuMemory.terminated(MoonBridge.ML_ERROR_NO_VIDEO_FRAME));
        assertFalse(GpuMemory.terminated(MoonBridge.ML_ERROR_UNEXPECTED_EARLY_TERMINATION));
        assertFalse(GpuMemory.terminated(MoonBridge.ML_ERROR_PROTECTED_CONTENT));
        assertFalse(GpuMemory.terminated(MoonBridge.ML_ERROR_FRAME_CONVERSION));
        assertFalse(GpuMemory.terminated(-1));
        assertFalse(GpuMemory.terminated(GpuMemory.LAUNCH_REFUSED));
    }

    @Test
    public void only507IsALaunchRefusal() {
        assertTrue(GpuMemory.launchRefused(507));
        for (int code : new int[]{200, 400, 401, 403, 404, 409, 418, 470, 503, 525, 599, 0, -1}) {
            assertFalse(String.valueOf(code), GpuMemory.launchRefused(code));
        }
        assertFalse(GpuMemory.launchRefused(GpuMemory.TERMINATED));
    }

    @Test
    public void theHostsNumbersWithoutItsAdvice() {
        assertEquals("Not enough graphics memory on the PC: about 412 MB free, a stream needs about 600 MB.",
                GpuMemory.hostDetail(HOST_507));
        assertEquals("About 1.5 GB free, a stream needs 2.1 GB.",
                GpuMemory.hostDetail("  About 1.5 GB free, a stream needs 2.1 GB. Close something.  "));
        assertEquals("Free: 300 MB of 8192 MB.",
                GpuMemory.hostDetail("Not enough graphics memory. Free: 300 MB of 8192 MB. Try again."));
    }

    @Test
    public void noNumbersNoSecondLine() {
        assertNull(GpuMemory.hostDetail(null));
        assertNull(GpuMemory.hostDetail(""));
        assertNull(GpuMemory.hostDetail("   "));
        assertNull(GpuMemory.hostDetail("Insufficient Storage"));
        assertNull(GpuMemory.hostDetail("Not enough graphics memory on the PC. Close other programs."));
    }

    @Test
    public void theDialogsWords() throws Exception {
        String xml = read("res/values/pyro_strings.xml");
        assertTrue(xml.contains("<string name=\"pyro_gpu_memory_title\">Not enough graphics memory</string>"));
        assertTrue(xml.contains("<string name=\"pyro_gpu_memory_msg\">The PC\\'s graphics memory is full."
                + " Lower the game\\'s textures or close programs, then try again.</string>"));
    }

    private static String read(String path) throws Exception {
        for (String p : new String[]{"src/main", "app/src/main", "tv/app/src/main"}) {
            File f = new File(p, path);
            if (f.isFile()) return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
        }
        throw new AssertionError("can't find " + path + " from " + new File(".").getAbsolutePath());
    }
}

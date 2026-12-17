package ca.pyrovision.tv.stream;

import org.junit.Test;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Arrays;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class StreamRecoveryCodesTest {
    private static final String MCC = "jni/moonlight-core/moonlight-common-c/src";

    private static final Set<String> KNOWN_ARGUMENTS = new TreeSet<>(Arrays.asList(
            "-1", "LastSocketFail()", "err", "ML_ERROR_NO_VIDEO_TRAFFIC", "ML_ERROR_NO_VIDEO_FRAME",
            "(int)terminationErrorCode"));

    @Test
    public void limelightsCodesAreMoonBridgesAndStreamRecoverysClasses() throws IOException {
        Map<String, Integer> defined = new TreeMap<>();
        Matcher m = Pattern.compile("#define\\s+(ML_ERROR_\\w+)\\s+(-?\\d+)").matcher(read(MCC + "/Limelight.h"));
        while (m.find()) defined.put(m.group(1), Integer.parseInt(m.group(2)));
        Map<String, Integer> java = new TreeMap<>();
        java.put("ML_ERROR_GRACEFUL_TERMINATION", MoonBridge.ML_ERROR_GRACEFUL_TERMINATION);
        java.put("ML_ERROR_NO_VIDEO_TRAFFIC", MoonBridge.ML_ERROR_NO_VIDEO_TRAFFIC);
        java.put("ML_ERROR_NO_VIDEO_FRAME", MoonBridge.ML_ERROR_NO_VIDEO_FRAME);
        java.put("ML_ERROR_UNEXPECTED_EARLY_TERMINATION", MoonBridge.ML_ERROR_UNEXPECTED_EARLY_TERMINATION);
        java.put("ML_ERROR_PROTECTED_CONTENT", MoonBridge.ML_ERROR_PROTECTED_CONTENT);
        java.put("ML_ERROR_FRAME_CONVERSION", MoonBridge.ML_ERROR_FRAME_CONVERSION);
        assertEquals(java, defined);
        for (int code : defined.values()) {
            assertFalse("code " + code, StreamRecovery.lostConnection(code));
        }
        assertFalse(defined.containsValue(DecoderRecovery.CLIENT_ERROR_DECODER));
        assertFalse(defined.containsValue(GpuMemory.TERMINATED));
        assertFalse(StreamRecovery.lostConnection(DecoderRecovery.CLIENT_ERROR_DECODER));
        assertFalse(StreamRecovery.lostConnection(GpuMemory.TERMINATED));
    }

    @Test
    public void thePcsEndArrivesAsZero() throws IOException {
        String c = read(MCC + "/ControlStream.c");
        assertTrue(Pattern.compile("case 0x80030023:[^}]*?terminationErrorCode = ML_ERROR_GRACEFUL_TERMINATION",
                Pattern.DOTALL).matcher(c).find());
        assertTrue(Pattern.compile("terminationReason == 0x0100\\)[^}]*?terminationErrorCode = ML_ERROR_GRACEFUL_TERMINATION",
                Pattern.DOTALL).matcher(c).find());
        assertFalse(c.contains("0x8007000e") || c.contains("0x8007000E"));
        assertEquals(StreamRecovery.End.OUT_OF_MEMORY, StreamRecovery.classify(0x8007000E));
    }

    @Test
    public void everyTerminationArgumentIsKnown() throws IOException {
        Set<String> seen = new TreeSet<>();
        File[] sources = new File(srcMain(), MCC).listFiles((d, n) -> n.endsWith(".c"));
        Pattern call = Pattern.compile("ListenerCallbacks\\.connectionTerminated\\(\\s*([^;]*?)\\s*\\);");
        for (File f : sources) {
            Matcher m = call.matcher(read(f));
            while (m.find()) seen.add(m.group(1).replaceAll("\\s+", ""));
        }
        assertFalse(seen.isEmpty());
        Set<String> unknown = new TreeSet<>(seen);
        unknown.removeAll(KNOWN_ARGUMENTS);
        assertTrue("connectionTerminated arguments not in StreamRecovery's table: " + unknown, unknown.isEmpty());
        assertTrue(read(MCC + "/PlatformSockets.h").contains(
                "#define LastSocketFail() ((LastSocketError() != 0) ? LastSocketError() : -1)"));
    }

    @Test
    public void theSocketErrorsAreTheNativeTestsLinuxValues() throws IOException {
        String t = read("jni/moonlight-core/tests/termination_codes_test.c");
        Matcher m = Pattern.compile("CHECK_EQ\\((E[A-Z]+), (\\d+)\\);").matcher(t);
        Set<Integer> nativeValues = new TreeSet<>();
        while (m.find()) nativeValues.add(Integer.parseInt(m.group(2)));
        Set<Integer> javaValues = new TreeSet<>();
        for (int e : StreamRecovery.SOCKET_ERRORS) javaValues.add(e);
        assertEquals(nativeValues, javaValues);
        assertEquals(12, javaValues.size());
    }

    private static String read(String underSrcMain) throws IOException {
        return read(new File(srcMain(), underSrcMain));
    }

    private static String read(File f) throws IOException {
        return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
    }

    private static File srcMain() {
        for (String p : new String[] {"src/main", "app/src/main", "tv/app/src/main"}) {
            File f = new File(p);
            if (new File(f, "AndroidManifest.xml").isFile()) return f;
        }
        throw new AssertionError("can't find src/main from " + new File(".").getAbsolutePath());
    }
}

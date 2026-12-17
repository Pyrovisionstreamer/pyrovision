package ca.pyrovision.tv.core;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.junit.Test;

import java.io.File;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public class MoonBridgeJniSignatureTest {
    private static final String BRIDGE = "ca.pyrovision.tv.core.nvstream.jni.MoonBridge";

    static File jniDir() {
        for (String p : new String[] {"src/main/jni/moonlight-core", "app/src/main/jni/moonlight-core",
                "tv/app/src/main/jni/moonlight-core"}) {
            File f = new File(p);
            if (new File(f, "callbacks.c").isFile()) return f;
        }
        throw new AssertionError("can't find moonlight-core from " + new File(".").getAbsolutePath());
    }

    static String read(String name) throws Exception {
        return new String(Files.readAllBytes(new File(jniDir(), name).toPath()), StandardCharsets.UTF_8);
    }

    static String jniType(Class<?> c) {
        if (c == int.class) return "I";
        if (c == long.class) return "J";
        if (c == char.class) return "C";
        if (c == short.class) return "S";
        if (c == byte.class) return "B";
        if (c == boolean.class) return "Z";
        if (c == float.class) return "F";
        if (c == double.class) return "D";
        if (c == void.class) return "V";
        if (c.isArray()) return "[" + jniType(c.getComponentType());
        return "L" + c.getName().replace('.', '/') + ";";
    }

    static String signature(Method m) {
        StringBuilder sb = new StringBuilder("(");
        for (Class<?> p : m.getParameterTypes()) sb.append(jniType(p));
        return sb.append(')').append(jniType(m.getReturnType())).toString();
    }

    static Class<?> bridge() throws Exception {
        return Class.forName(BRIDGE, false, MoonBridgeJniSignatureTest.class.getClassLoader());
    }

    @Test
    public void everyCallbackSignatureMatchesMoonBridge() throws Exception {
        Matcher m = Pattern.compile("GetStaticMethodID\\(env, clazz, \"(\\w+)\", \"([^\"]+)\"\\)")
                .matcher(read("callbacks.c"));
        Class<?> c = bridge();
        int checked = 0;
        List<String> problems = new ArrayList<>();
        while (m.find()) {
            String name = m.group(1), sig = m.group(2);
            List<String> found = new ArrayList<>();
            for (Method method : c.getDeclaredMethods()) {
                if (method.getName().equals(name) && Modifier.isStatic(method.getModifiers())) found.add(signature(method));
            }
            if (!found.contains(sig)) problems.add(name + " " + sig + " (MoonBridge has " + found + ")");
            checked++;
        }
        assertTrue("found only " + checked + " GetStaticMethodID calls", checked >= 20);
        assertTrue("JNI signatures that don't match MoonBridge: " + problems, problems.isEmpty());
    }

    @Test
    public void submitDecodeUnitCarriesTheRtpTimestamp() throws Exception {
        String src = read("callbacks.c");
        assertTrue(src.contains("\"bridgeDrSubmitDecodeUnit\", \"([BIIIICJJJI)I\""));
        assertTrue(src.contains("\"bridgeDrPyroFrame\", \"(ICJJJIIIIIIJJ)V\""));
        int calls = 0, idx = 0;
        while ((idx = src.indexOf("(jint)decodeUnit->rtpTimestamp", idx)) >= 0) {
            calls++;
            idx++;
        }
        assertEquals(3, calls);
    }

    @Test
    public void everyFrameCallCarriesTheLastPacketTime() throws Exception {
        String src = read("callbacks.c");
        int calls = 0, idx = 0;
        while ((idx = src.indexOf("(jlong)decodeUnit->enqueueTimeUs,", idx)) >= 0) {
            String next = src.substring(idx + "(jlong)decodeUnit->enqueueTimeUs,".length()).trim();
            assertTrue(next, next.startsWith("(jlong)decodeUnit->lastPacketReceiveTimeUs,"));
            calls++;
            idx++;
        }
        assertEquals(3, calls);
    }

    @Test
    public void everyNativeMethodHasAnImplementation() throws Exception {
        StringBuilder all = new StringBuilder();
        for (File f : jniDir().listFiles()) {
            if (f.getName().endsWith(".c")) all.append(new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8));
        }
        String prefix = "Java_" + BRIDGE.replace('.', '_') + "_";
        List<String> missing = new ArrayList<>();
        for (Method method : bridge().getDeclaredMethods()) {
            if (!Modifier.isNative(method.getModifiers())) continue;
            if (!all.toString().contains(prefix + method.getName() + "(")) missing.add(method.getName());
        }
        if (!missing.isEmpty()) fail("native methods without a C implementation: " + missing);
    }
}

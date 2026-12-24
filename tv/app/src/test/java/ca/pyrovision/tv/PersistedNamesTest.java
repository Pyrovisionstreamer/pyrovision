package ca.pyrovision.tv;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.junit.Test;

import java.io.File;
import java.io.IOException;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public class PersistedNamesTest {

    private static Object staticField(String className, String field) throws Exception {
        Class<?> c = Class.forName(className, false, PersistedNamesTest.class.getClassLoader());
        Field f = c.getDeclaredField(field);
        f.setAccessible(true);
        return f.get(null);
    }

    @Test
    public void computerDatabaseNamesAreUnchanged() throws Exception {
        assertEquals("computers4.db", staticField("ca.pyrovision.tv.core.computers.ComputerDatabaseManager", "COMPUTER_DB_NAME"));
        assertEquals("computers3.db", staticField("ca.pyrovision.tv.core.computers.LegacyDatabaseReader3", "COMPUTER_DB_NAME"));
        assertEquals("computers2.db", staticField("ca.pyrovision.tv.core.computers.LegacyDatabaseReader2", "COMPUTER_DB_NAME"));
        assertEquals("computers.db", staticField("ca.pyrovision.tv.core.computers.LegacyDatabaseReader", "COMPUTER_DB_NAME"));
    }

    @Test
    public void clientIdentityFileNamesAreUnchanged() throws Exception {
        assertEquals("uniqueid", staticField("ca.pyrovision.tv.core.computers.IdentityManager", "UNIQUE_ID_FILE_NAME"));
        assertEquals("client.crt", staticField("ca.pyrovision.tv.core.binding.crypto.AndroidCryptoProvider", "CERT_FILE_NAME"));
        assertEquals("client.key", staticField("ca.pyrovision.tv.core.binding.crypto.AndroidCryptoProvider", "KEY_FILE_NAME"));
    }

    @Test
    public void sharedPreferenceFileNamesAreUnchanged() throws Exception {
        assertEquals("pyrovision_link", staticField("ca.pyrovision.tv.link.LinkStore", "FILE"));
        assertEquals("pyro_tuner", staticField("ca.pyrovision.tv.stream.TunerMemory", "FILE"));
        assertEquals("pyro_tv_update", staticField("ca.pyrovision.tv.update.TvUpdateNotice", "FILE"));
        assertEquals("hidden_version_code", staticField("ca.pyrovision.tv.update.TvUpdateNotice", "HIDDEN"));

        assertEquals("OSC", staticField("ca.pyrovision.tv.core.binding.input.virtual_controller.VirtualControllerConfigurationLoader", "OSC_PREFERENCE"));
        assertEquals("GlPreferences", staticField("ca.pyrovision.tv.core.preferences.GlPreferences", "PREF_NAME"));
        assertEquals("DecoderTombstone", staticField("ca.pyrovision.tv.core.utils.UiHelper", "DECODER_TOMBSTONE_PREFS"));
    }

    @Test
    public void pyroWaveProbeNamesAreUnchanged() throws Exception {
        String store = "ca.pyrovision.tv.pyrowave.ProbeStore";
        assertEquals("pyro_pyrowave", staticField(store, "FILE"));
        String[][] keys = {
            {"K_KEY", "key"}, {"K_STATE", "state"}, {"K_REASON", "reason"}, {"K_DETAIL", "detail"},
            {"K_RENDERER", "renderer_starting"}, {"K_RENDERER_PATH", "renderer_path"}, {"K_STRIKES", "renderer_strikes"},
            {"K_STRIKE_REASON", "renderer_strike_reason"}, {"K_ATTEMPTS", "attempts"}, {"K_RETRYABLE", "retryable"},
            {"K_DECODE", "decode_p95_us_"}, {"K_HINT", "hint"}, {"K_PATH", "path_"}, {"K_SKIP", "skip_path"},
            {"K_SKIP_KEY", "skip_path_key"}, {"K_SKIP_REASON", "skip_path_reason"}, {"K_HANGS", "hangs"},
            {"K_OPEN", "open_"}, {"K_REMEASURED", "remeasured"},
            {"K_CHOSEN", "decode_path"}, {"K_SIZES_RUNNING", "sizes_running"}, {"K_STRIKE_PATH", "renderer_strike_path"},
        };
        for (String[] k : keys) assertEquals(k[0], k[1], staticField(store, k[0]));
        assertEquals("library_id", staticField("ca.pyrovision.tv.pyrowave.PyroProbe", "K_LIBRARY_ID"));
        assertEquals("library_id_install", staticField("ca.pyrovision.tv.pyrowave.PyroProbe", "K_LIBRARY_INSTALL"));
    }

    @Test
    public void applicationIdAndLauncherAreUnchanged() {
        assertEquals("ca.pyrovision.tv.debug", BuildConfig.APPLICATION_ID);
        assertEquals("ca.pyrovision.tv.HomeActivity", HomeActivity.class.getName());
        assertEquals("ca.pyrovision.tv", R.class.getPackage().getName());
    }

    private static File srcMain() {
        for (String p : new String[] {"src/main", "app/src/main", "tv/app/src/main"}) {
            File f = new File(p);
            if (new File(f, "AndroidManifest.xml").isFile()) return f;
        }
        throw new AssertionError("can't find src/main from " + new File(".").getAbsolutePath());
    }

    private static String read(File f) throws IOException {
        return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
    }

    private static void assertLoadable(String className, String where) {
        try {
            Class.forName(className, false, PersistedNamesTest.class.getClassLoader());
        } catch (ClassNotFoundException e) {
            fail(where + " names " + className + ", which doesn't exist");
        }
    }

    @Test
    public void manifestComponentsAreFullyQualifiedAndExist() throws IOException {
        String manifest = read(new File(srcMain(), "AndroidManifest.xml"));
        Matcher m = Pattern.compile("<(activity|service|receiver|provider)\\b[^>]*?android:name=\"([^\"]+)\"",
                Pattern.DOTALL).matcher(manifest);
        int n = 0;
        while (m.find()) {
            String name = m.group(2);
            assertFalse("relative component name " + name, name.startsWith("."));
            assertTrue(name, name.startsWith("ca.pyrovision.tv."));
            assertLoadable(name, "AndroidManifest.xml");
            n++;
        }
        assertEquals("activities + services in the manifest", 10, n);
    }

    @Test
    public void customViewsInXmlExist() throws IOException {
        List<File> xml = new ArrayList<>();
        for (String dir : new String[] {"res/layout", "res/xml"}) {
            File[] fs = new File(srcMain(), dir).listFiles((d, name) -> name.endsWith(".xml"));
            if (fs != null) java.util.Collections.addAll(xml, fs);
        }
        Pattern tag = Pattern.compile("<((?:ca|com)\\.[A-Za-z0-9_.]+)");
        int n = 0;
        for (File f : xml) {
            Matcher m = tag.matcher(read(f));
            while (m.find()) {
                assertLoadable(m.group(1), f.getName());
                n++;
            }
        }
        assertTrue("found the custom views", n >= 2);
    }

    @Test
    public void nativeExportsMatchMoonBridge() throws Exception {
        Class<?> bridge = Class.forName("ca.pyrovision.tv.core.nvstream.jni.MoonBridge", false,
                PersistedNamesTest.class.getClassLoader());
        File core = new File(srcMain(), "jni/moonlight-core");
        String c = read(new File(core, "callbacks.c")) + read(new File(core, "simplejni.c"));

        String binary = bridge.getName().replace('.', '/');
        assertTrue("FindClass(\"" + binary + "\") in callbacks.c", c.contains("FindClass(env, \"" + binary + "\")"));
        assertFalse("old JNI names left", c.contains("com_limelight") || c.contains("com/limelight"));

        String prefix = "Java_" + bridge.getName().replace('.', '_') + "_";
        int natives = 0;
        for (Method method : bridge.getDeclaredMethods()) {
            if (!Modifier.isNative(method.getModifiers())) continue;
            assertFalse(method.getName(), method.getName().contains("_"));
            assertTrue("no export for MoonBridge." + method.getName(), c.contains(prefix + method.getName() + "("));
            natives++;
        }
        assertEquals(35, natives);
    }

    @Test
    public void pyroWaveRendererExportsMatchPyroWaveNative() throws Exception {
        Class<?> nat = Class.forName("ca.pyrovision.tv.pyrowave.PyroWaveNative", false,
                PersistedNamesTest.class.getClassLoader());
        String c = read(new File(srcMain(), "jni/pyrowave-renderer/pyrowave_renderer.cpp"));
        String prefix = "Java_" + nat.getName().replace('.', '_') + "_";
        int natives = 0;
        for (Method method : nat.getDeclaredMethods()) {
            if (!Modifier.isNative(method.getModifiers())) continue;
            assertFalse(method.getName(), method.getName().contains("_"));
            assertTrue("no export for PyroWaveNative." + method.getName(), c.contains(prefix + method.getName() + "("));
            natives++;
        }
        assertEquals(8, natives);
        String cb = read(new File(srcMain(), "jni/moonlight-core/callbacks.c"));
        assertTrue(cb.contains("\"bridgeDrPyroFrame\", \"(ICJJJIIIIIIJJ)V\""));
        Method m = Class.forName("ca.pyrovision.tv.core.nvstream.jni.MoonBridge", false,
                PersistedNamesTest.class.getClassLoader()).getDeclaredMethod("bridgeDrPyroFrame",
                int.class, char.class, long.class, long.class, long.class, int.class, int.class, int.class, int.class,
                int.class, int.class, long.class, long.class);
        assertTrue(Modifier.isStatic(m.getModifiers()));
    }
}

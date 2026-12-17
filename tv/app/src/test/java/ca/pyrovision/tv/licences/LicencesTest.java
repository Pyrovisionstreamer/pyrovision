package ca.pyrovision.tv.licences;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.junit.Test;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.TreeSet;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public class LicencesTest {
    private static File srcMain() {
        for (String p : new String[] {"src/main", "app/src/main", "tv/app/src/main"}) {
            File f = new File(p);
            if (new File(f, "AndroidManifest.xml").isFile()) return f;
        }
        throw new AssertionError("can't find src/main from " + new File(".").getAbsolutePath());
    }

    private static File apkAssets() {
        String p = System.getProperty("pyro.mergedAssets");
        if (p == null) fail("pyro.mergedAssets is not set: run LicencesTest through Gradle (testDebugUnitTest)");
        File f = new File(p);
        assertTrue("merged assets missing: " + f, f.isDirectory());
        return f;
    }

    private static File dir() {
        return new File(apkAssets(), LicenceIndex.DIR);
    }

    private static File tv() {
        return srcMain().getAbsoluteFile().getParentFile().getParentFile().getParentFile();
    }

    private static String read(File f) throws IOException {
        return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
    }

    private static List<LicenceIndex.Component> index() throws Exception {
        return LicenceIndex.parse(read(new File(apkAssets(), LicenceIndex.FILE)));
    }

    @Test
    public void everyListedFileIsThereAndEveryFileIsListed() throws Exception {
        Set<String> listed = new TreeSet<>();
        Set<String> names = new HashSet<>();
        for (LicenceIndex.Component c : index()) {
            assertTrue("duplicate entry " + c.name, names.add(c.name));
            assertFalse(c.name + ": no licence", c.licence.isEmpty());
            for (String f : c.files) {
                File file = new File(dir(), f);
                assertTrue(c.name + ": " + f + " is missing", file.isFile());
                assertTrue(c.name + ": " + f + " is empty", file.length() > 100);
                listed.add(f);
            }
        }
        Set<String> present = new TreeSet<>();
        collect(dir(), "", present);
        present.remove("index.json");
        assertEquals("files in assets/licenses that no entry shows", present, listed);
    }

    private static void collect(File d, String prefix, Set<String> out) {
        File[] fs = d.listFiles();
        if (fs == null) return;
        for (File f : fs) {
            if (f.isDirectory()) collect(f, prefix + f.getName() + "/", out);
            else out.add(prefix + f.getName());
        }
    }

    @Test
    public void theApkCarriesTheTvLicenceAndNotice() throws IOException {
        for (String f : new String[] {"LICENSE.txt", "NOTICE"}) {
            assertArrayEquals("the APK's assets/licenses/" + f + " differs from tv/" + f,
                    Files.readAllBytes(new File(tv(), f).toPath()),
                    Files.readAllBytes(new File(dir(), f).toPath()));
            assertFalse("src/main/assets/licenses/" + f + ": keep it in tv/ only (app/build.gradle copies it)",
                    new File(srcMain(), "assets/" + LicenceIndex.DIR + "/" + f).exists());
        }
        String gpl = read(new File(dir(), "LICENSE.txt"));
        assertTrue(gpl.contains("GNU GENERAL PUBLIC LICENSE") && gpl.contains("Version 3, 29 June 2007"));
    }

    @Test
    public void theAppAndThePyroWaveLibrariesAreListed() throws Exception {
        Set<String> files = new HashSet<>();
        boolean app = false;
        for (LicenceIndex.Component c : index()) {
            files.addAll(c.files);
            app |= c.app;
        }
        assertTrue("no entry for Pyrovision TV itself", app);
        for (String f : new String[] {"LICENSE.txt", "NOTICE", "third-party/pyrowave/LICENSE",
                "third-party/granite/LICENSE", "third-party/volk/LICENSE.md",
                "third-party/vulkan-headers/LICENSE.md"}) {
            assertTrue(f + " (checked by check-licences.sh) is not shown", files.contains(f));
        }
    }

    @Test
    public void everyGradleDependencyHasAnEntry() throws Exception {
        Set<String> covered = new HashSet<>();
        for (LicenceIndex.Component c : index()) covered.addAll(c.maven);
        String gradle = read(new File(srcMain().getAbsoluteFile().getParentFile().getParentFile(), "build.gradle"));
        Matcher m = Pattern.compile("(?m)^\\s*implementation\\s+['\"]([^'\"]+)['\"]").matcher(gradle);
        List<String> missing = new ArrayList<>();
        int n = 0;
        while (m.find()) {
            n++;
            if (!covered.contains(m.group(1))) missing.add(m.group(1));
        }
        assertTrue("no implementation dependencies found in build.gradle", n > 0);
        Matcher v = Pattern.compile("(?m)^\\s*implementation\\s+files\\(['\"]libs/([^'\"/]+)-([0-9][^-'\"/]*)\\.(?:aar|jar)['\"]\\)")
                .matcher(gradle);
        while (v.find()) {
            boolean listed = false;
            for (String coordinate : covered) listed |= coordinate.endsWith(":" + v.group(1) + ":" + v.group(2));
            if (!listed) missing.add("libs/" + v.group(1) + "-" + v.group(2));
            assertTrue("libs/" + v.group(1) + " is not in the tree",
                    new File(srcMain().getAbsoluteFile().getParentFile().getParentFile(),
                            "libs/" + v.group(1) + "-" + v.group(2) + ".aar").isFile()
                            || new File(srcMain().getAbsoluteFile().getParentFile().getParentFile(),
                            "libs/" + v.group(1) + "-" + v.group(2) + ".jar").isFile());
        }
        if (!missing.isEmpty()) {
            fail("dependencies without an entry (or at another version) in assets/licenses/index.json: " + missing);
        }
    }
}

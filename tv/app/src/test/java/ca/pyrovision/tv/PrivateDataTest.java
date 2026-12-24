package ca.pyrovision.tv;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertTrue;

import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import ca.pyrovision.tv.link.LinkJson;
import ca.pyrovision.tv.ui.Res;

public class PrivateDataTest {
    @Rule
    public TemporaryFolder tmp = new TemporaryFolder();

    private static byte[] b(String s) {
        return s.getBytes(StandardCharsets.UTF_8);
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

    @Test
    public void setAsideCopiesGoToTheirOwnFolder() throws IOException {
        File files = tmp.newFolder("files");
        File noBackup = tmp.newFolder("no_backup");
        File key = new File(files, "client.key");
        File crt = new File(files, "client.crt");
        AtomicFiles.write(key, b("k1"));
        AtomicFiles.write(crt, b("c1"));
        assertEquals(2, AtomicFiles.setAsideEvent(Arrays.asList(crt, key), 1000, noBackup).size());
        assertEquals(Collections.emptyList(), Arrays.asList(files.list()));
        List<String> aside = Arrays.asList(noBackup.list());
        assertTrue(aside.toString(), aside.contains("client.key.bad-1-1000"));
        assertTrue(aside.toString(), aside.contains("client.crt.bad-1-1000"));

        for (long t : new long[] {2000, 3000}) {
            AtomicFiles.write(key, b("k" + t));
            AtomicFiles.write(crt, b("c" + t));
            AtomicFiles.setAsideEvent(Arrays.asList(crt, key), t, noBackup);
        }
        aside = Arrays.asList(noBackup.list());
        assertEquals(aside.toString(), 4, aside.size());
        assertTrue(aside.toString(), aside.contains("client.key.bad-1-1000"));
        assertTrue(aside.toString(), aside.contains("client.key.bad-3-3000"));
        assertEquals("k3000", new String(AtomicFiles.read(new File(noBackup, "client.key.bad-3-3000")).bytes,
                StandardCharsets.UTF_8));

        File uid = new File(files, "uniqueid");
        AtomicFiles.write(uid, b("x"));
        assertNotNull(AtomicFiles.setAside(uid, 4000, noBackup));
        assertTrue(new File(noBackup, "uniqueid.bad-1-4000").isFile());
    }

    @Test
    public void earlierCopiesMoveOnceAndKeepTheirSequence() throws IOException {
        File files = tmp.newFolder("files");
        File noBackup = new File(tmp.getRoot(), "no_backup");
        AtomicFiles.write(new File(files, "client.key.bad-1-1000"), b("oldest"));
        AtomicFiles.write(new File(files, "client.crt.bad-1-1000"), b("oldest crt"));
        AtomicFiles.write(new File(files, "client.key.bad-4-4000"), b("newest"));
        AtomicFiles.write(new File(files, "client.key"), b("live"));
        AtomicFiles.write(new File(files, "computers4.db.bad-1-1000"), b("not an identity file"));
        assertEquals(3, AtomicFiles.moveAsideCopies(files, noBackup, Arrays.asList("client.crt", "client.key")));
        assertEquals(Arrays.asList("client.key", "computers4.db.bad-1-1000"), sorted(files.list()));
        assertEquals(Arrays.asList("client.crt.bad-1-1000", "client.key.bad-1-1000", "client.key.bad-4-4000"),
                sorted(noBackup.list()));
        assertEquals(0, AtomicFiles.moveAsideCopies(files, noBackup, Arrays.asList("client.crt", "client.key")));
        File key = new File(files, "client.key");
        AtomicFiles.setAside(key, 5000, noBackup);
        assertEquals(Arrays.asList("client.crt.bad-1-1000", "client.key.bad-1-1000", "client.key.bad-5-5000"),
                sorted(noBackup.list()));
        AtomicFiles.write(new File(files, "client.key.bad-1-1000"), b("a stray"));
        assertEquals(0, AtomicFiles.moveAsideCopies(files, noBackup, Collections.singletonList("client.key")));
        assertEquals("oldest", new String(AtomicFiles.read(new File(noBackup, "client.key.bad-1-1000")).bytes,
                StandardCharsets.UTF_8));
    }

    private static List<String> sorted(String[] names) {
        List<String> l = Arrays.asList(names);
        Collections.sort(l);
        return l;
    }

    @Test
    public void backupsLeaveOutTheIdentityAndItsWriteCopies() throws IOException {
        String[] names = {"client.crt", "client.key", "uniqueid"};
        String full = read(new File(srcMain(), "res/xml/backup_rules.xml"));
        String s = read(new File(srcMain(), "res/xml/backup_rules_s.xml"));
        for (String n : names) {
            for (String path : new String[] {n, n + ".tmp"}) {
                String rule = "<exclude domain=\"file\" path=\"" + path + "\"/>";
                assertEquals(path + " in backup_rules.xml", 1, count(full, rule));
                assertEquals(path + " in backup_rules_s.xml", 2, count(s, rule));
            }
        }
    }

    // source-text: backup rules are read by the platform, not by app code
    @Test
    public void androidTwelveCloudBackupNeedsEncryption() {
        org.w3c.dom.NodeList cloud = Res.xml("res/xml/backup_rules_s.xml").getElementsByTagName("cloud-backup");
        assertEquals(1, cloud.getLength());
        assertEquals("true", ((org.w3c.dom.Element) cloud.item(0)).getAttribute("disableIfNoEncryptionCapabilities"));
    }

    // source-text: backup rules are read by the platform, not by app code
    @Test
    public void androidElevenBackupNeedsEncryptionOrATransfer() {
        org.w3c.dom.Element rules = Res.xml("res/xml/backup_rules.xml").getDocumentElement();
        org.w3c.dom.NodeList includes = rules.getElementsByTagName("include");
        List<String> found = new java.util.ArrayList<>();
        for (int i = 0; i < includes.getLength(); i++) {
            org.w3c.dom.Element e = (org.w3c.dom.Element) includes.item(i);
            found.add(e.getAttribute("domain") + " " + e.getAttribute("path") + " " + e.getAttribute("requireFlags"));
        }
        List<String> expected = new java.util.ArrayList<>();
        for (String domain : new String[] {"database", "external", "file"}) {
            for (String flag : new String[] {"clientSideEncryption", "deviceToDeviceTransfer"}) {
                expected.add(domain + " . " + flag);
            }
        }
        assertEquals(expected, found);

        org.w3c.dom.NodeList excludes = rules.getElementsByTagName("exclude");
        java.util.Set<String> left = new java.util.TreeSet<>();
        for (int i = 0; i < excludes.getLength(); i++) {
            org.w3c.dom.Element e = (org.w3c.dom.Element) excludes.item(i);
            left.add(e.getAttribute("domain") + " " + e.getAttribute("path"));
        }
        assertEquals(new java.util.TreeSet<>(Arrays.asList("sharedpref .", "file client.crt", "file client.key",
                "file uniqueid", "file client.crt.tmp", "file client.key.tmp", "file uniqueid.tmp")), left);
        assertEquals(7, excludes.getLength());
    }

    private static int count(String text, String what) {
        int n = 0;
        for (int i = text.indexOf(what); i >= 0; i = text.indexOf(what, i + 1)) n++;
        return n;
    }

    @Test
    public void noTvChannelPermissions() throws IOException {
        String manifest = read(new File(srcMain(), "AndroidManifest.xml"));
        Matcher m = Pattern.compile("<uses-permission\\b[^>]*android:name=\"([^\"]+)\"").matcher(manifest);
        StringBuilder all = new StringBuilder();
        while (m.find()) all.append(m.group(1)).append('\n');
        assertFalse(all.toString(), all.toString().contains("EPG_DATA"));
        assertTrue(all.toString(), all.toString().contains("android.permission.CAPTURE_KEYBOARD"));
        assertTrue(read(new File(srcMain(), "java/ca/pyrovision/tv/core/Game.java")).contains("setKeyboardCaptureEnabled"));
    }

    @Test
    public void onlyThisProcessesMarkCounts() {
        assertTrue(AppIntents.isOurs("n-1", "n-1"));
        assertFalse(AppIntents.isOurs(null, "n-1"));
        assertFalse(AppIntents.isOurs("", "n-1"));
        assertFalse(AppIntents.isOurs("n-2", "n-1"));
        assertFalse(AppIntents.isOurs("n-1", ""));
        assertFalse(AppIntents.isOurs("n-1", null));
        assertFalse(AppIntents.isOurs("true"));
        assertFalse(AppIntents.isOurs(null));
    }

    @Test
    public void startPollingWaitsForResume() throws IOException {
        String home = read(new File(srcMain(), "java/ca/pyrovision/tv/HomeActivity.java"));
        Matcher m = Pattern.compile("private void startPolling\\(\\) \\{(.*?)\\n    \\}", Pattern.DOTALL).matcher(home);
        assertTrue(m.find());
        assertTrue(m.group(1), m.group(1).contains("!resumed) return;"));
    }

    private static String homeMethod(String name) throws IOException {
        String home = read(new File(srcMain(), "java/ca/pyrovision/tv/HomeActivity.java"));
        Matcher m = Pattern.compile("private void " + name + "\\(Intent intent\\) \\{(.*?)\\n    \\}", Pattern.DOTALL)
                .matcher(home);
        assertTrue(name, m.find());
        return m.group(1);
    }

    @Test
    public void homeActsOnlyOnThisAppsOwnIntents() throws IOException {
        String guard = "if (!AppIntents.fromThisApp(intent)) return;";
        String settings = homeMethod("takeSettingsAction");
        assertTrue(settings, settings.contains(guard));
        assertTrue(settings, settings.indexOf(guard) < settings.indexOf("openPairing()"));
        assertTrue(settings, settings.indexOf(guard) < settings.indexOf("confirmForget()"));
        String pairStream = homeMethod("takePairStreamExtra");
        assertTrue(pairStream, pairStream.contains(guard));
        assertTrue(pairStream, pairStream.indexOf(guard) < pairStream.indexOf("pairStreamWanted = true"));
        assertTrue(pairStream, pairStream.indexOf(guard) < pairStream.indexOf("maybePairStream()"));
    }

    @Test
    public void thePairingDeadlineUsesAMonotonicClock() throws IOException {
        String session = read(new File(srcMain(), "java/ca/pyrovision/tv/link/PairingSession.java"));
        assertFalse(session, session.contains("currentTimeMillis"));
        Matcher m = Pattern.compile("SystemClock::elapsedRealtime, listener\\);").matcher(session);
        int defaults = 0;
        while (m.find()) defaults++;
        assertEquals(2, defaults);
    }

    @Test
    public void updatesOnlyFromOurOwnReleasePages() throws Exception {
        String[] ours = {
                "https://github.com/Pyrovisionstreamer/pyrovision-testers/releases/tag/pyrovision-0.1.0.e17",
                "https://github.com/Pyrovisionstreamer/pyrovision-testers/releases",
                "https://github.com/pyrovisionstreamer/pyrovision/releases/latest",
        };
        for (String u : ours) assertTrue(u, LinkJson.isOwnReleasePage(LinkJson.checkedPageUrl(u)));
        String[] others = {
                "https://github.com/",
                "https://github.com/x",
                "https://github.com/Pyrovisionstreamer",
                "https://github.com/Pyrovisionstreamer/pyrovision-testers",
                "https://github.com/Pyrovisionstreamer/pyrovision-testers/issues/1",
                "https://github.com/someone/pyrovision-testers/releases",
                "https://github.com/Pyrovisionstreamer-x/r/releases",
                "https://github.com/Pyrovisionstreamer//releases",
                "https://example.com/Pyrovisionstreamer/r/releases",
                null,
        };
        for (String u : others) assertFalse(String.valueOf(u), LinkJson.isOwnReleasePage(LinkJson.checkedPageUrl(u)));
        assertEquals(null, LinkJson.tvUpdate(new org.json.JSONObject().put("tv",
                new org.json.JSONObject().put("versionCode", 5).put("page_url", "https://github.com/x/y/releases"))));
        assertNotNull(LinkJson.tvUpdate(new org.json.JSONObject().put("tv",
                new org.json.JSONObject().put("versionCode", 5).put("page_url", ours[0]))));
    }
}

package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.link.LinkModels.Status;
import ca.pyrovision.tv.link.LinkModels.TvUpdate;

public class LinkJsonTvUpdateTest {
    private static final String PAGE =
            "https://github.com/Pyrovisionstreamer/pyrovision-testers/releases/tag/pyrovision-0.1.0.e17";

    private static Status status(String update) throws LinkException {
        return LinkJson.status("{\"streaming\": false, \"engine\": {\"running\": true, \"version\": \"r17\"},"
                + " \"health\": \"unknown\"" + (update != null ? ", \"update\": " + update : "") + "}");
    }

    private static TvUpdate tv(String tvJson) throws LinkException {
        return status("{\"tv\": " + tvJson + "}").tvUpdate;
    }

    @Test
    public void theLinkApiExample() throws Exception {
        TvUpdate u = tv("{\"versionCode\": 5, \"versionName\": \"0.1.1\","
                + " \"notes\": \"PyroWave on AMD GPUs. Faster pairing.\", \"page_url\": \"" + PAGE + "\"}");
        assertNotNull(u);
        assertEquals(5, u.versionCode);
        assertEquals("0.1.1", u.versionName);
        assertEquals("PyroWave on AMD GPUs. Faster pairing.", u.notes);
        assertEquals(PAGE, u.pageUrl);
    }

    @Test
    public void absent() throws Exception {
        assertNull(status(null).tvUpdate);
        assertNull(status("null").tvUpdate);
        assertNull(status("{}").tvUpdate);
        assertNull(status("{\"host\": {\"version\": \"0.2.0\"}}").tvUpdate);
        assertNull(tv("null"));
    }

    @Test
    public void malformedIsNoUpdate() throws Exception {
        String url = ", \"page_url\": \"" + PAGE + "\"";
        assertNull("tv not an object", tv("[5]"));
        assertNull("update not an object", status("\"tv\"").tvUpdate);
        assertNull("no versionCode", tv("{\"versionName\": \"0.1.1\"" + url + "}"));
        assertNull("versionCode a string", tv("{\"versionCode\": \"5\"" + url + "}"));
        assertNull("versionCode 0", tv("{\"versionCode\": 0" + url + "}"));
        assertNull("versionCode negative", tv("{\"versionCode\": -3" + url + "}"));
        assertNull("versionCode not whole", tv("{\"versionCode\": 5.5" + url + "}"));
        assertNull("versionCode past Android's limit", tv("{\"versionCode\": 2100000001" + url + "}"));
        assertNull("versionCode huge", tv("{\"versionCode\": 1e30" + url + "}"));
        assertNull("no page_url", tv("{\"versionCode\": 5, \"versionName\": \"0.1.1\"}"));
        assertNull("page_url null", tv("{\"versionCode\": 5, \"page_url\": null}"));
        assertNull("page_url http", tv("{\"versionCode\": 5, \"page_url\": \"http://example.com/r\"}"));
        assertNull("page_url not a URL", tv("{\"versionCode\": 5, \"page_url\": \"releases page\"}"));
        assertNull("page_url another scheme", tv("{\"versionCode\": 5, \"page_url\": \"javascript:alert(1)\"}"));
        Status s = status("{\"tv\": {\"versionCode\": \"x\"}}");
        assertEquals("r17", s.engineVersion);
    }

    @Test
    public void lenientWhereItCanBe() throws Exception {
        TvUpdate u = tv("{\"versionCode\": 2100000000, \"page_url\": \"" + PAGE + "\", \"extra\": 1}");
        assertNotNull(u);
        assertEquals(2_100_000_000, u.versionCode);
        assertEquals("no versionName: the code", "2100000000", u.versionName);
        assertEquals("", u.notes);
        assertEquals(PAGE, u.pageUrl);
        assertEquals(5, tv("{\"versionCode\": 5.0, \"versionName\": \"\", \"page_url\": \"" + PAGE + "\"}").versionCode);

        StringBuilder notes = new StringBuilder();
        for (int i = 0; i < 2100; i++) notes.append('n');
        StringBuilder name = new StringBuilder();
        for (int i = 0; i < 80; i++) name.append('1');
        u = tv("{\"versionCode\": 6, \"versionName\": \"" + name + "\", \"notes\": \"" + notes
                + "\", \"page_url\": \"" + PAGE + "\"}");
        assertEquals(2000, u.notes.length());
        assertEquals(64, u.versionName.length());
    }

    @Test
    public void limitsCountCodePointsAndNeverSplitAPair() throws Exception {
        String rocket = "🚀";
        StringBuilder notes = new StringBuilder();
        for (int i = 0; i < 2001; i++) notes.append(rocket);
        StringBuilder name = new StringBuilder();
        for (int i = 0; i < 65; i++) name.append(rocket);
        TvUpdate u = tv("{\"versionCode\": 6, \"versionName\": \"" + name + "\", \"notes\": \"" + notes
                + "\", \"page_url\": \"" + PAGE + "\"}");
        assertEquals(2000, u.notes.codePointCount(0, u.notes.length()));
        assertEquals(4000, u.notes.length());
        assertEquals(64, u.versionName.codePointCount(0, u.versionName.length()));
        assertEquals(rocket, u.versionName.substring(u.versionName.length() - 2));
    }

    private static String checkedTwice(String raw) {
        String once = LinkJson.checkedPageUrl(raw);
        if (once != null) {
            assertEquals("idempotent: " + raw, once, LinkJson.checkedPageUrl(once));
            assertTrue(once.length() <= 2048);
            assertTrue("printable ASCII: " + once, once.matches("[\\x21-\\x7E]+"));
        }
        return once;
    }

    @Test
    public void pageUrlsTheHostPublishes() {
        String base = "https://github.com/Pyrovisionstreamer/pyrovision-testers/releases";
        String[] same = {
                PAGE,
                base + "/tag/pyrovision%2B0.1.0",
                base + "?q=pyrovision&expanded=true",
                base + "#pyrovision-0.1.0",
                base + "/tag/pyrovision-0.1.0/",
                "https://github.com/",
        };
        for (String u : same) assertEquals(u, checkedTwice(u));
        assertEquals("https://github.com/?x", checkedTwice("https://github.com?x"));
        assertEquals("https://github.com/", checkedTwice("https://github.com"));

        StringBuilder max = new StringBuilder("https://github.com/");
        while (max.length() < 2048) max.append('a');
        assertEquals(max.toString(), checkedTwice(max.toString()));
        assertNull(checkedTwice(max + "a"));
    }

    @Test
    public void theLimitAppliesToTheKeptForm() {
        StringBuilder pipes = new StringBuilder("https://github.com/");
        for (int i = 0; i < 700; i++) pipes.append('|');
        assertNull("2119 characters once encoded", checkedTwice(pipes.toString()));
        assertEquals("https://github.com/a%7Cb", checkedTwice("https://github.com/a|b"));

        assertNull(checkedTwice("https://github.com/x#שלום"));
        assertEquals("https://github.com/%D7%A9%D7%9C%D7%95%D7%9D",
                checkedTwice("https://github.com/שלום"));
        assertEquals("https://github.com/x#%D7%A9%D7%9C%D7%95%D7%9D",
                checkedTwice("https://github.com/x#%D7%A9%D7%9C%D7%95%D7%9D"));
    }

    @Test
    public void pageUrlOnlyAsTheHostChecksIt() throws Exception {
        String[] rejected = {
                "https://github.com@evil.example/",
                "https://user:pw@github.com/x",
                "https://evil.example/",
                "https://github.com.evil.example/x",
                "https:\\\\evil.example\\\\x",
                "https:evil.example/x",
                "https:github.com/x",
                "https:/github.com/x",
                "https://github.com:443/x",
                "https://github.com:8443/x",
                "https://github.com/releases/‮exe.txt",
                "https://github.com/a​b",
                "https://github.com/a\u0085b",
                "https://github.com/a b",
                " " + PAGE,
                "http://github.com/x",
                "ftp://github.com/x",
        };
        for (String bad : rejected) {
            assertNull(bad, LinkJson.checkedPageUrl(bad));
            String json = org.json.JSONObject.quote(bad);
            assertNull(bad, tv("{\"versionCode\": 5, \"page_url\": " + json + "}"));
        }
        StringBuilder longPath = new StringBuilder("https://github.com/");
        while (longPath.length() <= 2048) longPath.append('a');
        assertNull("past 2048 bytes", LinkJson.checkedPageUrl(longPath.toString()));

        TvUpdate u = tv("{\"versionCode\": 5, \"page_url\": \"HTTPS://GitHub.com/Pyrovisionstreamer/pyrovision-testers/releases\"}");
        assertEquals("https://github.com/Pyrovisionstreamer/pyrovision-testers/releases", u.pageUrl);
        assertEquals("https://github.com/", LinkJson.checkedPageUrl("https://github.com"));
        assertEquals(PAGE, LinkJson.checkedPageUrl(PAGE));
    }
}

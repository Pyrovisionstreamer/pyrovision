package ca.pyrovision.tv.report;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

public class ReportStoreTest {
    @Rule
    public TemporaryFolder tmp = new TemporaryFolder();

    private static StreamReport report(String id) {
        StreamReport r = new StreamReport();
        r.id = id;
        r.cause = StutterAnalysis.Cause.PC;
        r.endedAtMs = 1_700_000_000_000L;
        r.seconds = 1500;
        r.height = 2160;
        r.fps = 60;
        r.videoFormat = "PyroWave";
        r.transport = "eth";
        r.troubleSeconds = 7;
        r.windowSeconds = 30;
        r.pcMs = 18.5f;
        r.decodeMs = 4.2f;
        r.rssiDbm = -60;
        r.refreshes = 0;
        r.stutters = 4;
        r.bitrateCuts = 2;
        r.lowestKbps = 120_000;
        return r;
    }

    @Test
    public void theFileNameIsPinned() {
        assertEquals("stream-report.json", ReportStore.FILE);
    }

    @Test
    public void aReportRoundTripsWithItsBlanks() throws IOException {
        File dir = tmp.newFolder("no_backup");
        ReportStore store = new ReportStore(dir);
        assertNull(store.load());
        StreamReport r = report("a");
        assertTrue(store.save(r));
        StreamReport back = new ReportStore(dir).load();
        assertNotNull(back);
        assertEquals("a", back.id);
        assertEquals(StutterAnalysis.Cause.PC, back.cause);
        assertEquals(1_700_000_000_000L, back.endedAtMs);
        assertEquals(2160, back.height);
        assertEquals("PyroWave", back.videoFormat);
        assertEquals("eth", back.transport);
        assertEquals(18.5f, back.pcMs, 0.001f);
        assertEquals(-60, back.rssiDbm);
        assertEquals(0, back.refreshes);
        assertEquals(2, back.bitrateCuts);
        assertEquals(120_000, back.lowestKbps);
        assertTrue(Float.isNaN(back.frameLossPct));
        assertTrue(Float.isNaN(back.jitterMs));
        assertEquals(0, back.wifiMbps);
        assertEquals(ReportRows.rows(r, ReportRows.DETAILS).size(), ReportRows.rows(back, ReportRows.DETAILS).size());
    }

    @Test
    public void unknownMarkersSurviveTheFile() throws IOException {
        File dir = tmp.newFolder("nb");
        StreamReport r = report("b");
        r.refreshes = -1;
        r.bitrateCuts = -1;
        r.rssiDbm = Integer.MIN_VALUE;
        r.videoFormat = null;
        new ReportStore(dir).save(r);
        StreamReport back = new ReportStore(dir).load();
        assertEquals(-1, back.refreshes);
        assertEquals(-1, back.bitrateCuts);
        assertEquals(Integer.MIN_VALUE, back.rssiDbm);
        assertNull(back.videoFormat);
    }

    @Test
    public void aDamagedOrForeignFileReadsAsNone() throws IOException {
        File dir = tmp.newFolder("nb");
        File f = new File(dir, ReportStore.FILE);
        Files.write(f.toPath(), "{not json".getBytes(StandardCharsets.UTF_8));
        assertNull(new ReportStore(dir).load());
        Files.write(f.toPath(), "{\"v\":99,\"id\":\"x\",\"cause\":\"PC\"}".getBytes(StandardCharsets.UTF_8));
        assertNull(new ReportStore(dir).load());
        Files.write(f.toPath(), "{\"v\":1,\"id\":\"x\",\"cause\":\"HEAT\"}".getBytes(StandardCharsets.UTF_8));
        assertNull(new ReportStore(dir).load());
        assertNull(new ReportStore(dir).takeNotice());
    }

    @Test
    public void nothingPersonalIsKept() throws Exception {
        File dir = tmp.newFolder("nb");
        new ReportStore(dir).save(report("c"));
        String json = new String(Files.readAllBytes(new File(dir, ReportStore.FILE).toPath()), StandardCharsets.UTF_8);
        org.json.JSONObject o = new org.json.JSONObject(json);
        java.util.Set<String> allowed = new java.util.HashSet<>(java.util.Arrays.asList("v", "id", "endedAt",
                "seconds", "height", "fps", "format", "transport", "cause", "trouble", "window", "pcMs",
                "frameLossPct", "packetLossPct", "repairedPct", "jitterMs", "rttMs", "decodeMs", "notShownPct",
                "wifiMbps", "rssiDbm", "refreshes", "stutters", "bitrateCuts", "lowestKbps", "freezes", "noticeShown"));
        for (java.util.Iterator<String> it = o.keys(); it.hasNext(); ) {
            String k = it.next();
            assertTrue("unexpected field " + k, allowed.contains(k));
        }
    }

    @Test
    public void theNoticeShowsOncePerStream() throws IOException {
        File dir = tmp.newFolder("nb");
        ReportStore store = new ReportStore(dir);
        assertNull("no stream yet", store.takeNotice());
        store.streamEnded(report("s1"));
        StreamReport first = store.takeNotice();
        assertNotNull(first);
        assertEquals("s1", first.id);
        assertNull("Home came back again: no second notice", store.takeNotice());
        assertNull(new ReportStore(dir).takeNotice());
        assertEquals("s1", store.load().id);
        assertTrue(store.load().noticeShown);

        store.streamEnded(report("s2"));
        assertEquals("s2", store.takeNotice().id);
        assertNull(store.takeNotice());
    }

    @Test
    public void readingFromSettingsLeavesTheNoticeAlone() throws IOException {
        File dir = tmp.newFolder("nb");
        ReportStore store = new ReportStore(dir);
        store.streamEnded(report("s1"));
        for (int i = 0; i < 3; i++) assertEquals("s1", new ReportStore(dir).load().id);
        assertFalse("reading doesn't mark it shown", store.load().noticeShown);
        assertEquals("s1", store.takeNotice().id);
        assertNull(store.takeNotice());
        for (int i = 0; i < 3; i++) assertEquals("s1", store.load().id);
        assertNull(store.takeNotice());
        store.streamEnded(report("s2"));
        assertEquals("s2", store.load().id);
        assertEquals("s2", store.takeNotice().id);
    }

    @Test
    public void aReportStaysUntilAnotherStreamHasIssues() throws IOException {
        File dir = tmp.newFolder("nb");
        ReportStore store = new ReportStore(dir);
        store.streamEnded(report("s1"));
        assertNotNull(store.takeNotice());
        for (int i = 0; i < 3; i++) {
            store.streamStarted();
            store.streamEnded(null);
        }
        assertEquals("s1", store.load().id);
        assertNull("a clean stream brings no notice", store.takeNotice());
    }

    @Test
    public void aCleanStreamAddsNoNotice() throws IOException {
        File dir = tmp.newFolder("nb");
        ReportStore store = new ReportStore(dir);
        store.streamEnded(null);
        assertNull(store.takeNotice());
        assertFalse(new File(dir, ReportStore.FILE).exists());
    }

    @Test
    public void aNewStreamMakesAnUnshownNoticeStale() throws IOException {
        File dir = tmp.newFolder("nb");
        ReportStore store = new ReportStore(dir);
        store.streamEnded(report("old"));
        store.streamStarted();
        assertNull(store.takeNotice());
        store.streamStarted();
        assertEquals("old", store.load().id);
    }

    @Test
    public void anUnusableFileIsDeleted() throws IOException {
        File dir = tmp.newFolder("nb");
        File f = new File(dir, ReportStore.FILE);
        Files.write(f.toPath(), "{\"v\":99}".getBytes(StandardCharsets.UTF_8));
        assertNull(new ReportStore(dir).load());
        assertFalse(f.exists());
        assertNull(new ReportStore(dir).takeNotice());
    }
}

package ca.pyrovision.tv.report;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.report.ReportRows.Item;
import ca.pyrovision.tv.report.ReportRows.Row;

public class ReportFrameSendTest {
    private static final long T0 = 100_000;

    private static StutterAnalysis.Sample withSend(long atMs, float ms) {
        StutterAnalysis.Sample s = Samples.clean(atMs);
        s.frameSendMs = ms;
        return s;
    }

    @Test
    public void theWindowKeepsItsLargestSecond() {
        List<StutterAnalysis.Sample> w = new ArrayList<>();
        for (int i = 0; i < 30; i++) w.add(withSend(i * 1000L, i == 7 ? 6.5f : 2f));
        w.add(Samples.clean(30_000));
        assertEquals(6.5f, StutterAnalysis.analyse(w).frameSendMs, 0);
        List<StutterAnalysis.Sample> none = new ArrayList<>();
        none.add(Samples.clean(0));
        assertTrue(Float.isNaN(StutterAnalysis.analyse(none).frameSendMs));
    }

    @Test
    public void aLongFrameSendIsNeverAVote() {
        List<StutterAnalysis.Sample> w = new ArrayList<>();
        for (int i = 0; i < 30; i++) w.add(withSend(i * 1000L, 40f));
        StutterAnalysis.Result r = StutterAnalysis.analyse(w);
        assertEquals(0, r.troubleSeconds);
        assertNull(r.cause);
        for (StutterAnalysis.Cause c : StutterAnalysis.Cause.values()) assertFalse(ReportRows.backs(c, Item.FRAME_SEND));
    }

    @Test
    public void theRecorderPutsTheWorstWindowsFigureInTheReport() {
        ReportRecorder r = new ReportRecorder();
        r.connected(T0, 1080, 60, "PyroWave", "wifi", false);
        long t = T0 + 6000;
        for (int i = 0; i < 60; i++, t += 1000) r.add(withSend(t, 3f));
        for (int i = 0; i < 6; i++) {
            StutterAnalysis.Sample bad = Samples.lossy(t);
            bad.frameSendMs = 7.2f;
            r.add(bad);
            t += 1000;
            for (int k = 0; k < 3; k++, t += 1000) r.add(withSend(t, 4f));
        }
        for (int i = 0; i < 60; i++, t += 1000) r.add(withSend(t, 3f));
        StreamReport rep = r.finish(1L);
        assertNotNull(rep);
        assertEquals(7.2f, rep.frameSendMs, 1e-6);
    }

    @Test
    public void itIsKeptInTheFileAndOlderFilesReadWithoutIt() {
        StreamReport r = new StreamReport();
        r.id = "x";
        r.cause = StutterAnalysis.Cause.NETWORK;
        r.frameSendMs = 5.25f;
        assertEquals(5.25f, StreamReport.fromJson(r.toJson()).frameSendMs, 1e-6);
        r.frameSendMs = Float.NaN;
        String json = r.toJson();
        assertFalse(json.contains("frameSendMs"));
        StreamReport old = StreamReport.fromJson(json);
        assertNotNull(old);
        assertTrue(Float.isNaN(old.frameSendMs));
    }

    @Test
    public void itShowsInThePopoutAndMoreDetailsOnlyWithAValue() {
        StreamReport r = new StreamReport();
        r.id = "x";
        r.cause = StutterAnalysis.Cause.NETWORK;
        r.jitterMs = 3f;
        r.decodeMs = 4f;
        assertNull(ReportRows.row(r, Item.FRAME_SEND));
        assertFalse(items(ReportRows.rows(r, ReportRows.MAIN)).contains(Item.FRAME_SEND));

        r.frameSendMs = 4.24f;
        Row row = ReportRows.row(r, Item.FRAME_SEND);
        assertEquals(ReportRows.Unit.MS, row.unit);
        assertEquals("4.2", row.number);
        assertFalse(row.cause);
        List<Item> main = items(ReportRows.rows(r, ReportRows.MAIN));
        assertEquals(java.util.Arrays.asList(Item.JITTER, Item.FRAME_SEND, Item.DECODE), main);
        r.rttMs = 3f;
        List<Item> details = items(ReportRows.rows(r, ReportRows.DETAILS));
        assertEquals(java.util.Arrays.asList(Item.JITTER, Item.RTT, Item.FRAME_SEND, Item.DECODE), details);
        r.frameSendMs = 0f;
        assertEquals("0.0", ReportRows.row(r, Item.FRAME_SEND).number);
    }

    @Test
    public void itsLabelAndHelpAreItsOwn() throws Exception {
        assertEquals(R.string.pyro_report_frame_send, ReportDialogs.labelText(Item.FRAME_SEND));
        assertEquals(R.string.pyro_report_frame_send_help, ReportDialogs.helpText(Item.FRAME_SEND, false));
        assertEquals(R.string.pyro_report_frame_send_help, ReportDialogs.helpText(Item.FRAME_SEND, true));
        String xml = read("res/values/pyro_report_strings.xml");
        assertTrue(xml.contains("<string name=\"pyro_report_frame_send\">Frame send</string>"));
        assertTrue(xml.contains("<string name=\"pyro_report_frame_send_help\">"));
    }

    private static List<Item> items(List<Row> rows) {
        List<Item> out = new ArrayList<>();
        for (Row r : rows) out.add(r.item);
        return out;
    }

    private static String read(String path) throws Exception {
        for (String p : new String[]{"src/main", "app/src/main", "tv/app/src/main"}) {
            File f = new File(p, path);
            if (f.isFile()) return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
        }
        throw new AssertionError("not found: " + path);
    }
}

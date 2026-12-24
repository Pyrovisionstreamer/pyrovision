package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;

public class FrameTraceTest {
    static List<String[]> rows(FrameTrace t) throws Exception {
        StringBuilder sb = new StringBuilder();
        t.writeCsv(sb, "test=1");
        List<String[]> out = new ArrayList<>();
        boolean header = false;
        for (String line : sb.toString().split("\n")) {
            if (line.startsWith("#")) continue;
            if (!header) {
                assertEquals(FrameTrace.HEADER, line);
                header = true;
                continue;
            }
            out.add(line.split(","));
        }
        return out;
    }

    @Test
    public void fourHookPointsJoinByPresentationTime() throws Exception {
        FrameTrace t = new FrameTrace();
        t.onSubmit(7, 15000, 36, 1000, 1500, 10_000_000L, 10_200_000L, 5000);
        t.onSubmit(8, 16500, 40, 17600, 18100, 26_600_000L, 26_800_000L, 21600);
        t.onOutput(5000, 14_000_000L);
        t.onRelease(5000, 14_100_000L, 14_100_000L, true);
        t.onRendered(5000, 30_000_000L);
        t.onOutput(21600, 31_000_000L);
        t.onRelease(21600, 31_050_000L, 0, false);
        t.onRendered(99999, 1L);
        List<String[]> r = rows(t);
        assertEquals(2, r.size());
        assertArrayEquals(new String[] {"7", "15000", "36", "1000", "1500", "10000000", "10200000", "5000",
                "14000000", "14100000", "14100000", "30000000", "shown"}, r.get(0));
        assertEquals("dropped", r.get(1)[12]);
        assertEquals("0", r.get(1)[11]);
        assertTrue(t.summary().contains("2 frames (1 shown, 1 dropped)"));
    }

    @Test
    public void decoderNudgesKeepTheirStatusAndStayOutOfTheSummary() throws Exception {
        FrameTrace t = new FrameTrace();
        t.onSubmit(10, 9000, 50, 0, 0, 1_000_000L, 1_100_000L, 100);
        t.onSubmit(11, 9000, 0, 0, 0, 3_000_000L, 3_050_000L, 101);
        t.onNudge(101);
        t.onOutput(100, 3_200_000L);
        t.onRelease(100, 3_250_000L, 3_250_000L, true);
        t.onOutput(101, 20_000_000L);
        t.onRelease(101, 20_000_000L, 0, false);
        List<String[]> r = rows(t);
        assertEquals("shown", r.get(0)[12]);
        assertEquals("nudge", r.get(1)[12]);
        assertEquals("20000000", r.get(1)[8]);
        String s = t.summary();
        assertTrue(s, s.contains("1 frames (1 shown, 0 dropped) + 1 nudges"));
        assertTrue(s, s.contains("decode p50 2.20"));
    }

    @Test
    public void unsignedRtpAndFirstValuesWin() throws Exception {
        FrameTrace t = new FrameTrace();
        t.onSubmit(1, 0xfffffff0, 0, 0, 0, 1, 2, 100);
        t.onOutput(100, 5);
        t.onOutput(100, 9);
        t.onRelease(100, 6, 6, true);
        t.onRelease(100, 7, 7, false);
        String[] row = rows(t).get(0);
        assertEquals(String.valueOf(0xfffffff0L), row[1]);
        assertEquals("5", row[8]);
        assertEquals("6", row[9]);
        assertEquals("shown", row[12]);
    }

    @Test
    public void aFrameCanBeReleasedBeforeItsQueuedTimeIsKnown() throws Exception {
        FrameTrace t = new FrameTrace();
        t.onSubmit(7, 15000, 36, 1000, 1500, 10, 0, 5000);
        assertEquals("0", rows(t).get(0)[6]);
        assertEquals(7, t.onRelease(5000, 30, 30, true));
        t.onQueued(5000, 40);
        t.onQueued(6000, 50);
        String[] r = rows(t).get(0);
        assertEquals("40", r[6]);
        assertEquals("30", r[9]);
        assertEquals("shown", r[12]);
    }

    @Test
    public void ringKeepsTheNewestOldestFirst() throws Exception {
        FrameTrace t = new FrameTrace(4);
        for (int f = 1; f <= 10; f++) t.onSubmit(f, f * 1500, 0, 0, 0, f, f, f * 1000L);
        List<String[]> r = rows(t);
        assertEquals(4, r.size());
        assertEquals("7", r.get(0)[0]);
        assertEquals("10", r.get(3)[0]);
        assertEquals(10, t.recorded());
        t.onOutput(7000, 77);
        assertEquals("77", rows(t).get(0)[8]);
    }

    @Test
    public void pyroWaveFramesAreOneCall() throws Exception {
        FrameTrace t = new FrameTrace();
        t.onPyroFrame(3, 4500, 25, 100, 200, 1_000_000L, 4_000_000L, 0);
        t.onPyroFrame(4, 6000, 25, 300, 400, 5_000_000L, 0, 2);
        List<String[]> r = rows(t);
        assertEquals("pw-shown", r.get(0)[12]);
        assertEquals("4000000", r.get(0)[8]);
        assertEquals("4000000", r.get(0)[9]);
        assertEquals("pw-notshown", r.get(1)[12]);
        t.onPyroFrame(5, 7500, 25, 500, 600, 6_000_000L, 0, 3);
        t.onPyroFrame(6, 9000, 25, 700, 800, 7_000_000L, 0, -1);
        r = rows(t);
        assertEquals("pw-notshown", r.get(2)[12]);
        assertEquals("pw-error", r.get(3)[12]);
    }

    @Test
    public void aSnapshotWritesWhatWasRecordedAndNothingAfter() throws Exception {
        FrameTrace t = new FrameTrace(4);
        for (int f = 1; f <= 6; f++) t.onSubmit(f, f * 1500, 0, 0, 0, f, f, f * 1000L);
        t.onOutput(6000, 66);
        t.addClockPair(10, 20);
        t.addHostTime(1, 2, 3, 4);
        StringBuilder before = new StringBuilder();
        t.writeCsv(before, "m");
        FrameTrace copy = t.snapshot();
        t.onSubmit(7, 10500, 0, 0, 0, 7, 7, 7000L);
        t.onRelease(6000, 67, 0, true);
        t.addClockPair(30, 40);
        StringBuilder after = new StringBuilder();
        copy.writeCsv(after, "m");
        assertEquals(before.toString(), after.toString());
        assertTrue(copy.summary(), copy.summary().startsWith("4 frames (0 shown, 0 dropped)"));
        assertEquals("7", rows(t).get(3)[0]);
    }

    @Test
    public void headerCarriesClocksAndHostTimes() throws Exception {
        FrameTrace t = new FrameTrace();
        t.addClockPair(1, 5_000_000_000L);
        t.addHostTime(100, 1_000_150, 1_000_160, 300);
        StringBuilder sb = new StringBuilder();
        t.writeCsv(sb, "codec=hevc");
        String s = sb.toString();
        assertTrue(s.startsWith("# pyrovision frametrace v1 codec=hevc\n"));
        assertTrue(s.contains("# clock li_us=1 mono_ns=5000000000\n"));
        assertTrue(s.contains("# hosttime t0_ns=100 rx_ns=1000150 tx_ns=1000160 t3_ns=300\n"));
        long[] best = t.bestHostTime();
        assertEquals(190, best[1]);
        assertEquals(999_955, best[0]);
    }

    @Test
    public void clockSyncKeepsTheSmallestRoundTrip() {
        long offset = 7_000_000_000L;
        long[][] samples = {
                {1000, 1000 + offset + 900, 1000 + offset + 910, 3000},
                {5000, 5000 + offset + 100, 5000 + offset + 110, 5210},
                {9000, 9000 + offset + 50, 9000 + offset + 40, 9300},
        };
        long[] best = ClockSync.best(samples, samples.length);
        assertEquals(200, best[1]);
        assertEquals(offset, best[0]);
        assertEquals(5105, best[2]);
        assertNull(ClockSync.best(new long[][] {{10, 100, 100, 5}}, 1));
    }

    @Test
    public void onReleaseReturnsTheFrameNumberOnce() {
        FrameTrace t = new FrameTrace(4);
        t.onSubmit(41, 0, 0, 1, 2, 3, 4, 1000);
        assertEquals(41, t.onRelease(1000, 5, 5, true));
        assertEquals(-1, t.onRelease(1000, 6, 6, true));
        assertEquals(-1, t.onRelease(999, 5, 5, true));
    }
}

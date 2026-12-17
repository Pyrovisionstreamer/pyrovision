package ca.pyrovision.tv.report;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.Arrays;
import java.util.Calendar;
import java.util.Locale;
import java.util.TimeZone;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.settings.SettingsLogic;

public class ReportSummaryTest {
    private static final TimeZone TORONTO = TimeZone.getTimeZone("America/Toronto");

    private static final SettingsLogic.Text TEXT = new SettingsLogic.Text() {
        @Override public String get(int id) {
            return "#" + id;
        }

        @Override public String format(int id, Object... args) {
            return "#" + id + Arrays.toString(args);
        }
    };

    private static long at(int year, int month, int day, int hour, int minute) {
        Calendar c = Calendar.getInstance(TORONTO, Locale.ROOT);
        c.clear();
        c.set(year, month - 1, day, hour, minute);
        return c.getTimeInMillis();
    }

    private static StreamReport report(StutterAnalysis.Cause cause, long endedAt) {
        StreamReport r = new StreamReport();
        r.id = "x";
        r.cause = cause;
        r.endedAtMs = endedAt;
        return r;
    }

    private static final long NOW = at(2026, 11, 12, 21, 0);

    @Test
    public void noReportHasNoValue() {
        assertNull(ReportSummary.line(null, NOW, TORONTO, Locale.US, true, TEXT));
    }

    @Test
    public void aReportSaysWhenAndWhy() {
        StreamReport r = report(StutterAnalysis.Cause.NETWORK, at(2026, 11, 12, 20, 40));
        assertEquals("#" + R.string.pyro_set_report_value + "[Thu 20:40, #" + R.string.pyro_set_report_cause_network + "]",
                ReportSummary.line(r, NOW, TORONTO, Locale.US, true, TEXT));
    }

    @Test
    public void everyCauseHasOneWord() {
        assertEquals(R.string.pyro_set_report_cause_network, ReportSummary.causeWord(report(StutterAnalysis.Cause.NETWORK, NOW)));
        assertEquals(R.string.pyro_set_report_cause_pc, ReportSummary.causeWord(report(StutterAnalysis.Cause.PC, NOW)));
        assertEquals(R.string.pyro_set_report_cause_decode, ReportSummary.causeWord(report(StutterAnalysis.Cause.DECODE, NOW)));
        assertEquals(R.string.pyro_set_report_cause_display, ReportSummary.causeWord(report(StutterAnalysis.Cause.DISPLAY, NOW)));
        assertEquals(R.string.pyro_set_report_cause_freeze, ReportSummary.causeWord(report(StutterAnalysis.Cause.FREEZE, NOW)));
        for (StutterAnalysis.Cause c : StutterAnalysis.Cause.values()) {
            assertTrue(ReportSummary.line(report(c, NOW), NOW, TORONTO, Locale.US, true, TEXT) != null);
        }
    }

    @Test
    public void aReportWithoutATimeSaysLastStream() {
        StreamReport r = report(StutterAnalysis.Cause.PC, 0);
        assertEquals("#" + R.string.pyro_set_report_value_undated + "[#" + R.string.pyro_set_report_cause_pc + "]",
                ReportSummary.line(r, NOW, TORONTO, Locale.US, true, TEXT));
    }

    @Test
    public void theTimeFollowsTheDevicesClockStyle() {
        long t = at(2026, 11, 12, 20, 40);
        assertEquals("Thu 20:40", ReportSummary.when(t, NOW, TORONTO, Locale.US, true));
        String twelve = ReportSummary.when(t, NOW, TORONTO, Locale.US, false);
        assertTrue(twelve, twelve.startsWith("Thu 8:40") && twelve.toUpperCase(Locale.ROOT).contains("PM"));
        assertEquals("Thu 08:05", ReportSummary.when(at(2026, 11, 12, 8, 5), NOW, TORONTO, Locale.US, true));
    }

    @Test
    public void aWeekdayOnlyWithinSixDaysThenADate() {
        assertEquals("Fri 23:59", ReportSummary.when(at(2026, 11, 6, 23, 59), NOW, TORONTO, Locale.US, true));
        assertEquals("Fri 00:01", ReportSummary.when(at(2026, 11, 6, 0, 1), NOW, TORONTO, Locale.US, true));
        assertEquals("Nov 5, 23:59", ReportSummary.when(at(2026, 11, 5, 23, 59), NOW, TORONTO, Locale.US, true));
        assertEquals("Mar 2, 19:30", ReportSummary.when(at(2026, 3, 2, 19, 30), NOW, TORONTO, Locale.US, true));
    }

    @Test
    public void aDaylightSavingChangeCountsAsOneDay() {
        long now = at(2026, 11, 13, 0, 30);
        assertEquals("Sat 00:10", ReportSummary.when(at(2026, 11, 7, 0, 10), now, TORONTO, Locale.US, true));
        long afterDst = at(2026, 11, 7, 0, 30);
        assertEquals("Sun 01:30", ReportSummary.when(at(2026, 11, 1, 1, 30), afterDst, TORONTO, Locale.US, true));
    }

    @Test
    public void aTimeAheadOfTheClockGetsTheDate() {
        assertEquals("Nov 13, 10:00", ReportSummary.when(at(2026, 11, 13, 10, 0), NOW, TORONTO, Locale.US, true));
        assertEquals("Thu 21:00", ReportSummary.when(NOW + 30_000, NOW, TORONTO, Locale.US, true));
    }
}

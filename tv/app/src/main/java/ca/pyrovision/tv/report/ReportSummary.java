package ca.pyrovision.tv.report;

import java.text.SimpleDateFormat;
import java.util.Calendar;
import java.util.Date;
import java.util.Locale;
import java.util.TimeZone;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.settings.SettingsLogic;

public final class ReportSummary {
    private ReportSummary() {}

    static final int WEEKDAY_DAYS = 6;

    public static String line(StreamReport r, long nowMs, TimeZone tz, Locale locale, boolean h24,
                              SettingsLogic.Text t) {
        if (r == null || r.cause == null) return null;
        String cause = t.get(causeWord(r));
        if (r.endedAtMs <= 0) return t.format(R.string.pyro_set_report_value_undated, cause);
        return t.format(R.string.pyro_set_report_value, when(r.endedAtMs, nowMs, tz, locale, h24), cause);
    }

    static int causeWord(StreamReport r) {
        switch (r.cause) {
            case PC: return R.string.pyro_set_report_cause_pc;
            case DECODE: return R.string.pyro_set_report_cause_decode;
            case DISPLAY: return R.string.pyro_set_report_cause_display;
            case FREEZE: return R.string.pyro_set_report_cause_freeze;
            default: return R.string.pyro_set_report_cause_network;
        }
    }

    static String when(long endedMs, long nowMs, TimeZone tz, Locale locale, boolean h24) {
        long days = calendarDays(endedMs, nowMs, tz);
        boolean recent = days >= 0 && days <= WEEKDAY_DAYS && endedMs <= nowMs + 60_000;
        String time = h24 ? "HH:mm" : "h:mm a";
        SimpleDateFormat f = new SimpleDateFormat(recent ? "EEE " + time : "MMM d, " + time, locale);
        f.setTimeZone(tz);
        return f.format(new Date(endedMs));
    }

    private static long calendarDays(long fromMs, long toMs, TimeZone tz) {
        return dayIndex(toMs, tz) - dayIndex(fromMs, tz);
    }

    private static long dayIndex(long ms, TimeZone tz) {
        Calendar c = Calendar.getInstance(tz, Locale.ROOT);
        c.setTimeInMillis(ms);
        Calendar u = Calendar.getInstance(TimeZone.getTimeZone("UTC"), Locale.ROOT);
        u.clear();
        u.set(c.get(Calendar.YEAR), c.get(Calendar.MONTH), c.get(Calendar.DAY_OF_MONTH));
        return Math.floorDiv(u.getTimeInMillis(), 86_400_000L);
    }
}

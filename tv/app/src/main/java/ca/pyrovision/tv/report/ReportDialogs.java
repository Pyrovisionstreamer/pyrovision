package ca.pyrovision.tv.report;

import android.app.AlertDialog;
import android.content.Context;
import android.graphics.Typeface;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.util.List;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.stream.NetworkKey;
import ca.pyrovision.tv.ui.PyroDialogs;

public final class ReportDialogs {
    private ReportDialogs() {}

    public static AlertDialog show(Context c, StreamReport r, java.util.function.Consumer<AlertDialog> shown) {
        LinearLayout body = column(c);
        String meta = meta(c, r);
        if (meta != null) body.addView(text(c, R.dimen.pyro_text_meta, R.color.pyro_text_muted, 400, meta), wrap(c, 0));
        body.addView(text(c, R.dimen.pyro_text_heading, R.color.pyro_text, 600, c.getString(causeText(r))), wrap(c, 6));
        body.addView(text(c, R.dimen.pyro_text_body, R.color.pyro_text_soft, 400, c.getString(hintText(r, ca.pyrovision.tv.stream.Pacing.current(c)))), wrap(c, 6));

        List<ReportRows.Row> rows = ReportRows.rows(r, ReportRows.MAIN);
        if (!rows.isEmpty()) {
            LinearLayout figures = new LinearLayout(c);
            figures.setOrientation(LinearLayout.VERTICAL);
            for (ReportRows.Row row : rows) figures.addView(figureRow(c, row, false), wrap(c, 4));
            body.addView(figures, wrap(c, 14));
        }
        body.addView(text(c, R.dimen.pyro_text_meta, R.color.pyro_text_muted, 400,
                c.getString(R.string.pyro_report_likely_note)), wrap(c, 14));

        AlertDialog d = PyroDialogs.show(new AlertDialog.Builder(c)
                .setTitle(R.string.pyro_report_title)
                .setView(scroll(c, body))
                .setNegativeButton(R.string.pyro_close, null)
                .setPositiveButton(R.string.pyro_report_more, null));
        Button more = d.getButton(AlertDialog.BUTTON_POSITIVE);
        Button close = d.getButton(AlertDialog.BUTTON_NEGATIVE);
        if (more != null) {
            more.setOnClickListener(v -> {
                d.dismiss();
                shown.accept(showDetails(c, r));
            });
        }
        if (close != null) close.requestFocus();
        shown.accept(d);
        return d;
    }

    public static AlertDialog showDetails(Context c, StreamReport r) {
        LinearLayout body = column(c);
        body.addView(text(c, R.dimen.pyro_text_meta, R.color.pyro_text_muted, 400,
                c.getString(R.string.pyro_report_details_note)), wrap(c, 0));
        View first = null;
        for (ReportRows.Row row : ReportRows.rows(r, ReportRows.DETAILS)) {
            LinearLayout item = new LinearLayout(c);
            item.setOrientation(LinearLayout.VERTICAL);
            item.setBackgroundResource(R.drawable.pyro_list_item_bg);
            item.setFocusable(true);
            int p = dp(c, 10);
            item.setPadding(p, dp(c, 8), p, dp(c, 8));
            item.addView(figureRow(c, row, true), wrap(c, 0));
            boolean gpu = "PyroWave".equals(r.videoFormat);
            int helpRes = helpText(row.item, gpu);
            String helpLine = helpRes == R.string.pyro_report_decode_gpu_help
                    ? c.getString(helpRes, ReportRows.gpuDecodeGoodMs(r.fps), r.fps > 0 ? r.fps : 60)
                    : c.getString(helpRes);
            TextView help = text(c, R.dimen.pyro_text_meta, R.color.pyro_text_soft, 400, helpLine);
            item.addView(help, wrap(c, 3));
            body.addView(item, wrap(c, 4));
            if (first == null) first = item;
        }
        AlertDialog d = PyroDialogs.show(new AlertDialog.Builder(c)
                .setTitle(R.string.pyro_report_details_title)
                .setView(scroll(c, body))
                .setPositiveButton(R.string.pyro_close, null));
        if (first != null) first.requestFocus();
        return d;
    }

    static int causeText(StreamReport r) {
        switch (r.cause) {
            case PC: return R.string.pyro_report_cause_pc;
            case DECODE: return R.string.pyro_report_cause_decode;
            case DISPLAY: return R.string.pyro_report_cause_display;
            case FREEZE:
                return r.freezes >= 2 ? R.string.pyro_report_cause_freeze : R.string.pyro_report_cause_freeze_long;
            default: return R.string.pyro_report_cause_network;
        }
    }

    static int hintText(StreamReport r, String pacing) {
        switch (r.cause) {
            case PC: return R.string.pyro_report_pc_hint;
            case DECODE: return R.string.pyro_report_decode_hint;
            case FREEZE:
                if ("wifi".equals(r.transport)) return R.string.pyro_report_freeze_hint;
                if ("eth".equals(r.transport)) return R.string.pyro_report_freeze_eth_hint;
                return R.string.pyro_report_freeze_other_hint;
            case DISPLAY:
                return ca.pyrovision.tv.stream.Pacing.isSmooth(pacing)
                        ? R.string.pyro_report_display_paced_hint : R.string.pyro_report_display_hint;
            default:
                if ("wifi".equals(r.transport)) return R.string.pyro_report_network_hint;
                if ("eth".equals(r.transport)) return R.string.pyro_report_network_eth_hint;
                return R.string.pyro_report_network_other_hint;
        }
    }

    static int labelText(ReportRows.Item item) {
        switch (item) {
            case PC: return R.string.pyro_report_pc;
            case LOSS: return R.string.pyro_report_loss;
            case PACKETS: return R.string.pyro_report_packets;
            case REPAIRED: return R.string.pyro_report_repaired;
            case JITTER: return R.string.pyro_report_jitter;
            case RTT: return R.string.pyro_report_rtt;
            case FRAME_SEND: return R.string.pyro_report_frame_send;
            case WIFI_RATE: return R.string.pyro_report_wifi_rate;
            case WIFI_SIGNAL: return R.string.pyro_report_wifi_signal;
            case DECODE: return R.string.pyro_report_decode;
            case NOT_SHOWN: return R.string.pyro_report_not_shown;
            case REFRESHES: return R.string.pyro_report_refreshes;
            case CUTS: return R.string.pyro_report_cuts;
            case LOW_BITRATE: return R.string.pyro_report_low_bitrate;
            default: return R.string.pyro_report_stutters;
        }
    }

    static int helpText(ReportRows.Item item, boolean gpuDecode) {
        switch (item) {
            case PC: return R.string.pyro_report_pc_help;
            case LOSS: return R.string.pyro_report_loss_help;
            case PACKETS: return R.string.pyro_report_packets_help;
            case REPAIRED: return R.string.pyro_report_repaired_help;
            case JITTER: return R.string.pyro_report_jitter_help;
            case RTT: return R.string.pyro_report_rtt_help;
            case FRAME_SEND: return R.string.pyro_report_frame_send_help;
            case WIFI_RATE: return R.string.pyro_report_wifi_rate_help;
            case WIFI_SIGNAL: return R.string.pyro_report_wifi_signal_help;
            case DECODE: return gpuDecode ? R.string.pyro_report_decode_gpu_help : R.string.pyro_report_decode_help;
            case NOT_SHOWN: return R.string.pyro_report_not_shown_help;
            case REFRESHES: return R.string.pyro_report_refreshes_help;
            case CUTS: return R.string.pyro_report_cuts_help;
            case LOW_BITRATE: return R.string.pyro_report_low_bitrate_help;
            default: return R.string.pyro_report_stutters_help;
        }
    }

    static String value(Context c, ReportRows.Row row) {
        switch (row.unit) {
            case MS: return c.getString(R.string.pyro_report_ms, row.number);
            case PCT: return c.getString(R.string.pyro_report_pct, row.number);
            case MBPS: return c.getString(R.string.pyro_report_mbps, row.number);
            case DBM: return c.getString(R.string.pyro_report_dbm, row.number);
            case STUTTERS: return c.getString(R.string.pyro_report_stutters_value, row.number, row.minutes);
            default: return row.number;
        }
    }

    static String meta(Context c, StreamReport r) {
        if (r.height <= 0) return null;
        String mode = c.getString(R.string.pyro_report_mode, r.height, r.fps);
        if (r.fps <= 0) mode = r.height + "p";
        String net = r.transport != null ? c.getString(NetworkKey.legName(r.transport)) : null;
        if (r.videoFormat != null && net != null) return c.getString(R.string.pyro_report_meta, mode, r.videoFormat, net);
        if (r.videoFormat != null || net != null) {
            return c.getString(R.string.pyro_report_meta_short, mode, r.videoFormat != null ? r.videoFormat : net);
        }
        return mode;
    }

    private static View figureRow(Context c, ReportRows.Row row, boolean details) {
        LinearLayout line = new LinearLayout(c);
        line.setOrientation(LinearLayout.HORIZONTAL);
        line.setBaselineAligned(true);
        TextView label = text(c, R.dimen.pyro_text_section, details ? R.color.pyro_text : R.color.pyro_text_soft,
                details ? 600 : 400, c.getString(labelText(row.item)));
        line.addView(label, new LinearLayout.LayoutParams(0, -2, 1f));
        TextView value = text(c, R.dimen.pyro_text_section, row.cause ? R.color.pyro_amber : R.color.pyro_text, 600,
                value(c, row));
        value.setGravity(Gravity.END);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-2, -2);
        lp.leftMargin = dp(c, 16);
        line.addView(value, lp);
        return line;
    }

    private static LinearLayout column(Context c) {
        LinearLayout v = new LinearLayout(c);
        v.setOrientation(LinearLayout.VERTICAL);
        v.setPadding(dp(c, 24), dp(c, 4), dp(c, 24), dp(c, 8));
        return v;
    }

    private static ScrollView scroll(Context c, View body) {
        ScrollView s = new ScrollView(c);
        s.setScrollBarStyle(View.SCROLLBARS_OUTSIDE_OVERLAY);
        s.setClipToPadding(false);
        s.addView(body);
        return s;
    }

    private static LinearLayout.LayoutParams wrap(Context c, int topDp) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-1, -2);
        lp.topMargin = dp(c, topDp);
        return lp;
    }

    private static TextView text(Context c, int sizeRes, int colorRes, int weight, CharSequence s) {
        TextView t = new TextView(c);
        t.setTextSize(TypedValue.COMPLEX_UNIT_PX, c.getResources().getDimension(sizeRes));
        t.setTextColor(c.getColor(colorRes));
        t.setTypeface(Typeface.create(PyroDialogs.outfit(c), weight, false));
        t.setLineSpacing(dp(c, 2), 1f);
        t.setText(s);
        return t;
    }

    private static int dp(Context c, float v) {
        return Math.round(v * c.getResources().getDisplayMetrics().density);
    }
}

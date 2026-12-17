package ca.pyrovision.tv.ui;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.res.ColorStateList;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.LinearLayout;
import android.widget.TextView;

import ca.pyrovision.tv.R;

public final class PyroRows {
    private PyroRows() {}

    public static int dp(Context c, float v) {
        return Math.round(v * c.getResources().getDisplayMetrics().density);
    }

    private static TextView text(Context c, float sp, int colorRes, int weight) {
        TextView t = new TextView(c);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        t.setTextColor(c.getColor(colorRes));
        t.setIncludeFontPadding(false);
        t.setTypeface(android.graphics.Typeface.create(PyroDialogs.outfit(c), weight, false));
        return t;
    }

    public static TextView heading(ViewGroup parent, CharSequence title, boolean first) {
        Context c = parent.getContext();
        TextView t = text(c, 18, R.color.pyro_text, 600);
        t.setText(title);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-2, -2);
        lp.topMargin = dp(c, first ? 0 : 22);
        lp.bottomMargin = dp(c, 6);
        parent.addView(t, lp);
        return t;
    }

    public static TextView note(ViewGroup parent, CharSequence s) {
        Context c = parent.getContext();
        TextView t = text(c, 13, R.color.pyro_text_muted, 400);
        t.setText(s);
        t.setLineSpacing(dp(c, 2), 1f);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-1, -2);
        lp.bottomMargin = dp(c, 8);
        parent.addView(t, lp);
        return t;
    }

    public static View row(ViewGroup parent, CharSequence title, CharSequence detail, int dotColorRes,
                           View.OnClickListener onClick) {
        Context c = parent.getContext();
        LinearLayout row = new LinearLayout(c);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setBackgroundResource(R.drawable.pyro_list_item_bg);
        row.setFocusable(true);
        row.setClickable(true);
        row.setPadding(dp(c, 14), dp(c, 10), dp(c, 14), dp(c, 10));
        if (dotColorRes != 0) {
            View dot = new View(c);
            dot.setBackgroundResource(R.drawable.pyro_dot);
            dot.setBackgroundTintList(ColorStateList.valueOf(c.getColor(dotColorRes)));
            LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(dp(c, 8), dp(c, 8));
            dlp.rightMargin = dp(c, 12);
            row.addView(dot, dlp);
        }
        LinearLayout texts = new LinearLayout(c);
        texts.setOrientation(LinearLayout.VERTICAL);
        TextView t = text(c, 16, R.color.pyro_text, 500);
        t.setText(title);
        t.setSingleLine(true);
        t.setEllipsize(TextUtils.TruncateAt.END);
        texts.addView(t);
        if (detail != null && detail.length() > 0) {
            TextView d = text(c, 13, R.color.pyro_text_muted, 400);
            d.setText(detail);
            d.setSingleLine(true);
            d.setEllipsize(TextUtils.TruncateAt.END);
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(-2, -2);
            tlp.topMargin = dp(c, 4);
            texts.addView(d, tlp);
        }
        row.addView(texts, new LinearLayout.LayoutParams(0, -2, 1f));
        row.setOnClickListener(onClick);
        Focus.lift(row, 1.012f, null);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-1, -2);
        lp.bottomMargin = dp(c, 4);
        parent.addView(row, lp);
        return row;
    }

    public static TextView chip(ViewGroup parent, CharSequence label, int iconRes, View.OnClickListener onClick) {
        Context c = parent.getContext();
        TextView t = new TextView(c, null, 0, R.style.PyroChip);
        t.setText(label);
        if (iconRes != 0) t.setCompoundDrawablesRelativeWithIntrinsicBounds(iconRes, 0, 0, 0);
        t.setOnClickListener(onClick);
        Focus.lift(t, 1.05f, null);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-2, -2);
        if (parent.getChildCount() > 0) lp.leftMargin = dp(c, 12);
        parent.addView(t, lp);
        return t;
    }

    public static LinearLayout chipRow(ViewGroup parent) {
        Context c = parent.getContext();
        LinearLayout r = new LinearLayout(c);
        r.setOrientation(LinearLayout.HORIZONTAL);
        r.setClipChildren(false);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-2, -2);
        lp.topMargin = dp(c, 8);
        lp.bottomMargin = dp(c, 4);
        parent.addView(r, lp);
        return r;
    }

    public static AlertDialog actions(Activity a, CharSequence title, CharSequence[] labels, Runnable[] actions) {
        return PyroDialogs.show(new AlertDialog.Builder(a)
                .setTitle(title)
                .setItems(labels, (d, which) -> actions[which].run())
                .setNegativeButton(R.string.pyro_pair_cancel, null));
    }
}

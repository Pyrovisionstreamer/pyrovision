package ca.pyrovision.tv.ui;

import android.app.AlertDialog;
import android.content.Context;
import android.graphics.Typeface;
import android.util.TypedValue;
import android.view.View;
import android.view.ViewGroup;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import ca.pyrovision.tv.R;

public final class PyroDialogs {
    private PyroDialogs() {}

    private static final int MESSAGE_MIN_DP = 40;

    private static Typeface outfit;

    public static Typeface outfit(Context c) {
        if (outfit == null) {
            try {
                outfit = c.getResources().getFont(R.font.outfit);
            } catch (Exception e) {
                outfit = Typeface.DEFAULT;
            }
        }
        return outfit;
    }

    public static AlertDialog style(AlertDialog d) {
        if (d == null || d.getWindow() == null) return d;
        Context c = d.getContext();
        TextView msg = d.findViewById(android.R.id.message);
        if (msg != null) {
            msg.setTypeface(outfit(c));
            msg.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
            msg.setTextColor(c.getColor(R.color.pyro_text_soft));
            msg.setLineSpacing(TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, 3,
                    c.getResources().getDisplayMetrics()), 1f);
        }
        keepButtonsWhole(d);
        return d;
    }

    // PyroDialog.ButtonBar's minHeight fits one row; stacked buttons need more
    private static void keepButtonsWhole(AlertDialog d) {
        View button = d.getButton(AlertDialog.BUTTON_POSITIVE);
        if (button == null || !(button.getParent() instanceof ViewGroup)) return;
        ViewGroup buttons = (ViewGroup) button.getParent();
        if (!(buttons.getParent() instanceof ScrollView)) {
            fitTheScreenHighBox(d);
            return;
        }
        ScrollView bar = (ScrollView) buttons.getParent();
        // Focus on the bar itself would light no button
        bar.setFocusable(false);
        int oneRow = bar.getMinimumHeight();
        int message = Math.round(MESSAGE_MIN_DP * bar.getResources().getDisplayMetrics().density);
        buttons.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or, ob) -> {
            // Not the height of buttons: the bar stretches it
            int top = Integer.MAX_VALUE, bottom = 0;
            for (int i = 0; i < buttons.getChildCount(); i++) {
                View child = buttons.getChildAt(i);
                if (child.getVisibility() != View.VISIBLE) continue;
                top = Math.min(top, child.getTop());
                bottom = Math.max(bottom, child.getBottom());
            }
            if (bottom == 0) return;
            int whole = bottom - top + buttons.getPaddingTop() + buttons.getPaddingBottom()
                    + bar.getPaddingTop() + bar.getPaddingBottom();
            // With no room left for the message the bar scrolls, as the platform has it
            ViewGroup card = (ViewGroup) bar.getParent();
            int room = card.getHeight() - card.getChildAt(0).getHeight() - message;
            int min = Math.max(oneRow, Math.min(whole, room));
            if (min != bar.getMinimumHeight()) bar.post(() -> bar.setMinimumHeight(min));
        });
    }

    // Fire OS puts its alert in a box as tall as the screen. The card's own edge leaves less than
    // that, so the buttons at the bottom of a long message fell outside the window.
    private static void fitTheScreenHighBox(AlertDialog d) {
        ViewGroup content = d.findViewById(android.R.id.content);
        View box = content == null ? null : content.getChildAt(0);
        if (box == null || box.getLayoutParams().height <= 0) return;
        ViewGroup.LayoutParams lp = box.getLayoutParams();
        lp.height = ViewGroup.LayoutParams.MATCH_PARENT;
        box.setLayoutParams(lp);
        int gap = Math.round(20 * box.getResources().getDisplayMetrics().density);
        box.setPadding(box.getPaddingLeft(), gap, box.getPaddingRight(), gap);
    }

    // Fire OS gives the alert a fixed width, wider than a window in the stream menu
    private static void fitTheNarrowWindow(android.app.Dialog d) {
        ViewGroup content = d.findViewById(android.R.id.content);
        View box = content == null ? null : content.getChildAt(0);
        View panel = box instanceof LinearLayout ? ((ViewGroup) box).getChildAt(0) : null;
        if (panel == null || panel.getLayoutParams().width <= 0) return;
        ViewGroup.LayoutParams lp = panel.getLayoutParams();
        lp.width = ViewGroup.LayoutParams.MATCH_PARENT;
        panel.setLayoutParams(lp);
    }

    public static <D extends android.app.Dialog> D inStreamMenu(D d, int columnDp, int insetDp) {
        if (d == null || d.getWindow() == null) return d;
        android.view.Window w = d.getWindow();
        float density = d.getContext().getResources().getDisplayMetrics().density;
        w.setGravity(android.view.Gravity.END | android.view.Gravity.CENTER_VERTICAL);
        w.clearFlags(android.view.WindowManager.LayoutParams.FLAG_DIM_BEHIND);
        android.view.WindowManager.LayoutParams lp = w.getAttributes();
        lp.x = Math.round(insetDp * density);
        lp.width = Math.round((columnDp - 2 * insetDp) * density);
        w.setAttributes(lp);
        fitTheNarrowWindow(d);
        return d;
    }

    public static AlertDialog cantOpen(Context c, String title, String msg, Runnable retry, Runnable monitor) {
        AlertDialog d = show(new AlertDialog.Builder(c)
                .setTitle(title)
                .setMessage(msg)
                .setPositiveButton(R.string.pyro_retry, (x, w) -> retry.run())
                .setNegativeButton(R.string.pyro_close, null)
                .setNeutralButton(R.string.pyro_show_monitor, (x, w) -> monitor.run()));
        d.getButton(AlertDialog.BUTTON_POSITIVE).requestFocus();
        return d;
    }

    public static AlertDialog show(AlertDialog.Builder b) {
        return style(b.show());
    }
}

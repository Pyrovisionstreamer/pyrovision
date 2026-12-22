package ca.pyrovision.tv.ui;

import android.app.AlertDialog;
import android.content.Context;
import android.graphics.Typeface;
import android.util.TypedValue;
import android.widget.TextView;

import ca.pyrovision.tv.R;

public final class PyroDialogs {
    private PyroDialogs() {}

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
        return d;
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

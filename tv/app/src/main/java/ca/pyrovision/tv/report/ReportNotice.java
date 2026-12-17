package ca.pyrovision.tv.report;

import android.app.Activity;
import android.app.AlertDialog;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.os.Handler;
import android.os.Looper;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewTreeObserver;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.ui.Focus;
import ca.pyrovision.tv.ui.PyroDialogs;

public final class ReportNotice {
    static final long SHOWN_MS = 20_000;
    static final long AFTER_FOCUS_MS = 3_000;
    static final long RETRY_MS = 1_000;
    static final int RETRIES = 120;

    private final Activity activity;
    private final View home;
    private final ReportStore store;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable hideLater = this::hide;
    private long leftMs, hideAtMs;
    private java.util.function.BooleanSupplier blocked = () -> false;
    private int retries;
    private final Runnable retry = () -> maybeShow(blocked);
    private LinearLayout card;
    private StreamReport report;
    private AlertDialog dialog;
    private View cameFrom;
    private final Rect cardRect = new Rect(), otherRect = new Rect();

    public ReportNotice(Activity activity, View home) {
        this.activity = activity;
        this.home = home;
        this.store = new ReportStore(activity.getNoBackupFilesDir());
    }

    public AlertDialog dialog() {
        return dialog;
    }

    public void maybeShow(java.util.function.BooleanSupplier blocked) {
        main.removeCallbacks(retry);
        if (blocked != this.blocked) {
            this.blocked = blocked;
            retries = 0;
        }
        if (card != null && card.getVisibility() == View.VISIBLE) return;
        if (blocked.getAsBoolean()) {
            if (retries++ < RETRIES) main.postDelayed(retry, RETRY_MS);
            return;
        }
        StreamReport r = store.takeNotice();
        if (r == null) return;
        report = r;
        if (card == null) build();
        card.setVisibility(View.VISIBLE);
        if (home.getId() != View.NO_ID) card.setNextFocusLeftId(home.getId());
        home.setNextFocusRightId(card.getId());
        hideIn(SHOWN_MS);
    }

    private void hideIn(long ms) {
        main.removeCallbacks(hideLater);
        hideAtMs = android.os.SystemClock.uptimeMillis() + ms;
        main.postDelayed(hideLater, ms);
    }

    public void onPause() {
        main.removeCallbacks(retry);
        retries = 0;
        blocked = () -> false;
        hide();
        AlertDialog d = dialog;
        dialog = null;
        if (d != null && d.isShowing()) d.dismiss();
    }

    private void open() {
        StreamReport r = report;
        hide();
        if (r == null || activity.isFinishing()) return;
        ReportDialogs.show(activity, r, d -> {
            dialog = d;
            d.setOnDismissListener(x -> {
                if (dialog == d) dialog = null;
            });
        });
    }

    void hide() {
        main.removeCallbacks(hideLater);
        if (card == null || card.getVisibility() != View.VISIBLE) return;
        boolean had = card.hasFocus();
        card.setVisibility(View.GONE);
        home.setNextFocusRightId(View.NO_ID);
        if (had) back();
    }

    private void back() {
        View to = cameFrom != null && cameFrom.isAttachedToWindow() && cameFrom.isShown() ? cameFrom : home;
        to.requestFocus();
    }

    private void build() {
        float density = activity.getResources().getDisplayMetrics().density;
        card = new LinearLayout(activity);
        card.setId(View.generateViewId());
        card.setOrientation(LinearLayout.HORIZONTAL);
        card.setGravity(Gravity.CENTER_VERTICAL);
        card.setBackgroundResource(R.drawable.pyro_tile_bg);
        int ph = Math.round(16 * density), pv = Math.round(12 * density);
        card.setPadding(ph, pv, Math.round(10 * density), pv);
        card.setFocusable(true);
        card.setClickable(true);
        card.setOnClickListener(v -> open());

        TextView t = new TextView(activity);
        t.setText(R.string.pyro_report_notice_hint);
        t.setTextSize(TypedValue.COMPLEX_UNIT_PX, activity.getResources().getDimension(R.dimen.pyro_text_body));
        t.setTextColor(activity.getColor(R.color.pyro_text));
        t.setTypeface(Typeface.create(PyroDialogs.outfit(activity), 500, false));
        t.setLineSpacing(2 * density, 1f);
        t.setMaxWidth(Math.round(240 * density));
        card.addView(t, new LinearLayout.LayoutParams(-2, -2));
        ImageView chevron = new ImageView(activity);
        chevron.setImageResource(R.drawable.pyro_ic_chevron);
        int size = Math.round(18 * density);
        LinearLayout.LayoutParams ip = new LinearLayout.LayoutParams(size, size);
        ip.leftMargin = Math.round(8 * density);
        card.addView(chevron, ip);

        Focus.lift(card, 1.04f, (v, has) -> {
            if (has) {
                leftMs = Math.max(0, hideAtMs - android.os.SystemClock.uptimeMillis());
                main.removeCallbacks(hideLater);
            } else if (card.getVisibility() == View.VISIBLE) {
                hideIn(Math.max(leftMs, AFTER_FOCUS_MS));
            }
        });
        card.setOnKeyListener((v, keyCode, e) -> {
            switch (keyCode) {
                case KeyEvent.KEYCODE_DPAD_LEFT:
                case KeyEvent.KEYCODE_DPAD_UP:
                    if (e.getAction() == KeyEvent.ACTION_DOWN) back();
                    return true;
                case KeyEvent.KEYCODE_DPAD_RIGHT:
                case KeyEvent.KEYCODE_DPAD_DOWN:
                    return true;
                case KeyEvent.KEYCODE_BACK:
                    if (e.getAction() == KeyEvent.ACTION_UP) hide();
                    return true;
                default:
                    return false;
            }
        });
        card.getViewTreeObserver().addOnGlobalFocusChangeListener(focusWatch);
        card.getViewTreeObserver().addOnScrollChangedListener(() -> {
            View f = activity.getCurrentFocus();
            if (f != null && f != card) makeWayFor(f);
        });

        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(-2, -2, Gravity.BOTTOM | Gravity.END);
        lp.rightMargin = activity.getResources().getDimensionPixelSize(R.dimen.pyro_safe_h);
        lp.bottomMargin = activity.getResources().getDimensionPixelSize(R.dimen.pyro_safe_v);
        activity.addContentView(card, lp);
    }

    private final ViewTreeObserver.OnGlobalFocusChangeListener focusWatch = (oldFocus, newFocus) -> {
        if (card == null || card.getVisibility() != View.VISIBLE || newFocus == null) return;
        if (newFocus == card) {
            if (oldFocus != null && oldFocus != card) cameFrom = oldFocus;
            return;
        }
        makeWayFor(newFocus);
    };

    private void makeWayFor(View focused) {
        if (card == null || card.getVisibility() != View.VISIBLE) return;
        if (card.getGlobalVisibleRect(cardRect) && focused.getGlobalVisibleRect(otherRect)
                && Rect.intersects(cardRect, otherRect)) {
            hide();
        }
    }
}

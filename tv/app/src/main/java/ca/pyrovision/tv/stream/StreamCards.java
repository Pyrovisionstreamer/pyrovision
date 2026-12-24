package ca.pyrovision.tv.stream;

import android.app.Activity;
import android.content.Context;
import android.graphics.Typeface;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.ui.Focus;
import ca.pyrovision.tv.ui.TouchUi;

public final class StreamCards {
    public static final long NOTICE_MS = 5_000;
    public static final long ASK_MS = 10_000;
    private static final int CARD_PAD_H_DP = 16;

    public static final class Choice {
        final CharSequence label;
        final Runnable action;

        public Choice(CharSequence label, Runnable action) {
            this.label = label;
            this.action = action;
        }
    }

    public interface FocusReturn {
        void afterAsk();
    }

    private final class Card {
        final String key;
        final LinearLayout view;
        final boolean ask;
        final List<TextView> buttons = new ArrayList<>();
        final Choice[] choices;
        final int safe;
        long remainingMs;
        long shownAt = -1;
        boolean everShown;
        boolean beforePicture;
        final Runnable expire;

        Card(String key, LinearLayout view, boolean ask, Choice[] choices, int safe, long ms) {
            this.key = key;
            this.view = view;
            this.ask = ask;
            this.choices = choices;
            this.safe = safe;
            this.remainingMs = ms;
            this.expire = () -> {
                if (this.ask) answer(this, this.safe);
                else close(this);
            };
        }
    }

    private final Activity activity;
    private final FrameLayout root;
    private final LinearLayout stack;
    private final float density;
    private final boolean touch;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final List<Card> cards = new ArrayList<>();
    private final Set<Integer> downSeen = new HashSet<>();
    private View badge;
    private FocusReturn focusReturn;
    private boolean ready, menuOpen, pip;

    public StreamCards(Activity activity, FrameLayout root, boolean touch) {
        this.activity = activity;
        this.root = root;
        this.touch = touch;
        this.density = activity.getResources().getDisplayMetrics().density;
        stack = new LinearLayout(activity);
        stack.setOrientation(LinearLayout.VERTICAL);
        stack.setGravity(Gravity.END);
        stack.setClipChildren(false);
        root.addView(stack, new FrameLayout.LayoutParams(-2, -2, Gravity.TOP | Gravity.END));
        root.setTag(R.id.pyro_stream_cards, this);
        root.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or, ob) -> {
            if (r - l != or - ol || b - t != ob - ot) main.post(this::place);
        });
        place();
    }

    public static StreamCards of(Activity a) {
        View content = a.findViewById(android.R.id.content);
        Object tag = content != null ? content.getTag(R.id.pyro_stream_cards) : null;
        return tag instanceof StreamCards ? (StreamCards) tag : null;
    }

    public static void notice(Activity a, CharSequence text) {
        StreamCards cards = of(a);
        if (cards != null) {
            cards.notice(text);
        } else {
            Toast.makeText(a, text, Toast.LENGTH_LONG).show();
        }
    }

    public void avoid(View badge) {
        this.badge = badge;
        place();
    }

    public void setFocusReturn(FocusReturn r) {
        focusReturn = r;
    }

    public void notice(CharSequence text) {
        notice(null, text, R.color.pyro_text, null, NOTICE_MS);
    }

    public void notice(String key, CharSequence text, int colorRes, CharSequence hint, long ms, Choice... taps) {
        Card old = find(key);
        if (old != null) remove(old);
        LinearLayout v = frame();
        TextView body = text(14, colorRes, 500);
        body.setText(text);
        v.addView(body);
        if (hint != null) {
            TextView h = text(12, R.color.pyro_text_muted, 400);
            h.setText(hint);
            h.setPadding(0, dp(6), 0, 0);
            v.addView(h);
        }
        Card c = new Card(key, v, false, taps != null ? taps : new Choice[0], -1, ms);
        if (touch && taps != null && taps.length > 0) {
            LinearLayout row = new LinearLayout(activity);
            row.setOrientation(LinearLayout.HORIZONTAL);
            for (int i = 0; i < taps.length; i++) {
                TextView b = text(14, i == 0 ? R.color.pyro_amber : R.color.pyro_text_muted, 600);
                b.setText(taps[i].label);
                b.setPadding(0, dp(8), dp(20), 0);
                final int which = i;
                b.setOnClickListener(x -> answer(c, which));
                b.setFocusable(false);
                row.addView(b);
            }
            v.addView(row);
        }
        add(c);
    }

    public void ask(String key, CharSequence title, CharSequence message, int safe, Choice... choices) {
        for (Card c : new ArrayList<>(cards)) {
            if (c.ask) remove(c);
        }
        Card old = find(key);
        if (old != null) remove(old);
        LinearLayout v = frame();
        TextView t = text(16, R.color.pyro_text, 600);
        t.setText(title);
        v.addView(t);
        if (message != null) {
            TextView m = text(14, R.color.pyro_text_soft, 400);
            m.setText(message);
            m.setLineSpacing(dp(2), 1f);
            m.setPadding(0, dp(6), 0, 0);
            v.addView(m);
        }
        Card c = new Card(key, v, true, choices, safe, ASK_MS);
        for (int i : askOrder(choices.length, safe)) {
            TextView b = text(14, touch ? R.color.pyro_text : R.color.pyro_menu_text, 500);
            b.setText(choices[i].label);
            b.setGravity(Gravity.CENTER);
            b.setBackgroundResource(touch ? R.drawable.pyro_button_bg : R.drawable.pyro_menu_chip_bg);
            b.setPadding(dp(14), dp(8), dp(14), dp(8));
            TouchUi.fingerSize(b, touch);
            b.setFocusable(true);
            b.setClickable(true);
            Focus.lift(b, 1.012f, null);
            final int which = i;
            b.setOnClickListener(x -> answer(c, which));
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-1, -2);
            lp.topMargin = dp(c.buttons.isEmpty() ? 12 : 8);
            v.addView(b, lp);
            c.buttons.add(b);
        }
        v.setBackgroundResource(R.drawable.pyro_card_bg);
        downSeen.clear();
        add(c);
        c.buttons.get(0).requestFocusFromTouch();
    }

    static int[] askOrder(int count, int safe) {
        int[] order = new int[count];
        int n = 0;
        if (safe >= 0 && safe < count) order[n++] = safe;
        for (int i = 0; i < count; i++) {
            if (i != safe) order[n++] = i;
        }
        return order;
    }

    public void close(String key) {
        Card c = find(key);
        if (c != null) close(c);
    }

    public boolean asking() {
        for (Card c : cards) {
            if (c.ask) return true;
        }
        return false;
    }

    public void clear() {
        for (Card c : new ArrayList<>(cards)) remove(c);
    }

    public void end() {
        boolean[] unseen = new boolean[cards.size()];
        for (int i = 0; i < unseen.length; i++) {
            Card c = cards.get(i);
            unseen[i] = !c.ask && !c.everShown && c.remainingMs > 0 && c.beforePicture;
        }
        for (int i : InputCapture.endToasts(unseen, END_TOASTS)) {
            Card c = cards.get(i);
            CharSequence text = c.view.getChildCount() > 0 && c.view.getChildAt(0) instanceof TextView
                    ? ((TextView) c.view.getChildAt(0)).getText() : null;
            if (text != null && text.length() > 0) Toast.makeText(activity, text, Toast.LENGTH_LONG).show();
        }
        clear();
    }

    static final int END_TOASTS = 2;

    public boolean pickSafe() {
        Card c = currentAsk();
        if (c == null) return false;
        answer(c, c.safe);
        return true;
    }

    private Card currentAsk() {
        Card c = null;
        for (Card x : cards) {
            if (x.ask) c = x;
        }
        return c;
    }

    public void setReady(boolean ready) {
        this.ready = ready;
        refresh();
    }

    public void setMenuOpen(boolean open) {
        menuOpen = open;
        place();
        refresh();
    }

    public void setPictureInPicture(boolean pip) {
        this.pip = pip;
        refresh();
    }

    private boolean held(Card c) {
        return pip || !c.ask && (!ready || menuOpen);
    }

    private void refresh() {
        for (Card c : cards) {
            boolean held = held(c);
            boolean shown = c.view.getVisibility() == View.VISIBLE;
            if (held && shown) {
                c.view.setVisibility(View.GONE);
                pause(c);
            } else if (!held && !shown) {
                c.view.setVisibility(View.VISIBLE);
                c.everShown = true;
                start(c);
                if (c.ask && !c.buttons.isEmpty()) c.buttons.get(0).requestFocusFromTouch();
            }
        }
        int max = placement().maxCards;
        while (visibleCount() > max) {
            Card drop = oldestVisibleNotice(true);
            if (drop == null) drop = oldestVisibleNotice(false);
            if (drop == null) break;
            remove(drop);
        }
        if (!cards.isEmpty()) stack.bringToFront();
    }

    private int visibleCount() {
        int n = 0;
        for (Card c : cards) {
            if (c.view.getVisibility() == View.VISIBLE) n++;
        }
        return n;
    }

    private Card oldestVisibleNotice(boolean timed) {
        for (Card c : cards) {
            if (!c.ask && c.view.getVisibility() == View.VISIBLE && (!timed || c.remainingMs > 0)) return c;
        }
        return null;
    }

    private void start(Card c) {
        if (c.remainingMs <= 0) return;
        c.shownAt = SystemClock.uptimeMillis();
        main.removeCallbacks(c.expire);
        main.postDelayed(c.expire, c.remainingMs);
    }

    private void pause(Card c) {
        main.removeCallbacks(c.expire);
        if (c.remainingMs > 0 && c.shownAt >= 0) {
            c.remainingMs = Math.max(1_000, c.remainingMs - (SystemClock.uptimeMillis() - c.shownAt));
        }
        c.shownAt = -1;
    }

    public boolean dispatchKey(KeyEvent e) {
        Card c = currentAsk();
        if (c == null) return false;
        int code = e.getKeyCode();
        if (e.getAction() == KeyEvent.ACTION_DOWN) {
            if (e.getRepeatCount() == 0) downSeen.add(code);
            if (c.view.getVisibility() == View.VISIBLE) {
                c.remainingMs = ASK_MS;
                start(c);
            }
            int step = focusStep(code, e.getRepeatCount());
            if (step != 0) move(c, step);
            return true;
        }
        if (e.getAction() != KeyEvent.ACTION_UP || !downSeen.remove(code)) return true;
        switch (code) {
            case KeyEvent.KEYCODE_DPAD_CENTER:
            case KeyEvent.KEYCODE_ENTER:
            case KeyEvent.KEYCODE_NUMPAD_ENTER:
            case KeyEvent.KEYCODE_BUTTON_A: {
                int at = c.buttons.indexOf(activity.getCurrentFocus());
                answer(c, at >= 0 ? askOrder(c.choices.length, c.safe)[at] : c.safe);
                return true;
            }
            case KeyEvent.KEYCODE_BACK:
            case KeyEvent.KEYCODE_BUTTON_B:
            case KeyEvent.KEYCODE_ESCAPE:
                answer(c, c.safe);
                return true;
            default:
                return true;
        }
    }

    static int focusStep(int keyCode, int repeatCount) {
        if (repeatCount > 0) return 0;
        switch (keyCode) {
            case KeyEvent.KEYCODE_DPAD_UP:
            case KeyEvent.KEYCODE_DPAD_LEFT:
                return -1;
            case KeyEvent.KEYCODE_DPAD_DOWN:
            case KeyEvent.KEYCODE_DPAD_RIGHT:
                return 1;
            default:
                return 0;
        }
    }

    private void move(Card c, int step) {
        int at = c.buttons.indexOf(activity.getCurrentFocus());
        int next = Math.max(0, Math.min(c.buttons.size() - 1, (at < 0 ? 0 : at + step)));
        c.buttons.get(next).requestFocus();
    }

    private void answer(Card c, int which) {
        if (!cards.contains(c)) return;
        boolean ask = c.ask;
        remove(c);
        if (which >= 0 && which < c.choices.length && c.choices[which].action != null) {
            c.choices[which].action.run();
        }
        if (ask && focusReturn != null) focusReturn.afterAsk();
    }

    private void close(Card c) {
        if (c.ask) {
            answer(c, c.safe);
        } else {
            remove(c);
        }
    }

    private void add(Card c) {
        c.beforePicture = !ready;
        c.view.setVisibility(View.GONE);
        cards.add(c);
        stack.addView(c.view, cardParams());
        refresh();
    }

    private void remove(Card c) {
        main.removeCallbacks(c.expire);
        cards.remove(c);
        stack.removeView(c.view);
    }

    private Card find(String key) {
        if (key == null) return null;
        for (Card c : cards) {
            if (key.equals(c.key)) return c;
        }
        return null;
    }

    private CardPlacement placement() {
        float w = root.getWidth() > 0 ? root.getWidth() / density
                : activity.getResources().getDisplayMetrics().widthPixels / density;
        float h = root.getHeight() > 0 ? root.getHeight() / density
                : activity.getResources().getDisplayMetrics().heightPixels / density;
        float badgeRight = badge != null && badge.getVisibility() == View.VISIBLE ? badge.getRight() / density : 0;
        return CardPlacement.place(w, h, menuOpen ? CardPlacement.menuWidthDp(touch) : 0, badgeRight);
    }

    private void place() {
        CardPlacement p = placement();
        FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) stack.getLayoutParams();
        lp.rightMargin = dp(p.rightDp);
        lp.topMargin = dp(p.topDp);
        stack.setLayoutParams(lp);
        for (Card c : cards) {
            for (int i = 0; i < c.view.getChildCount(); i++) {
                View child = c.view.getChildAt(i);
                if (child instanceof TextView) ((TextView) child).setMaxWidth(dp(p.maxWidthDp - CARD_PAD_H_DP * 2));
            }
        }
    }

    private LinearLayout.LayoutParams cardParams() {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-2, -2);
        lp.gravity = Gravity.END;
        lp.bottomMargin = dp(8);
        return lp;
    }

    private LinearLayout frame() {
        LinearLayout v = new LinearLayout(activity);
        v.setOrientation(LinearLayout.VERTICAL);
        v.setBackgroundResource(R.drawable.pyro_overlay_bg);
        v.setPadding(dp(CARD_PAD_H_DP), dp(10), dp(CARD_PAD_H_DP), dp(12));
        v.setClipChildren(false);
        v.setOnTouchListener((x, e) -> true);
        return v;
    }

    private TextView text(float sp, int colorRes, int weight) {
        Context c = activity;
        TextView t = new TextView(c);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        t.setTextColor(c.getColorStateList(colorRes));
        t.setIncludeFontPadding(false);
        Typeface base = c.getResources().getFont(R.font.outfit);
        t.setTypeface(Typeface.create(base, weight, false));
        t.setMaxWidth(dp(placement().maxWidthDp - CARD_PAD_H_DP * 2));
        return t;
    }

    private int dp(float v) {
        return Math.round(v * density);
    }
}

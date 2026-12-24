package ca.pyrovision.tv.stream;

public final class CardPlacement {
    public static final int SAFE_H_DP = 48;
    public static final int SAFE_V_DP = 28;
    public static final int MAX_WIDTH_DP = 320;
    public static final int MIN_WIDTH_DP = 180;
    public static final int BADGE_GAP_DP = 16;
    public static final int MENU_WIDTH_DP = 400;
    public static final int MENU_WIDTH_TOUCH_DP = 360;
    public static final int MENU_INSET_DP = 16;
    public static final int CARD_STEP_DP = 64;
    public static final int MAX_CARDS = 3;

    public final int rightDp;
    public final int topDp;
    public final int maxWidthDp;
    public final int maxCards;

    private CardPlacement(int rightDp, int topDp, int maxWidthDp, int maxCards) {
        this.rightDp = rightDp;
        this.topDp = topDp;
        this.maxWidthDp = maxWidthDp;
        this.maxCards = maxCards;
    }

    public static int menuWidthDp(boolean touch) {
        return touch ? MENU_WIDTH_TOUCH_DP : MENU_WIDTH_DP;
    }

    /** {@code menuWdp}: the open menu's width, 0 while it is closed. */
    public static CardPlacement place(float screenWdp, float screenHdp, int menuWdp, float badgeRightDp) {
        int width = MAX_WIDTH_DP;
        if (menuWdp > 0) width = Math.min(width, menuWdp - SAFE_H_DP - MENU_INSET_DP);
        float leftLimit = Math.max(screenWdp / 2f, badgeRightDp > 0 ? badgeRightDp + BADGE_GAP_DP : 0);
        float room = screenWdp - SAFE_H_DP - leftLimit;
        width = (int) Math.max(MIN_WIDTH_DP, Math.min(width, Math.floor(room)));
        int fit = (int) Math.floor((screenHdp / 2f - SAFE_V_DP) / CARD_STEP_DP);
        int maxCards = Math.max(1, Math.min(MAX_CARDS, fit));
        return new CardPlacement(SAFE_H_DP, SAFE_V_DP, width, maxCards);
    }

    public float leftEdgeDp(float screenWdp, float cardWdp) {
        return screenWdp - rightDp - cardWdp;
    }
}

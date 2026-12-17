package ca.pyrovision.tv.stream;

public final class KeyboardBack {
    public enum Route {
        OVERLAY,
        KEYBOARD,
        SWALLOW
    }

    private static final long NONE = Long.MIN_VALUE;
    private long keyboardPress = NONE;

    public Route route(boolean down, int repeatCount, long downTime, boolean preIme,
                       boolean keyboardShown, boolean menuOpen, boolean asking) {
        if (keyboardPress != NONE && downTime == keyboardPress) {
            return preIme ? Route.KEYBOARD : Route.SWALLOW;
        }
        if (down && repeatCount == 0) {
            if (keyboardShown && !menuOpen && !asking) {
                keyboardPress = downTime;
                return preIme ? Route.KEYBOARD : Route.SWALLOW;
            }
            keyboardPress = NONE;
        }
        return Route.OVERLAY;
    }

    public boolean keyboardOwns(long downTime) {
        return keyboardPress != NONE && downTime == keyboardPress;
    }
}

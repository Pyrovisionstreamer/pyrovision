package ca.pyrovision.tv.core.ui;

public interface GameGestures {
    void toggleKeyboard();

    default void openStreamMenu() {}

    default void capturedPadKey(int keyCode, boolean down) {}

    default short padKey(int keyCode) {
        return 0;
    }
}

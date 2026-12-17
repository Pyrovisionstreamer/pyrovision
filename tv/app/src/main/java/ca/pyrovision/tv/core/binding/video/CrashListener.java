package ca.pyrovision.tv.core.binding.video;

public interface CrashListener {
    void notifyCrash(Exception e);

    default void notifyRecoveries(Exception e) {
        notifyCrash(e);
    }
}

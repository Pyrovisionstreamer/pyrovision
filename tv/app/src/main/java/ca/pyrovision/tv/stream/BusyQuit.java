package ca.pyrovision.tv.stream;

public final class BusyQuit {
    private BusyQuit() {}

    public static final int STATUS = 503;

    static final long[] WAITS_MS = {0, 250, 250, 500, 500, 1000, 1000, 1500};

    public interface CurrentGame {
        int get() throws Exception;
    }

    public interface Sleeper {
        void sleep(long ms) throws InterruptedException;
    }

    public static boolean appEnded(CurrentGame currentGame, Sleeper sleeper) {
        for (long wait : WAITS_MS) {
            try {
                if (wait > 0) sleeper.sleep(wait);
                if (currentGame.get() == 0) return true;
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                return false;
            } catch (Exception e) {
            }
        }
        return false;
    }
}

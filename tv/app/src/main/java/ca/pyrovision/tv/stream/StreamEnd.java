package ca.pyrovision.tv.stream;

import ca.pyrovision.tv.link.EngineState;

public final class StreamEnd {
    public static final long WATCH_MS = 15_000;

    public static final int LOST_CONNECTION = -1;
    public static final long ALIVE_MS = 3_000;
    public static final long ASK_MS = 2_000;
    public static final long NET_LOST_MS = 30_000;

    public enum Lost {
        PC_ENDED,
        ASK_AGAIN,
        LOST
    }

    public static Lost judgeLost(boolean linkOnline, boolean statusAfterEnd, EngineState engine,
                                 boolean ownStreamListed, long msSinceAlive) {
        return judgeLost(linkOnline, statusAfterEnd, engine, ownStreamListed, msSinceAlive, false);
    }

    public static Lost judgeLost(boolean linkOnline, boolean statusAfterEnd, EngineState engine,
                                 boolean ownStreamListed, long msSinceAlive, boolean boundNetworkLost) {
        if (!linkOnline) return Lost.LOST;
        if (!statusAfterEnd || engine == EngineState.UNKNOWN) return Lost.ASK_AGAIN;
        if (engine == EngineState.STOPPED || engine == EngineState.RESTARTING) return Lost.PC_ENDED;
        if (boundNetworkLost) return Lost.LOST;
        if (engine == EngineState.RUNNING && ownStreamListed) return Lost.ASK_AGAIN;
        boolean aliveUntilEnd = msSinceAlive >= 0 && msSinceAlive <= ALIVE_MS;
        return aliveUntilEnd ? Lost.PC_ENDED : Lost.LOST;
    }

    public static boolean boundNetworkLost(long lostAtMs, long streamSinceMs, long endedAtMs, long nowMs) {
        return lostAtMs >= 0 && streamSinceMs >= 0 && lostAtMs >= streamSinceMs
                && lostAtMs <= nowMs && endedAtMs - lostAtMs <= NET_LOST_MS;
    }

    private static long endedAt = -1;

    private StreamEnd() {}

    public static synchronized void endedByPc(long nowMs) {
        endedAt = nowMs;
    }

    public static synchronized boolean takeRecent(long nowMs) {
        boolean recent = endedAt >= 0 && nowMs >= endedAt && nowMs - endedAt <= WATCH_MS;
        endedAt = -1;
        return recent;
    }
}

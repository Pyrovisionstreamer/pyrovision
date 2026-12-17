package ca.pyrovision.tv.netcheck;

public final class NetTestSchedule {
    private NetTestSchedule() {}

    public static final long STALE_MS = 7L * 24 * 3600 * 1000;
    public static final long RETEST_EVERY_MS = 24L * 3600 * 1000;
    public static final int TROUBLE_STREAMS = 2;

    public enum Decision { RUN, NOT_DUE, NO_PC, STREAMING_HERE, OTHER_DEVICE_STREAMING, TOO_SOON, METERED }

    public static final class Inputs {
        public boolean pcReachable;
        public boolean streamingHere;
        public boolean pcStreaming;
        public boolean metered;
        public boolean hasResult;
        public boolean sameLink = true;
        public boolean linkSpeedChanged;
        public long resultAgeMs;
        public int troubleStreams;
        public long sinceLastAttemptMs = -1;
    }

    public static boolean othersStreaming(boolean streaming, java.util.List<ca.pyrovision.tv.link.LinkModels.StreamSession> sessions) {
        if (sessions == null) return streaming;
        for (ca.pyrovision.tv.link.LinkModels.StreamSession s : sessions) {
            if (s != null && !s.you) return true;
        }
        return false;
    }

    public static Decision decide(Inputs in) {
        if (!in.pcReachable) return Decision.NO_PC;
        if (in.streamingHere) return Decision.STREAMING_HERE;
        if (in.metered) return Decision.METERED;
        boolean newOrChanged = !in.hasResult || !in.sameLink || in.linkSpeedChanged;
        boolean stale = in.hasResult && in.resultAgeMs >= STALE_MS;
        boolean troubled = in.troubleStreams >= TROUBLE_STREAMS;
        if (!newOrChanged && !stale && !troubled) return Decision.NOT_DUE;
        if (in.pcStreaming) return Decision.OTHER_DEVICE_STREAMING;
        long wait = newOrChanged ? NetTestStore.RETRY_AFTER_MS : RETEST_EVERY_MS;
        if (in.sinceLastAttemptMs >= 0 && in.sinceLastAttemptMs < wait) return Decision.TOO_SOON;
        return Decision.RUN;
    }
}

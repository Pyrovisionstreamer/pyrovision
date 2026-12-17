package ca.pyrovision.tv.stream;

import java.util.List;

import ca.pyrovision.tv.link.LinkModels.Status;
import ca.pyrovision.tv.link.LinkModels.StreamSession;

public final class SharedStream {
    private SharedStream() {}

    public static double hostMs(Status status, boolean linkOnline, double frameMs) {
        if (status != null && linkOnline && status.streaming && status.hasHostLatency()
                && figureIsOurs(status)) {
            return status.hostAvgMs;
        }
        return frameMs;
    }

    static boolean figureIsOurs(Status status) {
        List<StreamSession> sessions = status.sessions;
        if (sessions == null || sessions.size() <= 1) return true;
        return status.own() != null;
    }

    public enum QuitChoice {
        CONFIRM_QUIT,
        LEAVE_OR_END_ALL,
    }

    public static QuitChoice quitChoice(Status status, boolean linked) {
        if (!linked || status == null) return QuitChoice.CONFIRM_QUIT;
        return status.deviceCount() >= 2 ? QuitChoice.LEAVE_OR_END_ALL : QuitChoice.CONFIRM_QUIT;
    }

    public static String othersText(Status status) {
        if (status == null || status.own() == null) return null;
        List<String> names = status.otherNames();
        names.removeIf(n -> n == null || n.trim().isEmpty());
        if (names.isEmpty()) return null;
        if (names.size() == 1) return names.get(0);
        return String.join(", ", names.subList(0, names.size() - 1)) + " and " + names.get(names.size() - 1);
    }
}

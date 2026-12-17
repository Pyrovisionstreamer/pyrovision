package ca.pyrovision.tv.link;

import ca.pyrovision.tv.link.LinkModels.FocusResult;

public final class WindowFocus {
    public enum Outcome {
        CLOSE,
        ONE_WINDOW,
        FAILED,
        DESK_MONITOR,
        NO_LINK,
        HIDE
    }

    private int generation;
    private boolean unsupported;

    public synchronized int generation() {
        return generation;
    }

    public synchronized boolean supported() {
        return !unsupported;
    }

    public synchronized void notFound(int sentAt) {
        if (sentAt == generation) unsupported = true;
    }

    public synchronized void reset() {
        generation++;
        unsupported = false;
    }

    public static Outcome after(boolean next, FocusResult r) {
        if (next && r != null && r.windows >= 0 && r.windows <= 1) return Outcome.ONE_WINDOW;
        return Outcome.CLOSE;
    }

    public static Outcome afterError(Exception e) {
        if (e instanceof LinkException) {
            LinkException le = (LinkException) e;
            if (le.isNotFound()) return Outcome.HIDE;
            return isDeskMonitor(le) ? Outcome.DESK_MONITOR : Outcome.FAILED;
        }
        return Outcome.NO_LINK;
    }

    static boolean isDeskMonitor(LinkException e) {
        String m = e.getMessage();
        return e.httpStatus == 409 && "conflict".equals(e.code) && m != null
                && m.startsWith(DESK_MONITOR_MESSAGE);
    }

    static final String DESK_MONITOR_MESSAGE = "The stream shows a monitor at the desk";
}

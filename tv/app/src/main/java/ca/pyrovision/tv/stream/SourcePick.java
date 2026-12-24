package ca.pyrovision.tv.stream;

import java.io.InterruptedIOException;
import java.util.ArrayList;
import java.util.List;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.link.LinkException;
import ca.pyrovision.tv.link.LinkModels.App;
import ca.pyrovision.tv.link.LinkModels.Display;
import ca.pyrovision.tv.link.LinkModels.Program;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;
import ca.pyrovision.tv.link.LinkTls;

public final class SourcePick {
    private SourcePick() {}

    public static final long SETTLE_MS = 700;

    // The list while it's open
    public static final class Open {
        private List<Row> rows;
        private long slippedAt = -1;

        public Open(List<Row> rows) {
            this.rows = rows;
        }

        public List<Row> rows() {
            return rows;
        }

        public void update(List<Row> now, SourceRef focused, long nowMs) {
            if (slipped(rows, focused, now)) slippedAt = nowMs;
            rows = now;
        }

        public Row pick(SourceRef ref, long nowMs) {
            int at = indexOf(rows, ref);
            return at < 0 || slippedAt >= 0 && nowMs - slippedAt < SETTLE_MS ? null : rows.get(at);
        }
    }

    public static final class Row {
        public final SourceRef ref;
        public final String name;
        public final String detail;
        public final int state;

        Row(SourceRef ref, String name, String detail, int state) {
            this.ref = ref;
            this.name = name;
            this.detail = detail;
            this.state = state;
        }
    }

    public static List<Row> rows(Sources s) {
        List<Row> rows = new ArrayList<>();
        if (s == null) return rows;
        for (App a : s.apps) {
            rows.add(new Row(a.ref(), a.name, null, a.isRunning() ? R.string.pyro_app_running
                    : a.isStarting() ? R.string.pyro_app_starting : R.string.pyro_app_stopped));
        }
        for (Display d : s.displays) rows.add(new Row(d.ref(), d.name, d.connector, 0));
        for (Program p : s.programs) {
            boolean titled = p.title != null && !p.title.isEmpty() && !p.title.equalsIgnoreCase(p.name);
            rows.add(new Row(p.ref(), p.name, titled ? p.title : null, 0));
        }
        return rows;
    }

    public static int indexOf(List<Row> rows, SourceRef ref) {
        for (int i = 0; i < rows.size(); i++) if (rows.get(i).ref.equals(ref)) return i;
        return -1;
    }

    public static int shown(List<Row> rows, Sources s, SourceRef current) {
        int at = indexOf(rows, current);
        return at >= 0 || s == null ? at : indexOf(rows, s.rememberable(current));
    }

    public static boolean sameOrder(List<Row> a, List<Row> b) {
        if (a.size() != b.size()) return false;
        for (int i = 0; i < a.size(); i++) if (!a.get(i).ref.equals(b.get(i).ref)) return false;
        return true;
    }

    public static int focusAfter(List<Row> before, SourceRef focused, List<Row> after) {
        int was = focused == null ? -1 : indexOf(before, focused);
        if (was < 0) return -1;
        for (int i = was; i < before.size(); i++) {
            int now = indexOf(after, before.get(i).ref);
            if (now >= 0) return now;
        }
        for (int i = was - 1; i >= 0; i--) {
            int now = indexOf(after, before.get(i).ref);
            if (now >= 0) return now;
        }
        return after.isEmpty() ? -1 : 0;
    }

    public static boolean slipped(List<Row> before, SourceRef focused, List<Row> after) {
        return focused == null ? !sameOrder(before, after) : indexOf(after, focused) < 0;
    }

    public static int neighbour(boolean[] shown, int at) {
        for (int i = at + 1; i < shown.length; i++) if (shown[i]) return i;
        for (int i = at - 1; i >= 0; i--) if (shown[i]) return i;
        return -1;
    }

    public enum Miss {
        NONE(0), LATE(R.string.pyro_link_error_late), NO_HOST(R.string.pyro_link_error_no_host),
        OTHER_KEY(R.string.pyro_link_error_identity_changed);

        public final int text;

        Miss(int text) {
            this.text = text;
        }
    }

    public static Miss miss(Exception e, boolean online) {
        if (LinkTls.isOtherKey(e)) return Miss.OTHER_KEY;
        if (e == null || e instanceof LinkException) return Miss.NONE;
        return online && e instanceof InterruptedIOException ? Miss.LATE : Miss.NO_HOST;
    }

    public enum Line { MISSED, LAUNCH, FAILED, SWITCHING, LIVE, STREAMING }

    public static Line line(Miss miss, boolean online, boolean asked, boolean launching, boolean launchFailed,
                            boolean switching, boolean switchFailed) {
        if (miss != Miss.NONE) return Line.MISSED;
        boolean waiting = online || asked;
        if (launchFailed || launching && waiting) return Line.LAUNCH;
        if (switching && switchFailed) return Line.FAILED;
        if (switching && waiting) return Line.SWITCHING;
        return online ? Line.LIVE : Line.STREAMING;
    }
}

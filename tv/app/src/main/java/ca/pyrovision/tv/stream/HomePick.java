package ca.pyrovision.tv.stream;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.link.LinkManager;
import ca.pyrovision.tv.link.LinkException;
import ca.pyrovision.tv.link.LinkModels;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;
import ca.pyrovision.tv.link.LinkTls;

public final class HomePick {
    public static final long WAIT_MS = 8000;
    static final String UNKNOWN_PROGRAM = "Unknown program";

    public enum Answer {
        ACCEPTED, STREAM_FIRST, REFUSED, LATE, NO_HOST, OTHER_KEY, NOT_PAIRED;

        public boolean starts() {
            return this == ACCEPTED || this == STREAM_FIRST;
        }
    }

    public enum Continue { JOIN, PICK, SHOW, MONITOR }

    public final SourceRef ref;
    public final String name;
    private boolean online;
    private volatile boolean done;

    public HomePick(SourceRef ref, String name, boolean online) {
        this.ref = ref;
        this.name = name;
        this.online = online;
    }

    public static boolean waits(SourceRef ref) {
        return ref != null && LinkModels.KIND_PROGRAM.equals(ref.kind);
    }

    public interface Home {
        void start(SourceRef pending, String pendingName);

        void tell(Answer answer, String why);
    }

    public void deliver(Answer a, String why, Home home) {
        if (!a.starts()) {
            home.tell(a, why);
        } else if (a == Answer.STREAM_FIRST) {
            home.start(ref, name);
        } else {
            home.start(null, null);
        }
    }

    public boolean wanted() {
        return !done;
    }

    public void drop() {
        done = true;
    }

    // Reconnecting, the last status may be old: the engine still running something backs it up
    public static boolean joins(boolean streaming, LinkManager.State link, boolean engineBusy) {
        return streaming && (link == LinkManager.State.ONLINE || link == LinkManager.State.CONNECTING || engineBusy);
    }

    public static SourceRef monitor(boolean online, Sources s) {
        return online ? PcScreen.defaultMonitor(s) : null;
    }

    public static Continue onContinue(boolean streaming, SourceRef last, SourceRef from) {
        if (streaming) return Continue.JOIN;
        if (from == null) return Continue.MONITOR;
        return from.isDisplay() && !from.equals(last) ? Continue.SHOW : Continue.PICK;
    }

    public static SourceRef continueSource(SourceRef last, boolean online, Sources s) {
        boolean listKnown = online && !(s.apps.isEmpty() && s.displays.isEmpty() && s.programs.isEmpty());
        boolean ask = last != null && !last.isDisplay() && !listKnown;
        return PcScreen.continueSource(last, ask || last != null && s.nameOf(last) != null, s);
    }

    public Answer accepted() {
        return settle(Answer.ACCEPTED);
    }

    public Answer failed(Exception e, boolean engineMakesScreen) {
        return settle(of(e, online, engineMakesScreen));
    }

    public Answer late(Answer unreachable) {
        return settle(online ? Answer.LATE : unreachable);
    }

    public Answer link(boolean nowOnline, Answer unreachable) {
        // The first 401 already took the link down, so the forgotten PC has no drop of its own
        boolean lost = online && !nowOnline || unreachable == Answer.NOT_PAIRED;
        online = nowOnline;
        return lost ? settle(unreachable) : null;
    }

    /** UNPAIRED comes only after a confirmed 401 or the user's own Forget; one 401 is OFFLINE. */
    public static Answer unreachable(LinkManager.State link, boolean otherKey) {
        if (link == LinkManager.State.UNPAIRED) return Answer.NOT_PAIRED;
        return otherKey ? Answer.OTHER_KEY : Answer.NO_HOST;
    }

    /** 0: the answer has no sentence of its own. */
    public static int text(Answer a) {
        switch (a) {
            case OTHER_KEY: return R.string.pyro_link_error_identity_changed;
            case NOT_PAIRED: return R.string.pyro_link_not_paired;
            default: return 0;
        }
    }

    private Answer settle(Answer a) {
        if (done) return null;
        done = true;
        return a;
    }

    static Answer of(Exception e, boolean online, boolean engineMakesScreen) {
        if (LinkTls.isOtherKey(e)) return Answer.OTHER_KEY;
        if (e instanceof LinkException) {
            LinkException l = (LinkException) e;
            boolean needsStream = l.isNoSession() || l.isBadResponse()
                    || engineMakesScreen && l.isNotFound() && !UNKNOWN_PROGRAM.equals(l.getMessage());
            return needsStream ? Answer.STREAM_FIRST : Answer.REFUSED;
        }
        return SourcePick.miss(e, online) == SourcePick.Miss.LATE ? Answer.LATE : Answer.NO_HOST;
    }

    public static int noHostText(boolean pcOnline) {
        return pcOnline ? R.string.pyro_link_error_no_host : R.string.pyro_pc_offline_asleep;
    }
}

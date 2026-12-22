package ca.pyrovision.tv.link;

import ca.pyrovision.tv.link.LinkModels.Launch;
import ca.pyrovision.tv.link.LinkModels.SelectResult;
import ca.pyrovision.tv.stream.SourcePick;
import ca.pyrovision.tv.stream.SourcePick.Miss;

public final class LaunchTracker {
    public enum Phase {
        IDLE,
        SELECTING,
        STARTING,
        READY,
        FAILED
    }

    private Phase phase = Phase.IDLE;
    private String appId;
    private String name;
    private String message;
    private long elapsedS;
    private Miss miss = Miss.NONE;

    public Phase phase() {
        return phase;
    }

    public String appId() {
        return appId;
    }

    public String name() {
        return name;
    }

    public String message() {
        return message;
    }

    public long elapsedS() {
        return elapsedS;
    }

    public Miss miss() {
        return miss;
    }

    public boolean busy() {
        return phase == Phase.SELECTING || phase == Phase.STARTING;
    }

    public void begin(String appId, String name) {
        this.appId = appId;
        this.name = name;
        this.message = null;
        this.elapsedS = 0;
        this.miss = Miss.NONE;
        this.phase = Phase.SELECTING;
    }

    public boolean onSelected(String forAppId, SelectResult r) {
        if (appId == null || !appId.equals(forAppId) || phase != Phase.SELECTING) return false;
        if (r.isLaunching()) {
            apply(r.launch);
            if (phase == Phase.SELECTING) phase = Phase.STARTING;
        } else {
            phase = Phase.READY;
        }
        return true;
    }

    public boolean onSelectFailed(String forAppId, Exception e, boolean online) {
        if (appId == null || !appId.equals(forAppId) || phase != Phase.SELECTING) return false;
        phase = Phase.FAILED;
        miss = SourcePick.miss(e, online);
        message = miss != Miss.NONE || e instanceof LinkException && ((LinkException) e).isNotFound()
                ? null : e.getMessage();
        return true;
    }

    public boolean onLaunch(Launch l) {
        if (l == null || appId == null || !appId.equals(l.appId)) return false;
        if (phase != Phase.STARTING) return false;
        Phase before = phase;
        String msg = message;
        long el = elapsedS;
        apply(l);
        return phase != before || !eq(msg, message) || el != elapsedS;
    }

    private void apply(Launch l) {
        if (l.name != null && !l.name.isEmpty()) name = l.name;
        if (l.elapsedS > 0) elapsedS = l.elapsedS;
        switch (l.state) {
            case Launch.READY:
                phase = Phase.READY;
                message = null;
                break;
            case Launch.FAILED:
                phase = Phase.FAILED;
                message = l.message;
                break;
            default:
                phase = Phase.STARTING;
                break;
        }
    }

    public void clear() {
        phase = Phase.IDLE;
        appId = null;
        name = null;
        message = null;
        elapsedS = 0;
        miss = Miss.NONE;
    }

    private static boolean eq(String a, String b) {
        return a == null ? b == null : a.equals(b);
    }
}

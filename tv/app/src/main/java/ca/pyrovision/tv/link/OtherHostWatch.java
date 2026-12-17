package ca.pyrovision.tv.link;

public final class OtherHostWatch {
    public static final long GAP_MS = 24 * 60 * 60_000L;

    private String id;
    private long since = -1;
    private long lastSeen = -1;
    private long searchedMs;
    private boolean searching;
    private long searchFrom = -1;
    private boolean said;
    private boolean pending;

    public void searchStarted(long now) {
        if (searching) return;
        searching = true;
        searchFrom = now;
    }

    public void searchStopped(long now) {
        if (!searching) return;
        searchedMs += Math.max(0, now - searchFrom);
        searching = false;
        searchFrom = -1;
    }

    public long searchedMs(long now) {
        return searchedMs + (searching ? Math.max(0, now - searchFrom) : 0);
    }

    public void sighting(String otherId, long now) {
        boolean fresh = lastSeen < 0 || now - lastSeen > GAP_MS;
        if (fresh) restartSearchCount(now);
        if (fresh || !otherId.equals(id)) {
            id = otherId;
            since = now;
        }
        lastSeen = now;
    }

    public long sinceOther(String helloId, long now) {
        return since < 0 || helloId == null || !helloId.equals(id) ? -1 : now - since;
    }

    public String id() {
        return id;
    }

    public void pairedHostFound(long now) {
        id = null;
        since = -1;
        lastSeen = -1;
        restartSearchCount(now);
        pending = false;
    }

    public void reset(long now) {
        pairedHostFound(now);
        said = false;
        pending = false;
    }

    public boolean offer(LinkRejection.Verdict v) {
        return v == LinkRejection.Verdict.PAIR_AGAIN && !said;
    }

    public void shown() {
        said = true;
        pending = false;
    }

    public void queue() {
        pending = true;
    }

    public boolean pending() {
        return pending && !said;
    }

    private void restartSearchCount(long now) {
        searchedMs = 0;
        if (searching) searchFrom = now;
    }
}

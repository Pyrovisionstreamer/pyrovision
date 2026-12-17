package ca.pyrovision.tv.update;

import ca.pyrovision.tv.link.LinkModels.Status;
import ca.pyrovision.tv.link.LinkModels.TvUpdate;
import ca.pyrovision.tv.settings.Prefs;

public final class TvUpdateNotice {
    public static final String FILE = "pyro_tv_update";
    static final String HIDDEN = "hidden_version_code";

    private final Prefs prefs;
    private final int ownVersionCode;
    private final boolean enabled;

    public TvUpdateNotice(Prefs prefs, int ownVersionCode) {
        this(prefs, ownVersionCode, true);
    }

    public TvUpdateNotice(Prefs prefs, int ownVersionCode, boolean enabled) {
        this.prefs = prefs;
        this.ownVersionCode = ownVersionCode;
        this.enabled = enabled;
    }

    public static TvUpdate newer(TvUpdate u, int ownVersionCode) {
        return u != null && u.versionCode > ownVersionCode ? u : null;
    }

    public static boolean streamingHere(Status s) {
        if (s == null || !s.streaming) return false;
        return s.sessions == null || s.own() != null;
    }

    public TvUpdate shown(Status s) {
        if (!enabled || s == null || streamingHere(s)) return null;
        TvUpdate u = newer(s.tvUpdate, ownVersionCode);
        return u != null && !hidden(u) ? u : null;
    }

    public boolean hidden(TvUpdate u) {
        return u.versionCode <= prefs.getInt(HIDDEN, 0);
    }

    public void hide(TvUpdate u) {
        if (u == null || hidden(u)) return;
        prefs.putInt(HIDDEN, u.versionCode);
    }
}

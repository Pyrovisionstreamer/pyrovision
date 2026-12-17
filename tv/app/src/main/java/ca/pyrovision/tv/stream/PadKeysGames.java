package ca.pyrovision.tv.stream;

import java.util.LinkedHashSet;
import java.util.Set;

import ca.pyrovision.tv.link.LinkModels.Program;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;

public final class PadKeysGames {
    public static final long PENDING_MS = 2000;

    private static final String APP = "app:", PROGRAM = "prog:";

    private final Set<String> games = new LinkedHashSet<>();
    private SourceRef live;
    private String key;
    private boolean onHere;
    private boolean pending, wasOn;
    private long deadline;

    public PadKeysGames(String saved) {
        if (saved != null) {
            for (String s : saved.split("\n")) if (remembered(s)) games.add(s);
        }
    }

    public String encode() {
        return String.join("\n", games);
    }

    static String keyOf(SourceRef ref, Sources sources) {
        if (ref == null || ref.id == null) return null;
        if (ref.isScreen()) return "screen";
        if (ref.isDisplay()) return "display:" + ref.id;
        if (sources == null) return null;
        SourceRef kept = sources.rememberable(ref);
        if (kept.isApp()) return line(APP + kept.id);
        for (Program p : sources.programs) {
            if (p.id.equals(ref.id)) return p.app == null || p.app.isEmpty() ? null : line(PROGRAM + p.app);
        }
        return null;
    }

    private static String line(String key) {
        return key.replace('\n', ' ');
    }

    private static boolean remembered(String key) {
        return key != null && (key.startsWith(APP) || key.startsWith(PROGRAM));
    }

    public boolean onLive(SourceRef ref, long now) {
        if (ref == null || ref.equals(live)) return false;
        wasOn = mode() != PadKeys.Mode.OFF;
        live = ref;
        key = keyOf(ref, null);
        onHere = false;
        pending = key == null;
        deadline = now + PENDING_MS;
        return pending;
    }

    public void onList(Sources sources, SourceRef active, boolean follow, long now) {
        if (active == null || sources == null) return;
        boolean same = live != null && sources.rememberable(active).equals(sources.rememberable(live));
        if (!same) {
            if (pending || !follow) return;
            onLive(active, now);
        }
        String k = keyOf(live, sources);
        if (k != null && !k.equals(key) && (key == null || key.startsWith(PROGRAM))) {
            key = k;
            onHere = false;
        }
        if (key != null) pending = false;
    }

    public boolean expire(long now) {
        if (!pending || now < deadline) return false;
        pending = false;
        return true;
    }

    public boolean pending() {
        return pending;
    }

    public long deadline() {
        return deadline;
    }

    public PadKeys.Mode mode() {
        if (pending) return wasOn ? PadKeys.Mode.HOLD : PadKeys.Mode.OFF;
        return key != null && (onHere || games.contains(key)) ? PadKeys.Mode.ON : PadKeys.Mode.OFF;
    }

    public String game() {
        return pending ? null : key;
    }

    public boolean gameKnown() {
        return remembered(game());
    }

    public boolean onScreen() {
        return onHere;
    }

    public boolean toggle() {
        if (game() == null) return false;
        if (remembered(key)) {
            if (!games.remove(key)) games.add(key);
            return true;
        }
        onHere = !onHere;
        return false;
    }
}

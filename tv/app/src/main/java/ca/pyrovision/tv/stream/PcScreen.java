package ca.pyrovision.tv.stream;

import java.util.ArrayList;
import java.util.List;

import ca.pyrovision.tv.link.LinkModels;
import ca.pyrovision.tv.link.LinkModels.Display;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;

public final class PcScreen {
    private PcScreen() {}

    public static final String MONITOR = "monitor";
    public static final String DESKTOP_MONITORS = "monitors";

    public static String launchQuery(boolean showMonitor) {
        return showMonitor ? "&virtualDisplay=0" : "";
    }

    public static boolean launchShowsMonitor(boolean linked, String pendingKind, String startKind) {
        if (!linked) return false;
        if (pendingKind != null) return LinkModels.KIND_DISPLAY.equals(pendingKind);
        return startKind != null && SessionSettings.desktopSource(startKind, null);
    }

    public static boolean pickReconnects(boolean engineMakesScreen, boolean launchedOnMonitor, SourceRef pick) {
        return engineMakesScreen && launchedOnMonitor && pick != null
                && (LinkModels.KIND_PROGRAM.equals(pick.kind) || pick.isApp());
    }

    public static SourceRef defaultMonitor(Sources s) {
        if (s == null || s.displays.isEmpty()) return null;
        for (Display d : s.displays) if (d.active) return d.ref();
        return s.displays.get(0).ref();
    }

    public static boolean remembered(SourceRef ref) {
        return ref != null && !ref.isScreen();
    }

    public static SourceRef switchingAfterDrop(SourceRef switching, SourceRef dropped) {
        return switching != null && switching.equals(dropped) ? null : switching;
    }

    public static SourceRef switchingAfterPick(SourceRef switching, SourceRef dropped, boolean app) {
        return app ? null : switchingAfterDrop(switching, dropped);
    }

    public static List<SourceRef> displayRows(Sources s) {
        List<SourceRef> rows = new ArrayList<>();
        if (s == null) return rows;
        for (Display d : s.displays) rows.add(d.ref());
        return rows;
    }

    public static SourceRef continueSource(SourceRef last, boolean lastListed, Sources s) {
        return last != null && lastListed && remembered(last) ? last : defaultMonitor(s);
    }

    public static SourceRef reconnectSource(SourceRef shown, Sources s) {
        return shown != null && shown.isScreen() ? defaultMonitor(s) : shown;
    }

    public static boolean selectOnceStreaming(SourceRef ref, boolean streaming) {
        return !streaming && ref != null && ref.isDisplay();
    }

    public static SourceRef activeIn(Sources s, SourceRef before) {
        SourceRef current = before;
        if (s == null) return current;
        if (s.screen != null && s.screen.active) current = SourceRef.screen();
        for (Display d : s.displays) if (d.active) current = d.ref();
        for (LinkModels.Program p : s.programs) if (p.active) current = p.ref();
        return current;
    }

    public static DisplayModes.Mode panel(List<DisplayModes.Mode> modes) {
        DisplayModes.Mode best = null;
        if (modes == null) return null;
        for (DisplayModes.Mode m : modes) {
            if (m.width <= 0 || m.height <= 0) continue;
            if (best == null) {
                best = m;
                continue;
            }
            long area = (long) m.width * m.height, bestArea = (long) best.width * best.height;
            if (area > bestArea || area == bestArea && m.hz > best.hz) best = m;
        }
        if (best == null || best.width >= best.height) return best;
        return new DisplayModes.Mode(best.id, best.height, best.width, best.hz);
    }
}

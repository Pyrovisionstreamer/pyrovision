package ca.pyrovision.tv.stream;

import ca.pyrovision.tv.PyroStream;
import ca.pyrovision.tv.link.LinkModels;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.pyrowave.CodecPlanner;

public final class CodecSwitch {
    public interface Extras {
        boolean get(String key);

        void set(String key, boolean on);
    }

    public static final class Switch {
        public final CodecPlanner.Plan plan;

        Switch(CodecPlanner.Plan plan) {
            this.plan = plan;
        }

        public boolean towardHevc() {
            return !plan.pyrowave();
        }
    }

    private CodecSwitch() {}

    public static boolean ownSwitch(SourceRef asked, SourceRef live, SourceRef liveApp, boolean appLaunching) {
        if (asked == null || live == null) return false;
        if (asked.isApp()) {
            return asked.equals(liveApp) || appLaunching && LinkModels.KIND_PROGRAM.equals(live.kind);
        }
        return asked.equals(live);
    }

    public static SourceRef askAfterLive(SourceRef asked, boolean own) {
        if (own || asked == null || !asked.isApp()) return null;
        return asked;
    }

    public static boolean askSettled(SourceRef asked, SourceRef current) {
        return asked != null && !asked.isApp() && asked.equals(current);
    }

    public static Switch afterSwitch(CodecPlanner.Inputs started, CodecPlanner.Plan planned,
                                     boolean pyroWaveNegotiated, String fromKind, String toKind) {
        if (started == null || planned == null || toKind == null) return null;
        if (!CodecPlanner.auto(started.preference) || started.desktopPyroWave) return null;
        if (planned.pyrowave() != pyroWaveNegotiated) return null;
        boolean toDisplay = SessionSettings.desktopSource(toKind, null);
        if (toDisplay == started.desktopSource) return null;
        if (fromKind != null && SessionSettings.desktopSource(fromKind, null) == toDisplay) return null;
        CodecPlanner.Inputs next = started.asking(started.fresh());
        next.desktopSource = toDisplay;
        CodecPlanner.Plan plan = CodecPlanner.plan(next);
        return plan.codec != planned.codec ? new Switch(plan) : null;
    }

    public static void reconnecting(Extras e) {
        e.set(PyroStream.EXTRA_SWITCHED_TO_HEVC, false);
    }

    public static void switching(Extras e, boolean towardHevc) {
        e.set(PyroStream.EXTRA_SWITCHED_TO_HEVC, towardHevc);
    }

    public static boolean switchedToHevc(Extras e) {
        return e.get(PyroStream.EXTRA_SWITCHED_TO_HEVC);
    }

    public static boolean pyroWaveForMemory(boolean switchedToHevc, CodecPlanner.Inputs started,
                                            CodecPlanner.Plan planned, boolean otherReconnect) {
        if (!switchedToHevc || otherReconnect || started == null || planned == null) return false;
        if (!CodecPlanner.auto(started.preference) || started.desktopPyroWave || !started.desktopSource
                || planned.pyrowave()) {
            return false;
        }
        CodecPlanner.Inputs next = started.copy();
        next.desktopPyroWave = true;
        return CodecPlanner.plan(next).pyrowave();
    }

    public static void keepPyroWave(Extras e) {
        e.set(PyroStream.EXTRA_DISPLAY_PYROWAVE, true);
    }

    public static boolean displayPyroWave(Extras e) {
        return e.get(PyroStream.EXTRA_DISPLAY_PYROWAVE);
    }
}

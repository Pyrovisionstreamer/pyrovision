package ca.pyrovision.tv.stream;

import java.util.List;
import java.util.Locale;

import ca.pyrovision.tv.link.LinkModels;

public final class HighFrameRate {
    private HighFrameRate() {}

    public static final String PREF_KEY = "pyro_auto_120fps";
    public static final float MIN_HZ = 119.88f - 0.01f;

    public static final class Inputs {
        public boolean enabled;
        public int requestedFps;
        public boolean latencyPacing;
        public boolean pyrowave;
        public int streamWidth, streamHeight;
        public int currentWidth, currentHeight;
        public List<DisplayModes.Mode> modes;
        public boolean decoderCan120;
        public double sourceRefreshHz = Double.NaN;
        public boolean sourceKnowable;
    }

    public static final class Decision {
        public final int fps;
        public final String reason;

        Decision(int fps, String reason) {
            this.fps = fps;
            this.reason = reason;
        }

        @Override
        public String toString() {
            return fps + " fps (" + reason + ")";
        }
    }

    public static Decision decide(Inputs in) {
        if (!in.enabled) return new Decision(in.requestedFps, "120 fps when possible is off");
        if (in.requestedFps != 60) return new Decision(in.requestedFps, "the frame rate is set to " + in.requestedFps);
        if (in.pyrowave) return new Decision(60, "PyroWave streams stay at 60 fps (GPU decode budget)");
        if (!in.latencyPacing) return new Decision(60, "pacing is not Lowest latency");
        if (Double.isNaN(in.sourceRefreshHz) || in.sourceRefreshHz < MIN_HZ) {
            return new Decision(60, Double.isNaN(in.sourceRefreshHz) ? "the PC's refresh rate is unknown"
                    : String.format(Locale.ROOT, "the PC's source runs at %.2f Hz", in.sourceRefreshHz));
        }
        if (!in.decoderCan120) return new Decision(60, "the decoder cannot do " + in.streamWidth + "x" + in.streamHeight + "@120");
        DisplayModes.Mode mode = mode120(in);
        if (mode == null) return new Decision(60, "the TV offers no 120 Hz mode at this resolution");
        return new Decision(120, "TV mode " + mode + ", PC at " + String.format(Locale.ROOT, "%.2f", in.sourceRefreshHz) + " Hz");
    }

    public static final double SCREEN_FOLLOWS_STREAM_HZ = 240;

    public static double sourceRefreshHz(LinkModels.Sources sources, LinkModels.SourceRef source) {
        return sourceRefreshHz(sources, source, true, true);
    }

    public static double sourceRefreshHz(LinkModels.Sources sources, LinkModels.SourceRef source,
                                         boolean streaming, boolean pcMonitor) {
        if (sources == null) return Double.NaN;
        LinkModels.Screen screen = sources.screen;
        boolean v110 = sources.offersScreen();
        boolean follows = v110 && LinkModels.Screen.POLICY_MATCH.equals(screen.policy);
        double modeHz = v110 && screen.active && screen.mode != null && screen.mode.refresh > 0
                ? screen.mode.refresh : Double.NaN;
        double fixedHz = screen == null ? Double.NaN
                : v110 && screen.mode != null && screen.mode.refresh > 0 ? screen.mode.refresh
                : screen.refresh > 0 ? screen.refresh : Double.NaN;
        if (source != null && !source.isDisplay()) {
            if (!Double.isNaN(modeHz)) return modeHz;
            if (follows) return SCREEN_FOLLOWS_STREAM_HZ;
            return fixedHz;
        }
        if (source == null) {
            if (!Double.isNaN(modeHz)) return modeHz;
            if (v110 && !streaming && !pcMonitor) {
                if (follows) return SCREEN_FOLLOWS_STREAM_HZ;
                if (LinkModels.Screen.POLICY_FIXED.equals(screen.policy) && !Double.isNaN(fixedHz)) return fixedHz;
            }
        }
        for (LinkModels.Display d : sources.displays) {
            if (source != null ? d.id.equals(source.id) : d.active) return d.refresh > 0 ? d.refresh : Double.NaN;
        }
        return Double.NaN;
    }

    public static LinkModels.SourceRef launchSource(LinkModels.SourceRef pending, LinkModels.SourceRef statusSource) {
        return pending != null ? pending : statusSource;
    }

    static DisplayModes.Mode mode120(Inputs in) {
        if (in.modes == null) return null;
        DisplayModes.Mode atStream = null;
        for (DisplayModes.Mode m : in.modes) {
            if (m.hz < MIN_HZ) continue;
            if (m.width == in.currentWidth && m.height == in.currentHeight) return m;
            if (m.width == in.streamWidth && m.height == in.streamHeight && atStream == null) atStream = m;
        }
        return atStream;
    }
}

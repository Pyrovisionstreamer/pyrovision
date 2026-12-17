package ca.pyrovision.tv.stream;

import java.util.List;
import java.util.Locale;

import ca.pyrovision.tv.link.LinkModels;

public final class StreamMode {
    public final int width;
    public final int height;
    public final int fps;
    public final int kbps;

    public StreamMode(int width, int height, int fps, int kbps) {
        this.width = width;
        this.height = height;
        this.fps = fps;
        this.kbps = kbps;
    }

    public String encode() {
        return width + "x" + height + "@" + fps + "/" + kbps;
    }

    public static StreamMode parse(String s) {
        if (s == null) return null;
        try {
            int x = s.indexOf('x');
            int at = s.indexOf('@');
            int slash = s.indexOf('/');
            if (x <= 0 || at <= x || slash <= at) return null;
            StreamMode m = new StreamMode(Integer.parseInt(s.substring(0, x)), Integer.parseInt(s.substring(x + 1, at)),
                    Integer.parseInt(s.substring(at + 1, slash)), Integer.parseInt(s.substring(slash + 1)));
            return m.height > 0 && m.width > 0 && m.fps >= 0 && m.kbps >= 0 ? m : null;
        } catch (NumberFormatException e) {
            return null;
        }
    }

    public static StreamMode ofSessions(List<LinkModels.StreamSession> sessions) {
        if (sessions == null) return null;
        for (LinkModels.StreamSession s : sessions) {
            if (s.you && s.height > 0 && s.width > 0) return new StreamMode(s.width, s.height, 0, Math.max(0, s.bitrateKbps));
        }
        return null;
    }

    public static StreamMode forContinue(StreamMode live, StreamMode last, StreamMode settings, int fixedKbps) {
        StreamMode base = live != null ? live : last != null ? last : settings;
        int fps = base.fps > 0 ? base.fps : last != null && last.fps > 0 ? last.fps : settings.fps;
        int kbps;
        if (live != null && live.kbps > 0) {
            kbps = live.kbps;
        } else if (fixedKbps > 0) {
            kbps = fixedKbps;
        } else {
            kbps = base.kbps > 0 ? base.kbps : settings.kbps;
        }
        return new StreamMode(base.width, base.height, fps, kbps);
    }

    public String resolutionLabel() {
        return fps > 0 ? String.format(Locale.US, "%dp · %d fps", height, fps)
                : String.format(Locale.US, "%dp", height);
    }

    public String bitrateLabel() {
        return mbps(kbps);
    }

    public static String mbps(int kbps) {
        if (kbps >= 10_000 || kbps % 1000 == 0) return String.format(Locale.US, "%d Mbps", Math.round(kbps / 1000.0));
        return String.format(Locale.US, "%.1f Mbps", kbps / 1000.0);
    }

    @Override
    public String toString() {
        return encode();
    }
}

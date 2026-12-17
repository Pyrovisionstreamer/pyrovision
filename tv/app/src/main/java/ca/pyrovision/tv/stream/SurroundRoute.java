package ca.pyrovision.tv.stream;

public final class SurroundRoute {
    private SurroundRoute() {}

    public enum Mode {
        PCM_ONLY,
        AUTOMATIC,
        AC3
    }

    public static final String PREF_KEY = "list_surround_format";
    public static final String PREF_PCM = "pcm";
    public static final String PREF_AUTO = "auto";
    public static final String PREF_AC3 = "ac3";
    public static final String PREF_DEFAULT = PREF_PCM;

    public static Mode modeFor(boolean ac3Build, String pref) {
        if (!ac3Build || pref == null) {
            return Mode.PCM_ONLY;
        }
        switch (pref) {
            case PREF_AUTO:
                return Mode.AUTOMATIC;
            case PREF_AC3:
                return Mode.AC3;
            default:
                return Mode.PCM_ONLY;
        }
    }

    public enum Output { PCM, AC3 }

    static final int TYPE_HDMI = 9;
    static final int TYPE_HDMI_ARC = 10;
    static final int TYPE_HDMI_EARC = 29;
    static final int ENCODING_PCM_16BIT = 2;
    static final int ENCODING_PCM_8BIT = 3;
    static final int ENCODING_PCM_FLOAT = 4;
    static final int ENCODING_AC3 = 5;
    static final int ENCODING_PCM_24BIT_PACKED = 21;
    static final int ENCODING_PCM_32BIT = 22;
    static final int DIRECT_PLAYBACK_BITSTREAM_SUPPORTED = 4;

    static final int API_EARC = 31;
    static final int API_DIRECT_PLAYBACK_SUPPORT = 33;

    public static final int AC3_CHANNELS = 6;

    public static final class Route {
        public int sdk;
        public int deviceType;
        public int[] encodings = new int[0];
        public boolean pcmProfileSixOrMore;
        public int directPlaybackSupport = -1;
        public boolean ac3DirectLegacy;
        public boolean encoderAvailable;
        public boolean hearingConfirmed;
    }

    public static final class Decision {
        public final Output output;
        public final String reason;

        Decision(Output output, String reason) {
            this.output = output;
            this.reason = reason;
        }

        @Override
        public String toString() {
            return output + " (" + reason + ")";
        }
    }

    public static boolean hdmiRoute(Route r) {
        return r.deviceType == TYPE_HDMI || r.deviceType == TYPE_HDMI_ARC
                || (r.deviceType == TYPE_HDMI_EARC && r.sdk >= API_EARC);
    }

    public static boolean pcmMultichannel(Route r) {
        if (r.pcmProfileSixOrMore) {
            return true;
        }
        for (int e : r.encodings) {
            if (isPcm(e)) {
                return true;
            }
        }
        return false;
    }

    public static boolean listsAc3(Route r) {
        for (int e : r.encodings) {
            if (e == ENCODING_AC3) {
                return true;
            }
        }
        return false;
    }

    public static boolean ac3Passthrough(Route r) {
        if (r.sdk >= API_DIRECT_PLAYBACK_SUPPORT) {
            return r.directPlaybackSupport > 0
                    && (r.directPlaybackSupport & DIRECT_PLAYBACK_BITSTREAM_SUPPORTED) != 0;
        }
        return r.ac3DirectLegacy;
    }

    public static Decision decide(Mode mode, int speakerChannels, Route route) {
        if (speakerChannels < AC3_CHANNELS) {
            return new Decision(Output.PCM, "speakers are stereo");
        }
        if (mode == null || mode == Mode.PCM_ONLY) {
            return new Decision(Output.PCM, "PCM only");
        }
        if (route == null) {
            return new Decision(Output.PCM, "no route read");
        }
        if (!route.encoderAvailable) {
            return new Decision(Output.PCM, "no AC-3 encoder");
        }
        if (mode == Mode.AC3) {
            return new Decision(Output.AC3, "AC-3 chosen in Settings");
        }
        if (!hdmiRoute(route)) {
            return new Decision(Output.PCM, "route is not HDMI (type " + route.deviceType + ")");
        }
        if (route.encodings.length == 0) {
            return new Decision(Output.PCM, "route lists no encodings");
        }
        if (pcmMultichannel(route)) {
            return new Decision(Output.PCM, "route takes PCM");
        }
        if (!listsAc3(route)) {
            return new Decision(Output.PCM, "route does not list AC-3");
        }
        if (!ac3Passthrough(route)) {
            return new Decision(Output.PCM, "no AC-3 passthrough reported");
        }
        if (!route.hearingConfirmed) {
            return new Decision(Output.PCM, "test sound not confirmed on this route");
        }
        return new Decision(Output.AC3, "route passes AC-3 through");
    }

    public static int hostChannels(Decision d, int speakerChannels) {
        return d.output == Output.AC3 ? Math.min(speakerChannels, AC3_CHANNELS) : speakerChannels;
    }

    private static boolean isPcm(int encoding) {
        return encoding == ENCODING_PCM_16BIT || encoding == ENCODING_PCM_8BIT
                || encoding == ENCODING_PCM_FLOAT || encoding == ENCODING_PCM_24BIT_PACKED
                || encoding == ENCODING_PCM_32BIT;
    }
}

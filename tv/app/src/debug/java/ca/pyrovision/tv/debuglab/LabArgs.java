package ca.pyrovision.tv.debuglab;

/** The extras of LabStreamActivity: a mode, or an error that names the wrong extra. */
final class LabArgs {
    enum Mode { STREAM, CLIP }

    static final String CLIP_DIR = "/sdcard/Download/";

    final Mode mode;
    final String error;

    private LabArgs(Mode mode, String error) {
        this.mode = mode;
        this.error = error;
    }

    static LabArgs parse(String host, String source, String clip) {
        if (clip != null) {
            if (host != null) return refuse("clip: not together with host");
            if (!clip.startsWith(CLIP_DIR) || clip.length() == CLIP_DIR.length() || clip.contains("..")) {
                return refuse("clip: not a file under " + CLIP_DIR + ": " + clip);
            }
            return new LabArgs(Mode.CLIP, null);
        }
        if (host == null || host.isEmpty()) return refuse("host: give a saved PC's name or address, or a clip");
        if (source != null && !source.equals("Desktop")) return refuse("source: only Desktop, not " + source);
        return new LabArgs(Mode.STREAM, null);
    }

    private static LabArgs refuse(String error) {
        return new LabArgs(null, error);
    }
}

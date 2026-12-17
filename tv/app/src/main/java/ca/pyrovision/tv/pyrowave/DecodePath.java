package ca.pyrovision.tv.pyrowave;

public enum DecodePath {
    COMPUTE(0, "compute"),
    FRAGMENT(1, "fragment");

    public final int code;
    public final String label;

    DecodePath(int code, String label) {
        this.code = code;
        this.label = label;
    }

    public DecodePath other() {
        return this == COMPUTE ? FRAGMENT : COMPUTE;
    }

    public static DecodePath of(String label) {
        for (DecodePath p : values()) {
            if (p.label.equals(label)) return p;
        }
        return null;
    }
}

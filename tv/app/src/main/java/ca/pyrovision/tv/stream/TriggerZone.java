package ca.pyrovision.tv.stream;

public final class TriggerZone {
    private TriggerZone() {}

    public static final float REST = 0.02f;
    public static final float MAX = 0.13f;

    public static float zone(float flat) {
        if (Float.isNaN(flat)) return REST;
        return Math.max(REST, Math.min(flat, MAX));
    }

    public static float apply(float value, float zone) {
        return value <= zone ? 0 : value;
    }
}

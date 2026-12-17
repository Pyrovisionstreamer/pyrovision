package ca.pyrovision.tv.link;

public final class LinkImages {
    private LinkImages() {}

    public static final int MAX_WIDTH = 1280;
    public static final int MAX_HEIGHT = 720;
    static final int MAX_SIDE = 16384;

    public static int sampleSize(int width, int height, int maxWidth, int maxHeight) {
        if (width <= 0 || height <= 0 || width > MAX_SIDE || height > MAX_SIDE) return 0;
        int sample = 1;
        while (width / sample > maxWidth || height / sample > maxHeight) {
            sample *= 2;
        }
        return sample;
    }
}

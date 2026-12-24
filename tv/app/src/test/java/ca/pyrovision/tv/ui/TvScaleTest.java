package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;
import org.w3c.dom.Element;
import org.w3c.dom.NodeList;

public class TvScaleTest {
    private static final float DELTA = 0.001f;

    private static double tv(double inches, int w, int h) {
        float dpi = (float) (Math.hypot(w, h) / inches);
        return TvScale.inches(w, h, dpi, dpi, 320);
    }

    private static float scale(double inches) {
        return TvScale.forSize(tv(inches, 3840, 2160), 1f);
    }

    @Test
    public void theOwnersTvIsFortyInchesAndDrawnLarger() {
        double inches = TvScale.inches(3840, 2160, 109.591f, 109.728f, 320);
        assertEquals(40.2, inches, 0.05);
        assertEquals(TvScale.SMALL, TvScale.forSize(inches, 1f), DELTA);
    }

    @Test
    public void theSizeComesFromTheOutputModeNotTheResolution() {
        assertEquals(40, tv(40, 3840, 2160), 0.01);
        assertEquals(40, tv(40, 1920, 1080), 0.01);
    }

    @Test
    public void smallerTvsAreDrawnLarger() {
        for (double d : new double[]{24, 31.5, 40, 41.5}) assertEquals(TvScale.SMALL, scale(d), DELTA);
        for (double d : new double[]{42.5, 43, 47.6, 48.5}) assertEquals(TvScale.MEDIUM, scale(d), DELTA);
        for (double d : new double[]{49.5, 50, 55, 85, 119}) assertEquals(1f, scale(d), DELTA);
    }

    @Test
    public void figuresThatCantBeRightAreIgnored() {
        assertEquals(0, tv(7.2, 1920, 1080), 0);
        assertEquals(0, tv(19.5, 1920, 1080), 0);
        assertEquals(0, tv(121, 3840, 2160), 0);
        assertEquals(0, TvScale.inches(3840, 2160, 110, 117, 320), 0);
        assertTrue(TvScale.inches(3840, 2160, 110, 113, 320) > 0);
        assertEquals(0, TvScale.inches(3840, 2160, 0, 0, 320), 0);
        assertEquals(0, TvScale.inches(3840, 2160, Float.NaN, 110, 320), 0);
        assertEquals(0, TvScale.inches(0, 0, 110, 110, 320), 0);
        assertEquals(1f, TvScale.forSize(0, 1f), DELTA);
    }

    @Test
    public void placeholderDpiIsIgnored() {
        for (float dpi : new float[]{160, 213, 240, 320}) {
            assertEquals(0, TvScale.inches(3840, 2160, dpi, dpi, 640), 0);
        }
        assertEquals(0, TvScale.inches(3840, 2160, 140, 140, 140), 0);
        assertTrue(TvScale.inches(3840, 2160, 140, 140, 320) > 0);
    }

    @Test
    public void largeTextTakesTheScaleBack() {
        assertEquals(TvScale.SMALL, TvScale.forSize(40, 0.85f), DELTA);
        assertEquals(1.3f / 1.15f, TvScale.forSize(40, 1.15f), DELTA);
        assertEquals(TvScale.MEDIUM, TvScale.forSize(45, 1.15f), DELTA);
        assertEquals(1f, TvScale.forSize(40, 1.3f), DELTA);
        assertEquals(1f, TvScale.forSize(40, 2f), DELTA);
        assertEquals(TvScale.SMALL, TvScale.forSize(40, 0f), DELTA);
    }

    // source-text: an activity that misses the call is drawn at the old size without an error
    @Test
    public void everyActivityIsScaled() {
        NodeList all = Res.xml("AndroidManifest.xml").getElementsByTagName("activity");
        assertTrue(all.getLength() > 0);
        for (int i = 0; i < all.getLength(); i++) {
            String name = ((Element) all.item(i)).getAttribute("android:name");
            String body = Res.body("java/" + name.replace('.', '/') + ".java", "protected void attachBaseContext(");
            int scaled = body.indexOf("UiHelper.applyTvScale(this, base);");
            assertTrue(name, scaled >= 0);
            assertTrue(name + ": Fire OS throws when the scale comes second",
                    body.indexOf("super.attachBaseContext(base);") > scaled);
        }
    }
}

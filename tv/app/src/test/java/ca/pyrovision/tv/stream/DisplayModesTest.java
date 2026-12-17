package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertSame;

import org.junit.Test;

import java.util.Arrays;
import java.util.List;

import ca.pyrovision.tv.stream.DisplayModes.Mode;

public class DisplayModesTest {
    private final Mode k60 = new Mode(1, 3840, 2160, 60f);
    private final Mode k5994 = new Mode(2, 3840, 2160, 59.94f);
    private final Mode hd60 = new Mode(3, 1920, 1080, 60f);
    private final Mode hd120 = new Mode(4, 1920, 1080, 120f);
    private final Mode hd11988 = new Mode(5, 1920, 1080, 119.88f);

    @Test
    public void prefers120AtTheSameResolution() {
        List<Mode> modes = Arrays.asList(hd60, hd11988, hd120);
        assertSame(hd120, DisplayModes.prefer120(modes, hd60, 60, false));
    }

    @Test
    public void takes11988WhenThatIsAllThereIs() {
        assertSame(hd11988, DisplayModes.prefer120(Arrays.asList(hd60, hd11988), hd60, 60, false));
    }

    @Test
    public void keeps60WhenNo120IsOffered() {
        assertSame(hd60, DisplayModes.prefer120(Arrays.asList(hd60), hd60, 60, false));
    }

    @Test
    public void neverChangesResolution() {
        List<Mode> modes = Arrays.asList(k60, k5994, hd60, hd120);
        assertSame(k60, DisplayModes.prefer120(modes, k60, 60, false));
    }

    @Test
    public void smoothPacingAndOddRatesAreLeftAlone() {
        List<Mode> modes = Arrays.asList(hd60, hd120);
        assertSame(hd60, DisplayModes.prefer120(modes, hd60, 60, true));
        assertSame(hd60, DisplayModes.prefer120(modes, hd60, 50, false));
        assertSame(hd60, DisplayModes.prefer120(modes, hd60, 90, false));
    }

    @Test
    public void matchStreamPicksTheStreamsResolutionAtTheSameRate() {
        java.util.List<DisplayModes.Mode> fireTv = java.util.Arrays.asList(
                new DisplayModes.Mode(1, 1920, 1080, 60.00f), new DisplayModes.Mode(2, 1920, 1080, 59.94f),
                new DisplayModes.Mode(6, 3840, 2160, 60.000004f), new DisplayModes.Mode(7, 3840, 2160, 59.94f));
        DisplayModes.Mode chosen = fireTv.get(2);
        org.junit.Assert.assertEquals(1, DisplayModes.matchStream(fireTv, chosen, 1920, 1080).id);
        org.junit.Assert.assertSame(fireTv.get(0), DisplayModes.matchStream(fireTv, fireTv.get(0), 1920, 1080));
        org.junit.Assert.assertSame(chosen, DisplayModes.matchStream(fireTv, chosen, 1280, 720));
    }
}

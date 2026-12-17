package ca.pyrovision.tv.pyrowave;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.Arrays;

import ca.pyrovision.tv.stream.DisplayModes.Mode;
import ca.pyrovision.tv.stream.ExternalDisplay;

public class ExternalDisplayPlanTest {
    static ExternalDisplay.Info tv(Mode... modes) {
        ExternalDisplay.Info d = new ExternalDisplay.Info();
        d.id = 2;
        d.type = "EXTERNAL";
        d.flags = ExternalDisplay.FLAG_PRESENTATION;
        d.modes.addAll(Arrays.asList(modes));
        return d;
    }

    static CodecPlanner.Plan planOn(int[] display, int fps) {
        CodecPlanner.Inputs in = CodecPlannerTest.at("auto", 3840, 2160, fps, 8_000, 16_000);
        in.displayWidth = display[0];
        in.displayHeight = display[1];
        return CodecPlanner.plan(in);
    }

    @Test
    public void fourKOnTheTvButNotOnTheMirroredPanel() {
        int[] tv4k = ExternalDisplay.planningSize(tv(new Mode(1, 3840, 2160, 60f), new Mode(2, 1920, 1080, 60f)), 30);
        CodecPlanner.Plan onTv = planOn(tv4k, 30);
        assertEquals(PyroModes.Tier.P2160, onTv.tier);
        assertEquals(3840, onTv.width);

        CodecPlanner.Plan mirrored = planOn(new int[]{3168, 1440}, 30);
        assertEquals(PyroModes.Tier.P1440, mirrored.tier);
        assertTrue(mirrored.toString(), mirrored.toString().contains("display is 3168x1440"));
    }

    @Test
    public void aTvAt1080pKeepsPyroWaveAt1080p() {
        int[] tv1080 = ExternalDisplay.planningSize(tv(new Mode(1, 1920, 1080, 60f)), 30);
        CodecPlanner.Plan p = planOn(tv1080, 30);
        assertEquals(PyroModes.Tier.P1080, p.tier);
        assertEquals(1920, p.width);
    }
}

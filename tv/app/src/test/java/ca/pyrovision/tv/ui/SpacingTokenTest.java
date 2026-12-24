package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

import java.util.Collections;
import java.util.HashSet;
import java.util.Set;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

// source-text: resources are files; the android.jar stubs can't resolve them
public class SpacingTokenTest {
    @Test
    public void tileAndCardCornersShareOneRadius() {
        for (String d : new String[] {"pyro_tile_bg", "pyro_card_bg", "pyro_tile_scrim"}) {
            Set<String> radii = new HashSet<>();
            Matcher m = Pattern.compile("android:radius=\"([^\"]+)\"").matcher(Res.text("res/drawable/" + d + ".xml"));
            while (m.find()) radii.add(m.group(1));
            assertEquals(d, Collections.singleton("@dimen/pyro_radius_tile"), radii);
        }
        assertEquals(14f, Res.dp("@dimen/pyro_radius_tile"), 0f);
    }

    @Test
    public void twoSpacingsAreOnTheGrid() {
        assertEquals("@dimen/pyro_space_5", Res.attr("layout/pyro_activity_update.xml", "updateNotesScroll", "padding"));
        assertEquals("@dimen/pyro_space_5", Res.attr("layout/pyro_activity_pair.xml", "codeButton", "layout_marginTop"));
    }
}

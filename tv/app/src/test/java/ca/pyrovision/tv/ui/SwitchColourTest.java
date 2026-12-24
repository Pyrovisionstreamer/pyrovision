package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;
import org.w3c.dom.Element;
import org.w3c.dom.NodeList;

// source-text: resources are files; the android.jar stubs can't draw them
public class SwitchColourTest {
    private static Element sliderLayer(String id) {
        NodeList items = Res.xml("res/drawable/pyro_slider.xml").getElementsByTagName("item");
        for (int i = 0; i < items.getLength(); i++) {
            Element item = (Element) items.item(i);
            if (("@android:id/" + id).equals(item.getAttribute("android:id"))) return item;
        }
        throw new AssertionError("no layer " + id);
    }

    private static String fill(Element shapes, int index) {
        return ((Element) shapes.getElementsByTagName("solid").item(index)).getAttribute("android:color");
    }

    private static void assertSeen(String colour, String... grounds) {
        for (String g : grounds) {
            assertTrue(colour + " on " + g, Wcag.contrast(Res.argb(colour), Res.argb(g)) >= 3.0);
        }
    }

    @Test
    public void anOnSwitchIsSolidBubblegum() {
        Element on = Res.stateItem("pyro_switch", "activated");
        assertEquals(0, on.getElementsByTagName("gradient").getLength());
        String track = fill(on, 0);
        assertEquals("@color/pyro_bubblegum", track);
        assertSeen(track, "@color/pyro_panel_dim", "@color/pyro_panel_raised", fill(on, 1));
    }

    @Test
    public void anOffSwitchKeepsItsColours() {
        Element off = Res.stateItem("pyro_switch");
        assertEquals("@color/pyro_sink", fill(off, 0));
        assertEquals("@color/pyro_text_muted", fill(off, 1));
    }

    @Test
    public void aSlidersFilledPartIsSolidPeach() {
        Element filled = sliderLayer("progress");
        assertEquals(0, filled.getElementsByTagName("gradient").getLength());
        String colour = fill(filled, 0);
        assertEquals("@color/pyro_peach", colour);
        assertSeen(colour, fill(sliderLayer("background"), 0), "@color/pyro_panel_dim", "@color/pyro_panel_raised");
        // ProgressBar shows the value by clipping this layer
        assertEquals(1, filled.getElementsByTagName("clip").getLength());
    }
}

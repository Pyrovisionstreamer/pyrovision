package ca.pyrovision.tv;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;
import org.w3c.dom.Element;
import org.w3c.dom.Node;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

import ca.pyrovision.tv.ui.Res;

// source-text: the layout is a file; the android.jar stubs can't inflate it
public class PairCodeFitTest {
    private static final String ANDROID = "http://schemas.android.com/apk/res/android";
    private static final String PAIR = "java/ca/pyrovision/tv/PairActivity.java";

    private static List<Element> children(Element e) {
        List<Element> found = new ArrayList<>();
        for (Node n = e.getFirstChild(); n != null; n = n.getNextSibling()) if (n instanceof Element) found.add((Element) n);
        return found;
    }

    private static String attr(Element e, String name) {
        return e.getAttributeNS(ANDROID, name);
    }

    private static Element only(Element e) {
        assertEquals(1, children(e).size());
        return children(e).get(0);
    }

    @Test
    public void theCodePanelScrolls() {
        Element panel = null;
        for (Element e : children(Res.xml("res/layout/pyro_activity_pair.xml").getDocumentElement())) {
            if (attr(e, "id").equals("@+id/codePanel")) panel = e;
        }
        // PairActivity holds the panel as a LinearLayout
        assertEquals("LinearLayout", panel.getTagName());
        assertEquals("1", attr(panel, "layout_weight"));

        Element scroll = only(panel);
        assertEquals("ScrollView", scroll.getTagName());
        assertEquals("@+id/codeScroll", attr(scroll, "id"));
        assertEquals("true", attr(scroll, "fillViewport"));
        assertEquals("match_parent", attr(scroll, "layout_height"));

        Element box = only(scroll);
        assertEquals("LinearLayout", box.getTagName());
        assertEquals("vertical", attr(box, "orientation"));
        assertEquals("center", attr(box, "gravity"));
        List<String> ids = new ArrayList<>();
        for (Element e : children(box)) ids.add(attr(e, "id").replace("@+id/", ""));
        assertEquals(Arrays.asList("codeHost", "codeDigits", "codeHelp", "codeExpiry", "codeButton"), ids);
    }

    // source-text: PairActivity is an Activity
    @Test
    public void anotherTryStartsAtTheTop() {
        String begin = Res.body(PAIR, "private void beginPairing(");
        int top = begin.indexOf("codeScroll.post(() -> codeScroll.scrollTo(0, 0));");
        assertTrue(begin, top > begin.indexOf("codeButton.requestFocus();"));
    }
}

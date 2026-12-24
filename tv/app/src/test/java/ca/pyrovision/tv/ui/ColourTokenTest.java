package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;
import org.w3c.dom.Element;
import org.w3c.dom.NodeList;

import java.io.File;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public class ColourTokenTest {
    private static final Pattern LITERAL = Pattern.compile("\"(#[0-9A-Fa-f]{3,8})\"");

    private static Map<Integer, String> opaqueTokens() {
        Map<Integer, String> tokens = new HashMap<>();
        NodeList all = Res.xml("res/values/pyro_colors.xml").getElementsByTagName("color");
        for (int i = 0; i < all.getLength(); i++) {
            Element e = (Element) all.item(i);
            int argb = Res.argb(e.getTextContent().trim());
            if (argb >>> 24 == 0xFF) tokens.put(argb, e.getAttribute("name"));
        }
        return tokens;
    }

    // source-text: drawables are files; the android.jar stubs can't inflate them
    @Test
    public void drawablesTakeTheirColoursFromTokens() {
        Map<Integer, String> tokens = opaqueTokens();
        assertTrue(tokens.containsKey(0xFFFFF7FB));
        List<String> literals = new ArrayList<>();
        File[] files = new File(Res.main(), "res/drawable").listFiles((d, n) -> n.matches("pyro_.*\\.xml"));
        Arrays.sort(files);
        for (File f : files) {
            String[] lines = Res.text("res/drawable/" + f.getName()).split("\n", -1);
            for (int i = 0; i < lines.length; i++) {
                Matcher m = LITERAL.matcher(lines[i]);
                while (m.find()) {
                    String token = tokens.get(Res.argb(m.group(1)));
                    if (token != null) literals.add(f.getName() + ":" + (i + 1) + " " + token);
                }
            }
        }
        assertEquals(Collections.emptyList(), literals);
    }

    // source-text: as above. White icons are tinted where they need another colour
    @Test
    public void iconsAreDrawnInTheTextColour() {
        Matcher m = Pattern.compile("android:(?:strokeColor|fillColor)=\"(@color/[a-z_]+)\"").matcher("");
        for (File f : new File(Res.main(), "res/drawable").listFiles((d, n) -> n.matches("pyro_ic_.*\\.xml"))) {
            String own = f.getName().equals("pyro_ic_update.xml") ? "@color/pyro_peach" : "@color/pyro_text";
            m.reset(Res.text("res/drawable/" + f.getName()));
            while (m.find()) {
                boolean knob = f.getName().equals("pyro_ic_settings.xml") && m.group().startsWith("android:fill");
                assertEquals(f.getName(), knob ? "@color/pyro_panel_dim" : own, m.group(1));
            }
        }
    }

    // source-text: Focus reads its colour through a View's Context
    @Test
    public void theGlowTakesItsColourFromAToken() {
        String focus = Res.text("java/ca/pyrovision/tv/ui/Focus.java");
        assertFalse(Pattern.compile("0xFF[0-9A-Fa-f]{6}").matcher(focus).find());
        assertTrue(focus.contains("int glow = v.getContext().getColor(R.color.pyro_bubblegum);"));
        assertTrue(focus.contains("v.setOutlineSpotShadowColor(glow);"));
        assertTrue(focus.contains("v.setOutlineAmbientShadowColor(glow);"));
    }
}

package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.stream.Collectors;
import java.util.stream.Stream;

// source-text: sizes are literals passed to helpers that build Views; no seam without a Context
public class TypeFloorTest {
    private static final float FLOOR = 12f;
    private static final Pattern HELPER = Pattern.compile("\\btext\\(\\s*(?:\\w+\\s*,\\s*)?(\\d+(?:\\.\\d+)?)f?\\s*,");
    private static final Pattern SETTER = Pattern.compile(
            "setTextSize\\(\\s*(?:TypedValue\\.COMPLEX_UNIT_SP\\s*,\\s*)?(\\d+(?:\\.\\d+)?)f?\\s*\\)");

    @Test
    public void resourceTextIsAtLeast12sp() {
        List<Res.Site> sites = Res.textSizes();
        assertTrue("found only " + sites.size() + " text sizes", sites.size() > 30);
        List<Res.Site> small = new ArrayList<>();
        for (Res.Site s : sites) if (s.sp < FLOOR) small.add(s);
        assertEquals("under 12sp", Collections.emptyList(), small);
    }

    @Test
    public void javaTextIsAtLeast12sp() throws IOException {
        Path java = Res.main().toPath().resolve("java");
        List<Path> files;
        try (Stream<Path> all = Files.walk(java)) {
            files = all.filter(p -> p.toString().endsWith(".java"))
                    .filter(p -> !p.toString().contains("core/binding/input/virtual_controller/"))
                    .sorted().collect(Collectors.toList());
        }
        int found = 0;
        List<String> small = new ArrayList<>();
        for (Path p : files) {
            String src = Res.text("java/" + java.relativize(p));
            for (Pattern size : new Pattern[] {HELPER, SETTER}) {
                Matcher m = size.matcher(src);
                while (m.find()) {
                    found++;
                    if (Float.parseFloat(m.group(1)) >= FLOOR) continue;
                    long line = src.substring(0, m.start()).chars().filter(c -> c == '\n').count() + 1;
                    small.add(p.getFileName() + ":" + line + " (" + m.group(1) + "sp)");
                }
            }
        }
        assertTrue("found only " + found + " text sizes", found > 20);
        assertEquals("under 12sp", Collections.emptyList(), small);
    }
}

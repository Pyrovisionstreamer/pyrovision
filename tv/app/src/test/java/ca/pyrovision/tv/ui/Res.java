package ca.pyrovision.tv.ui;

import org.w3c.dom.Document;
import org.w3c.dom.Element;
import org.w3c.dom.NamedNodeMap;
import org.w3c.dom.Node;
import org.w3c.dom.NodeList;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import javax.xml.parsers.DocumentBuilderFactory;

/** Reads the app's resources and sources as files, for what has no seam on the JVM. */
public final class Res {
    private static final String ANDROID = "http://schemas.android.com/apk/res/android";
    private static final Pattern LAYOUT_SIZE = Pattern.compile("android:textSize=\"([^\"]+)\"");
    private static final Pattern STYLE_SIZE = Pattern.compile("<item name=\"android:textSize\">([^<]+)</item>");

    private Res() {}

    public static final class Site {
        /** For example {@code layout/x.xml:121}. */
        public final String where;
        public final float sp;

        Site(String where, float sp) {
            this.where = where;
            this.sp = sp;
        }

        @Override
        public String toString() {
            return where + " (" + sp + "sp)";
        }
    }

    public static File main() {
        for (String p : new String[] {"src/main", "app/src/main", "tv/app/src/main"}) {
            File f = new File(p);
            if (new File(f, "AndroidManifest.xml").isFile()) return f;
        }
        throw new AssertionError("can't find src/main from " + new File(".").getAbsolutePath());
    }

    public static String text(String path) {
        try {
            return new String(Files.readAllBytes(new File(main(), path).toPath()), StandardCharsets.UTF_8);
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    public static Document xml(String path) {
        try {
            DocumentBuilderFactory dbf = DocumentBuilderFactory.newInstance();
            dbf.setNamespaceAware(true);
            return dbf.newDocumentBuilder().parse(new ByteArrayInputStream(text(path).getBytes(StandardCharsets.UTF_8)));
        } catch (Exception e) {
            throw new AssertionError(path + ": " + e, e);
        }
    }

    /** The raw text of {@code <type name="name">} in res/values. */
    public static String value(String type, String name) {
        Element e = named(type, name);
        if (e == null) throw new AssertionError("no " + type + " " + name + " in res/values");
        return e.getTextContent().trim();
    }

    public static float sp(String v) {
        return size(v, "sp");
    }

    public static float dp(String v) {
        return size(v, "dp");
    }

    public static int argb(String v) {
        if (v.startsWith("@color/")) return argb(value("color", v.substring("@color/".length())));
        if (!v.matches("#([0-9A-Fa-f]{3}|[0-9A-Fa-f]{6}|[0-9A-Fa-f]{8})")) throw new AssertionError("not a colour: " + v);
        String hex = v.substring(1);
        if (hex.length() == 3) hex = hex.replaceAll("(.)", "$1$1");
        if (hex.length() == 6) hex = "FF" + hex;
        return (int) Long.parseLong(hex, 16);
    }

    /** The style's items with its parents' merged in; a platform parent ends the chain. */
    public static Map<String, String> style(String name) {
        Element e = named("style", name);
        if (e == null) throw new AssertionError("no style " + name + " in res/values");
        String parent = e.hasAttribute("parent") ? e.getAttribute("parent").replace("@style/", "")
                : name.contains(".") ? name.substring(0, name.lastIndexOf('.')) : "";
        Map<String, String> items = parent.isEmpty() || parent.contains("android:")
                ? new LinkedHashMap<>() : style(parent);
        NodeList own = e.getElementsByTagName("item");
        for (int i = 0; i < own.getLength(); i++) {
            Element item = (Element) own.item(i);
            items.put(item.getAttribute("name"), item.getTextContent().trim());
        }
        return items;
    }

    /** {@code android:name} of the view with this id, or of the root when id is null; null when absent. */
    public static String attr(String layout, String id, String name) {
        Element view = id == null ? xml("res/" + layout).getDocumentElement() : view(layout, id);
        return view.hasAttributeNS(ANDROID, name) ? view.getAttributeNS(ANDROID, name) : null;
    }

    /** What a state list shows for a view in exactly these states: the first match. */
    public static Element stateItem(String drawable, String... states) {
        List<String> on = Arrays.asList(states);
        for (Node n = xml("res/drawable/" + drawable + ".xml").getDocumentElement().getFirstChild();
                n != null; n = n.getNextSibling()) {
            if (n instanceof Element && matches((Element) n, on)) return (Element) n;
        }
        throw new AssertionError("no item for " + on + " in " + drawable);
    }

    private static boolean matches(Element item, List<String> on) {
        NamedNodeMap attrs = item.getAttributes();
        for (int i = 0; i < attrs.getLength(); i++) {
            String name = attrs.item(i).getNodeName();
            if (!name.startsWith("android:state_")) continue;
            boolean wanted = "true".equals(attrs.item(i).getNodeValue());
            if (on.contains(name.substring("android:state_".length())) != wanted) return false;
        }
        return true;
    }

    /** {@code android:name} of the first {@code tag} inside this element. */
    public static String part(Element in, String tag, String name) {
        Element e = (Element) in.getElementsByTagName(tag).item(0);
        if (e == null) throw new AssertionError("no " + tag);
        return e.getAttributeNS(ANDROID, name);
    }

    public static List<Site> textSizes() {
        List<Site> sites = new ArrayList<>();
        collect(sites, "layout", LAYOUT_SIZE);
        collect(sites, "values", STYLE_SIZE);
        return sites;
    }

    /** From {@code header} to the brace that closes its body. */
    public static String body(String javaPath, String header) {
        String src = text(javaPath);
        int start = src.indexOf(header);
        if (start < 0) throw new AssertionError("no " + header + " in " + javaPath);
        int depth = 0;
        for (int i = start; i < src.length(); i++) {
            char c = src.charAt(i);
            if (src.startsWith("//", i)) {
                i = src.indexOf('\n', i);
            } else if (src.startsWith("/*", i)) {
                i = src.indexOf("*/", i) + 1;
            } else if (c == '"' || c == '\'') {
                for (i++; src.charAt(i) != c; i++) if (src.charAt(i) == '\\') i++;
            } else if (c == '{') {
                depth++;
            } else if (c == '}' && --depth == 0) {
                return src.substring(start, i + 1);
            }
        }
        throw new AssertionError("no end of " + header + " in " + javaPath);
    }

    private static File[] files(String dir) {
        File[] files = new File(main(), "res/" + dir).listFiles((d, n) -> n.endsWith(".xml"));
        if (files == null) throw new AssertionError("no res/" + dir);
        Arrays.sort(files);
        return files;
    }

    private static void collect(List<Site> sites, String dir, Pattern size) {
        for (File f : files(dir)) {
            String[] lines = text("res/" + dir + "/" + f.getName()).split("\n", -1);
            for (int i = 0; i < lines.length; i++) {
                Matcher m = size.matcher(lines[i]);
                while (m.find()) sites.add(new Site(dir + "/" + f.getName() + ":" + (i + 1), sp(m.group(1))));
            }
        }
    }

    private static Element named(String type, String name) {
        for (File f : files("values")) {
            NodeList all = xml("res/values/" + f.getName()).getElementsByTagName(type);
            for (int i = 0; i < all.getLength(); i++) {
                Element e = (Element) all.item(i);
                if (name.equals(e.getAttribute("name"))) return e;
            }
        }
        return null;
    }

    private static Element view(String layout, String id) {
        NodeList all = xml("res/" + layout).getElementsByTagName("*");
        for (int i = 0; i < all.getLength(); i++) {
            Element e = (Element) all.item(i);
            if (("@+id/" + id).equals(e.getAttributeNS(ANDROID, "id"))) return e;
        }
        throw new AssertionError("no view " + id + " in " + layout);
    }

    private static float size(String v, String unit) {
        if (v.startsWith("@dimen/")) return size(value("dimen", v.substring("@dimen/".length())), unit);
        if (!v.matches("[0-9.]+" + unit)) throw new AssertionError("not in " + unit + ": " + v);
        return Float.parseFloat(v.substring(0, v.length() - unit.length()));
    }
}

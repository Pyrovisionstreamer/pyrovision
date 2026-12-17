package ca.pyrovision.tv.licences;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

public final class LicenceIndex {
    public static final String DIR = "licenses";
    public static final String FILE = DIR + "/index.json";

    public static final class Component {
        public final String name;
        public final String version;
        public final String licence;
        public final String url;
        public final String about;
        public final List<String> files;
        public final List<String> maven;
        public final String pending;
        public final boolean app;

        Component(JSONObject o) throws JSONException {
            name = o.getString("name");
            version = o.optString("version", "");
            licence = o.getString("licence");
            url = o.optString("url", "");
            about = o.optString("about", "");
            files = strings(o.optJSONArray("files"));
            maven = strings(o.optJSONArray("maven"));
            pending = o.optString("pending", "");
            app = o.optBoolean("app", false);
            if (files.isEmpty() && pending.isEmpty()) {
                throw new JSONException(name + ": no licence files and no pending note");
            }
        }

        public boolean isPending() {
            return !pending.isEmpty();
        }
    }

    private LicenceIndex() {}

    public static List<Component> parse(String json) throws JSONException {
        JSONArray a = new JSONObject(json).getJSONArray("components");
        List<Component> out = new ArrayList<>(a.length());
        for (int i = 0; i < a.length(); i++) {
            out.add(new Component(a.getJSONObject(i)));
        }
        return Collections.unmodifiableList(out);
    }

    private static List<String> strings(JSONArray a) throws JSONException {
        if (a == null) return Collections.emptyList();
        List<String> out = new ArrayList<>(a.length());
        for (int i = 0; i < a.length(); i++) out.add(a.getString(i));
        return Collections.unmodifiableList(out);
    }
}

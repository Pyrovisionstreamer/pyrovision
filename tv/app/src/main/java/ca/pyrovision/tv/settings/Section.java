package ca.pyrovision.tv.settings;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

public final class Section {
    public final String id;
    public final int title, subtitle, icon;
    public final List<Setting> rows;

    public Section(String id, int title, int subtitle, int icon, List<Setting> rows) {
        this.id = id;
        this.title = title;
        this.subtitle = subtitle;
        this.icon = icon;
        this.rows = Collections.unmodifiableList(new ArrayList<>(rows));
    }

    public Setting find(String key) {
        for (Setting s : rows) if (s.key.equals(key)) return s;
        return null;
    }
}

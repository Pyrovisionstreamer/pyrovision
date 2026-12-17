package ca.pyrovision.tv.settings;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

public final class Setting {
    public enum Kind { TOGGLE, CHOICE, SLIDER, ACTION, INFO }

    public enum Store { MAIN, LINK }

    public static final class Choice {
        public final String value;
        public final int label;
        public final String literal;
        public final int note;
        public final int warnTitle, warnText;
        public final int disabledReason;
        public final int disabledSummary;

        public Choice(String value, int label, String literal, int note, int warnTitle, int warnText) {
            this(value, label, literal, note, warnTitle, warnText, 0, 0);
        }

        private Choice(String value, int label, String literal, int note, int warnTitle, int warnText,
                       int disabledReason, int disabledSummary) {
            this.value = value;
            this.label = label;
            this.literal = literal;
            this.note = note;
            this.warnTitle = warnTitle;
            this.warnText = warnText;
            this.disabledReason = disabledReason;
            this.disabledSummary = disabledSummary;
        }

        public boolean selectable() {
            return disabledReason == 0;
        }

        public static Choice unavailable(String value, int label, int reason, int summary) {
            return new Choice(value, label, null, 0, 0, 0, reason, summary);
        }

        public static Choice of(String value, int label) {
            return new Choice(value, label, null, 0, 0, 0);
        }

        public static Choice of(String value, int label, int note) {
            return new Choice(value, label, null, note, 0, 0);
        }

        public static Choice literal(String value, String text) {
            return new Choice(value, 0, text, 0, 0, 0);
        }
    }

    public final String key;
    public final Kind kind;
    public final Store store;
    public final int title, help;
    public final int group;
    public final Object def;
    public final Object recommended;
    public final boolean intChoice;
    public final List<Choice> choices;
    public final int min, max, step, keyStep, divisor, suffix;
    public final String dependsOn;
    public final boolean inverted;
    public final int warnTitle, warnText;
    public final int disabledReason;
    public final boolean resettable;

    private Setting(Builder b) {
        key = b.key; kind = b.kind; store = b.store; title = b.title; help = b.help; group = b.group;
        def = b.def; recommended = b.recommended; intChoice = b.intChoice;
        choices = Collections.unmodifiableList(new ArrayList<>(b.choices));
        min = b.min; max = b.max; step = b.step; keyStep = b.keyStep; divisor = b.divisor; suffix = b.suffix;
        dependsOn = b.dependsOn; inverted = b.inverted; warnTitle = b.warnTitle; warnText = b.warnText;
        disabledReason = b.disabledReason; resettable = b.resettable;
    }

    public boolean isStored() {
        return kind == Kind.TOGGLE || kind == Kind.CHOICE || kind == Kind.SLIDER;
    }

    public Choice choice(String value) {
        for (Choice c : choices) if (c.value.equalsIgnoreCase(value)) return c;
        return null;
    }

    @Override
    public String toString() {
        return key;
    }

    public static Builder toggle(String key, int title, int help, boolean def) {
        Builder b = new Builder(key, Kind.TOGGLE, title, help);
        b.def = def;
        b.recommended = def;
        return b;
    }

    public static Builder choice(String key, int title, int help, String def) {
        Builder b = new Builder(key, Kind.CHOICE, title, help);
        b.def = def;
        b.recommended = def;
        return b;
    }

    public static Builder slider(String key, int title, int help, Integer def, int min, int max, int step) {
        Builder b = new Builder(key, Kind.SLIDER, title, help);
        b.def = def;
        b.recommended = def;
        b.min = min;
        b.max = max;
        b.step = step;
        b.keyStep = step;
        return b;
    }

    public static Builder action(String id, int title, int help) {
        Builder b = new Builder(id, Kind.ACTION, title, help);
        b.resettable = false;
        return b;
    }

    public static Builder info(String id, int title, int help) {
        Builder b = new Builder(id, Kind.INFO, title, help);
        b.resettable = false;
        return b;
    }

    public static final class Builder {
        private final String key;
        private final Kind kind;
        private final int title, help;
        private Store store = Store.MAIN;
        private int group;
        private Object def, recommended;
        private boolean intChoice;
        private final List<Choice> choices = new ArrayList<>();
        private int min, max = 100, step = 1, keyStep = 1, divisor = 1, suffix;
        private String dependsOn;
        private boolean inverted;
        private int warnTitle, warnText, disabledReason;
        private boolean resettable = true;

        private Builder(String key, Kind kind, int title, int help) {
            this.key = key;
            this.kind = kind;
            this.title = title;
            this.help = help;
        }

        public Builder group(int g) { group = g; return this; }
        public Builder store(Store s) { store = s; return this; }
        public Builder recommended(Object r) { recommended = r; return this; }
        public Builder intChoice() { intChoice = true; return this; }
        public Builder add(Choice c) { choices.add(c); return this; }
        public Builder suffix(int s) { suffix = s; return this; }
        public Builder divisor(int d) { divisor = d; return this; }
        public Builder keyStep(int k) { keyStep = k; return this; }
        public Builder dependsOn(String k) { dependsOn = k; return this; }
        public Builder inverted() { inverted = true; return this; }
        public Builder warn(int t, int text) { warnTitle = t; warnText = text; return this; }
        public Builder disabled(int reason) { disabledReason = reason; return this; }
        public Builder notResettable() { resettable = false; return this; }

        public Setting build() { return new Setting(this); }
    }
}

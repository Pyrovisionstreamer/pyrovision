package ca.pyrovision.tv.settings;

import static ca.pyrovision.tv.core.preferences.PreferenceConfiguration.*;

import ca.pyrovision.tv.R;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

import ca.pyrovision.tv.stream.AutoBitrate;
import ca.pyrovision.tv.stream.Bitrates;

public final class SettingsLogic {
    public interface Text {
        String get(int id);

        String format(int id, Object... args);
    }

    private final Prefs main;
    private final Prefs link;

    public SettingsLogic(Prefs main, Prefs link) {
        this.main = main;
        this.link = link;
    }

    private Prefs store(Setting s) {
        return s.store == Setting.Store.LINK ? link : main;
    }

    public boolean flag(Setting s) {
        boolean def = s.def instanceof Boolean ? (Boolean) s.def : false;
        return store(s).getBoolean(s.key, def);
    }

    public boolean shownOn(Setting s) {
        return s.inverted != flag(s);
    }

    public String choiceValue(Setting s) {
        Prefs p = store(s);
        if (s.intChoice) {
            int def = s.def == null ? 0 : Integer.parseInt(s.def.toString());
            return String.valueOf(p.getInt(s.key, def));
        }
        return p.getString(s.key, s.def == null ? null : s.def.toString());
    }

    public int sliderValue(Setting s) {
        return store(s).getInt(s.key, sliderDefault(s));
    }

    public int sliderDefault(Setting s) {
        if (BITRATE_PREF_STRING.equals(s.key)) return defaultBitrate();
        return s.def instanceof Integer ? (Integer) s.def : s.min;
    }

    public int defaultBitrate() {
        return getDefaultBitrate(main.getString(RESOLUTION_PREF_STRING, DEFAULT_RESOLUTION),
                main.getString(FPS_PREF_STRING, DEFAULT_FPS));
    }

    public boolean enabled(Setting s) {
        if (s.disabledReason != 0) return false;
        if (s.dependsOn == null) return true;
        return main.getBoolean(s.dependsOn, dependencyDefault(s.dependsOn));
    }

    private static boolean dependencyDefault(String key) {
        Object d = effectiveDefaults().get(key);
        return d instanceof Boolean && (Boolean) d;
    }

    public String choiceLabel(Setting s, Setting.Choice c, Text t) {
        if (isBitrateMode(s)) {
            int kbps = Integer.parseInt(c.value);
            return Bitrates.isAuto(kbps) ? t.get(R.string.pyro_bitrate_auto) : t.format(R.string.pyro_bitrate_mbps, kbps / 1000);
        }
        if (c.label == R.string.pyro_native_res) return t.format(R.string.pyro_native_res, c.literal);
        if (c.literal != null) return c.literal;
        return t.get(c.label);
    }

    private static boolean isBitrateMode(Setting s) {
        return SettingsCatalog.BITRATE_MODE_KEY.equals(s.key);
    }

    public String valueLabel(Setting s, Text t, Caps caps) {
        switch (s.kind) {
            case TOGGLE:
                return t.get(shownOn(s) ? R.string.pyro_on : R.string.pyro_off);
            case CHOICE: {
                String v = choiceValue(s);
                if (isBitrateMode(s)) {
                    int kbps = Integer.parseInt(v);
                    return Bitrates.isAuto(kbps)
                            ? t.format(R.string.pyro_bitrate_auto_summary, AutoBitrate.WIFI_START_KBPS / 1000)
                            : t.format(R.string.pyro_bitrate_mbps, kbps / 1000);
                }
                Setting.Choice c = v == null ? null : s.choice(v);
                if (c != null && !c.selectable() && c.disabledSummary != 0) return t.get(c.disabledSummary);
                return c != null ? choiceLabel(s, c, t) : String.valueOf(v);
            }
            case SLIDER:
                return formatSlider(s, sliderValue(s), t);
            case INFO:
                return infoValue(s, t, caps);
            case ACTION:
                if (SettingsCatalog.ACT_NET_TEST.equals(s.key)) {
                    return caps.netTestSummary != null ? caps.netTestSummary : t.get(R.string.pyro_net_not_tested);
                }
                if (SettingsCatalog.ACT_LAST_REPORT.equals(s.key)) return caps.reportSummary;
                return null;
            default:
                return null;
        }
    }

    public String formatSlider(Setting s, int value, Text t) {
        String n;
        if (s.divisor == 1) {
            n = String.valueOf(value);
        } else if (value % s.divisor == 0) {
            n = String.valueOf(value / s.divisor);
        } else {
            n = String.format(Locale.ROOT, "%.1f", value / (float) s.divisor);
        }
        if (s.suffix == 0) return n;
        String suffix = t.get(s.suffix);
        return suffix.length() > 1 ? n + " " + suffix : n + suffix;
    }

    private String infoValue(Setting s, Text t, Caps caps) {
        switch (s.key) {
            case SettingsCatalog.INFO_PC:
                if (caps.pairedPcName == null) return t.get(R.string.pyro_set_pc_none);
                return caps.pairedPcAddress == null ? caps.pairedPcName
                        : t.format(R.string.pyro_set_pc_value, caps.pairedPcName, caps.pairedPcAddress);
            case SettingsCatalog.INFO_VERSION:
                return caps.versionName;
            case SettingsCatalog.INFO_LICENCE:
                return t.get(R.string.pyro_set_licence_value);
            case SettingsCatalog.INFO_SOURCE:
                return t.get(R.string.pyro_set_source_value);
            default:
                return null;
        }
    }

    public String recommendedLabel(Setting s, Text t) {
        if (s.kind != Setting.Kind.CHOICE || s.recommended == null) return null;
        Setting.Choice c = s.choice(s.recommended.toString());
        return c == null ? null : t.format(R.string.pyro_recommended_value, choiceLabel(s, c, t));
    }

    public boolean isRecommended(Setting s, Setting.Choice c) {
        return s.recommended != null && s.recommended.toString().equalsIgnoreCase(c.value);
    }

    public void setShownOn(Setting s, boolean on) {
        store(s).putBoolean(s.key, s.inverted != on);
    }

    public void setChoice(Setting s, String value) {
        Prefs p = store(s);
        if (s.intChoice) p.putInt(s.key, Integer.parseInt(value));
        else p.putString(s.key, value);
        if (RESOLUTION_PREF_STRING.equals(s.key) || FPS_PREF_STRING.equals(s.key)) setMode(s.key, value);
    }

    /** Resolution or frame rate, from Settings or the stream menu. */
    public void setMode(String key, String value) {
        main.putString(key, value);
        main.putInt(BITRATE_PREF_STRING, defaultBitrate());
        if (!ca.pyrovision.tv.stream.LinkModes.AUTO.equals(value)) {
            main.putBoolean(ca.pyrovision.tv.stream.LinkModes.USER_CHOSE_PREF, true);
        }
    }

    public int setSlider(Setting s, int value) {
        int v = clampSlider(s, value);
        store(s).putInt(s.key, v);
        return v;
    }

    public static int clampSlider(Setting s, int value) {
        int v = Math.max(s.min, Math.min(s.max, value));
        if (s.step > 1) {
            v = Math.round(v / (float) s.step) * s.step;
            v = Math.max(s.min, Math.min(s.max, v));
        }
        return v;
    }

    public static int sliderValueAt(Setting s, float fraction) {
        float f = Math.max(0f, Math.min(1f, Float.isNaN(fraction) ? 0f : fraction));
        return clampSlider(s, s.min + Math.round(f * (s.max - s.min)));
    }

    public int nudgeSlider(Setting s, int direction) {
        int step = s.keyStep > 0 ? s.keyStep : s.step;
        return setSlider(s, sliderValue(s) + direction * step);
    }

    public List<String> resetToRecommended(List<Section> sections) {
        List<String> changed = new ArrayList<>();
        for (Setting s : SettingsCatalog.all(sections)) {
            if (!s.isStored() || !s.resettable) continue;
            Prefs p = store(s);
            Object r = s.recommended;
            if (r == null) {
                p.remove(s.key);
            } else if (r instanceof Boolean) {
                p.putBoolean(s.key, (Boolean) r);
            } else if (r instanceof Integer) {
                p.putInt(s.key, (Integer) r);
            } else if (s.intChoice) {
                p.putInt(s.key, Integer.parseInt(r.toString()));
            } else {
                p.putString(s.key, r.toString());
            }
            changed.add(s.key);
        }
        main.remove(BITRATE_PREF_STRING);
        return changed;
    }

    public List<String> applyFixups(List<Section> sections) {
        List<String> changed = new ArrayList<>();
        Setting res = SettingsCatalog.find(sections, RESOLUTION_PREF_STRING);
        if (res != null) {
            String cur = choiceValue(res);
            String[] order = {RES_4K, RES_1440P, RES_1080P, RES_720P};
            if (cur != null && res.choice(cur) == null && indexOf(order, cur) >= 0) {
                for (int i = indexOf(order, cur) + 1; i < order.length; i++) {
                    if (res.choice(order[i]) != null) {
                        main.putString(RESOLUTION_PREF_STRING, order[i]);
                        main.putInt(BITRATE_PREF_STRING, defaultBitrate());
                        changed.add(RESOLUTION_PREF_STRING);
                        break;
                    }
                }
            }
        }
        Setting fps = SettingsCatalog.find(sections, FPS_PREF_STRING);
        if (fps != null) {
            String cur = choiceValue(fps);
            String[] order = {"120", "90", "60"};
            if (cur != null && fps.choice(cur) == null && indexOf(order, cur) >= 0) {
                for (int i = indexOf(order, cur) + 1; i < order.length; i++) {
                    if (fps.choice(order[i]) != null) {
                        main.putString(FPS_PREF_STRING, order[i]);
                        main.putInt(BITRATE_PREF_STRING, defaultBitrate());
                        changed.add(FPS_PREF_STRING);
                        break;
                    }
                }
            }
        }
        return changed;
    }

    private static int indexOf(String[] a, String v) {
        for (int i = 0; i < a.length; i++) if (a[i].equalsIgnoreCase(v)) return i;
        return -1;
    }
}

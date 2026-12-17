package ca.pyrovision.tv.settings;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;

import org.junit.Before;
import org.junit.Test;

import java.util.Arrays;
import java.util.List;

public class SettingsLogicTest {
    private static final SettingsLogic.Text TEXT = new SettingsLogic.Text() {
        @Override public String get(int id) {
            if (id == R.string.suffix_seekbar_deadzone) return "%";
            return "#" + id;
        }

        @Override public String format(int id, Object... args) {
            return "#" + id + Arrays.toString(args);
        }
    };

    private MapPrefs main, link;
    private SettingsLogic logic;
    private List<Section> sections;

    @Before
    public void setUp() {
        main = new MapPrefs();
        link = new MapPrefs();
        logic = new SettingsLogic(main, link);
        sections = SettingsCatalog.build(Caps.fireTv());
    }

    private Setting row(String key) {
        return SettingsCatalog.find(sections, key);
    }

    @Test
    public void readingEveryRowWritesNothing() {
        for (Setting s : SettingsCatalog.all(sections)) {
            logic.valueLabel(s, TEXT, Caps.fireTv());
            logic.enabled(s);
        }
        assertTrue(main.writes.isEmpty());
        assertTrue(link.writes.isEmpty());
    }

    @Test
    public void lastStreamReportShowsItsSummaryOrWhyItIsDimmed() {
        Caps caps = Caps.fireTv();
        Setting none = SettingsCatalog.find(SettingsCatalog.build(caps), SettingsCatalog.ACT_LAST_REPORT);
        assertFalse(logic.enabled(none));
        assertNull(logic.valueLabel(none, TEXT, caps));

        caps.reportSummary = "Stream on Thu 20:40 · Network";
        Setting some = SettingsCatalog.find(SettingsCatalog.build(caps), SettingsCatalog.ACT_LAST_REPORT);
        assertTrue(logic.enabled(some));
        assertEquals(caps.reportSummary, logic.valueLabel(some, TEXT, caps));
    }

    @Test
    public void unsetKeysShowTheCodeDefaults() {
        assertEquals("auto", logic.choiceValue(row("video_format")));
        assertEquals("auto", logic.choiceValue(row("list_resolution")));
        assertEquals(7, logic.sliderValue(row("seekbar_deadzone")));
        assertEquals("0", logic.choiceValue(row(SettingsCatalog.BITRATE_MODE_KEY)));
    }

    @Test
    public void storedValuesWin() {
        main.map.put("video_format", "forceh265");
        assertEquals("forceh265", logic.choiceValue(row("video_format")));
        assertEquals("#" + R.string.pyro_codec_hevc, logic.valueLabel(row("video_format"), TEXT, Caps.fireTv()));
    }

    @Test
    public void aStoredFormatThisDeviceCantUseSaysSoOnTheRow() {
        main.map.put("video_format", "forceav1");
        assertEquals("forceav1", logic.choiceValue(row("video_format")));
        assertEquals("#" + R.string.pyro_codec_av1_unavailable,
                logic.valueLabel(row("video_format"), TEXT, Caps.fireTv()));
        assertTrue(main.writes.isEmpty());
    }

    @Test
    public void invertedToggleShowsAndStoresTheOppositeFlag() {
        Setting warnings = row("checkbox_disable_warnings");
        assertTrue(logic.shownOn(warnings));
        logic.setShownOn(warnings, false);
        assertEquals(Boolean.TRUE, main.map.get("checkbox_disable_warnings"));
        assertFalse(logic.shownOn(warnings));
    }

    @Test
    public void bitrateUsesTheLinkStoreAndLabelsAuto() {
        Setting b = row(SettingsCatalog.BITRATE_MODE_KEY);
        assertEquals("#" + R.string.pyro_bitrate_auto_summary + "[40]", logic.valueLabel(b, TEXT, Caps.fireTv()));
        logic.setChoice(b, "60000");
        assertEquals(60000, link.map.get("bitrate_mode"));
        assertFalse(main.map.containsKey("bitrate_mode"));
        assertEquals("#" + R.string.pyro_bitrate_mbps + "[60]", logic.valueLabel(b, TEXT, Caps.fireTv()));
    }

    @Test
    public void changingResolutionResetsTheWiredBitrateLikeBefore() {
        main.map.put("seekbar_bitrate_kbps", 12345);
        logic.setChoice(row("list_resolution"), "1280x720");
        assertEquals("1280x720", main.map.get("list_resolution"));
        assertEquals(PreferenceConfiguration.getDefaultBitrate("1280x720", "60"), main.map.get("seekbar_bitrate_kbps"));
        logic.setChoice(row("list_fps"), "30");
        assertEquals(PreferenceConfiguration.getDefaultBitrate("1280x720", "30"), main.map.get("seekbar_bitrate_kbps"));
    }

    @Test
    public void slidersClampStepAndNudge() {
        Setting dz = row("seekbar_deadzone");
        assertEquals(8, logic.nudgeSlider(dz, +1));
        assertEquals(20, logic.setSlider(dz, 99));
        assertEquals(1, logic.setSlider(dz, -5));
    }

    @Test
    public void touchAlongTheBarPicksAValueOnTheStep() {
        Setting dz = row("seekbar_deadzone");
        assertEquals(1, SettingsLogic.sliderValueAt(dz, 0f));
        assertEquals(20, SettingsLogic.sliderValueAt(dz, 1f));
        assertEquals(11, SettingsLogic.sliderValueAt(dz, 0.5f));
        assertEquals(1, SettingsLogic.sliderValueAt(dz, -0.3f));
        assertEquals(20, SettingsLogic.sliderValueAt(dz, 1.7f));
        assertEquals(1, SettingsLogic.sliderValueAt(dz, Float.NaN));
        Setting rumble = Setting.slider("x", 0, 0, 100, 1, 200, 5).build();
        assertEquals(100, SettingsLogic.sliderValueAt(rumble, 0.5f));
        assertEquals(200, SettingsLogic.sliderValueAt(rumble, 1f));
        assertEquals(0, SettingsLogic.sliderValueAt(rumble, 0.26f) % 5);
    }

    @Test
    public void sliderLabels() {
        assertEquals("7%", logic.valueLabel(row("seekbar_deadzone"), TEXT, Caps.fireTv()));
    }

    @Test
    public void dependentRowsFollowTheirParent() {
        Setting scroll = row("analog_scrolling");
        assertTrue(logic.enabled(scroll));
        main.map.put("checkbox_mouse_emulation", false);
        assertFalse(logic.enabled(scroll));
    }

    @Test
    public void resetWritesRecommendedValuesAndKeepsLanguage() {
        main.map.put("list_resolution", "3840x2160");
        main.map.put("video_format", "forceh265");
        main.map.put("checkbox_full_range", true);
        main.map.put("checkbox_disable_warnings", true);
        main.map.put("seekbar_bitrate_kbps", 90000);
        main.map.put("list_languages", "fr");
        link.map.put("bitrate_mode", 80000);
        link.map.put("token", "keep-me");

        logic.resetToRecommended(sections);

        assertEquals("auto", main.map.get("list_resolution"));
        assertEquals("auto", main.map.get("list_fps"));
        assertEquals("auto", main.map.get("video_format"));
        assertEquals(Boolean.FALSE, main.map.get("checkbox_full_range"));
        assertEquals(Boolean.FALSE, main.map.get("checkbox_disable_warnings"));
        assertFalse(main.map.containsKey("seekbar_bitrate_kbps"));
        assertEquals(0, link.map.get("bitrate_mode"));
        assertEquals("fr", main.map.get("list_languages"));
        assertEquals("keep-me", link.map.get("token"));
    }

    @Test
    public void fixupsStepDownToWhatTheDeviceOffers() {
        Caps c = Caps.fireTv();
        c.maxResolutionWidth = 1920;
        List<Section> s = SettingsCatalog.build(c);
        main.map.put("list_resolution", "3840x2160");
        main.map.put("list_fps", "120");
        List<String> changed = logic.applyFixups(s);
        assertEquals(Arrays.asList("list_resolution", "list_fps"), changed);
        assertEquals("1920x1080", main.map.get("list_resolution"));
        assertEquals("60", main.map.get("list_fps"));
        assertEquals(PreferenceConfiguration.getDefaultBitrate("1920x1080", "60"), main.map.get("seekbar_bitrate_kbps"));
    }

    @Test
    public void fixupsLeaveSupportedAndNativeValuesAlone() {
        main.map.put("list_resolution", "3440x1440");
        assertTrue(logic.applyFixups(sections).isEmpty());
        assertTrue(main.writes.isEmpty());
    }

    @Test
    public void recommendedLabelNamesTheRecommendedChoice() {
        assertEquals("#" + R.string.pyro_recommended_value + "[#" + R.string.pyro_codec_auto + "]",
                logic.recommendedLabel(row("video_format"), TEXT));
        assertNull(logic.recommendedLabel(row("checkbox_stretch_video"), TEXT));
    }

    @Test
    public void infoRowsShowThePairedPc() {
        Caps c = Caps.fireTv();
        Setting pc = SettingsCatalog.find(SettingsCatalog.build(c), SettingsCatalog.INFO_PC);
        assertEquals("#" + R.string.pyro_set_pc_none, logic.valueLabel(pc, TEXT, c));
        c.pairedPcName = "Gaming PC";
        c.pairedPcAddress = "192.0.2.10";
        assertEquals("#" + R.string.pyro_set_pc_value + "[Gaming PC, 192.0.2.10]", logic.valueLabel(pc, TEXT, c));
    }
}

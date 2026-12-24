package ca.pyrovision.tv.settings;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;

import org.junit.Test;
import org.w3c.dom.Element;
import org.w3c.dom.NodeList;

import java.io.File;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;

import javax.xml.parsers.DocumentBuilderFactory;

import ca.pyrovision.tv.stream.Bitrates;

public class SettingsCatalogTest {
    private static final String ANDROID = "http://schemas.android.com/apk/res/android";

    private static File res(String path) {
        return new File("src/main/res/" + path);
    }

    private static org.w3c.dom.Document parse(File f) throws Exception {
        DocumentBuilderFactory dbf = DocumentBuilderFactory.newInstance();
        dbf.setNamespaceAware(true);
        return dbf.newDocumentBuilder().parse(f);
    }

    private static Map<String, String> xmlPreferences() throws Exception {
        Map<String, String> out = new LinkedHashMap<>();
        NodeList all = parse(res("xml/preferences.xml")).getElementsByTagName("*");
        for (int i = 0; i < all.getLength(); i++) {
            Element e = (Element) all.item(i);
            String key = e.getAttributeNS(ANDROID, "key");
            if (key.isEmpty() || e.getTagName().equals("PreferenceCategory")) continue;
            String def = e.getAttributeNS(ANDROID, "defaultValue");
            out.put(key, def.isEmpty() ? null : def);
        }
        return out;
    }

    private static List<String> stringArray(String name) throws Exception {
        NodeList arrays = parse(res("values/arrays.xml")).getElementsByTagName("string-array");
        for (int i = 0; i < arrays.getLength(); i++) {
            Element a = (Element) arrays.item(i);
            if (!a.getAttribute("name").equals(name)) continue;
            List<String> items = new ArrayList<>();
            NodeList kids = a.getElementsByTagName("item");
            for (int j = 0; j < kids.getLength(); j++) items.add(kids.item(j).getTextContent().trim());
            return items;
        }
        throw new AssertionError("no array " + name);
    }

    private static Set<String> storedKeys(List<Section> sections) {
        Set<String> keys = new TreeSet<>();
        for (Setting s : SettingsCatalog.all(sections)) if (s.isStored()) keys.add(s.key);
        return keys;
    }

    private static Caps everythingWithLanguages() throws Exception {
        Caps c = Caps.everything();
        c.languageValues = stringArray("language_values").toArray(new String[0]);
        c.languageNames = stringArray("language_names").toArray(new String[0]);
        return c;
    }

    @Test
    public void everyOldKeyIsStillOffered() throws Exception {
        Set<String> offered = storedKeys(SettingsCatalog.build(Caps.everything()));
        Set<String> missing = new TreeSet<>(xmlPreferences().keySet());
        missing.removeAll(offered);
        missing.remove("seekbar_bitrate_kbps");
        assertTrue("keys from preferences.xml missing from Settings: " + missing, missing.isEmpty());
    }

    @Test
    public void oscLayoutResetIsStillOfferedOnTouchDevices() {
        assertNotNull(SettingsCatalog.find(SettingsCatalog.build(Caps.everything()), SettingsCatalog.ACT_OSC_RESET));
    }

    @Test
    public void newStoredKeysAreTheSharedBitrateModeAndPyrovisionsOwn() throws Exception {
        Set<String> extra = storedKeys(SettingsCatalog.build(Caps.everything()));
        extra.removeAll(xmlPreferences().keySet());
        assertEquals(new TreeSet<>(Arrays.asList(SettingsCatalog.BITRATE_MODE_KEY,
                ca.pyrovision.tv.stream.HighFrameRate.PREF_KEY, ca.pyrovision.tv.stream.TraceSession.PREF_KEY,
                ca.pyrovision.tv.stream.ExternalDisplay.PREF_KEY,
                ca.pyrovision.tv.stream.DisplayModes.MATCH_STREAM_KEY,
                ca.pyrovision.tv.stream.StreamRecovery.PREF_KEY)), extra);
    }

    @Test
    public void reconnectWhenTheNetworkDropsIsOnByDefaultEverywhere() {
        for (Caps caps : new Caps[]{Caps.fireTv(), Caps.everything()}) {
            Setting row = SettingsCatalog.find(SettingsCatalog.build(caps), ca.pyrovision.tv.stream.StreamRecovery.PREF_KEY);
            assertNotNull(row);
            assertEquals(Setting.Kind.TOGGLE, row.kind);
            assertEquals(Boolean.TRUE, row.def);
            assertEquals(ca.pyrovision.tv.R.string.pyro_set_reconnect, row.title);
            assertEquals(ca.pyrovision.tv.R.string.pyro_grp_connection, row.group);
        }
        Caps paired = Caps.fireTv();
        paired.pairedPcName = "PC";
        List<Setting> pc = SettingsCatalog.pc(paired);
        int test = -1;
        for (int i = 0; i < pc.size(); i++) {
            if (SettingsCatalog.ACT_NET_TEST.equals(pc.get(i).key)) test = i;
        }
        assertTrue(test >= 0);
        assertEquals(ca.pyrovision.tv.stream.StreamRecovery.PREF_KEY, pc.get(test + 1).key);
    }

    @Test
    public void lastStreamReportFollowsReconnectWithOrWithoutAPc() {
        for (Caps caps : new Caps[]{Caps.fireTv(), Caps.everything()}) {
            for (String pcName : new String[]{null, "PC"}) {
                caps.pairedPcName = pcName;
                List<Setting> pc = SettingsCatalog.pc(caps);
                int reconnect = -1, report = -1;
                for (int i = 0; i < pc.size(); i++) {
                    if (ca.pyrovision.tv.stream.StreamRecovery.PREF_KEY.equals(pc.get(i).key)) reconnect = i;
                    if (SettingsCatalog.ACT_LAST_REPORT.equals(pc.get(i).key)) report = i;
                }
                assertTrue(reconnect >= 0);
                assertEquals(reconnect + 1, report);
                Setting row = pc.get(report);
                assertEquals(Setting.Kind.ACTION, row.kind);
                assertEquals(ca.pyrovision.tv.R.string.pyro_set_report, row.title);
                assertEquals("same group as Reconnect", 0, row.group);
                assertFalse(row.resettable);
                if (report + 1 < pc.size()) assertTrue(pc.get(report + 1).group != 0);
                assertEquals(1, pc.stream().filter(r -> SettingsCatalog.ACT_LAST_REPORT.equals(r.key)).count());
            }
        }
    }

    @Test
    public void lastStreamReportIsDimmedWithoutAReport() {
        Caps caps = Caps.fireTv();
        Setting none = SettingsCatalog.find(SettingsCatalog.build(caps), SettingsCatalog.ACT_LAST_REPORT);
        assertNotNull("listed even without a report", none);
        assertEquals(ca.pyrovision.tv.R.string.pyro_set_report_none, none.disabledReason);

        caps.reportSummary = "Stream on Thu 20:40 · Network";
        Setting some = SettingsCatalog.find(SettingsCatalog.build(caps), SettingsCatalog.ACT_LAST_REPORT);
        assertEquals(0, some.disabledReason);
    }

    @Test
    public void noPcDisplaySetting() {
        for (Caps caps : new Caps[]{Caps.fireTv(), Caps.everything()}) {
            assertNull(SettingsCatalog.find(SettingsCatalog.build(caps), "pyro_pc_screen"));
        }
    }

    @Test
    public void fireTvHidesOnlyRowsThatDoNothingThere() {
        Set<String> all = storedKeys(SettingsCatalog.build(Caps.everything()));
        Set<String> fire = storedKeys(SettingsCatalog.build(Caps.fireTv()));
        Set<String> hidden = new TreeSet<>(all);
        hidden.removeAll(fire);
        Set<String> expected = new TreeSet<>(Arrays.asList(
                "checkbox_touchscreen_trackpad", "checkbox_show_onscreen_controls", "checkbox_vibrate_osc",
                "checkbox_only_show_L3R3", "checkbox_show_guide_button", "seekbar_osc_opacity",
                "checkbox_vibrate_fallback", "seekbar_vibrate_fallback_strength",
                "checkbox_gamepad_motion_fallback", "checkbox_usb_driver", "checkbox_usb_bind_all",
                "checkbox_gamepad_motion_sensors",
                "checkbox_enable_pip",
                ca.pyrovision.tv.stream.ExternalDisplay.PREF_KEY));
        assertEquals(expected, hidden);
        assertNull(SettingsCatalog.find(SettingsCatalog.build(Caps.fireTv()), SettingsCatalog.ACT_OSC_RESET));
    }

    @Test
    public void fireTvKeepsTheEssentials() {
        List<Section> s = SettingsCatalog.build(Caps.fireTv());
        for (String k : new String[]{"list_resolution", "list_fps", SettingsCatalog.BITRATE_MODE_KEY,
                "video_format", "checkbox_enable_hdr", "list_audio_config", "seekbar_deadzone",
                "checkbox_enable_perf_overlay", "frame_pacing"}) {
            assertNotNull(k, SettingsCatalog.find(s, k));
        }
    }

    @Test
    public void sectionsAreTheDocumentedTopLevel() {
        List<String> ids = new ArrayList<>();
        for (Section s : SettingsCatalog.build(Caps.fireTv())) ids.add(s.id);
        assertEquals(Arrays.asList("video", "audio", "controls", "info", "pc", "advanced", "about"), ids);
    }

    @Test
    public void effectiveDefaultsAreUnchanged() {
        Map<String, Object> d = PreferenceConfiguration.effectiveDefaults();
        Map<String, Object> golden = new LinkedHashMap<>();
        golden.put("list_resolution", "auto");
        golden.put("list_fps", "auto");
        golden.put("frame_pacing", "latency");
        golden.put("checkbox_stretch_video", false);
        golden.put("list_audio_config", "2");
        golden.put("checkbox_enable_audiofx", false);
        golden.put("seekbar_deadzone", 7);
        golden.put("checkbox_multi_controller", true);
        golden.put("checkbox_usb_driver", true);
        golden.put("checkbox_usb_bind_all", false);
        golden.put("checkbox_mouse_emulation", true);
        golden.put("analog_scrolling", "right");
        golden.put("checkbox_vibrate_fallback", false);
        golden.put("seekbar_vibrate_fallback_strength", 100);
        golden.put("checkbox_flip_face_buttons", false);
        golden.put("checkbox_gamepad_touchpad_as_mouse", false);
        golden.put("checkbox_gamepad_motion_sensors", true);
        golden.put("checkbox_gamepad_motion_fallback", false);
        golden.put("checkbox_touchscreen_trackpad", true);
        golden.put("checkbox_mouse_nav_buttons", false);
        golden.put("checkbox_absolute_mouse_mode", false);
        golden.put("checkbox_show_onscreen_controls", false);
        golden.put("checkbox_vibrate_osc", true);
        golden.put("checkbox_only_show_L3R3", false);
        golden.put("checkbox_show_guide_button", true);
        golden.put("seekbar_osc_opacity", 90);
        golden.put("checkbox_enable_sops", true);
        golden.put("checkbox_host_audio", false);
        golden.put("checkbox_enable_pip", false);
        golden.put("list_languages", "default");
        golden.put("checkbox_unlock_fps", false);
        golden.put("checkbox_reduce_refresh_rate", false);
        golden.put("checkbox_disable_warnings", false);
        golden.put("video_format", "auto");
        golden.put("checkbox_enable_hdr", false);
        golden.put("checkbox_full_range", false);
        golden.put("checkbox_enable_perf_overlay", false);
        golden.put("checkbox_enable_post_stream_toast", false);
        assertEquals(golden, d);
        assertEquals(40000, PreferenceConfiguration.getDefaultBitrate("1920x1080", "60"));
    }

    @Test
    public void xmlDefaultsMatchCodeDefaults() throws Exception {
        Map<String, Object> code = PreferenceConfiguration.effectiveDefaults();
        List<String> mismatches = new ArrayList<>();
        for (Map.Entry<String, String> e : xmlPreferences().entrySet()) {
            if (e.getValue() == null || !code.containsKey(e.getKey())) continue;
            if (!String.valueOf(code.get(e.getKey())).equals(e.getValue())) {
                mismatches.add(e.getKey() + ": xml=" + e.getValue() + " code=" + code.get(e.getKey()));
            }
        }
        assertEquals(new ArrayList<String>(), mismatches);
    }

    @Test
    public void rowDefaultsAreTheCodeDefaults() throws Exception {
        Map<String, Object> code = PreferenceConfiguration.effectiveDefaults();
        for (Setting s : SettingsCatalog.all(SettingsCatalog.build(Caps.everything()))) {
            if (!s.isStored() || s.def == null || !code.containsKey(s.key)) continue;
            assertEquals(s.key, String.valueOf(code.get(s.key)), String.valueOf(s.def));
        }
    }

    @Test
    public void choiceValuesAreTheOldStoredValues() throws Exception {
        List<Section> s = SettingsCatalog.build(everythingWithLanguages());
        String[][] pairs = {
                {"list_resolution", "resolution_values"},
                {"list_fps", "fps_values"},
                {"list_audio_config", "audio_config_values"},
                {"video_format", "video_format_values"},
                {"frame_pacing", "video_frame_pacing_values"},
                {"analog_scrolling", "analog_scrolling_values"},
                {"list_languages", "language_values"},
        };
        for (String[] p : pairs) {
            Set<String> values = new HashSet<>();
            for (Setting.Choice c : SettingsCatalog.find(s, p[0]).choices) values.add(c.value);
            if ("video_format".equals(p[0])) values.remove("pyrowave");
            assertEquals(p[0], new HashSet<>(stringArray(p[1])), values);
        }
    }

    private static List<String> values(Setting s) {
        List<String> out = new ArrayList<>();
        for (Setting.Choice c : s.choices) out.add(c.value);
        return out;
    }

    @Test
    public void everyVideoFormatIsListedInOneOrderWithAutomaticFirst() {
        List<String> order = Arrays.asList("auto", "pyrowave", "forceh265", "forceav1");
        Caps pw = Caps.everything();
        pw.pyrowave = true;
        for (Caps c : new Caps[]{Caps.fireTv(), Caps.everything(), pw}) {
            Setting codec = SettingsCatalog.find(SettingsCatalog.build(c), "video_format");
            assertEquals(order, values(codec));
            assertNull(codec.choice("forceh264"));
            assertTrue(codec.choice("auto").selectable());
            assertTrue(codec.choice("forceh265").selectable());
        }
    }

    @Test
    public void av1IsGreyedOutWithoutAnAv1Decoder() {
        Setting fire = SettingsCatalog.find(SettingsCatalog.build(Caps.fireTv()), "video_format");
        Setting.Choice av1 = fire.choice("forceav1");
        assertFalse(av1.selectable());
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_av1, av1.label);
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_no_av1_tv, av1.disabledReason);
        Caps phone = Caps.everything();
        phone.av1Decoder = false;
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_no_av1_device,
                SettingsCatalog.find(SettingsCatalog.build(phone), "video_format").choice("forceav1").disabledReason);
        Setting all = SettingsCatalog.find(SettingsCatalog.build(Caps.everything()), "video_format");
        assertTrue(all.choice("forceav1").selectable());
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_av1, all.choice("forceav1").label);
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_av1_note, all.choice("forceav1").note);
    }

    @Test
    public void pyroWaveIsGreyedOutWithTheReason() {
        Caps fire = Caps.fireTv();
        Setting.Choice pw = SettingsCatalog.find(SettingsCatalog.build(fire), "video_format").choice("pyrowave");
        assertFalse(pw.selectable());
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_pyrowave, pw.label);
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_no_pyrowave_tv, pw.disabledReason);
        Caps phone = Caps.everything();
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_no_pyrowave_device, SettingsCatalog.pyroWaveReason(phone));
        phone.pyrowaveRecheck = true;
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_pyrowave_turned_off, SettingsCatalog.pyroWaveReason(phone));
        phone.pyrowaveSlow = true;
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_pyrowave_too_slow, SettingsCatalog.pyroWaveReason(phone));
        phone.pyrowaveRecheck = false;
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_no_pyrowave_device, SettingsCatalog.pyroWaveReason(phone));
        assertNull(SettingsCatalog.find(SettingsCatalog.build(phone), SettingsCatalog.ACT_PYROWAVE_RECHECK));
        phone.pyrowaveRecheck = true;
        assertNotNull(SettingsCatalog.find(SettingsCatalog.build(phone), SettingsCatalog.ACT_PYROWAVE_RECHECK));
        phone.pyrowaveSlow = false;
        assertNotNull(SettingsCatalog.find(SettingsCatalog.build(phone), SettingsCatalog.ACT_PYROWAVE_RECHECK));
        phone.pyrowaveRecheck = false;
        phone.pyrowaveUnchecked = true;
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_pyrowave_unchecked, SettingsCatalog.pyroWaveReason(phone));
        phone.pyrowaveChecking = true;
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_pyrowave_checking, SettingsCatalog.pyroWaveReason(phone));
    }

    @Test
    public void pyroWaveIsSelectableOnlyWhereTheCheckPassed() {
        Setting fire = SettingsCatalog.find(SettingsCatalog.build(Caps.fireTv()), "video_format");
        assertFalse(fire.choice("pyrowave").selectable());
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_auto_note_no_pyrowave, fire.choice("auto").note);
        Caps phone = Caps.everything();
        phone.pyrowave = true;
        Setting codec = SettingsCatalog.find(SettingsCatalog.build(phone), "video_format");
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_pyrowave, codec.choice("pyrowave").label);
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_auto_note, codec.choice("auto").note);
        assertEquals("auto", String.valueOf(codec.def));
        assertEquals("auto", String.valueOf(codec.recommended));
        assertTrue(codec.choice("pyrowave").selectable());
    }

    @Test
    public void aStoredPyroWaveChoiceStaysReadableAsUnavailable() {
        Caps c = Caps.fireTv();
        c.storedVideoFormat = "pyrowave";
        Setting.Choice pw = SettingsCatalog.find(SettingsCatalog.build(c), "video_format").choice("pyrowave");
        assertNotNull(pw);
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_pyrowave_unavailable, pw.disabledSummary);
        c.pyrowaveUnchecked = true;
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_pyrowave_off, SettingsCatalog.find(
                SettingsCatalog.build(c), "video_format").choice("pyrowave").disabledSummary);
        c.pyrowaveUnchecked = false;
        c.pyrowaveRecheck = true;
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_pyrowave_off, SettingsCatalog.find(
                SettingsCatalog.build(c), "video_format").choice("pyrowave").disabledSummary);
    }

    @Test
    public void aStoredAv1ChoiceStaysReadableAsUnavailable() {
        Caps c = Caps.fireTv();
        c.storedVideoFormat = "forceav1";
        Setting.Choice av1 = SettingsCatalog.find(SettingsCatalog.build(c), "video_format").choice("forceav1");
        assertNotNull(av1);
        assertEquals(ca.pyrovision.tv.R.string.pyro_codec_av1_unavailable, av1.disabledSummary);
    }

    @Test
    public void bitrateChoicesAreTheStreamMenuPresets() {
        Setting b = SettingsCatalog.find(SettingsCatalog.build(Caps.fireTv()), SettingsCatalog.BITRATE_MODE_KEY);
        assertEquals(Setting.Store.LINK, b.store);
        assertEquals(Bitrates.normal(0).length, b.choices.size());
        for (int i = 0; i < b.choices.size(); i++) {
            assertEquals(String.valueOf(Bitrates.normal(0)[i]), b.choices.get(i).value);
            assertTrue(b.choices.get(i).value, b.choices.get(i).note != 0);
        }
        assertEquals("0", b.recommended);
    }

    @Test
    public void pyroWaveHasItsOwnBitratesAndASavedOneIsListed() {
        Caps c = Caps.everything();
        c.pyrowave = true;
        c.storedVideoFormat = "pyrowave";
        c.storedBitrateKbps = 20000;
        Setting b = SettingsCatalog.find(SettingsCatalog.build(c), SettingsCatalog.BITRATE_MODE_KEY);
        assertEquals(ca.pyrovision.tv.R.string.pyro_bitrate_note_low, b.choice("20000").note);
        assertEquals(ca.pyrovision.tv.R.string.pyro_bitrate_note_pw_1080, b.choice("100000").note);
        assertNull(b.choice("60000"));
        assertNotNull(b.choice("500000"));
        for (Setting.Choice each : b.choices) assertTrue(each.value, each.note != 0);

        c.storedVideoFormat = "forceh265";
        c.storedBitrateKbps = 300000;
        b = SettingsCatalog.find(SettingsCatalog.build(c), SettingsCatalog.BITRATE_MODE_KEY);
        assertEquals(ca.pyrovision.tv.R.string.pyro_bitrate_note_high, b.choice("300000").note);
        assertNotNull(b.choice("150000"));
        assertNull(b.choice("200000"));
    }

    @Test
    public void resolutionListFollowsTheDecoder() {
        Caps c = Caps.fireTv();
        c.maxResolutionWidth = 1920;
        Setting r = SettingsCatalog.resolution(c);
        assertNotNull(r.choice("1920x1080"));
        assertNull(r.choice("2560x1440"));
        assertNull(r.choice("3840x2160"));
        c.maxResolutionWidth = 0;
        assertNotNull(SettingsCatalog.resolution(c).choice("3840x2160"));
        c.nativeResolutions.add("3440x1440");
        Setting.Choice nat = SettingsCatalog.resolution(c).choice("3440x1440");
        assertNotNull(nat);
        assertTrue(nat.warnTitle != 0);
    }

    @Test
    public void largerSizesSayWhatPyroWaveDoesThere() {
        for (String fmt : new String[]{null, "auto", "pyrowave", "forceh265"}) {
            Caps fire = Caps.fireTv();
            fire.storedVideoFormat = fmt;
            Setting r = SettingsCatalog.resolution(fire);
            assertEquals(0, r.choice("2560x1440").note);
            assertEquals(0, r.choice("3840x2160").note);
        }
        Caps phone = Caps.everything();
        phone.pyrowave = true;
        phone.pyrowaveDecode = ca.pyrovision.tv.pyrowave.PyroModesTest.decode(8_000, 16_000);
        phone.storedVideoFormat = "forceh265";
        assertEquals(0, SettingsCatalog.resolution(phone).choice("3840x2160").note);
        phone.storedVideoFormat = "auto";
        Setting r = SettingsCatalog.resolution(phone);
        assertEquals(ca.pyrovision.tv.R.string.pyro_res_pw_60, r.choice("2560x1440").note);
        assertEquals(ca.pyrovision.tv.R.string.pyro_res_pw_30, r.choice("3840x2160").note);
        assertEquals(0, r.choice("1920x1080").note);
        phone.displayLong = 3168;
        phone.displayShort = 1440;
        r = SettingsCatalog.resolution(phone);
        assertEquals(ca.pyrovision.tv.R.string.pyro_res_pw_60, r.choice("2560x1440").note);
        assertEquals(ca.pyrovision.tv.R.string.pyro_res_pw_smaller, r.choice("3840x2160").note);
        phone.storedVideoFormat = "pyrowave";
        assertEquals(ca.pyrovision.tv.R.string.pyro_res_pw_30, SettingsCatalog.resolution(phone).choice("3840x2160").note);
        phone.storedVideoFormat = "pyrowave";
        phone.pyrowaveDecode = ca.pyrovision.tv.pyrowave.PyroModes.DecodeTimes.NONE;
        r = SettingsCatalog.resolution(phone);
        assertEquals(ca.pyrovision.tv.R.string.pyro_res_pw_smaller, r.choice("2560x1440").note);
        assertEquals(ca.pyrovision.tv.R.string.pyro_res_pw_smaller, r.choice("3840x2160").note);
    }

    @Test
    public void frameRatesFollowTheDisplayUnlessUnlocked() {
        Caps c = Caps.fireTv();
        Setting f = SettingsCatalog.frameRate(c);
        assertNotNull(f.choice("60"));
        assertNull(f.choice("90"));
        assertNull(f.choice("120"));
        c.unlockFps = true;
        assertNotNull(SettingsCatalog.frameRate(c).choice("120"));
        Caps odd = Caps.fireTv();
        odd.maxFps = 75f;
        Setting.Choice nat = SettingsCatalog.frameRate(odd).choice("75");
        assertNotNull(nat);
        assertTrue(nat.warnTitle != 0);
    }

    @Test
    public void hdrIsHiddenWithoutHdr10AndDisabledOnBrokenShield() {
        Caps c = Caps.fireTv();
        c.hdr10 = false;
        assertNull(SettingsCatalog.find(SettingsCatalog.build(c), "checkbox_enable_hdr"));
        c.hdr10 = true;
        c.shieldBrokenHdr = true;
        assertTrue(SettingsCatalog.find(SettingsCatalog.build(c), "checkbox_enable_hdr").disabledReason != 0);
    }

    @Test
    public void riskySettingsWarn() {
        List<Section> s = SettingsCatalog.build(Caps.everything());
        for (String k : new String[]{"checkbox_unlock_fps", "checkbox_full_range",
                SettingsCatalog.ACT_RESET_ALL, SettingsCatalog.ACT_OSC_RESET}) {
            assertTrue(k, SettingsCatalog.find(s, k).warnTitle != 0);
        }
        assertFalse(SettingsCatalog.find(s, "checkbox_stretch_video").warnTitle != 0);
    }

    @Test
    public void pyroWaveCheckAgainOnlyWhenFailedStreamsTurnedItOff() {
        Caps c = Caps.everything();
        assertNull(SettingsCatalog.find(SettingsCatalog.build(c), SettingsCatalog.ACT_PYROWAVE_RECHECK));
        c.pyrowaveRecheck = true;
        Setting row = SettingsCatalog.find(SettingsCatalog.build(c), SettingsCatalog.ACT_PYROWAVE_RECHECK);
        assertNotNull(row);
        assertEquals(Setting.Kind.ACTION, row.kind);
        List<Setting> video = SettingsCatalog.video(c);
        int codec = -1;
        for (int i = 0; i < video.size(); i++) {
            if ("video_format".equals(video.get(i).key)) codec = i;
        }
        assertEquals(SettingsCatalog.ACT_PYROWAVE_RECHECK, video.get(codec + 1).key);
    }

    @Test
    public void playOnTvIsAPhoneRowOnByDefaultAndAbsentOnTheFireTv() {
        String key = ca.pyrovision.tv.stream.ExternalDisplay.PREF_KEY;
        assertNull(SettingsCatalog.find(SettingsCatalog.build(Caps.fireTv()), key));
        Setting phone = SettingsCatalog.find(SettingsCatalog.build(Caps.everything()), key);
        assertNotNull(phone);
        assertEquals(Boolean.TRUE, phone.def);
    }
}

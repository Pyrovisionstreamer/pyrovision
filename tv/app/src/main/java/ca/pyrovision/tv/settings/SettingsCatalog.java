package ca.pyrovision.tv.settings;

import static ca.pyrovision.tv.core.preferences.PreferenceConfiguration.*;

import ca.pyrovision.tv.R;

import java.util.ArrayList;
import java.util.List;

import ca.pyrovision.tv.link.LinkStore;
import ca.pyrovision.tv.pyrowave.PyroModes;
import ca.pyrovision.tv.stream.Bitrates;
import ca.pyrovision.tv.stream.SessionSettings;

public final class SettingsCatalog {
    private SettingsCatalog() {}

    public static final String SEC_VIDEO = "video";
    public static final String SEC_AUDIO = "audio";
    public static final String SEC_CONTROLS = "controls";
    public static final String SEC_INFO = "info";
    public static final String SEC_PC = "pc";
    public static final String SEC_ADVANCED = "advanced";
    public static final String SEC_ABOUT = "about";

    public static final String BITRATE_MODE_KEY = "bitrate_mode";

    public static final String ACT_OSC_RESET = "action_osc_reset";
    public static final String ACT_PAIR = "action_pair";
    public static final String ACT_FORGET = "action_forget";
    public static final String ACT_RESET_ALL = "action_reset_all";
    public static final String ACT_CREDITS = "action_credits";
    public static final String ACT_HELP = "action_help";
    public static final String ACT_DIAGNOSTICS = "action_diagnostics";
    public static final String ACT_NET_TEST = "action_net_test";
    public static final String ACT_PYROWAVE_RECHECK = "action_pyrowave_recheck";
    public static final String ACT_LAST_REPORT = "action_last_report";
    public static final String INFO_PC = "info_pc";
    public static final String INFO_VERSION = "info_version";
    public static final String INFO_LICENCE = "info_licence";
    public static final String INFO_SOURCE = "info_source";

    public static List<Section> build(Caps caps) {
        List<Section> out = new ArrayList<>();
        out.add(new Section(SEC_VIDEO, R.string.pyro_sec_video, R.string.pyro_sec_video_sub,
                R.drawable.pyro_ic_video, video(caps)));
        out.add(new Section(SEC_AUDIO, R.string.pyro_sec_audio, R.string.pyro_sec_audio_sub,
                R.drawable.pyro_ic_audio, audio(caps)));
        out.add(new Section(SEC_CONTROLS, R.string.pyro_sec_controls, R.string.pyro_sec_controls_sub,
                R.drawable.pyro_ic_gamepad, controls(caps)));
        out.add(new Section(SEC_INFO, R.string.pyro_sec_info, R.string.pyro_sec_info_sub,
                R.drawable.pyro_ic_stats, info()));
        out.add(new Section(SEC_PC, R.string.pyro_sec_pc, R.string.pyro_sec_pc_sub,
                R.drawable.pyro_ic_pcs, pc(caps)));
        out.add(new Section(SEC_ADVANCED, R.string.pyro_sec_advanced, R.string.pyro_sec_advanced_sub,
                R.drawable.pyro_ic_settings, advanced(caps)));
        out.add(new Section(SEC_ABOUT, R.string.pyro_sec_about, R.string.pyro_sec_about_sub,
                R.drawable.pyro_ic_about, about()));
        return out;
    }

    static List<Setting> video(Caps caps) {
        List<Setting> rows = new ArrayList<>();
        rows.add(resolution(caps));
        rows.add(frameRate(caps));

        Setting.Builder bitrate = Setting.choice(BITRATE_MODE_KEY, R.string.pyro_set_bitrate,
                R.string.pyro_set_bitrate_help, String.valueOf(LinkStore.BITRATE_AUTO))
                .store(Setting.Store.LINK).intChoice();
        boolean pyroWave = caps.pyrowave && "pyrowave".equals(caps.storedVideoFormat);
        int[] rates = pyroWave
                ? Bitrates.pyroWave(PyroModes.FLOOR_1080P_KBPS, PyroModes.ENGINE_MAX_KBPS, caps.storedBitrateKbps)
                : Bitrates.normal(caps.storedBitrateKbps);
        for (int kbps : rates) {
            if (Bitrates.isAuto(kbps)) {
                bitrate.add(Setting.Choice.of("0", R.string.pyro_bitrate_auto, R.string.pyro_bitrate_note_auto));
            } else {
                bitrate.add(new Setting.Choice(String.valueOf(kbps), 0, null, bitrateNote(kbps, pyroWave), 0, 0));
            }
        }
        rows.add(bitrate.build());

        rows.add(videoFormat(caps));
        if (caps.pyrowaveRecheck) {
            rows.add(Setting.action(ACT_PYROWAVE_RECHECK, R.string.pyro_set_pyrowave_recheck,
                    R.string.pyro_set_pyrowave_recheck_help).build());
        }

        if (caps.hdr10) {
            Setting.Builder hdr = Setting.toggle(ENABLE_HDR_PREF_STRING, R.string.pyro_set_hdr,
                    R.string.pyro_set_hdr_help, false);
            if (caps.shieldBrokenHdr) hdr.disabled(R.string.pyro_hdr_shield);
            rows.add(hdr.build());
        }
        rows.add(Setting.toggle(STRETCH_PREF_STRING, R.string.pyro_set_stretch,
                R.string.pyro_set_stretch_help, false).build());
        if (!caps.television) {
            rows.add(Setting.toggle(ca.pyrovision.tv.stream.ExternalDisplay.PREF_KEY, R.string.pyro_set_play_on_tv,
                    R.string.pyro_set_play_on_tv_help, ca.pyrovision.tv.stream.ExternalDisplay.PREF_DEFAULT).build());
        }
        return rows;
    }

    static Setting videoFormat(Caps caps) {
        Setting.Builder codec = Setting.choice(VIDEO_FORMAT_PREF_STRING, R.string.pyro_set_codec,
                        R.string.pyro_set_codec_help, (String) effectiveDefaults().get(VIDEO_FORMAT_PREF_STRING))
                .recommended("auto");
        codec.add(Setting.Choice.of("auto", R.string.pyro_codec_auto,
                caps.pyrowave ? R.string.pyro_codec_auto_note : R.string.pyro_codec_auto_note_no_pyrowave));
        if (caps.pyrowave) {
            codec.add(Setting.Choice.of("pyrowave", R.string.pyro_codec_pyrowave, R.string.pyro_codec_pyrowave_note));
        } else {
            codec.add(Setting.Choice.unavailable("pyrowave", R.string.pyro_codec_pyrowave,
                    pyroWaveReason(caps), pyroWaveSummary(caps)));
        }
        codec.add(Setting.Choice.of("forceh265", R.string.pyro_codec_hevc));
        if (caps.av1Decoder) {
            codec.add(Setting.Choice.of("forceav1", R.string.pyro_codec_av1, R.string.pyro_codec_av1_note));
        } else {
            codec.add(Setting.Choice.unavailable("forceav1", R.string.pyro_codec_av1,
                    caps.television ? R.string.pyro_codec_no_av1_tv : R.string.pyro_codec_no_av1_device,
                    R.string.pyro_codec_av1_unavailable));
        }
        return codec.build();
    }

    static int pyroWaveReason(Caps caps) {
        if (caps.pyrowaveChecking) return R.string.pyro_codec_pyrowave_checking;
        if (caps.pyrowaveUnchecked) return R.string.pyro_codec_pyrowave_unchecked;
        if (caps.pyrowaveRecheck) {
            return caps.pyrowaveSlow ? R.string.pyro_codec_pyrowave_too_slow : R.string.pyro_codec_pyrowave_turned_off;
        }
        return caps.television ? R.string.pyro_codec_no_pyrowave_tv : R.string.pyro_codec_no_pyrowave_device;
    }

    static int pyroWaveSummary(Caps caps) {
        return caps.pyrowaveUnchecked || caps.pyrowaveRecheck ? R.string.pyro_codec_pyrowave_off
                : R.string.pyro_codec_pyrowave_unavailable;
    }

    static int bitrateNote(int kbps, boolean pyroWave) {
        if (pyroWave && kbps < PyroModes.FLOOR_1080P_KBPS) return R.string.pyro_bitrate_note_low;
        if (pyroWave && kbps <= PyroModes.START_1080P_KBPS) return R.string.pyro_bitrate_note_pw_1080;
        if (!pyroWave && kbps > SessionSettings.MAX_ASK_KBPS) return R.string.pyro_bitrate_note_high;
        switch (kbps) {
            case 20000: return R.string.pyro_bitrate_note_20;
            case 30000: return R.string.pyro_bitrate_note_30;
            case 40000: return R.string.pyro_bitrate_note_40;
            case 50000: return R.string.pyro_bitrate_note_50;
            case 60000: return R.string.pyro_bitrate_note_60;
            case 80000: return R.string.pyro_bitrate_note_80;
            case 100000: return R.string.pyro_bitrate_note_100;
            case 150000: return R.string.pyro_bitrate_note_150;
            case 200000: return R.string.pyro_bitrate_note_200;
            case 300000:
            case 400000:
            case 500000: return R.string.pyro_bitrate_note_300;
            default: return 0;
        }
    }

    static Setting resolution(Caps caps) {
        int max = caps.maxResolutionWidth;
        Setting.Builder b = Setting.choice(RESOLUTION_PREF_STRING, R.string.pyro_set_resolution,
                R.string.pyro_set_resolution_help, ca.pyrovision.tv.stream.LinkModes.AUTO);
        b.add(caps.autoResolutionText != null
                ? Setting.Choice.literal(ca.pyrovision.tv.stream.LinkModes.AUTO, caps.autoResolutionText)
                : Setting.Choice.of(ca.pyrovision.tv.stream.LinkModes.AUTO, R.string.pyro_mode_auto));
        b.add(Setting.Choice.of(RES_360P, R.string.resolution_360p));
        b.add(Setting.Choice.of(RES_480P, R.string.resolution_480p));
        b.add(Setting.Choice.of(RES_720P, R.string.resolution_720p));
        if (max == 0 || max >= 1920) b.add(Setting.Choice.of(RES_1080P, R.string.resolution_1080p));
        if (max == 0 || max >= 2560) b.add(withPyroNote(RES_1440P, R.string.resolution_1440p, caps, PyroModes.Tier.P1440));
        if (max == 0 || max >= 3840) b.add(withPyroNote(RES_4K, R.string.resolution_4k, caps, PyroModes.Tier.P2160));
        List<String> seen = new ArrayList<>();
        for (String r : new String[]{RES_360P, RES_480P, RES_720P, RES_1080P, RES_1440P, RES_4K}) seen.add(r);
        for (String nat : caps.nativeResolutions) {
            if (seen.contains(nat)) continue;
            seen.add(nat);
            b.add(new Setting.Choice(nat, R.string.pyro_native_res, nat, 0,
                    R.string.pyro_native_warn_title, R.string.pyro_native_warn_msg));
        }
        return b.build();
    }

    static Setting.Choice withPyroNote(String value, int label, Caps caps, PyroModes.Tier tier) {
        boolean mayUsePyroWave = "auto".equals(caps.storedVideoFormat) || "pyrowave".equals(caps.storedVideoFormat);
        if (!caps.pyrowave || !mayUsePyroWave) return Setting.Choice.of(value, label);
        int fps = PyroModes.bestFps(tier, caps.pyrowaveDecode);
        boolean smallScreen = caps.displayLong > 0 && caps.displayShort > 0
                && (caps.displayLong < tier.width || caps.displayShort < tier.height);
        if ("auto".equals(caps.storedVideoFormat) && smallScreen) fps = 0;
        int note = fps >= 60 ? R.string.pyro_res_pw_60 : fps >= 30 ? R.string.pyro_res_pw_30 : R.string.pyro_res_pw_smaller;
        return Setting.Choice.of(value, label, note);
    }

    static Setting frameRate(Caps caps) {
        Setting.Builder b = Setting.choice(FPS_PREF_STRING, R.string.pyro_set_fps,
                R.string.pyro_set_fps_help, ca.pyrovision.tv.stream.LinkModes.AUTO);
        b.add(caps.autoFpsText != null
                ? Setting.Choice.literal(ca.pyrovision.tv.stream.LinkModes.AUTO, caps.autoFpsText)
                : Setting.Choice.of(ca.pyrovision.tv.stream.LinkModes.AUTO, R.string.pyro_mode_auto));
        for (int fps : ca.pyrovision.tv.stream.LinkModes.frameRates(caps.maxFps, caps.unlockFps)) {
            int label = fps == 30 ? R.string.fps_30 : fps == 60 ? R.string.fps_60 : fps == 90 ? R.string.fps_90
                    : fps == 120 ? R.string.fps_120 : 0;
            b.add(label != 0 ? Setting.Choice.of(String.valueOf(fps), label)
                    : new Setting.Choice(String.valueOf(fps), R.string.pyro_native_res, fps + " fps", 0,
                    R.string.pyro_native_warn_title, R.string.pyro_native_warn_msg));
        }
        return b.build();
    }

    static List<Setting> audio(Caps caps) {
        List<Setting> rows = new ArrayList<>();
        rows.add(Setting.choice(AUDIO_CONFIG_PREF_STRING, R.string.pyro_set_audio, R.string.pyro_set_audio_help, "2")
                .add(Setting.Choice.of("2", R.string.pyro_audio_stereo))
                .add(Setting.Choice.of("51", R.string.pyro_audio_51))
                .add(Setting.Choice.of("71", R.string.pyro_audio_71))
                .build());
        rows.add(Setting.toggle(HOST_AUDIO_PREF_STRING, R.string.pyro_set_host_audio,
                R.string.pyro_set_host_audio_help, false).build());
        rows.add(Setting.toggle(ENABLE_AUDIO_FX_PREF_STRING, R.string.pyro_set_audiofx,
                R.string.pyro_set_audiofx_help, false).build());
        if (caps.ac3Output) {
            rows.add(Setting.choice(ca.pyrovision.tv.stream.SurroundRoute.PREF_KEY, R.string.pyro_set_surround,
                            R.string.pyro_set_surround_help, ca.pyrovision.tv.stream.SurroundRoute.PREF_DEFAULT)
                    .add(Setting.Choice.of(ca.pyrovision.tv.stream.SurroundRoute.PREF_PCM, R.string.pyro_surround_pcm))
                    .add(Setting.Choice.of(ca.pyrovision.tv.stream.SurroundRoute.PREF_AUTO, R.string.pyro_surround_auto))
                    .add(Setting.Choice.of(ca.pyrovision.tv.stream.SurroundRoute.PREF_AC3, R.string.pyro_surround_ac3))
                    .build());
        }
        return rows;
    }

    static List<Setting> controls(Caps caps) {
        List<Setting> rows = new ArrayList<>();
        rows.add(Setting.toggle(MULTI_CONTROLLER_PREF_STRING, R.string.pyro_set_multi,
                R.string.pyro_set_multi_help, true).group(R.string.pyro_grp_gamepad).build());
        rows.add(Setting.toggle(FLIP_FACE_BUTTONS_PREF_STRING, R.string.pyro_set_flip,
                R.string.pyro_set_flip_help, false).build());
        rows.add(Setting.slider(DEADZONE_PREF_STRING, R.string.pyro_set_deadzone,
                R.string.pyro_set_deadzone_help, 7, 1, 20, 1).suffix(R.string.suffix_seekbar_deadzone).build());
        if (caps.sdk >= 31) {
            rows.add(Setting.toggle(GAMEPAD_MOTION_SENSORS_PREF_STRING, R.string.pyro_set_motion,
                    R.string.pyro_set_motion_help, true).build());
        }
        rows.add(Setting.toggle(GAMEPAD_TOUCHPAD_AS_MOUSE_PREF_STRING, R.string.pyro_set_touchpad,
                R.string.pyro_set_touchpad_help, false).build());
        if (caps.vibrator) {
            rows.add(Setting.toggle(VIBRATE_FALLBACK_PREF_STRING, R.string.pyro_set_rumble,
                    R.string.pyro_set_rumble_help, false).build());
            if (caps.vibratorAmplitude) {
                rows.add(Setting.slider(VIBRATE_FALLBACK_STRENGTH_PREF_STRING, R.string.pyro_set_rumble_strength,
                                R.string.pyro_set_rumble_strength_help, 100, 1, 200, 5)
                        .suffix(R.string.suffix_seekbar_vibrate_fallback_strength)
                        .dependsOn(VIBRATE_FALLBACK_PREF_STRING).build());
            }
        }
        if (caps.motionSensors) {
            rows.add(Setting.toggle(GAMEPAD_MOTION_FALLBACK_PREF_STRING, R.string.pyro_set_motion_fallback,
                    R.string.pyro_set_motion_fallback_help, false).build());
        }
        if (caps.usbHost) {
            rows.add(Setting.toggle(USB_DRIVER_PREF_SRING, R.string.pyro_set_usb,
                    R.string.pyro_set_usb_help, true).group(R.string.pyro_grp_usb).build());
            rows.add(Setting.toggle(BIND_ALL_USB_STRING, R.string.pyro_set_usb_all,
                    R.string.pyro_set_usb_all_help, false).dependsOn(USB_DRIVER_PREF_SRING).build());
        }

        rows.add(Setting.toggle(MOUSE_EMULATION_STRING, R.string.pyro_set_mouse_emu,
                R.string.pyro_set_mouse_emu_help, true).group(R.string.pyro_grp_mouse).build());
        rows.add(Setting.choice(ANALOG_SCROLLING_PREF_STRING, R.string.pyro_set_scroll,
                        R.string.pyro_set_scroll_help, "right")
                .add(Setting.Choice.of("right", R.string.pyro_scroll_right))
                .add(Setting.Choice.of("left", R.string.pyro_scroll_left))
                .add(Setting.Choice.of("none", R.string.pyro_scroll_none))
                .dependsOn(MOUSE_EMULATION_STRING).build());
        rows.add(Setting.toggle(MOUSE_NAV_BUTTONS_STRING, R.string.pyro_set_mouse_nav,
                R.string.pyro_set_mouse_nav_help, false).build());
        if (!caps.shield) {
            rows.add(Setting.toggle(ABSOLUTE_MOUSE_MODE_PREF_STRING, R.string.pyro_set_abs_mouse,
                    R.string.pyro_set_abs_mouse_help, false).build());
        }

        if (caps.touchscreen) {
            rows.add(Setting.toggle(TOUCHSCREEN_TRACKPAD_PREF_STRING, R.string.pyro_set_trackpad,
                    R.string.pyro_set_trackpad_help, true).group(R.string.pyro_grp_touch).build());
            rows.add(Setting.toggle(ONSCREEN_CONTROLLER_PREF_STRING, R.string.pyro_set_osc,
                    R.string.pyro_set_osc_help, false).build());
            if (caps.vibrator) {
                rows.add(Setting.toggle(VIBRATE_OSC_PREF_STRING, R.string.pyro_set_osc_vibrate,
                        R.string.pyro_set_osc_vibrate_help, true).dependsOn(ONSCREEN_CONTROLLER_PREF_STRING).build());
            }
            rows.add(Setting.toggle(ONLY_L3_R3_PREF_STRING, R.string.pyro_set_osc_l3r3,
                    R.string.pyro_set_osc_l3r3_help, false).dependsOn(ONSCREEN_CONTROLLER_PREF_STRING).build());
            rows.add(Setting.toggle(SHOW_GUIDE_BUTTON_PREF_STRING, R.string.pyro_set_osc_guide,
                    R.string.pyro_set_osc_guide_help, true).dependsOn(ONSCREEN_CONTROLLER_PREF_STRING).build());
            rows.add(Setting.slider(OSC_OPACITY_PREF_STRING, R.string.pyro_set_osc_opacity,
                            R.string.pyro_set_osc_opacity_help, 90, 0, 100, 5)
                    .suffix(R.string.suffix_osc_opacity).dependsOn(ONSCREEN_CONTROLLER_PREF_STRING).build());
            rows.add(Setting.action(ACT_OSC_RESET, R.string.pyro_set_osc_reset, R.string.pyro_set_osc_reset_help)
                    .warn(R.string.pyro_osc_reset_title, R.string.pyro_osc_reset_msg).build());
        }
        return rows;
    }

    static List<Setting> info() {
        List<Setting> rows = new ArrayList<>();
        rows.add(Setting.toggle(ENABLE_PERF_OVERLAY_STRING, R.string.pyro_set_stats,
                R.string.pyro_set_stats_help, false).build());
        rows.add(Setting.toggle(DISABLE_TOASTS_PREF_STRING, R.string.pyro_set_warnings,
                R.string.pyro_set_warnings_help, false).inverted().build());
        rows.add(Setting.toggle(LATENCY_TOAST_PREF_STRING, R.string.pyro_set_latency_toast,
                R.string.pyro_set_latency_toast_help, false).build());
        return rows;
    }

    static List<Setting> pc(Caps caps) {
        List<Setting> rows = new ArrayList<>();
        rows.add(Setting.info(INFO_PC, R.string.pyro_set_pc, R.string.pyro_set_pc_help)
                .group(R.string.pyro_grp_this_pc).build());
        rows.add(Setting.action(ACT_PAIR, R.string.pyro_set_pair, R.string.pyro_set_pair_help).build());
        if (caps.pairedPcName != null) {
            rows.add(Setting.action(ACT_FORGET, R.string.pyro_set_forget, R.string.pyro_set_forget_help).build());
        }
        if (caps.pairedPcName != null) {
            rows.add(Setting.action(ACT_NET_TEST, R.string.pyro_set_net_test, R.string.pyro_set_net_test_help).build());
        }
        rows.add(Setting.toggle(ca.pyrovision.tv.stream.StreamRecovery.PREF_KEY, R.string.pyro_set_reconnect,
                        R.string.pyro_set_reconnect_help, ca.pyrovision.tv.stream.StreamRecovery.PREF_DEFAULT)
                .group(R.string.pyro_grp_connection).build());
        Setting.Builder report = Setting.action(ACT_LAST_REPORT, R.string.pyro_set_report, R.string.pyro_set_report_help);
        if (caps.reportSummary == null) report.disabled(R.string.pyro_set_report_none);
        rows.add(report.build());
        if (caps.pip && !caps.fireOs) {
            rows.add(Setting.toggle(ENABLE_PIP_PREF_STRING, R.string.pyro_set_pip,
                    R.string.pyro_set_pip_help, false).group(R.string.pyro_grp_app).build());
        }
        return rows;
    }

    static List<Setting> advanced(Caps caps) {
        List<Setting> rows = new ArrayList<>();
        rows.add(Setting.choice(FRAME_PACING_PREF_STRING, R.string.pyro_set_pacing,
                        R.string.pyro_set_pacing_help, "latency")
                .add(Setting.Choice.of("latency", R.string.pyro_pacing_latency))
                .add(Setting.Choice.of("balanced", R.string.pyro_pacing_balanced))
                .add(Setting.Choice.of("cap-fps", R.string.pyro_pacing_cap))
                .add(Setting.Choice.of("smoothness", R.string.pyro_pacing_smooth))
                .group(R.string.pyro_grp_picture).build());
        rows.add(Setting.toggle(UNLOCK_FPS_STRING, R.string.pyro_set_unlock_fps,
                        R.string.pyro_set_unlock_fps_help, false)
                .warn(R.string.pyro_unlock_warn_title, R.string.pyro_unlock_warn_msg).build());
        rows.add(Setting.toggle(REDUCE_REFRESH_RATE_PREF_STRING, R.string.pyro_set_reduce_refresh,
                R.string.pyro_set_reduce_refresh_help, false).build());
        rows.add(Setting.toggle(ca.pyrovision.tv.stream.HighFrameRate.PREF_KEY, R.string.pyro_set_auto120,
                R.string.pyro_set_auto120_help, false).build());
        rows.add(Setting.toggle(ca.pyrovision.tv.stream.DisplayModes.MATCH_STREAM_KEY, R.string.pyro_set_match_stream,
                R.string.pyro_set_match_stream_help, false).build());
        rows.add(Setting.toggle(ca.pyrovision.tv.stream.TraceSession.PREF_KEY, R.string.pyro_set_frame_trace,
                R.string.pyro_set_frame_trace_help, false).build());
        rows.add(Setting.toggle(FULL_RANGE_PREF_STRING, R.string.pyro_set_full_range,
                        R.string.pyro_set_full_range_help, false)
                .warn(R.string.pyro_full_range_warn_title, R.string.pyro_full_range_warn_msg).build());
        rows.add(Setting.toggle(SOPS_PREF_STRING, R.string.pyro_set_sops,
                R.string.pyro_set_sops_help, true).build());

        Setting.Builder lang = Setting.choice(LANGUAGE_PREF_STRING, R.string.pyro_set_language,
                R.string.pyro_set_language_help, DEFAULT_LANGUAGE).group(R.string.pyro_grp_app).notResettable();
        lang.add(Setting.Choice.of(DEFAULT_LANGUAGE, R.string.pyro_language_default));
        for (int i = 0; i < caps.languageValues.length && i < caps.languageNames.length; i++) {
            if (DEFAULT_LANGUAGE.equals(caps.languageValues[i])) continue;
            lang.add(Setting.Choice.literal(caps.languageValues[i], caps.languageNames[i]));
        }
        rows.add(lang.build());
        rows.add(Setting.action(ACT_RESET_ALL, R.string.pyro_set_reset_all, R.string.pyro_set_reset_all_help)
                .warn(R.string.pyro_reset_title, R.string.pyro_reset_msg).build());
        return rows;
    }

    static List<Setting> about() {
        List<Setting> rows = new ArrayList<>();
        rows.add(Setting.action(ACT_HELP, R.string.pyro_set_help, R.string.pyro_set_help_help).build());
        rows.add(Setting.info(INFO_VERSION, R.string.pyro_set_version, R.string.pyro_set_version_help).build());
        rows.add(Setting.info(INFO_LICENCE, R.string.pyro_set_licence, R.string.pyro_set_licence_help).build());
        rows.add(Setting.info(INFO_SOURCE, R.string.pyro_set_source, R.string.pyro_set_source_help).build());
        rows.add(Setting.action(ACT_CREDITS, R.string.pyro_set_credits, R.string.pyro_set_credits_help).build());
        rows.add(Setting.action(ACT_DIAGNOSTICS, R.string.pyro_set_diag, R.string.pyro_set_diag_help).build());
        return rows;
    }

    public static List<Setting> all(List<Section> sections) {
        List<Setting> out = new ArrayList<>();
        for (Section s : sections) out.addAll(s.rows);
        return out;
    }

    public static Setting find(List<Section> sections, String key) {
        for (Section s : sections) {
            Setting r = s.find(key);
            if (r != null) return r;
        }
        return null;
    }
}

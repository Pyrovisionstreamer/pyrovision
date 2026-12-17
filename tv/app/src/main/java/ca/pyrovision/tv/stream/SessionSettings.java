package ca.pyrovision.tv.stream;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.hardware.display.DisplayManager;
import android.os.SystemClock;
import android.view.Display;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;

import ca.pyrovision.tv.PyroStream;
import ca.pyrovision.tv.link.LinkStore;
import ca.pyrovision.tv.netcheck.NetTest;
import ca.pyrovision.tv.netcheck.NetTestStore;
import ca.pyrovision.tv.pyrowave.CodecBlocks;
import ca.pyrovision.tv.pyrowave.CodecPlanner;
import ca.pyrovision.tv.pyrowave.DecodeWatch;
import ca.pyrovision.tv.pyrowave.PyroModes;
import ca.pyrovision.tv.pyrowave.PyroProbe;
import ca.pyrovision.tv.settings.AndroidPrefs;

public final class SessionSettings {
    public static final int MAX_ASK_KBPS = 150000;
    static final long RECONNECT_HOLD_OFF_MS = 30000;

    public final boolean onWifi;
    public final boolean autoBitrate;
    public final BitrateTuner tuner;
    public final TunerMemory memory;
    public String networkKey;
    public final String pcUuid, pcAddress;
    public String linkKey;
    public String localName;
    public String streamNetwork;
    public final int startKbps;
    public final int audioChannels;
    public final boolean liveAllowed;
    public final CodecPlanner.Plan codecPlan;
    public final CodecPlanner.Inputs codecInputs;
    public final ca.pyrovision.tv.pyrowave.BurstPacing.Counter burst = new ca.pyrovision.tv.pyrowave.BurstPacing.Counter();
    private ca.pyrovision.tv.pyrowave.BurstPacing.Memory pacing;
    public final CodecBlocks blocks;
    public final DecodeWatch decodeWatch;
    public int announcedLinkMbps;
    public LinkAnnouncement.Route announcedRoute;
    public String linkModeNotice;
    public LinkModes.Store linkModes;
    public LinkModes.Mode streamMode, modeCeiling;
    public boolean modeLowered;
    public boolean autoSize, autoFps;

    private SessionSettings(boolean onWifi, boolean autoBitrate, BitrateTuner tuner, TunerMemory memory,
                            String networkKey, String linkKey, String pcUuid, String pcAddress, String localName,
                            int startKbps, int audioChannels, boolean liveAllowed,
                            CodecPlanner.Plan codecPlan, CodecPlanner.Inputs codecInputs, CodecBlocks blocks,
                            DecodeWatch decodeWatch) {
        this.codecPlan = codecPlan;
        this.codecInputs = codecInputs;
        this.blocks = blocks;
        this.decodeWatch = decodeWatch;
        this.onWifi = onWifi;
        this.autoBitrate = autoBitrate;
        this.tuner = tuner;
        this.memory = memory;
        this.networkKey = networkKey;
        this.linkKey = linkKey;
        this.pcUuid = pcUuid;
        this.pcAddress = pcAddress;
        this.localName = localName;
        this.startKbps = startKbps;
        this.audioChannels = audioChannels;
        this.liveAllowed = liveAllowed;
    }

    static BitrateTuner.Profile profile(PreferenceConfiguration prefs, CodecPlanner.Plan plan) {
        if (plan != null && plan.pyrowave()) return BitrateTuner.Profile.pyrowave(plan.tier, plan.floorKbps);
        if (plan != null && plan.codec == CodecPlanner.Codec.AV1) return BitrateTuner.Profile.AV1;
        if (plan != null && plan.codec == CodecPlanner.Codec.H264) return BitrateTuner.Profile.H264;
        if (plan != null && plan.codec == CodecPlanner.Codec.HEVC) return BitrateTuner.Profile.HEVC;
        return profile(prefs);
    }

    static BitrateTuner.Profile profile(PreferenceConfiguration prefs) {
        if (prefs.videoFormat == PreferenceConfiguration.FormatOption.FORCE_H264) return BitrateTuner.Profile.H264;
        if (prefs.videoFormat == PreferenceConfiguration.FormatOption.FORCE_AV1) return BitrateTuner.Profile.AV1;
        return BitrateTuner.Profile.HEVC;
    }

    static int maxAskKbps(boolean pyrowave, int planMaxKbps) {
        return withinEngineCeiling(pyrowave ? planMaxKbps : MAX_ASK_KBPS);
    }

    static int withinEngineCeiling(int kbps) {
        return Math.min(kbps, PyroModes.ENGINE_MAX_KBPS);
    }

    static NetTest.Result netTest(Context context, String netKey, NetworkState net, String pcUuid) {
        NetTestStore store = new NetTestStore(new AndroidPrefs(
                context.getSharedPreferences(NetTestStore.FILE, Context.MODE_PRIVATE)));
        return store.usable(netKey, net.network, net.iface, pcUuid, System.currentTimeMillis());
    }

    static String testedBand(Context context, String netKey) {
        NetTestStore store = new NetTestStore(new AndroidPrefs(
                context.getSharedPreferences(NetTestStore.FILE, Context.MODE_PRIVATE)));
        NetTestStore.Entry e = store.get(netKey);
        return e != null ? e.band : null;
    }

    public static SessionSettings apply(Context context, PreferenceConfiguration prefs, Intent intent) {
        return apply(context, prefs, intent, null);
    }

    public static SessionSettings apply(Context context, PreferenceConfiguration prefs, Intent intent,
                                        ExternalDisplay.Decision tv) {
        int w = intent.getIntExtra(PyroStream.EXTRA_WIDTH, 0);
        int h = intent.getIntExtra(PyroStream.EXTRA_HEIGHT, 0);
        if (w > 0 && h > 0) {
            prefs.width = w;
            prefs.height = h;
        }
        int intentFps = intent.getIntExtra(PyroStream.EXTRA_FPS, 0);
        if (intentFps > 0) prefs.fps = intentFps;
        LinkModes.Mode configuredMode = new LinkModes.Mode(prefs.width, prefs.height, prefs.fps);
        int[] panel = largestDisplayMode(context);
        LinkModes.Mode deviceTop = LinkModes.deviceTop(Math.max(panel[0], panel[1]), Math.min(panel[0], panel[1]),
                maxRefreshHz(context));
        if (w <= 0 && prefs.autoResolution) {
            prefs.width = deviceTop.width;
            prefs.height = deviceTop.height;
        }
        if (intentFps <= 0 && prefs.autoFps) prefs.fps = deviceTop.fps;
        int[] tvDisplay = tvPlanning(prefs, tv);

        String pcUuid = intent.getStringExtra(ca.pyrovision.tv.core.Game.EXTRA_PC_UUID);
        String pcAddress = intent.getStringExtra(ca.pyrovision.tv.core.Game.EXTRA_HOST);
        NetBinding.apply(context, pcAddress);
        NetworkState net = NetworkState.read(context, pcAddress);
        LimeLog.info(net.streamingLine(pcAddress));
        boolean wifi = net.wifi;
        int linkSpeed = net.linkSpeedMbps;
        String netKey = NetworkKey.forPc(context, net, pcUuid, pcAddress);
        NetTest.Result netTest = netTest(context, netKey, net, pcUuid);
        int measuredMbps = NetTest.limitMbps(netTest);
        int passedMbps = CodecPlanner.passedLinkMbps(netTest);
        boolean wired = net.ethernet && !net.wifi && !net.vpn && !net.cellular;
        int adapterMbps = wired ? LinkAnnouncement.adapterMbps(net.iface) : 0;
        int announcedMbps = LinkAnnouncement.linkMbps(wired, adapterMbps, measuredMbps);
        LinkAnnouncement.Route route = LinkAnnouncement.route(net.wifi, net.ethernet, net.vpn, net.cellular,
                announcedMbps, netTest, testedBand(context, netKey), net.wifiBand, System.currentTimeMillis(),
                net.rxLinkSpeedMbps);
        boolean remote = net.remote(pcAddress);

        LinkStore store = new LinkStore(context);
        int mode = store.bitrateMode();
        int override = intent.getIntExtra(PyroStream.EXTRA_BITRATE_KBPS, 0);
        boolean liveAllowed = !intent.getBooleanExtra(PyroStream.EXTRA_NO_LIVE, false);

        AndroidPrefs tunerPrefs = new AndroidPrefs(context.getSharedPreferences(TunerMemory.FILE, Context.MODE_PRIVATE));
        CodecBlocks blocks = new CodecBlocks(tunerPrefs);
        CodecPlanner.Inputs codecInputs = new CodecPlanner.Inputs();
        CodecPlanner.Plan plan = planCodec(context, prefs, intent, net, netKey, blocks, new TunerMemory(tunerPrefs),
                tvDisplay, measuredMbps, passedMbps, codecInputs);
        boolean pyro = plan.pyrowave();
        if (pyro) {
            prefs.width = plan.width;
            prefs.height = plan.height;
        }

        LinkModes.Store linkModes = new LinkModes.Store(new AndroidPrefs(
                context.getSharedPreferences(LinkModes.Store.FILE, Context.MODE_PRIVATE)));
        String linkModeNotice = null;
        LinkModes.Choice modeChoice = null;
        int recommendationMbps = -1;
        if (!pyro) {
            linkModes.followAdapter(netKey, announcedMbps);
            recommendationMbps = linkModes.recommendationMbps(netKey);
            LinkModes.Inputs in = new LinkModes.Inputs();
            in.configured = configuredMode;
            in.autoSize = prefs.autoResolution;
            in.autoFps = prefs.autoFps;
            in.deviceTop = decoderTop(deviceTop, plan, null);
            in.linkMbps = recommendationMbps;
            in.lowered = linkModes.lowered(netKey);
            if (w > 0 && h > 0 || intentFps > 0) {
                in.requested = new LinkModes.Mode(prefs.width, prefs.height, prefs.fps);
                in.requestedFpsFree = intentFps <= 0 && prefs.autoFps;
            }
            modeChoice = LinkModes.choose(in);
            LinkModes.Mode use = modeChoice.mode;
            LinkModes.Mode last = linkModes.lastMode(netKey);
            LimeLog.info("Pyrovision: stream mode " + use + " (rows " + (in.autoSize ? "auto" : configuredMode.height + "p")
                    + "/" + (in.autoFps ? "auto" : configuredMode.fps + " fps") + ", device " + in.deviceTop
                    + ", link " + recommendationMbps + " Mbps, lowered " + in.lowered + ", last " + last + ")");
            if (in.requested == null && last != null && !last.equals(use)) {
                linkModeNotice = context.getString(ca.pyrovision.tv.R.string.pyro_link_mode_now, use.label());
            }
            linkModes.streamed(netKey, use);
            prefs.width = use.width;
            prefs.height = use.height;
            prefs.fps = use.fps;
        }

        boolean auto = mode == LinkStore.BITRATE_AUTO
                || pyro && mode < plan.floorKbps;
        BitrateTuner.Profile profile = profile(prefs, plan);
        int maxKbps = maxAskKbps(pyro, plan.maxKbps);
        TunerMemory memory = null;
        TunerMemory.Entry learned = null;
        if (auto) {
            memory = new TunerMemory(tunerPrefs);
            learned = memory.get(netKey, profile.codec);
        }

        if (override > 0) {
            prefs.bitrate = override;
        } else if (pyro && auto) {
            prefs.bitrate = BitrateTuner.startKbps(profile, learned.lastGoodKbps, plan.startKbps, maxKbps);
        } else if (mode != LinkStore.BITRATE_AUTO) {
            prefs.bitrate = mode;
        } else if (auto) {
            int defaultStart = AutoBitrate.startBitrateKbps(true, wifi ? linkSpeed : 0, prefs.bitrate);
            if (recommendationMbps > 0) {
                defaultStart = LinkModes.recommendedStartKbps(recommendationMbps, defaultStart,
                        modeChoice != null ? modeChoice.mode : null);
            }
            prefs.bitrate = BitrateTuner.startKbps(profile, learned.lastGoodKbps, defaultStart, maxKbps);
            int hint = intent.getIntExtra(PyroStream.EXTRA_START_HINT_KBPS, 0);
            int storedHint = pyro ? 0 : linkModes.takeHint(netKey);
            if (hint <= 0) hint = storedHint;
            if (hint > 0) prefs.bitrate = Math.max(profile.floorKbps, Math.min(prefs.bitrate, hint));
        } else {
            prefs.bitrate = AutoBitrate.startBitrateKbps(wifi, linkSpeed, prefs.bitrate);
        }
        prefs.bitrate = withinEngineCeiling(prefs.bitrate);
        int channels = prefs.audioConfiguration != null ? prefs.audioConfiguration.channelCount : 2;
        LimeLog.info("Pyrovision: " + prefs.width + "x" + prefs.height + " at " + prefs.bitrate
                + " kbps (wifi=" + wifi + ", link=" + linkSpeed + " Mbps, rssi=" + net.rssiDbm
                + ", net=" + netKey + (measuredMbps > 0 ? ", net test " + measuredMbps + " Mbps" : "")
                + (passedMbps > 0 ? ", net test passed at " + passedMbps + " Mbps" : "")
                + (adapterMbps > 0 ? ", adapter " + adapterMbps + " Mbps" : "")
                + (announcedMbps > 0 ? ", announced link " + announcedMbps + " Mbps" : "")
                + ", route " + route
                + ", auto=" + auto + ", live=" + liveAllowed + (remote ? ", remote" : "") + ", codec " + plan
                + (learned != null ? ", learned " + learned.lastGoodKbps + "/" + learned.ceilingKbps
                + "/" + learned.probeWaitMs / 1000 + "s" : "") + ")");

        BitrateTuner tuner = null;
        if (auto) {
            long now = SystemClock.uptimeMillis();
            tuner = new BitrateTuner(profile, prefs.bitrate, learned.ceilingKbps, learned.probeWaitMs,
                    maxKbps, liveAllowed, remote, now);
            if (intent.getBooleanExtra(PyroStream.EXTRA_AUTO_STEPPED, false)) {
                tuner.holdOff(now, RECONNECT_HOLD_OFF_MS);
            }
            tuner.pacedLink(announcedMbps > 0 && !pyro);
        }
        SessionSettings session = new SessionSettings(wifi, auto, tuner, memory, netKey,
                NetworkKey.link(netKey, net.iface), pcUuid, pcAddress, net.localName, prefs.bitrate, channels, liveAllowed, plan,
                codecInputs, blocks,
                pyro && plan.tier != PyroModes.Tier.P1080 ? new DecodeWatch(prefs.fps) : null);
        session.streamNetwork = net.egressNetwork != null ? net.egressNetwork : net.network;
        session.announcedLinkMbps = announcedMbps;
        session.announcedRoute = route;
        session.linkModeNotice = linkModeNotice;
        session.linkModes = linkModes;
        session.modeCeiling = modeChoice != null ? modeChoice.ceiling : null;
        session.modeLowered = modeChoice != null && modeChoice.lowered;
        session.autoSize = prefs.autoResolution;
        session.autoFps = prefs.autoFps;
        session.streamMode = new LinkModes.Mode(prefs.width, prefs.height, prefs.fps);
        if (pyro && net.ethernet && !net.wifi) {
            session.pacing = new ca.pyrovision.tv.pyrowave.BurstPacing.Memory(new AndroidPrefs(
                    context.getSharedPreferences(ca.pyrovision.tv.pyrowave.BurstPacing.FILE, Context.MODE_PRIVATE)));
        }
        return session;
    }

    static CodecPlanner.Plan planCodec(Context context, PreferenceConfiguration prefs, Intent intent,
                                       NetworkState net, String netKey, CodecBlocks blocks, TunerMemory memory,
                                       int[] tvDisplay, int measuredMbps, int passedMbps, CodecPlanner.Inputs in) {
        in.measuredLinkMbps = measuredMbps;
        in.passedLinkMbps = passedMbps;
        String startKind = intent.getStringExtra(PyroStream.EXTRA_START_KIND);
        String appName = intent.getStringExtra(ca.pyrovision.tv.core.Game.EXTRA_APP_NAME);
        in.desktopSource = desktopSource(startKind, appName);
        in.desktopPyroWave = CodecSwitch.displayPyroWave(PyroStream.extras(intent));
        String override = intent.getStringExtra(PyroStream.EXTRA_CODEC);
        in.preference = override != null ? override : PreferenceConfiguration.videoFormatAfterMigration(
                android.preference.PreferenceManager.getDefaultSharedPreferences(context)
                        .getString(PreferenceConfiguration.VIDEO_FORMAT_PREF_STRING, CodecPlanner.PREF_AUTO));
        in.ethernet = net.ethernet && !net.wifi;
        CodecPlanner.hostCodecs(in, intent.getLongExtra(PyroStream.EXTRA_SERVER_CODECS, -1));
        in.width = prefs.width;
        in.height = prefs.height;
        in.fps = prefs.fps;
        boolean autoOrPyroWave = CodecPlanner.auto(in.preference)
                || CodecPlanner.PREF_PYROWAVE.equals(in.preference);
        if (autoOrPyroWave) deviceCodecs(context, in);
        ca.pyrovision.tv.pyrowave.ProbeStore.Snapshot probe = autoOrPyroWave ? PyroProbe.snapshot(context) : null;
        in.capable = probe != null && probe.capable;
        if (in.capable) {
            long now = System.currentTimeMillis();
            String linkKey = NetworkKey.link(netKey, net.iface);
            in.blockedHere = blocks.blocked(linkKey, now);
            in.blockedOnPc = blocks.blocked(CodecBlocks.pc(intent.getStringExtra(ca.pyrovision.tv.core.Game.EXTRA_PC_UUID)),
                    now);
            in.learnedCeilingKbps = memory.get(netKey, BitrateTuner.Profile.PYROWAVE.codec).ceilingKbps;
            in.learnedCeilings = tier -> memory.get(netKey, tier.codecKey).ceilingKbps;
            if (in.ethernet) {
                in.learnedPaceMbps = new ca.pyrovision.tv.pyrowave.BurstPacing.Memory(new AndroidPrefs(
                        context.getSharedPreferences(ca.pyrovision.tv.pyrowave.BurstPacing.FILE, Context.MODE_PRIVATE)))
                        .get(linkKey);
            }
            in.tierBlocks = blocks.tiers(linkKey, now);
            in.decodePath = probe.path;
            in.decode = probe.decode;
            int[] display = tvDisplay != null ? tvDisplay : largestDisplayMode(context);
            in.displayWidth = display[0];
            in.displayHeight = display[1];
        }
        CodecPlanner.Plan plan = CodecPlanner.plan(in);
        applyFormat(prefs, plan, autoOrPyroWave, override);
        LimeLog.info("Pyrovision: codec " + plan + " (setting " + in.preference + ", capable " + in.capable
                + ", PC/device hevc " + in.hostHevc + "/" + in.deviceHevc
                + ", source " + (in.desktopSource ? "a display" : "a program") + ": start kind " + startKind
                + ", app " + appName + (in.desktopPyroWave ? ", PyroWave kept for graphics memory" : "") + ")");
        return plan;
    }

    static void applyFormat(PreferenceConfiguration prefs, CodecPlanner.Plan plan, boolean autoOrPyroWave,
                            String override) {
        if (autoOrPyroWave) {
            prefs.videoFormat = formatOption(plan.fallback);
        } else if (override != null) {
            prefs.videoFormat = formatOption(CodecPlanner.PREF_H264.equals(override) ? CodecPlanner.Codec.H264
                    : CodecPlanner.PREF_AV1.equals(override) ? CodecPlanner.Codec.AV1 : CodecPlanner.Codec.HEVC);
        }
        prefs.pyroHevcFallback = prefs.videoFormat == PreferenceConfiguration.FormatOption.FORCE_AV1;
    }

    static PreferenceConfiguration.FormatOption formatOption(CodecPlanner.Codec codec) {
        switch (codec) {
            case AV1: return PreferenceConfiguration.FormatOption.FORCE_AV1;
            case H264: return PreferenceConfiguration.FormatOption.FORCE_H264;
            default: return PreferenceConfiguration.FormatOption.FORCE_HEVC;
        }
    }

    static void deviceCodecs(Context context, CodecPlanner.Inputs in) {
        try {
            ca.pyrovision.tv.core.binding.video.MediaCodecHelper.initialize(context,
                    ca.pyrovision.tv.core.preferences.GlPreferences.readPreferences(context).glRenderer);
            in.deviceHevc = ca.pyrovision.tv.core.binding.video.MediaCodecHelper
                    .findProbableSafeDecoder("video/hevc", -1) != null;
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: decoder lookup failed, Auto plans HEVC: " + e);
            in.deviceHevc = true;
        }
    }

    static boolean desktopSource(String startKind, String appName) {
        if (startKind != null) return ca.pyrovision.tv.link.LinkModels.KIND_DISPLAY.equals(startKind)
                || ca.pyrovision.tv.link.LinkModels.KIND_SCREEN.equals(startKind);
        return appName == null || PyroStream.DESKTOP_APP.equalsIgnoreCase(appName);
    }

    public static final class RestartSource {
        public final String startKind;
        public final boolean dropOverrides;

        RestartSource(String startKind, boolean dropOverrides) {
            this.startKind = startKind;
            this.dropOverrides = dropOverrides;
        }
    }

    public static RestartSource restartSource(String startKind, String shownKind, String appName) {
        if (shownKind == null) return new RestartSource(startKind, false);
        return new RestartSource(shownKind, desktopSource(startKind, appName) != desktopSource(shownKind, appName));
    }

    static int[] tvPlanning(PreferenceConfiguration prefs, ExternalDisplay.Decision tv) {
        if (tv == null || !tv.external) return null;
        DisplayModes.Mode tvMode = ExternalDisplay.chooseMode(tv.display.modes, prefs.fps, true);
        int[] size = ExternalDisplay.streamSize(prefs.width, prefs.height,
                PreferenceConfiguration.isNativeResolution(prefs.width, prefs.height), tvMode);
        if (size[0] != prefs.width || size[1] != prefs.height) {
            LimeLog.info("Pyrovision: the panel's native " + prefs.width + "x" + prefs.height
                    + " becomes the TV's " + size[0] + "x" + size[1]);
            prefs.width = size[0];
            prefs.height = size[1];
        }
        return ExternalDisplay.planningSize(tv.display, prefs.fps);
    }

    static float maxRefreshHz(Context context) {
        try {
            Display d = context instanceof Activity
                    ? ((Activity) context).getWindowManager().getDefaultDisplay()
                    : ((DisplayManager) context.getSystemService(Context.DISPLAY_SERVICE)).getDisplay(Display.DEFAULT_DISPLAY);
            float max = 0;
            for (Display.Mode m : d.getSupportedModes()) max = Math.max(max, m.getRefreshRate());
            return max;
        } catch (RuntimeException e) {
            return 0;
        }
    }

    public static LinkModes.Mode decoderTop(LinkModes.Mode top, CodecPlanner.Plan plan, LinkModes.Mode fallback) {
        String mime = plan != null && plan.codec == CodecPlanner.Codec.AV1 ? "video/av01"
                : plan != null && plan.codec == CodecPlanner.Codec.H264 ? "video/avc" : "video/hevc";
        try {
            android.media.MediaCodecInfo info = ca.pyrovision.tv.core.binding.video.MediaCodecHelper
                    .findProbableSafeDecoder(mime, -1);
            if (info == null) return fallback;
            android.media.MediaCodecInfo.VideoCapabilities caps =
                    info.getCapabilitiesForType(mime).getVideoCapabilities();
            for (LinkModes.Mode m = top; m != null; m = LinkModes.stepDown(m)) {
                if (caps.areSizeAndRateSupported(m.width, m.height, m.fps)) return m;
            }
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: decoder limits unknown: " + e);
        }
        return fallback;
    }

    static int[] largestDisplayMode(Context context) {
        try {
            Display d = context instanceof Activity
                    ? ((Activity) context).getWindowManager().getDefaultDisplay()
                    : ((DisplayManager) context.getSystemService(Context.DISPLAY_SERVICE)).getDisplay(Display.DEFAULT_DISPLAY);
            int w = 0, h = 0;
            for (Display.Mode m : d.getSupportedModes()) {
                if ((long) m.getPhysicalWidth() * m.getPhysicalHeight() > (long) w * h) {
                    w = m.getPhysicalWidth();
                    h = m.getPhysicalHeight();
                }
            }
            return new int[]{w, h};
        } catch (RuntimeException e) {
            return new int[]{0, 0};
        }
    }

    public void discard() {
        discarded = true;
    }

    private boolean discarded;
    private String memoryCodec;

    private String streamCodec;

    public String streamCodec() { return streamCodec; }


    static String codecKey(int videoFormat) {
        if ((videoFormat & ca.pyrovision.tv.core.nvstream.jni.MoonBridge.VIDEO_FORMAT_MASK_PYROWAVE) != 0) return null;
        if ((videoFormat & ca.pyrovision.tv.core.nvstream.jni.MoonBridge.VIDEO_FORMAT_MASK_AV1) != 0) {
            return BitrateTuner.Profile.AV1.codec;
        }
        if ((videoFormat & ca.pyrovision.tv.core.nvstream.jni.MoonBridge.VIDEO_FORMAT_MASK_H265) != 0) {
            return BitrateTuner.Profile.HEVC.codec;
        }
        if ((videoFormat & ca.pyrovision.tv.core.nvstream.jni.MoonBridge.VIDEO_FORMAT_MASK_H264) != 0) {
            return BitrateTuner.Profile.H264.codec;
        }
        return null;
    }

    public void negotiated(int videoFormat) {
        streamCodec = codecKey(videoFormat);
        if (tuner == null || codecPlan == null || codecPlan.pyrowave()) return;
        String key = codecKey(videoFormat);
        if (key != null && !key.equals(tuner.profile().codec)) {
            LimeLog.info("Pyrovision: planned " + codecPlan.codec + ", negotiated " + key + "; learning under " + key);
            memoryCodec = key;
        }
    }

    public void save() {
        if (discarded) return;
        if (tuner != null && memory != null) memory.save(networkKey, tuner, memoryCodec);
        if (pacing != null && codecPlan != null && codecPlan.pyrowave()) {
            int next = ca.pyrovision.tv.pyrowave.BurstPacing.next(codecPlan.paceMbps, burst.frames(), burst.partialFrames());
            if (next != codecPlan.paceMbps) {
                LimeLog.info("Pyrovision: PyroWave pace for " + linkKey + " " + codecPlan.paceMbps + " -> " + next
                        + " Mbps (" + burst.partialFrames() + " partial of " + burst.frames() + " frames)");
            }
            pacing.put(linkKey, next);
        }
    }
}

package ca.pyrovision.tv.stream;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.hardware.display.DisplayManager;
import android.os.SystemClock;
import android.view.Display;

import java.util.function.Function;
import java.util.function.Predicate;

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
import ca.pyrovision.tv.pyrowave.ProbeStore;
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
    private int startNotice;
    private LinkModes.Mode noticeAsked;
    public LinkModes.Store linkModes;
    public LinkModes.Mode streamMode, modeCeiling;
    public boolean modeLowered;
    public boolean autoSize, autoFps;
    private boolean touch, unlockFps;
    private float maxHz;

    SessionSettings(boolean onWifi, boolean autoBitrate, BitrateTuner tuner, TunerMemory memory,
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
        android.content.SharedPreferences saved = android.preference.PreferenceManager.getDefaultSharedPreferences(context);
        PyroStream.savedMode(intent, saved.getString(PreferenceConfiguration.RESOLUTION_PREF_STRING, LinkModes.AUTO) + "@"
                + saved.getString(PreferenceConfiguration.FPS_PREF_STRING, LinkModes.AUTO));
        int w = intent.getIntExtra(PyroStream.EXTRA_WIDTH, 0);
        int h = intent.getIntExtra(PyroStream.EXTRA_HEIGHT, 0);
        int settingsWidth = prefs.width, settingsHeight = prefs.height;
        if (w > 0 && h > 0) {
            prefs.width = w;
            prefs.height = h;
        }
        int intentFps = intent.getIntExtra(PyroStream.EXTRA_FPS, 0);
        int settingsFps = prefs.fps;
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
        codecInputs.adapterMbps = adapterMbps;
        codecInputs.fpsFree = prefs.autoFps && intentFps <= 0;
        codecInputs.fresh = fresh(prefs, w > 0 && h > 0, settingsWidth, settingsHeight, settingsFps, deviceTop);
        CodecPlanner.Plan plan = planCodec(context, prefs, intent, net, netKey, blocks, new TunerMemory(tunerPrefs),
                tvDisplay, measuredMbps, passedMbps, codecInputs);
        boolean pyro = plan.pyrowave();
        if (pyro) {
            prefs.width = plan.width;
            prefs.height = plan.height;
            prefs.fps = plan.fps;
        }

        LinkModes.Store linkModes = new LinkModes.Store(new AndroidPrefs(
                context.getSharedPreferences(LinkModes.Store.FILE, Context.MODE_PRIVATE)));
        boolean touch = ca.pyrovision.tv.ui.TouchUi.touchOnly(context);
        CodecPlanner.SizePick pick = codecInputs.sizePick;
        int lastPyroWidth = intent.getIntExtra(PyroStream.EXTRA_PYROWAVE_WIDTH, 0);
        intent.putExtra(PyroStream.EXTRA_PYROWAVE_WIDTH, pyro ? plan.width : 0);
        override = carriedKbps(override, lastPyroWidth, pyro);
        int startNotice = 0;
        LinkModes.Choice modeChoice = null;
        int recommendationMbps = -1;
        LinkModes.Mode askedMode = new LinkModes.Mode(codecInputs.width, codecInputs.height, codecInputs.fps);
        if (!pyro) {
            linkModes.followAdapter(netKey, announcedMbps);
            recommendationMbps = linkModes.recommendationMbps(netKey);
            LinkModes.Inputs in = new LinkModes.Inputs();
            in.configured = configuredMode;
            in.autoSize = prefs.autoResolution;
            in.autoFps = prefs.autoFps;
            in.deviceTop = touch && !prefs.autoFps
                    ? decoderTop(new LinkModes.Mode(deviceTop.width, deviceTop.height, configuredMode.fps), plan, null, false)
                    : decoderTop(deviceTop, plan, null);
            if (pick != CodecPlanner.SizePick.NONE && decoderDecides(plan, touch)) in.fpsAtSize = deviceTop.fps;
            in.linkMbps = recommendationMbps;
            in.lowered = linkModes.lowered(netKey);
            if (w > 0 && h > 0 || intentFps > 0) {
                in.requested = new LinkModes.Mode(prefs.width, prefs.height, prefs.fps);
                in.requestedFpsFree = intentFps <= 0 && prefs.autoFps;
            }
            modeChoice = LinkModes.choose(in);
            LinkModes.Mode use = modeChoice.mode;
            if (pick != CodecPlanner.SizePick.NONE) {
                Predicate<LinkModes.Mode> decodes = decoder(plan);
                LinkModes.Mode linkMode = use;
                use = pickedMode(plan, touch, use, codecInputs.fpsFree, decodes);
                startNotice = pickNotice(plan, pick, codecInputs.named, lastPyroWidth, touch, askedMode, linkMode, use,
                        decodes.test(use));
            }
            LinkModes.Mode last = linkModes.lastMode(netKey);
            LimeLog.info("Pyrovision: stream mode " + use + " (rows " + (in.autoSize ? "auto" : configuredMode.height + "p")
                    + "/" + (in.autoFps ? "auto" : configuredMode.fps + " fps") + ", device " + in.deviceTop
                    + ", link " + recommendationMbps + " Mbps, lowered " + in.lowered + ", last " + last + ")");
            if (startNotice == 0 && in.requested == null && last != null && !last.equals(use)
                    && use.pixelRate() < LinkModes.min(askedMode, in.deviceTop).pixelRate()) {
                startNotice = ca.pyrovision.tv.R.string.pyro_link_mode_now;
            }
            if (startNotice == ca.pyrovision.tv.R.string.pyro_link_mode_now && !LinkModes.linkLimits(in)) {
                startNotice = ca.pyrovision.tv.R.string.pyro_mode_now;
            }
            linkModes.streamed(netKey, use);
            prefs.width = use.width;
            prefs.height = use.height;
            prefs.fps = use.fps;
        } else {
            LinkModes.Mode use = new LinkModes.Mode(plan.width, plan.height, plan.fps);
            startNotice = pickNotice(plan, pick, codecInputs.named, lastPyroWidth, touch, askedMode, use, use, true);
        }

        if (!pyro && CodecPlanner.PREF_PYROWAVE.equals(codecInputs.preference)
                && formatNews(intent.getBooleanExtra(PyroStream.EXTRA_RESTARTED, false), lastPyroWidth)) {
            startNotice = missingNotice(PyroProbe.verdict(context), codecInputs.hostLacksPyroWave);
        }

        int maxKbps = maxAskKbps(pyro, plan.maxKbps);
        int fixedKbps = Bitrates.used(mode, pyro, plan.floorKbps, maxFixedKbps(pyro, plan.maxKbps, adapterMbps));
        boolean auto = Bitrates.isAuto(fixedKbps);
        BitrateTuner.Profile profile = profile(prefs, plan);
        TunerMemory memory = null;
        TunerMemory.Entry learned = null;
        if (auto) {
            memory = new TunerMemory(tunerPrefs);
            learned = memory.get(netKey, profile.codec);
        }

        if (override > 0) {
            prefs.bitrate = Math.min(auto ? maxKbps : maxFixedKbps(pyro, plan.maxKbps, adapterMbps), pyro ? Math.max(plan.floorKbps, override) : override);
        } else if (pyro && auto) {
            prefs.bitrate = BitrateTuner.startKbps(profile, learned.lastGoodKbps, plan.startKbps, maxKbps);
        } else if (!auto) {
            prefs.bitrate = fixedKbps;
        } else {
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
        session.startNotice = startNotice;
        session.noticeAsked = askedMode;
        session.linkModes = linkModes;
        session.modeCeiling = modeChoice != null ? modeChoice.ceiling : null;
        session.modeLowered = modeChoice != null && modeChoice.lowered;
        session.autoSize = prefs.autoResolution;
        session.autoFps = prefs.autoFps;
        session.unlockFps = prefs.unlockFps;
        session.maxHz = tv != null && tv.external ? maxHz(tv.display) : maxRefreshHz(context);
        session.touch = touch;
        session.streamMode = new LinkModes.Mode(prefs.width, prefs.height, prefs.fps);
        if (pyro && net.ethernet && !net.wifi) {
            session.pacing = new ca.pyrovision.tv.pyrowave.BurstPacing.Memory(new AndroidPrefs(
                    context.getSharedPreferences(ca.pyrovision.tv.pyrowave.BurstPacing.FILE, Context.MODE_PRIVATE)));
        }
        return session;
    }

    static boolean decoderDecides(CodecPlanner.Plan plan, boolean touch) {
        return touch || plan.offForSize;
    }

    static LinkModes.Mode pickedMode(CodecPlanner.Plan plan, boolean touch, LinkModes.Mode m, boolean fpsFree,
                                     Predicate<LinkModes.Mode> decodes) {
        return fpsFree && decoderDecides(plan, touch) ? LinkModes.atFps(m, decodes) : m;
    }

    static int pickNotice(CodecPlanner.Plan plan, CodecPlanner.SizePick pick, boolean named, int lastPyroWidth, boolean touch,
                          LinkModes.Mode requested, LinkModes.Mode linkMode, LinkModes.Mode use, boolean decodes) {
        if (pick == CodecPlanner.SizePick.NONE) return 0;
        boolean changed = lastPyroWidth != (plan.pyrowave() ? plan.width : 0);
        if (pick != CodecPlanner.SizePick.NEW && !changed) return 0;
        if (plan.pyrowave()) {
            if (named) {
                return plan.stepDown != null ? ca.pyrovision.tv.R.string.pyro_size_smaller
                        : use.fps < requested.fps ? ca.pyrovision.tv.R.string.pyro_size_rate : 0;
            }
            // Auto keeps PyroWave below a picked size only when the PC is short of graphics memory
            return plan.stepDown != null ? ca.pyrovision.tv.R.string.pyro_size_memory : 0;
        }
        if (!decoderDecides(plan, touch)) return 0;
        if (plan.offForSize) return ca.pyrovision.tv.R.string.pyro_size_codec;
        if (!decodes) return ca.pyrovision.tv.R.string.pyro_size_may_lag;
        if (use.fps < linkMode.fps) return ca.pyrovision.tv.R.string.pyro_size_device;
        if (use.fps < requested.fps) return ca.pyrovision.tv.R.string.pyro_link_mode_now;
        return 0;
    }

    /** What the stream runs and why; read it once the frame rate is final. */
    public String startNotice(Context context) {
        return startNotice == 0 ? null
                : context.getString(startNotice, noticeArgs(codecPlan.codec, streamMode, noticeAsked));
    }

    /** A rate raised past the limit a notice names leaves no limit to name. */
    static int raisedNotice(int notice) {
        return notice == ca.pyrovision.tv.R.string.pyro_link_mode_now || notice == ca.pyrovision.tv.R.string.pyro_size_device
                ? ca.pyrovision.tv.R.string.pyro_mode_now : notice;
    }

    /** A restart repeats the last stream's format unless that one still ran PyroWave. */
    static boolean formatNews(boolean restarted, int lastPyroWidth) {
        return !restarted || lastPyroWidth > 0;
    }

    static int missingNotice(ProbeStore.Verdict v, boolean hostLacksPyroWave) {
        if (hostLacksPyroWave) return ca.pyrovision.tv.R.string.pyro_format_missing;
        if (v.unfinished()) return ca.pyrovision.tv.R.string.pyro_format_unchecked;
        return v.stoppedStreaming() ? ca.pyrovision.tv.R.string.pyro_format_stopped
                : ca.pyrovision.tv.R.string.pyro_format_missing;
    }

    static Object[] noticeArgs(CodecPlanner.Codec codec, LinkModes.Mode runs, LinkModes.Mode asked) {
        return new Object[]{runs.size(), runs.fps, CodecPlanner.label(codec), asked.size()};
    }

    static int carriedKbps(int override, int lastPyroWidth, boolean pyrowave) {
        return lastPyroWidth > 0 && !pyrowave ? 0 : override;
    }

    static int maxFixedKbps(boolean pyrowave, int planMaxKbps, int adapterMbps) {
        int max = maxAskKbps(pyrowave, planMaxKbps);
        return pyrowave || adapterMbps <= 0 ? max : Math.min(max, PyroModes.linkShareKbps(adapterMbps));
    }

    public int maxFixedKbps(boolean pyrowave) {
        return maxFixedKbps(pyrowave, codecPlan.maxKbps, codecInputs.adapterMbps);
    }

    static final class Offer {
        final LinkModes.Mode runs;
        final String format;
        final int limitFps;

        Offer(LinkModes.Mode runs, String format, int limitFps) {
            this.runs = runs;
            this.format = format;
            this.limitFps = limitFps;
        }
    }

    static CodecPlanner.Ask sizeAsk(CodecPlanner.Inputs started, int width, int height) {
        CodecPlanner.Ask f = started.fresh();
        return new CodecPlanner.Ask(width, height, f.fps, f.fpsFree, CodecPlanner.SizePick.NEW);
    }

    static CodecPlanner.Ask fpsAsk(CodecPlanner.Inputs started, int fps) {
        CodecPlanner.Ask f = started.fresh();
        return new CodecPlanner.Ask(f.width, f.height, fps, false, f.pick);
    }

    Offer offer(CodecPlanner.Ask ask) {
        return offer(codecInputs, ask, touch, SessionSettings::decoder);
    }

    /** What a pick would run; null hides it, an Offer that runs nothing shows it with a reason. */
    static Offer offer(CodecPlanner.Inputs started, CodecPlanner.Ask ask, boolean touch,
                       Function<CodecPlanner.Plan, Predicate<LinkModes.Mode>> decoders) {
        CodecPlanner.Plan plan = CodecPlanner.plan(started.asking(ask));
        String format = CodecPlanner.label(plan.codec);
        LinkModes.Mode runs = runs(plan, ask, touch, decoders);
        if (runs != null) return new Offer(runs, format, 0);
        if (!started.named) return null;
        CodecPlanner.Ask slowest = new CodecPlanner.Ask(ask.width, ask.height, 30, false, ask.pick);
        boolean slower = runs(CodecPlanner.plan(started.asking(slowest)), slowest, touch, decoders) != null;
        return new Offer(null, format, slower ? ask.fps : 0);
    }

    private static LinkModes.Mode runs(CodecPlanner.Plan plan, CodecPlanner.Ask ask, boolean touch,
                                       Function<CodecPlanner.Plan, Predicate<LinkModes.Mode>> decoders) {
        boolean sizeFree = ask.pick == CodecPlanner.SizePick.NONE;
        if (plan.pyrowave()) {
            return plan.stepDown == null || sizeFree ? new LinkModes.Mode(plan.width, plan.height, plan.fps) : null;
        }
        LinkModes.Mode m = new LinkModes.Mode(ask.width, ask.height, ask.fps);
        Predicate<LinkModes.Mode> decodes = decoders.apply(plan);
        if (decoderDecides(plan, touch)) {
            if (sizeFree) return decodable(m, ask.fpsFree, decodes);
            m = pickedMode(plan, touch, m, ask.fpsFree, decodes);
            return decodes.test(m) ? m : null;
        }
        // TV decoders under-report, so only a rate HighFrameRate checks too is held to them
        if (m.fps <= 60) return m;
        if (sizeFree) {
            LinkModes.Mode top = decodable(new LinkModes.Mode(m.width, m.height, 60), true, decodes);
            if (top != null) m = new LinkModes.Mode(top.width, top.height, m.fps);
        }
        if (decodes.test(m)) return m;
        return ask.fpsFree ? new LinkModes.Mode(m.width, m.height, 60) : null;
    }

    private static LinkModes.Mode decodable(LinkModes.Mode top, boolean fpsFree, Predicate<LinkModes.Mode> decodes) {
        LinkModes.Mode m = top;
        while (m != null && !decodes.test(m)) m = LinkModes.stepDown(m, fpsFree, true);
        return m;
    }

    static CodecPlanner.SizePick pick(CodecPlanner.SizePick intent, boolean autoSize) {
        if (autoSize) return CodecPlanner.SizePick.NONE;
        return intent == CodecPlanner.SizePick.NONE ? CodecPlanner.SizePick.KEPT : intent;
    }

    java.util.Set<Integer> frameRates() {
        java.util.Set<Integer> rates = new java.util.TreeSet<>(LinkModes.frameRates(maxHz, unlockFps));
        rates.add(streamMode.fps);
        return rates;
    }

    public void runsAt(int fps) {
        if (fps > streamMode.fps) startNotice = raisedNotice(startNotice);
        streamMode = new LinkModes.Mode(streamMode.width, streamMode.height, fps);
    }

    String format() {
        String negotiated = StreamOverlay.reportFormat(codecPlan.pyrowave() && streamCodec == null, streamCodec);
        return negotiated != null ? negotiated : CodecPlanner.label(codecPlan.codec);
    }

    /** The format chosen in Settings while it runs; null while the format is Auto's choice. */
    public String namedFormat() {
        return codecInputs.named ? format() : null;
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
        String setting = PreferenceConfiguration.videoFormatAfterMigration(
                android.preference.PreferenceManager.getDefaultSharedPreferences(context)
                        .getString(PreferenceConfiguration.VIDEO_FORMAT_PREF_STRING, CodecPlanner.PREF_AUTO));
        in.named = !CodecPlanner.auto(setting);
        in.preference = override != null ? override : setting;
        in.ethernet = net.ethernet && !net.wifi;
        CodecPlanner.hostCodecs(in, intent.getLongExtra(PyroStream.EXTRA_SERVER_CODECS, -1));
        in.width = prefs.width;
        in.height = prefs.height;
        in.fps = prefs.fps;
        in.sizePick = pick(PyroStream.sizePick(intent), prefs.autoResolution);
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

    static CodecPlanner.Ask fresh(PreferenceConfiguration prefs, boolean sizeAsked, int settingsWidth,
                                  int settingsHeight, int settingsFps, LinkModes.Mode deviceTop) {
        boolean auto = prefs.autoResolution;
        return new CodecPlanner.Ask(!sizeAsked ? prefs.width : auto ? deviceTop.width : settingsWidth,
                !sizeAsked ? prefs.height : auto ? deviceTop.height : settingsHeight,
                prefs.autoFps ? deviceTop.fps : settingsFps, prefs.autoFps,
                pick(CodecPlanner.SizePick.NONE, auto));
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

    private static float maxHz(ExternalDisplay.Info display) {
        float max = 0;
        for (DisplayModes.Mode m : display.modes) max = Math.max(max, m.hz);
        return max;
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

    private static android.media.MediaCodecInfo.VideoCapabilities decoderLimits(CodecPlanner.Plan plan) {
        String mime = plan != null && plan.codec == CodecPlanner.Codec.AV1 ? "video/av01"
                : plan != null && plan.codec == CodecPlanner.Codec.H264 ? "video/avc" : "video/hevc";
        try {
            android.media.MediaCodecInfo info = ca.pyrovision.tv.core.binding.video.MediaCodecHelper
                    .findProbableSafeDecoder(mime, -1);
            return info != null ? info.getCapabilitiesForType(mime).getVideoCapabilities() : null;
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: decoder limits unknown: " + e);
            return null;
        }
    }

    private static Predicate<LinkModes.Mode> decoder(CodecPlanner.Plan plan) {
        android.media.MediaCodecInfo.VideoCapabilities caps = decoderLimits(plan);
        return m -> caps == null || caps.areSizeAndRateSupported(m.width, m.height, m.fps);
    }

    public static LinkModes.Mode decoderTop(LinkModes.Mode top, CodecPlanner.Plan plan, LinkModes.Mode fallback) {
        return decoderTop(top, plan, fallback, true);
    }

    private static LinkModes.Mode decoderTop(LinkModes.Mode top, CodecPlanner.Plan plan, LinkModes.Mode fallback,
                                             boolean fpsFree) {
        android.media.MediaCodecInfo.VideoCapabilities caps = decoderLimits(plan);
        if (caps == null) return fallback;
        for (LinkModes.Mode m = top; m != null; m = LinkModes.stepDown(m, fpsFree, true)) {
            if (caps.areSizeAndRateSupported(m.width, m.height, m.fps)) return m;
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

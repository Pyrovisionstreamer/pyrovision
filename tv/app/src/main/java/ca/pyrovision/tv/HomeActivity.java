package ca.pyrovision.tv;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ComponentName;
import android.content.Intent;
import android.content.ServiceConnection;
import android.content.res.ColorStateList;
import android.graphics.Bitmap;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.view.KeyEvent;
import android.view.LayoutInflater;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ImageView;
import android.widget.TextView;
import android.widget.Toast;
import ca.pyrovision.tv.ui.PyroDialogs;
import ca.pyrovision.tv.ui.PictureTip;

import ca.pyrovision.tv.core.computers.ComputerManagerListener;
import ca.pyrovision.tv.core.computers.ComputerManagerService;
import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;
import ca.pyrovision.tv.core.nvstream.http.PairingManager;
import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;
import ca.pyrovision.tv.core.preferences.StreamSettings;
import ca.pyrovision.tv.core.utils.UiHelper;

import java.util.HashMap;
import java.util.Locale;
import java.util.Map;

import ca.pyrovision.tv.link.LaunchTracker;
import ca.pyrovision.tv.link.LinkJson;
import ca.pyrovision.tv.link.LinkManager;
import ca.pyrovision.tv.link.LinkModels.App;
import ca.pyrovision.tv.link.LinkModels.SelectResult;
import ca.pyrovision.tv.link.LinkModels.Display;
import ca.pyrovision.tv.link.LinkModels.Program;
import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkModels.Sources;
import ca.pyrovision.tv.link.LinkModels.Status;
import ca.pyrovision.tv.link.LinkModels.TvUpdate;
import ca.pyrovision.tv.link.LinkStore;
import ca.pyrovision.tv.netcheck.NetAdvice;
import ca.pyrovision.tv.netcheck.NetTest;
import ca.pyrovision.tv.netcheck.NetTestRunner;
import ca.pyrovision.tv.netcheck.NetTestSchedule;
import ca.pyrovision.tv.netcheck.NetTestStore;
import ca.pyrovision.tv.stream.HomePick;
import ca.pyrovision.tv.stream.SourcePick;
import ca.pyrovision.tv.stream.LatencyGrade;
import ca.pyrovision.tv.stream.NetworkKey;
import ca.pyrovision.tv.stream.NetworkState;
import ca.pyrovision.tv.update.TvUpdateNotice;
import ca.pyrovision.tv.update.UpdateActivity;
import ca.pyrovision.tv.ui.Focus;
import ca.pyrovision.tv.ui.TouchUi;

public class HomeActivity extends Activity implements LinkManager.Listener {

    private final ca.pyrovision.tv.ui.DpadEcho dpadEcho = new ca.pyrovision.tv.ui.DpadEcho();

    @Override
    public boolean dispatchKeyEvent(android.view.KeyEvent event) {
        if (dpadEcho.drop(event)) {
            return true;
        }
        return super.dispatchKeyEvent(event);
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (!hasFocus) {
            dpadEcho.reset();
        }
    }
    public static final String EXTRA_STAY = "ca.pyrovision.tv.Stay";
    public static final String EXTRA_PAIR_STREAM = "ca.pyrovision.tv.PairStream";
    public static final String EXTRA_SETTINGS_ACTION = "ca.pyrovision.tv.SettingsAction";
    private static final long ADD_PC_AFTER_MS = 6000;

    private LinkManager link;
    private LinkStore store;
    private final Handler main = new Handler(Looper.getMainLooper());
    private static final long IDLE_MS = 3000;
    private final Runnable whenIdle = () -> {
        if (!startPending()) ca.pyrovision.tv.pyrowave.PyroProbe.whenIdle(this);
    };

    private ComputerManagerService.ComputerManagerBinder managerBinder;
    private boolean bound;
    private final Map<String, ComputerDetails> computers = new HashMap<>();
    private boolean starting;
    private PyroStream.Start launch;
    private boolean resumed;
    private boolean pairStreamWanted;
    private boolean pairingStream;
    private Runnable afterStreamPaired;
    private Runnable onResumeStart;
    private boolean addedPc;
    private final Map<String, Long> identityProbes = new HashMap<>();
    private static final long IDENTITY_PROBE_EVERY_MS = 30_000;
    private boolean applyingEngine;
    private long engineAppliedAt;
    private static final long ENGINE_RETRY_MS = 10_000;
    private Runnable afterEngineApplied;
    private int engineFailures;
    private NetTestRunner netTest;
    private long netTestCheckedAt;
    private static final long NET_TEST_CHECK_MS = 5000;

    private View continueTile;
    private TextView continueLabel, continueTitle, continueMeta;
    private TextView hostName, hostState, lastLatency, lastLatencyUnit, lastDetails, emptyNote, programsHint;
    private View hostDot;
    private ViewGroup displaysTiles, programsTiles, appsTiles;
    private View appsSection;
    private boolean noSources = true;
    private TextView updatePill, chipQuit;
    private TvUpdate pillUpdate;
    private TvUpdateNotice updateNotice;
    private ca.pyrovision.tv.report.ReportNotice reportNotice;
    private AlertDialog launchDialog;
    private LaunchTracker.Phase launchDialogPhase;
    private boolean streamWhenReady;
    private HomePick homePick;
    private Toast homePickToast;

    private final ServiceConnection serviceConnection = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName name, IBinder binder) {
            final ComputerManagerService.ComputerManagerBinder b = (ComputerManagerService.ComputerManagerBinder) binder;
            b.setDiscoveredPcFilter(d -> PyroStream.keepDiscovered(d, store.moonlightUuid(), store.hostAddress()));
            new Thread(() -> {
                b.waitForReady();
                removeOtherPcs(b);
                runOnUiThread(() -> {
                    managerBinder = b;
                    startPolling();
                });
            }).start();
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            managerBinder = null;
        }
    };

    @Override
    protected void attachBaseContext(android.content.Context base) {
        UiHelper.applyTvScale(this, base);
        super.attachBaseContext(base);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        link = LinkManager.get(this);
        store = link.store();

        android.preference.PreferenceManager.setDefaultValues(this, R.xml.preferences, false);
        ca.pyrovision.tv.pyrowave.PyroProbe.ensure(this, null);
        removeOldShortcuts();

        if (!link.isPaired() && !getIntent().getBooleanExtra(EXTRA_STAY, false)) {
            startActivity(new Intent(this, PairActivity.class));
            finish();
            return;
        }

        UiHelper.setLocale(this);
        setContentView(R.layout.pyro_activity_home);
        bindViews();

        bindService(new Intent(this, ComputerManagerService.class), serviceConnection, BIND_AUTO_CREATE);
        bound = true;
        takePairStreamExtra(getIntent());
        takeSettingsAction(getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        takePairStreamExtra(intent);
        takeSettingsAction(intent);
    }

    private void takeSettingsAction(Intent intent) {
        String action = intent.getStringExtra(EXTRA_SETTINGS_ACTION);
        if (action == null) return;
        intent.removeExtra(EXTRA_SETTINGS_ACTION);
        if (!AppIntents.fromThisApp(intent)) return;
        if ("pair".equals(action)) {
            openPairing();
        } else if ("forget".equals(action)) {
            confirmForget();
        }
    }

    private void takePairStreamExtra(Intent intent) {
        if (intent.getBooleanExtra(EXTRA_PAIR_STREAM, false)) {
            intent.removeExtra(EXTRA_PAIR_STREAM);
            if (!AppIntents.fromThisApp(intent)) return;
            pairStreamWanted = true;
            addedPc = false;
            main.postDelayed(this::addHostPcIfMissing, ADD_PC_AFTER_MS);
            maybePairStream();
        }
    }

    private void bindViews() {
        continueTile = findViewById(R.id.continueTile);
        continueLabel = findViewById(R.id.continueLabel);
        continueTitle = findViewById(R.id.continueTitle);
        continueMeta = findViewById(R.id.continueMeta);
        hostName = findViewById(R.id.hostName);
        hostState = findViewById(R.id.hostState);
        hostDot = findViewById(R.id.hostDot);
        lastLatency = findViewById(R.id.lastLatency);
        lastLatencyUnit = findViewById(R.id.lastLatencyUnit);
        lastDetails = findViewById(R.id.lastDetails);
        emptyNote = findViewById(R.id.emptyNote);
        programsHint = findViewById(R.id.programsHint);
        displaysTiles = findViewById(R.id.displaysTiles);
        programsTiles = findViewById(R.id.programsTiles);
        appsTiles = findViewById(R.id.appsTiles);
        appsSection = findViewById(R.id.appsSection);
        findViewById(R.id.sourcesRow).setFocusable(false);
        ((View) appsTiles.getParent()).setFocusable(false);

        Focus.lift(continueTile, 1.03f, null);
        continueTile.setOnClickListener(v -> onContinue());

        updateNotice = UpdateActivity.notice(this);
        updatePill = findViewById(R.id.updatePill);
        Focus.lift(updatePill, 1.05f, null);
        updatePill.setOnClickListener(v -> {
            if (pillUpdate != null && !starting) startActivity(UpdateActivity.intent(this, pillUpdate));
        });

        chipQuit = findViewById(R.id.chipQuit);
        TextView settings = findViewById(R.id.chipSettings);
        boolean touch = TouchUi.touchOnly(this);
        TouchUi.fingerSize(updatePill, touch);
        TouchUi.fingerSize(chipQuit, touch);
        TouchUi.fingerSize(settings, touch);
        for (View chip : new View[]{chipQuit, settings}) Focus.lift(chip, 1.05f, null);
        chipQuit.setOnClickListener(v -> confirmQuit());
        settings.setOnClickListener(v -> startActivity(new Intent(this, StreamSettings.class)));

        reportNotice = new ca.pyrovision.tv.report.ReportNotice(this, continueTile);

        continueTile.requestFocus();
        updateLastSession();
    }

    @Override
    protected void onResume() {
        super.onResume();
        resumed = true;
        starting = false;
        if (!link.isPaired() && !getIntent().getBooleanExtra(EXTRA_STAY, false)) {
            startActivity(new Intent(this, PairActivity.class));
            finish();
            return;
        }
        if (ca.pyrovision.tv.stream.StreamEnd.takeRecent(android.os.SystemClock.elapsedRealtime())) {
            store.clearLastSource();
            Toast.makeText(this, R.string.pyro_pc_ended_stream, Toast.LENGTH_LONG).show();
            watchEngineAfterStream();
        }
        link.addListener(this);
        startPolling();
        updateLastSession();
        main.postDelayed(whenIdle, IDLE_MS);
        if (onResumeStart != null) {
            Runnable r = onResumeStart;
            onResumeStart = null;
            main.post(r);
            return;
        }
        if (!showPendingPairAgain() && !engineNoticeBusy() && !maybeSuggestPictureTip()) maybeShowNetNotice();
        if (reportNotice != null) reportNotice.maybeShow(() -> otherDialogShows() || showing(pairAgainDialog) || engineNoticeBusy());
        maybeAutoNetTest();
    }

    private boolean startPending() {
        return starting || streamWhenReady || onResumeStart != null || afterStreamPaired != null
                || afterEngineApplied != null;
    }

    @Override
    protected void onPause() {
        super.onPause();
        resumed = false;
        main.removeCallbacks(whenIdle);
        ca.pyrovision.tv.pyrowave.PyroProbe.disturb();
        endHomePick();
        if (reportNotice != null) reportNotice.onPause();
        dismissLaunchDialog();
        abandonTestBeforeStream();
        if (launch != null) launch.callOff();
        link.removeListener(this);
        if (managerBinder != null) managerBinder.stopPolling();
        engineWatch.disarm();
        cancelEngineRechecks();
    }

    @Override
    protected void onStop() {
        super.onStop();
        ca.pyrovision.tv.stream.StreamLeft.clear();
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        // unpaired, Home starts the check and finishes without ever pausing
        ca.pyrovision.tv.pyrowave.PyroProbe.disturb();
        cancelEngineRechecks();
        if (engineDialog != null) {
            engineDialog.dismiss();
            engineDialog = null;
        }
        dismissPairAgain();
        if (bound) unbindService(serviceConnection);
    }

    private long linkPcPolledAt = -1;
    private boolean replayingEntries;

    private void startPolling() {
        if (managerBinder == null || pairingStream || !resumed) return;
        maybeApplyEngineIdentity();
        replayingEntries = true;
        try {
            startPollingNow();
        } finally {
            replayingEntries = false;
        }
    }

    private void startPollingNow() {
        managerBinder.startPolling(new ComputerManagerListener() {
            @Override
            public void notifyComputerUpdated(ComputerDetails details) {
                runOnUiThread(() -> {
                    if (details.uuid != null && !removingPcs.contains(details.uuid)) computers.put(details.uuid, details);
                    if (!replayingEntries && MoonlightPinRelay.isLinkHost(details, store.moonlightUuid(), store.hostAddress())) {
                        linkPcPolledAt = android.os.SystemClock.elapsedRealtime();
                    }
                    dropOtherPcs();
                    updateQuitChip();
                    maybeApplyEngineIdentity();
                    maybePairStream();
                    maybeReplaceStaleHost();
                    maybeAutoNetTest();
                });
            }
        });
    }

    private boolean engineIdentityPending() {
        return applyingEngine || store.pendingEngine() != null;
    }

    private void maybeApplyEngineIdentity() {
        if (applyingEngine || managerBinder == null || isDestroyed() || !store.isPaired()) return;
        final String json = store.pendingEngine();
        if (json == null) return;
        final long now = android.os.SystemClock.elapsedRealtime();
        if (engineAppliedAt != 0 && now - engineAppliedAt < ENGINE_RETRY_MS) return;
        final ca.pyrovision.tv.link.LinkModels.EngineIdentity engine = LinkJson.engineIdentity(json);
        final String address = store.hostAddress();
        if (engine == null || address == null) {
            store.clearPendingEngine();
            return;
        }
        applyingEngine = true;
        engineAppliedAt = now;
        final ComputerManagerService.ComputerManagerBinder binder = managerBinder;
        final java.util.List<ComputerDetails> stale =
                OnePairing.staleEntries(computers.values(), engine, null, address);
        final String hostName = store.hostName();
        new Thread(() -> {
            boolean answered = false;
            boolean unusable = false;
            PairingManager.PairState pairState = null;
            try {
                ComputerDetails entry = OnePairing.entryFor(engine, address, hostName);
                for (ComputerDetails old : stale) {
                    ca.pyrovision.tv.core.LimeLog.info("Pyrovision: dropping the old entry " + old.uuid + " of " + address);
                    binder.removeComputer(old);
                }
                answered = binder.addPairedComputerBlocking(entry);
                pairState = entry.pairState;
            } catch (java.security.cert.CertificateException e) {
                ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: unusable engine certificate, pairing with the PIN: " + e);
                unusable = true;
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
            final boolean ok = answered;
            final boolean unusableIdentity = unusable;
            final PairingManager.PairState state = pairState;
            runOnUiThread(() -> {
                applyingEngine = false;
                for (ComputerDetails old : stale) computers.remove(old.uuid);
                if (!ok && !unusableIdentity && link.state() == LinkManager.State.ONLINE) engineFailures++;
                boolean giveUp = unusableIdentity || OnePairing.giveUp(engineFailures);
                if (ok || giveUp) {
                    store.clearPendingEngine();
                    engineFailures = 0;
                }
                Runnable next = afterEngineApplied;
                afterEngineApplied = null;
                if (isDestroyed()) return;
                if (ok) {
                    ca.pyrovision.tv.core.LimeLog.info("Pyrovision: PC entry made from the engine identity "
                            + engine.uniqueId + ", pair state " + state
                            + (state == PairingManager.PairState.PAIRED ? ": stream paired through the link" : ""));
                } else if (giveUp) {
                    ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: the engine identity from the link pairing didn't work; "
                            + "pairing the stream with the PIN instead");
                } else {
                    if (next != null) Toast.makeText(this, R.string.pair_pc_offline, Toast.LENGTH_SHORT).show();
                    if (resumed) main.postDelayed(this::maybeApplyEngineIdentity, ENGINE_RETRY_MS);
                    return;
                }
                maybePairStream();
                addHostPcIfMissing();
                if (next != null) {
                    if (resumed) next.run();
                    else onResumeStart = next;
                }
            });
        }, "pyro-one-pairing").start();
    }

    private ComputerDetails linkHostComputer() {
        for (ComputerDetails d : computers.values()) {
            if (MoonlightPinRelay.isLinkHost(d, store.moonlightUuid(), store.hostAddress())) return d;
        }
        return null;
    }

    private void maybeReplaceStaleHost() {
        if (managerBinder == null || pairingStream || engineIdentityPending() || !store.isPaired()
                || link.state() != LinkManager.State.ONLINE) return;
        final ComputerDetails entry = linkHostComputer();
        final String address = store.hostAddress();
        if (entry == null || address == null || entry.uuid == null
                || entry.state == ComputerDetails.State.ONLINE) return;
        final long now = android.os.SystemClock.elapsedRealtime();
        final Long last = identityProbes.get(entry.uuid);
        if (last != null && now - last < IDENTITY_PROBE_EVERY_MS) return;
        identityProbes.put(entry.uuid, now);
        final ComputerManagerService.ComputerManagerBinder binder = managerBinder;
        final String uuid = entry.uuid;
        new Thread(() -> {
            String advertised = null;
            try {
                advertised = new ca.pyrovision.tv.core.nvstream.http.NvHTTP(
                        new ComputerDetails.AddressTuple(address,
                                ca.pyrovision.tv.core.nvstream.http.NvHTTP.DEFAULT_HTTP_PORT),
                        0, binder.getUniqueId(), null,
                        ca.pyrovision.tv.core.binding.PlatformBinding.getCryptoProvider(this))
                        .getComputerDetails(false).uuid;
            } catch (Exception e) {
                ca.pyrovision.tv.core.LimeLog.info("Pyrovision: no identity from " + address + ": " + e);
            }
            ca.pyrovision.tv.link.PinnedEngine.Answer pinCheck = null;
            if (advertised != null && !advertised.equals(uuid) && entry.serverCert != null) {
                ca.pyrovision.tv.core.nvstream.http.LimelightCryptoProvider cp =
                        ca.pyrovision.tv.core.binding.PlatformBinding.getCryptoProvider(this);
                pinCheck = ca.pyrovision.tv.link.PinnedEngine.serverInfo(address,
                        entry.httpsPort > 0 ? entry.httpsPort : ca.pyrovision.tv.link.PinnedEngine.DEFAULT_HTTPS_PORT,
                        entry.serverCert,
                        ca.pyrovision.tv.link.PinnedEngine.clientKey(cp.getClientCertificate(), cp.getClientPrivateKey()),
                        binder.getUniqueId(), ca.pyrovision.tv.link.PinnedEngine.TIMEOUT_MS);
            }
            final String advertisedUuid = advertised;
            final ca.pyrovision.tv.link.PinnedEngine.Answer pinned = pinCheck;
            runOnUiThread(() -> {
                if (isDestroyed() || managerBinder != binder) return;
                ComputerDetails current = computers.get(uuid);
                boolean stale = MoonlightPinRelay.isStaleHost(link.state() == LinkManager.State.ONLINE,
                        current, advertisedUuid);
                if (stale && !MoonlightPinRelay.mayReplace(entry.serverCert != null, pinned, uuid)) {
                    ca.pyrovision.tv.core.LimeLog.info("Pyrovision: the PC at " + address + " says it is host "
                            + advertisedUuid + ", not " + uuid + ", but its TLS port "
                            + (pinned != null && pinned.result == ca.pyrovision.tv.link.PinnedEngine.Result.PROVEN
                            ? "still shows the paired certificate and pairing" : "doesn't answer") + ": keeping the entry");
                    if (resumed) main.postDelayed(this::maybeReplaceStaleHost, IDENTITY_PROBE_EVERY_MS);
                    return;
                }
                if (!stale) {
                    if (advertisedUuid == null && resumed) {
                        main.postDelayed(this::maybeReplaceStaleHost, IDENTITY_PROBE_EVERY_MS);
                    }
                    return;
                }
                ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: the PC at " + address + " is now host "
                        + advertisedUuid + ", not " + uuid + ": replacing the stored entry");
                computers.remove(uuid);
                if (uuid.equals(store.moonlightUuid())) store.setMoonlightUuid(null);
                identityProbes.remove(uuid);
                new Thread(() -> {
                    binder.removeComputer(current);
                    runOnUiThread(() -> {
                        if (isDestroyed()) return;
                        pairStreamWanted = true;
                        addedPc = false;
                        addHostPcIfMissing();
                    });
                }, "pyro-replace-pc").start();
            });
        }, "pyro-identity").start();
    }

    private void maybePairStream() {
        if (!pairStreamWanted || pairingStream || managerBinder == null || !store.isPaired()) return;
        if (engineIdentityPending()) return;
        ComputerDetails pc = linkHostComputer();
        if (pc == null || pc.state != ComputerDetails.State.ONLINE) return;
        if (pc.pairState == PairingManager.PairState.PAIRED) {
            pairStreamWanted = false;
            return;
        }
        pairStreamWanted = false;
        pairStream(pc, null);
    }

    private void addHostPcIfMissing() {
        if (!pairStreamWanted || addedPc || managerBinder == null || linkHostComputer() != null) return;
        if (engineIdentityPending()) return;
        final String address = store.hostAddress();
        if (address == null) return;
        addedPc = true;
        final ComputerManagerService.ComputerManagerBinder binder = managerBinder;
        new Thread(() -> {
            ComputerDetails details = new ComputerDetails();
            details.manualAddress = new ComputerDetails.AddressTuple(address,
                    ca.pyrovision.tv.core.nvstream.http.NvHTTP.DEFAULT_HTTP_PORT);
            try {
                if (!binder.addComputerBlocking(details)) {
                    ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: couldn't add the PC at " + address);
                }
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
        }, "pyro-add-pc").start();
    }

    private void pairStream(ComputerDetails pc, Runnable onPaired) {
        if (pairingStream) {
            if (onPaired != null) afterStreamPaired = onPaired;
            return;
        }
        if (managerBinder == null) return;
        pairingStream = true;
        afterStreamPaired = onPaired;
        String name = store.isPaired() ? store.hostName() : pc.name;
        Toast.makeText(this, getString(R.string.pyro_pairing_stream, name), Toast.LENGTH_SHORT).show();
        MoonlightPairing.pair(this, pc, managerBinder, (paired, message) -> {
            pairingStream = false;
            Runnable next = afterStreamPaired;
            afterStreamPaired = null;
            if (resumed) startPolling();
            if (paired) {
                Toast.makeText(this, getString(R.string.pyro_stream_paired, name), Toast.LENGTH_SHORT).show();
                if (next != null) {
                    if (resumed) next.run();
                    else onResumeStart = next;
                }
            } else if (message != null) {
                Toast.makeText(this, message, Toast.LENGTH_LONG).show();
            }
        });
    }

    @Override
    public void onLinkState(LinkManager.State state) {
        if (state == LinkManager.State.ONLINE) {
            maybeApplyEngineIdentity();
            maybeReplaceStaleHost();
        }
        HomePick pick = homePick;
        if (pick != null) {
            onPicked(pick, pick.link(state == LinkManager.State.ONLINE, unreachable()), null);
        }
        if (hostName == null) return;
        hostName.setText(store.isPaired() ? store.hostName() : getString(R.string.pyro_pair_pc));
        int dot;
        String text;
        switch (state) {
            case ONLINE:
                dot = getColor(R.color.pyro_green);
                text = getString(R.string.pyro_online);
                Status s = link.lastStatus();
                ca.pyrovision.tv.link.EngineState engine = ca.pyrovision.tv.link.EngineState.of(s);
                if (engine == ca.pyrovision.tv.link.EngineState.RESTARTING) {
                    dot = getColor(R.color.pyro_amber);
                    text = getString(R.string.pyro_engine_restarting);
                } else if (engine.down()) {
                    dot = getColor(R.color.pyro_red);
                    text = getString(engine == ca.pyrovision.tv.link.EngineState.STOPPED
                            ? R.string.pyro_engine_stopped : R.string.pyro_engine_unreachable);
                } else if (s != null && s.hasHostLatency()) {
                    text = getString(R.string.pyro_online_host, LatencyGrade.format(s.hostAvgMs));
                }
                break;
            case CONNECTING:
                dot = getColor(R.color.pyro_amber);
                text = getString(R.string.pyro_connecting);
                break;
            case UNPAIRED:
                dot = getColor(R.color.pyro_text_faint);
                text = "";
                break;
            default:
                dot = getColor(R.color.pyro_red);
                text = getString(R.string.pyro_offline);
        }
        if (state == LinkManager.State.ONLINE) maybeSayEngineStopped(ca.pyrovision.tv.link.EngineState.of(link.lastStatus()));
        hostDot.setBackgroundTintList(ColorStateList.valueOf(dot));
        if (state == LinkManager.State.ONLINE && netStatus != null) text = text + " · " + netStatus;
        hostState.setText(text);
        updateContinue();
        updateQuitChip();
        updateUpdatePill();
        showEmptyNote();
    }

    private final ca.pyrovision.tv.stream.EngineDownWatch engineWatch = new ca.pyrovision.tv.stream.EngineDownWatch();
    private static final long[] ENGINE_RECHECK_MS = {1500, 4000, 8000, 13000};
    private final Runnable engineConfirm = () -> {
        if (resumed && engineWatch.armed()) link.refresh();
    };
    private AlertDialog engineDialog;

    private void watchEngineAfterStream() {
        engineWatch.arm(android.os.SystemClock.elapsedRealtime());
        cancelEngineRechecks();
        link.refresh();
        for (long delay : ENGINE_RECHECK_MS) main.postDelayed(engineConfirm, delay);
    }

    private void cancelEngineRechecks() {
        main.removeCallbacks(engineConfirm);
    }

    private void maybeSayEngineStopped(ca.pyrovision.tv.link.EngineState engine) {
        if (!engineWatch.armed()) return;
        ca.pyrovision.tv.stream.EngineDownWatch.Verdict v = engineWatch.onState(engine, link.lastStatusAt());
        if (!engineWatch.armed()) cancelEngineRechecks();
        if (v == ca.pyrovision.tv.stream.EngineDownWatch.Verdict.CONFIRM_LATER) {
            main.postDelayed(engineConfirm, ca.pyrovision.tv.stream.EngineDownWatch.CONFIRM_MS + 500);
            return;
        }
        if (v != ca.pyrovision.tv.stream.EngineDownWatch.Verdict.SAY || !resumed || isFinishing()) return;
        engineDialog = PyroDialogs.show(new AlertDialog.Builder(this)
                .setTitle(R.string.pyro_stream_engine_stopped_title)
                .setMessage(engine == ca.pyrovision.tv.link.EngineState.STOPPED
                        ? R.string.pyro_stream_engine_stopped_msg : R.string.pyro_stream_engine_unreachable_msg)
                .setPositiveButton(R.string.pyro_ok, null)
                .setOnDismissListener(d -> showPendingPairAgain()));
    }

    private boolean engineNoticeBusy() {
        return engineWatch.watching(android.os.SystemClock.elapsedRealtime())
                || engineDialog != null && engineDialog.isShowing();
    }

    private void updateUpdatePill() {
        if (updatePill == null) return;
        TvUpdate u = starting ? null : updateNotice.shown(link.lastStatus());
        pillUpdate = u;
        if (u == null) {
            if (updatePill.hasFocus()) continueTile.requestFocus();
            updatePill.setVisibility(View.GONE);
            return;
        }
        updatePill.setText(R.string.pyro_update_available);
        updatePill.setVisibility(View.VISIBLE);
    }

    private AlertDialog pairAgainDialog;
    private long pairAgainShownAt = -1;
    private AlertDialog tipOrNotice;
    private boolean tipQueued;

    private static boolean showing(AlertDialog d) {
        return d != null && d.isShowing();
    }

    private boolean otherDialogShows() {
        return tipQueued || showing(tipOrNotice) || showing(engineDialog) || showing(launchDialog)
                || showing(testBeforeStreamDialog)
                || reportNotice != null && showing(reportNotice.dialog());
    }

    private boolean showPendingPairAgain() {
        if (!link.pairAgainPending() || !onPairAgain()) return false;
        link.pairAgainShown();
        return true;
    }

    @Override
    public boolean onPairAgain() {
        if (!resumed || isFinishing() || !store.isPaired()) return false;
        if (showing(pairAgainDialog)) return true;
        if (otherDialogShows()) return false;
        pairAgainShownAt = android.os.SystemClock.elapsedRealtime();
        pairAgainDialog = PyroDialogs.show(new AlertDialog.Builder(this)
                .setTitle(getString(R.string.pyro_pair_again_title, store.hostName()))
                .setMessage(getString(link.pairAgainMoved() ? R.string.pyro_pair_again_moved_msg
                        : R.string.pyro_pair_again_msg, store.hostName()))
                .setPositiveButton(R.string.pyro_pair_again, (d, w) -> {
                    endHomePick();
                    // A pinned pairing stays until a v2 pairing replaces it, so this prompt can't downgrade it.
                    if (store.pairAgainForgetsFirst()) link.forgetByUser("user Pair again");
                    openPairing();
                    finish();
                })
                .setNegativeButton(R.string.pyro_pair_cancel, null));
        return true;
    }

    private void dismissPairAgain() {
        if (pairAgainDialog != null && pairAgainDialog.isShowing()) pairAgainDialog.dismiss();
        pairAgainDialog = null;
    }

    @Override
    public void onStatus(Status status) {
        if (link.lastStatusAt() > pairAgainShownAt) dismissPairAgain();
        onLinkState(link.state());
        maybeAutoNetTest();
    }

    @Override
    public void onSources(Sources sources) {
        if (displaysTiles == null) return;
        fillTiles(sources);
        fillApps(sources);
        updateContinue();
    }

    @Override
    public void onLaunchChanged(LaunchTracker launch) {
        renderLaunch(launch);
    }

    @Override
    public void onSourceChanged(SourceRef source, boolean live) {
        if (live) {
            SourceRef remember = link.lastSources().rememberable(source);
            String name = ca.pyrovision.tv.stream.PcScreen.remembered(remember)
                    ? link.lastSources().nameOf(remember) : null;
            if (name != null) store.setLastSource(remember, name);
        }
        updateContinue();
    }

    private ca.pyrovision.tv.stream.StreamMode continueMode(Status s) {
        PreferenceConfiguration prefs = PreferenceConfiguration.readPreferences(this);
        ca.pyrovision.tv.stream.StreamMode settings = new ca.pyrovision.tv.stream.StreamMode(prefs.width,
                prefs.height, prefs.fps, PreferenceConfiguration.PYROVISION_WIFI_BITRATE_KBPS);
        ca.pyrovision.tv.stream.StreamMode live = s != null && s.streaming
                ? ca.pyrovision.tv.stream.StreamMode.ofSessions(s.sessions) : null;
        int mode = store.bitrateMode();
        return ca.pyrovision.tv.stream.StreamMode.forContinue(live, store.lastMode(), settings,
                mode == LinkStore.BITRATE_AUTO ? 0 : mode);
    }

    private void updateContinue() {
        if (continueTitle == null) return;
        Status s = link.lastStatus();
        Sources sources = link.lastSources();
        ca.pyrovision.tv.stream.StreamMode m = continueMode(s);
        String res = m.resolutionLabel();
        String rate = m.bitrateLabel();
        if (joins()) {
            String name = sources.nameOf(s.source);
            continueLabel.setText(R.string.pyro_resume);
            continueTitle.setText(name != null ? name : getString(R.string.pyro_desktop));
            continueMeta.setText(getString(R.string.pyro_resume_meta, res, rate));
            return;
        }
        SourceRef last = store.lastSource();
        if (!ca.pyrovision.tv.stream.PcScreen.remembered(last)) last = null;
        String lastName = last != null ? sources.nameOf(last) : null;
        if (lastName == null && last != null) lastName = store.lastSourceName();
        continueLabel.setText(R.string.pyro_continue);
        if (lastName != null) {
            continueTitle.setText(lastName);
            continueMeta.setText(getString(R.string.pyro_continue_meta, res, rate));
        } else {
            continueTitle.setText(R.string.pyro_desktop);
            continueMeta.setText(getString(R.string.pyro_first_meta, res, rate));
        }
    }

    private void updateLastSession() {
        if (lastLatency == null) return;
        float total = store.lastTotal();
        LatencyGrade g = LatencyGrade.of(total);
        if (Float.isNaN(total)) {
            lastLatency.setText("–");
            lastLatency.setTextColor(getColor(R.color.pyro_text_soft));
            lastDetails.setText(R.string.pyro_no_session_yet);
            return;
        }
        lastLatency.setText(LatencyGrade.format(total));
        lastLatency.setTextColor(g.textColor);
        lastLatencyUnit.setText(getString(R.string.pyro_ms) + "  " + g.label);
        lastDetails.setText(getString(R.string.pyro_details, LatencyGrade.format(store.lastHost()),
                getString(NetworkKey.legName(store.lastTransport())),
                LatencyGrade.format(store.lastNet()), LatencyGrade.format(store.lastDecode())));
    }

    private void fillTiles(Sources sources) {
        View focused = getCurrentFocus();
        Object focusedTag = focused != null ? focused.getTag() : null;

        displaysTiles.removeAllViews();
        programsTiles.removeAllViews();
        LayoutInflater inf = getLayoutInflater();

        for (Display d : sources.displays) {
            String what = d.model != null && !d.model.isEmpty() ? d.model : d.connector;
            String meta = what != null && !what.isEmpty()
                    ? String.format(Locale.US, "%s · %dp", what, d.height)
                    : String.format(Locale.US, "%dx%d", d.width, d.height);
            addTile(inf, displaysTiles, d.ref(), d.name, meta, d.active, d.thumbnail);
        }
        for (Program p : sources.programs) {
            String meta = p.title != null && !p.title.isEmpty() && !p.title.equalsIgnoreCase(p.name)
                    ? p.title
                    : getString(p.active ? R.string.pyro_active : R.string.pyro_running);
            addTile(inf, programsTiles, p.ref(), p.name, meta, p.active, p.thumbnail);
        }

        String screen = sources.screen != null ? sources.screen.height + "p" : "1080p";
        programsHint.setText(getString(R.string.pyro_programs_hint, screen));
        boolean noDisplays = displaysTiles.getChildCount() == 0;
        findViewById(R.id.displaysSection).setVisibility(noDisplays ? View.GONE : View.VISIBLE);
        findViewById(R.id.sourcesDivider).setVisibility(
                noDisplays || sources.programs.isEmpty() ? View.GONE : View.VISIBLE);
        findViewById(R.id.programsSection).setVisibility(sources.programs.isEmpty() ? View.GONE : View.VISIBLE);

        noSources = noDisplays && sources.programs.isEmpty();
        showEmptyNote();

        if (focusedTag instanceof SourceRef && !((SourceRef) focusedTag).isApp()) {
            View again = findTile((SourceRef) focusedTag);
            if (again != null) again.requestFocus();
            else continueTile.requestFocus();
        }
    }

    private void showEmptyNote() {
        int note = HomeNote.emptyNote(link.state(), noSources, link.sourcesKnown(), link.refused());
        emptyNote.setVisibility(note == 0 ? View.GONE : View.VISIBLE);
        if (note != 0) emptyNote.setText(getString(note, store.hostName()));
    }

    private View findTile(SourceRef ref) {
        for (ViewGroup g : new ViewGroup[]{displaysTiles, programsTiles}) {
            for (int i = 0; i < g.getChildCount(); i++) {
                if (ref.equals(g.getChildAt(i).getTag())) return g.getChildAt(i);
            }
        }
        return null;
    }

    private void addTile(LayoutInflater inf, ViewGroup parent, SourceRef ref, String name, String meta,
                         boolean active, String thumbnail) {
        View tile = inf.inflate(R.layout.pyro_source_tile, parent, false);
        tile.setTag(ref);
        ((TextView) tile.findViewById(R.id.tileTitle)).setText(name);
        ((TextView) tile.findViewById(R.id.tileMeta)).setText(meta);
        tile.findViewById(R.id.tileActive).setVisibility(active ? View.VISIBLE : View.GONE);
        Focus.lift(tile);
        tile.setOnClickListener(v -> choose(ref, name));
        parent.addView(tile);

        if (thumbnail != null) {
            final ImageView img = tile.findViewById(R.id.tileThumb);
            final View scrim = tile.findViewById(R.id.tileScrim);
            Focus.roundCorners(img, 13);
            Focus.roundCorners(scrim, 13);
            link.thumbnail(thumbnail, new LinkManager.Callback<Bitmap>() {
                @Override
                public void onResult(Bitmap b) {
                    if (b == null || tile.getParent() == null) return;
                    img.setImageBitmap(b);
                    img.setVisibility(View.VISIBLE);
                    scrim.setVisibility(View.VISIBLE);
                }
            });
        }
    }

    private ComputerDetails streamComputer() {
        return PyroStream.findComputer(computers.values(), store);
    }

    private boolean streaming() {
        Status s = link.lastStatus();
        return s != null && s.streaming && link.state() == LinkManager.State.ONLINE;
    }

    private boolean joins() {
        Status s = link.lastStatus();
        ComputerDetails pc = streamComputer();
        return HomePick.joins(s != null && s.streaming, link.state(),
                pc != null && pc.state == ComputerDetails.State.ONLINE && pc.runningGameId != 0);
    }

    private void onContinue() {
        Status s = link.lastStatus();
        SourceRef from = HomePick.continueSource(store.lastSource(), link.state() == LinkManager.State.ONLINE,
                link.lastSources());
        switch (HomePick.onContinue(joins(), store.lastSource(), from)) {
            case JOIN:
                startStream(null, null, s.source != null ? s.source.kind : null);
                break;
            case PICK:
                String name = link.lastSources().nameOf(from);
                choose(from, name != null ? name : store.lastSourceName());
                break;
            case SHOW:
                startStream(from, link.lastSources().nameOf(from), from.kind);
                break;
            default:
                startStream(null, null, ca.pyrovision.tv.link.LinkModels.KIND_DISPLAY);
                break;
        }
    }

    private Toast startingToast;

    private void choose(SourceRef ref, String name) {
        if (starting) {
            if (startingToast != null) startingToast.cancel();
            startingToast = Toast.makeText(this, R.string.pyro_stream_already_starting, Toast.LENGTH_SHORT);
            startingToast.show();
            return;
        }
        if (ref.isApp()) {
            chooseApp(ref.id, name);
            return;
        }
        if (HomePick.waits(ref)) {
            streamOncePicked(ref, name);
            return;
        }
        store.setLastSource(ref, name);
        Status s = link.lastStatus();
        if (!ca.pyrovision.tv.stream.PcScreen.selectOnceStreaming(ref, streaming())) {
            link.select(ref, store.selectHint(s), new LinkManager.Callback<SelectResult>() {
                @Override
                public void onResult(SelectResult result) {
                }

                @Override
                public void onError(Exception e) {
                    Toast.makeText(HomeActivity.this, getString(R.string.pyro_status_failed, name),
                            Toast.LENGTH_SHORT).show();
                }
            });
            startStream(null, null, ref.kind);
        } else {
            startStream(ref, name, ref.kind);
        }
    }

    private void streamOncePicked(SourceRef ref, String name) {
        if (homePick != null && homePick.ref.equals(ref)) return;
        endHomePick();
        HomePick pick = new HomePick(ref, name, link.state() == LinkManager.State.ONLINE);
        homePick = pick;
        homePickToast = Toast.makeText(this, getString(R.string.pyro_status_switching, name), Toast.LENGTH_SHORT);
        homePickToast.show();
        main.postDelayed(() -> onPicked(pick, pick.late(unreachable()), null), HomePick.WAIT_MS);
        link.select(ref, store.selectHint(link.lastStatus()), pick::wanted, new LinkManager.Callback<SelectResult>() {
            @Override
            public void onResult(SelectResult result) {
                onPicked(pick, pick.accepted(), null);
            }

            @Override
            public void onError(Exception e) {
                Status s = link.lastStatus();
                onPicked(pick, pick.failed(e, s != null && s.engineMakesScreen), e.getMessage());
            }
        });
    }

    private HomePick.Answer unreachable() {
        return HomePick.unreachable(link.state(), link.otherKey());
    }

    private void endHomePick() {
        if (homePick != null) homePick.drop();
        homePick = null;
        if (homePickToast != null) homePickToast.cancel();
        homePickToast = null;
    }

    private void onPicked(HomePick pick, HomePick.Answer answer, String why) {
        if (answer == null || homePick != pick) return;
        endHomePick();
        if (!resumed) return;
        pick.deliver(answer, why, new HomePick.Home() {
            @Override
            public void start(SourceRef pending, String pendingName) {
                store.setLastSource(pick.ref, pick.name);
                startStream(pending, pendingName, pick.ref.kind);
            }

            @Override
            public void tell(HomePick.Answer answer, String why) {
                tellPickFailed(pick, answer, why);
            }
        });
    }

    private void tellPickFailed(HomePick pick, HomePick.Answer answer, String why) {
        String msg = answer == HomePick.Answer.NO_HOST ? noHostText()
                : HomePick.text(answer) != 0 ? getString(HomePick.text(answer))
                : answer == HomePick.Answer.LATE || why == null || why.isEmpty()
                ? getString(R.string.pyro_link_error_late) : why;
        dismissLaunchDialog();
        launchDialogPhase = LaunchTracker.Phase.FAILED;
        launchDialog = PyroDialogs.cantOpen(this, getString(R.string.pyro_status_failed, pick.name), msg,
                () -> choose(pick.ref, pick.name), this::showMonitor);
    }

    private void showMonitor() {
        SourceRef monitor = HomePick.monitor(link.state() == LinkManager.State.ONLINE, link.lastSources());
        startStream(monitor, monitor != null ? link.lastSources().nameOf(monitor) : null,
                ca.pyrovision.tv.link.LinkModels.KIND_DISPLAY);
    }

    private String noHostText() {
        ComputerDetails pc = streamComputer();
        return getString(HomePick.noHostText(pc != null && pc.state == ComputerDetails.State.ONLINE));
    }

    private void startStream(SourceRef pending, String pendingName, String kind) {
        endHomePick();
        if (starting) return;
        NetTestRunner.cancelRunning();
        if (engineIdentityPending()) {
            afterEngineApplied = () -> startStream(pending, pendingName, kind);
            engineAppliedAt = 0;
            maybeApplyEngineIdentity();
            return;
        }
        if (pairingStream) {
            afterStreamPaired = () -> startStream(pending, pendingName, kind);
            return;
        }
        ComputerDetails pc = streamComputer();
        if (pc != null && pc.pairState != PairingManager.PairState.PAIRED
                && pc.state == ComputerDetails.State.ONLINE && managerBinder != null
                && MoonlightPinRelay.isLinkHost(pc, store.moonlightUuid(), store.hostAddress())) {
            pairStream(pc, () -> startStream(pending, pendingName, kind));
            return;
        }
        if (pc == null || pc.pairState != PairingManager.PairState.PAIRED) {
            switch (PyroStream.notReady(link.state(), pc)) {
                case PC_OFF:
                    PyroDialogs.show(new AlertDialog.Builder(this)
                            .setTitle(getString(R.string.pyro_pc_offline_title, store.hostName()))
                            .setMessage(R.string.pyro_pc_offline_msg)
                            .setPositiveButton(R.string.pyro_ok, null));
                    break;
                case CONNECTING:
                case STREAM_OFFLINE:
                    Toast.makeText(this, PyroStream.notReadyMessage(link.state(), link.lastStatus()),
                            Toast.LENGTH_LONG).show();
                    break;
                default:
                    PyroDialogs.show(new AlertDialog.Builder(this)
                            .setTitle(R.string.pyro_need_stream_pair_title)
                            .setMessage(R.string.pyro_need_stream_pair_msg)
                            .setPositiveButton(R.string.pyro_ok, null));
                    break;
            }
            return;
        }
        if (managerBinder == null) return;
        if (testBeforeStream(pc, () -> startStream(pending, pendingName, kind))) return;
        starting = true;
        updateUpdatePill();
        launch = PyroStream.start(this, pc, managerBinder, pending, pendingName, kind, (started, error) -> {
            if (started) return;
            starting = false;
            updateUpdatePill();
            if (error != null) Toast.makeText(this, error, Toast.LENGTH_LONG).show();
        });
    }

    private static final java.util.Set<String> testedBeforeStream = new java.util.HashSet<>();
    private NetTestRunner testBeforeStream;
    private AlertDialog testBeforeStreamDialog;
    private boolean testBeforeStreamAbandoned;

    private boolean testBeforeStream(ComputerDetails pc, Runnable then) {
        NetworkState net = NetworkState.read(this);
        boolean wired = net.ethernet && !net.wifi && !net.vpn && !net.cellular;
        if (!wired) return false;
        String key = NetTestRunner.networkKey(this, net, pc, store.hostAddress());
        boolean due = NetTestRunner.store(this).due(key, net.network, net.iface, pc.uuid, System.currentTimeMillis());
        if (!ca.pyrovision.tv.stream.LinkAnnouncement.testBeforeStream(wired,
                ca.pyrovision.tv.stream.LinkAnnouncement.adapterMbps(net.iface), due, testedBeforeStream.contains(key))) {
            return false;
        }
        testedBeforeStream.add(key);
        testBeforeStreamAbandoned = false;
        NetTestRunner r = NetTestRunner.start(this, pc, true, new NetTestRunner.Listener() {
            @Override
            public void onStep(int mbps, int index) {
                if (testBeforeStreamDialog != null && testBeforeStreamDialog.isShowing()) {
                    testBeforeStreamDialog.setMessage(getString(R.string.pyro_net_test_before_stream_step, mbps));
                }
            }

            @Override
            public void onDone(NetTestRunner.Done done) {
                testBeforeStream = null;
                starting = false;
                updateUpdatePill();
                if (testBeforeStreamDialog != null) {
                    testBeforeStreamDialog.dismiss();
                    testBeforeStreamDialog = null;
                }
                ca.pyrovision.tv.core.LimeLog.info("Pyrovision: network test before the first stream on " + key + ": "
                        + (done.result != null ? done.result : String.valueOf(done.failure))
                        + (testBeforeStreamAbandoned ? " (stream called off)" : ""));
                if (testBeforeStreamAbandoned || !resumed || isFinishing()) return;
                then.run();
            }
        });
        if (r == null) return false;
        testBeforeStream = r;
        starting = true;
        updateUpdatePill();
        testBeforeStreamDialog = PyroDialogs.show(new AlertDialog.Builder(this, R.style.PyroDialog)
                .setTitle(R.string.pyro_net_test_before_stream_title)
                .setMessage(R.string.pyro_net_test_before_stream)
                .setPositiveButton(R.string.pyro_net_test_skip, (d, w) -> r.cancel())
                .setNegativeButton(R.string.pyro_pair_cancel, (d, w) -> abandonTestBeforeStream())
                .setOnCancelListener(d -> abandonTestBeforeStream()));
        return true;
    }

    private void abandonTestBeforeStream() {
        if (testBeforeStream == null) return;
        testBeforeStreamAbandoned = true;
        testedBeforeStream.clear();
        testBeforeStream.cancel();
        if (testBeforeStreamDialog != null) {
            testBeforeStreamDialog.dismiss();
            testBeforeStreamDialog = null;
        }
    }

    private void fillApps(Sources sources) {
        View focused = getCurrentFocus();
        Object focusedTag = focused != null ? focused.getTag() : null;
        appsTiles.removeAllViews();
        LayoutInflater inf = getLayoutInflater();
        for (App a : sources.apps) {
            View tile = inf.inflate(R.layout.pyro_app_tile, appsTiles, false);
            tile.setTag(a.ref());
            ((TextView) tile.findViewById(R.id.appName)).setText(a.name);
            int dot = a.isRunning() ? R.color.pyro_green : a.isStarting() ? R.color.pyro_amber : R.color.pyro_text_disabled;
            tile.findViewById(R.id.appState).setBackgroundTintList(ColorStateList.valueOf(getColor(dot)));
            tile.setContentDescription(a.name + ", " + getString(a.isRunning() ? R.string.pyro_app_running
                    : a.isStarting() ? R.string.pyro_app_starting : R.string.pyro_app_stopped));
            Focus.lift(tile);
            tile.setOnClickListener(v -> chooseApp(a.id, a.name));
            appsTiles.addView(tile);
            if (a.icon != null) {
                final ImageView img = tile.findViewById(R.id.appIcon);
                link.thumbnail(a.icon, new LinkManager.Callback<Bitmap>() {
                    @Override
                    public void onResult(Bitmap b) {
                        if (b == null || tile.getParent() == null) return;
                        img.setImageBitmap(b);
                    }
                });
            }
            if (a.ref().equals(focusedTag)) tile.requestFocus();
        }
        appsSection.setVisibility(sources.apps.isEmpty() ? View.GONE : View.VISIBLE);
        if (focusedTag instanceof SourceRef && ((SourceRef) focusedTag).isApp()
                && sources.app(((SourceRef) focusedTag).id) == null) {
            continueTile.requestFocus();
        }
    }

    private void chooseApp(String id, String name) {
        if (link.launches().busy() && id.equals(link.launches().appId())) {
            renderLaunch(link.launches());
            return;
        }
        store.setLastSource(new SourceRef(ca.pyrovision.tv.link.LinkModels.KIND_APP, id), name);
        endHomePick();
        streamWhenReady = true;
        link.selectApp(id, name, store.selectHint(link.lastStatus()), null);
    }

    private void renderLaunch(LaunchTracker t) {
        if (!resumed) return;
        LaunchTracker.Phase phase = t.phase();
        switch (phase) {
            case SELECTING:
            case STARTING: {
                String text = t.elapsedS() > 0
                        ? getString(R.string.pyro_launch_starting_s, t.name(), (int) t.elapsedS())
                        : getString(R.string.pyro_launch_starting, t.name());
                if (launchDialog != null && launchDialogPhase == LaunchTracker.Phase.STARTING) {
                    launchDialog.setTitle(text);
                    return;
                }
                dismissLaunchDialog();
                if (!streamWhenReady) return;
                launchDialogPhase = LaunchTracker.Phase.STARTING;
                launchDialog = PyroDialogs.show(new AlertDialog.Builder(this)
                        .setTitle(text)
                        .setMessage(R.string.pyro_launch_wait)
                        .setNegativeButton(R.string.pyro_launch_hide, (d, w) -> streamWhenReady = false)
                        .setOnCancelListener(d -> streamWhenReady = false));
                break;
            }
            case READY:
                dismissLaunchDialog();
                link.clearLaunch();
                if (streamWhenReady) {
                    streamWhenReady = false;
                    startStream(null, null, ca.pyrovision.tv.link.LinkModels.KIND_APP);
                }
                break;
            case FAILED: {
                dismissLaunchDialog();
                final String id = t.appId();
                final String name = t.name();
                String msg = t.miss() == SourcePick.Miss.NO_HOST ? noHostText()
                        : t.miss() != SourcePick.Miss.NONE ? getString(t.miss().text)
                        : t.message() != null && !t.message().isEmpty() ? t.message()
                        : link.lastSources().app(id) == null ? getString(R.string.pyro_launch_gone)
                        : getString(R.string.pyro_launch_failed_default);
                streamWhenReady = false;
                link.clearLaunch();
                launchDialogPhase = LaunchTracker.Phase.FAILED;
                launchDialog = PyroDialogs.cantOpen(this, getString(R.string.pyro_launch_failed_title, name), msg,
                        () -> chooseApp(id, name), this::showMonitor);
                break;
            }
            default:
                if (launchDialogPhase == LaunchTracker.Phase.STARTING) dismissLaunchDialog();
                break;
        }
    }

    private void dismissLaunchDialog() {
        if (launchDialog != null) {
            launchDialog.setOnCancelListener(null);
            launchDialog.dismiss();
        }
        launchDialog = null;
        launchDialogPhase = null;
    }

    private PyroStream.QuitVia quitVia() {
        Status s = link.lastStatus();
        boolean online = link.state() == LinkManager.State.ONLINE;
        boolean streaming = s != null && s.streaming;
        ComputerDetails pc = linkHostComputer();
        if (pc != null && pc.state == ComputerDetails.State.ONLINE) {
            ca.pyrovision.tv.stream.StreamLeft.observe(pc.runningGameId, linkPcPolledAt, streaming,
                    online ? link.lastStatusAt() : -1);
        }
        return PyroStream.quitVia(online, streaming, pc, pc != null
                && ca.pyrovision.tv.stream.StreamLeft.leftHere(pc.runningGameId, android.os.SystemClock.elapsedRealtime()));
    }

    private void updateQuitChip() {
        if (chipQuit == null) return;
        PyroStream.QuitVia via = quitVia();
        boolean show = via != PyroStream.QuitVia.NONE;
        if (!show && chipQuit.hasFocus()) continueTile.requestFocus();
        if (show) ((TextView) chipQuit).setText(via == PyroStream.QuitVia.ENGINE
                ? R.string.pyro_quit_app : R.string.pyro_menu_quit);
        chipQuit.setVisibility(show ? View.VISIBLE : View.GONE);
    }

    private void confirmQuit() {
        final PyroStream.QuitVia offered = quitVia();
        if (offered == PyroStream.QuitVia.NONE) {
            updateQuitChip();
            return;
        }
        boolean appOnly = offered == PyroStream.QuitVia.ENGINE;
        AlertDialog d = PyroDialogs.show(new AlertDialog.Builder(this)
                .setTitle(appOnly ? R.string.pyro_quit_app_title : R.string.pyro_quit_title)
                .setMessage(getString(appOnly ? R.string.pyro_quit_app_msg : R.string.pyro_quit_msg, store.hostName()))
                .setPositiveButton(appOnly ? R.string.pyro_quit_app : R.string.pyro_menu_quit, (dd, w) -> quit(offered))
                .setNegativeButton(R.string.pyro_pair_cancel, null));
        View cancel = d.getButton(AlertDialog.BUTTON_NEGATIVE);
        if (cancel != null) cancel.requestFocus();
    }

    private void quit(PyroStream.QuitVia offered) {
        PyroStream.QuitVia via = PyroStream.onConfirm(offered, quitVia());
        if (via == PyroStream.QuitVia.NONE) {
            ca.pyrovision.tv.core.LimeLog.info("Pyrovision: End " + offered + " no longer applies; nothing ended");
            updateQuitChip();
            link.refresh();
            return;
        }
        if (via == PyroStream.QuitVia.ENGINE) {
            quitLeftApp();
            return;
        }
        link.quit(true, new LinkManager.Callback<Void>() {
                    @Override
                    public void onResult(Void result) {
                        Toast.makeText(HomeActivity.this, R.string.pyro_quit_done, Toast.LENGTH_SHORT).show();
                        link.refresh();
                    }

                    @Override
                    public void onError(Exception e) {
                        ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: End stream failed: " + e);
                        Toast.makeText(HomeActivity.this, PyroStream.quitFailure(e), Toast.LENGTH_LONG).show();
                        link.refresh();
                    }
                });
    }

    private void quitLeftApp() {
        final ComputerDetails pc = linkHostComputer();
        final ComputerManagerService.ComputerManagerBinder binder = managerBinder;
        if (pc == null || binder == null) {
            Toast.makeText(this, R.string.pyro_quit_left_app_failed, Toast.LENGTH_LONG).show();
            return;
        }
        final ca.pyrovision.tv.link.LinkClient hostClient = link.client();
        final android.content.Context app = getApplicationContext();
        new Thread(() -> {
            ca.pyrovision.tv.stream.StreamLeft.Check check = null;
            Boolean streamLive = null;
            Boolean quit = null;
            try {
                ca.pyrovision.tv.core.nvstream.http.NvHTTP http = new ca.pyrovision.tv.core.nvstream.http.NvHTTP(
                        ca.pyrovision.tv.core.utils.ServerHelper.getCurrentAddressFromComputer(pc),
                        pc.httpsPort, binder.getUniqueId(), pc.serverCert,
                        ca.pyrovision.tv.core.binding.PlatformBinding.getCryptoProvider(app));
                int current = http.getCurrentGame(http.getServerInfo(true));
                check = ca.pyrovision.tv.stream.StreamLeft.check(current, android.os.SystemClock.elapsedRealtime());
                if (check == ca.pyrovision.tv.stream.StreamLeft.Check.OURS && hostClient != null) {
                    streamLive = hostClient.status().streaming;
                    if (!streamLive) quit = http.quitApp();
                }
            } catch (Exception e) {
                ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: ending the app left running failed: " + e);
            }
            final ca.pyrovision.tv.stream.StreamLeft.QuitResult result = check == null
                    ? ca.pyrovision.tv.stream.StreamLeft.QuitResult.FAILED
                    : ca.pyrovision.tv.stream.StreamLeft.result(check, streamLive, quit);
            if (result == ca.pyrovision.tv.stream.StreamLeft.QuitResult.NOT_OURS) {
                ca.pyrovision.tv.core.LimeLog.info("Pyrovision: the PC's app isn't the one this TV left any more"
                        + " (another app, or a stream is live): not ending it");
            }
            runOnUiThread(() -> {
                if (result.forget) ca.pyrovision.tv.stream.StreamLeft.clear();
                if (result.clearsContinue()) store.clearLastSource();
                if (isDestroyed()) return;
                updateContinue();
                updateQuitChip();
                int text;
                switch (result) {
                    case ENDED: text = R.string.pyro_quit_app_done; break;
                    case GONE: text = R.string.pyro_quit_app_gone; break;
                    default: text = R.string.pyro_quit_left_app_failed; break;
                }
                Toast.makeText(this, text, Toast.LENGTH_LONG).show();
                link.refresh();
            });
        }, "pyro-quit-app").start();
    }

    private final java.util.Set<String> removingPcs = new java.util.HashSet<>();

    private void dropOtherPcs() {
        final ComputerManagerService.ComputerManagerBinder b = managerBinder;
        if (b == null) return;
        final java.util.List<ComputerDetails> others = new java.util.ArrayList<>();
        for (ComputerDetails d : PyroStream.otherPcEntries(computers.values(), store.moonlightUuid(), store.hostAddress())) {
            if (removingPcs.add(d.uuid)) others.add(d);
        }
        if (others.isEmpty()) return;
        for (ComputerDetails d : others) computers.remove(d.uuid);
        new Thread(() -> {
            for (ComputerDetails d : others) {
                ca.pyrovision.tv.core.LimeLog.info("Pyrovision: removing the entry of another PC, " + d.uuid);
                b.removeComputer(d);
            }
            runOnUiThread(() -> {
                for (ComputerDetails d : others) removingPcs.remove(d.uuid);
            });
        }, "pyro-drop-pcs").start();
    }

    private void removeOtherPcs(ComputerManagerService.ComputerManagerBinder b) {
        for (ComputerDetails d : PyroStream.otherPcEntries(b.getComputers(), store.moonlightUuid(), store.hostAddress())) {
            ca.pyrovision.tv.core.LimeLog.info("Pyrovision: removing another PC's entry, " + d.uuid
                    + " (linked: " + store.moonlightUuid() + ")");
            b.removeComputer(d);
        }
    }

    private void removeOldShortcuts() {
        try {
            android.content.pm.ShortcutManager sm = getSystemService(android.content.pm.ShortcutManager.class);
            if (sm != null && !sm.getDynamicShortcuts().isEmpty()) sm.removeAllDynamicShortcuts();
        } catch (RuntimeException e) {
            ca.pyrovision.tv.core.LimeLog.info("Pyrovision: shortcuts: " + e);
        }
    }

    private void openPairing() {
        Intent i = new Intent(this, PairActivity.class);
        java.util.List<ComputerDetails> known = new java.util.ArrayList<>(computers.values());
        if (managerBinder != null) known.addAll(managerBinder.getDiscoveredOthers());
        i.putStringArrayListExtra(PyroStream.EXTRA_FALLBACK_ADDRESSES, PyroStream.addressesOf(known));
        startActivity(i);
    }

    private void confirmForget() {
        if (!store.isPaired()) return;
        AlertDialog d = PyroDialogs.show(new AlertDialog.Builder(this)
                .setTitle(getString(R.string.pyro_forget_title, store.hostName()))
                .setMessage(R.string.pyro_forget_msg)
                .setPositiveButton(R.string.pyro_forget, (dd, w) -> {
                    endHomePick();
                    link.forgetByUser("user Forget");
                    openPairing();
                    finish();
                })
                .setNegativeButton(R.string.pyro_pair_cancel, null));
        View cancel = d.getButton(AlertDialog.BUTTON_NEGATIVE);
        if (cancel != null) cancel.requestFocus();
    }

    private boolean maybeSuggestPictureTip() {
        PictureTip.Kind tip = PictureTip.forDevice(this);
        if (tip == PictureTip.Kind.NONE) return false;
        boolean gameMode = tip == PictureTip.Kind.GAME_MODE || tip == PictureTip.Kind.GAME_MODE_BY_HAND;
        if (gameMode ? store.gameModeHintShown() : store.pictureTipShown()) return false;
        if (gameMode) store.setGameModeHintShown();
        else store.setPictureTipShown();
        tipQueued = true;
        main.postDelayed(() -> {
            tipQueued = false;
            if (isFinishing()) return;
            tipOrNotice = PyroDialogs.show(new AlertDialog.Builder(this)
                    .setTitle(PictureTip.title(tip))
                    .setMessage(PictureTip.message(tip))
                    .setPositiveButton(R.string.pyro_ok, null)
                    .setOnDismissListener(d -> showPendingPairAgain()));
        }, 600);
        return true;
    }

    private void maybeAutoNetTest() {
        if (!resumed || netTest != null || NetTestRunner.running() || managerBinder == null) return;
        long now = android.os.SystemClock.elapsedRealtime();
        if (netTestCheckedAt != 0 && now - netTestCheckedAt < NET_TEST_CHECK_MS) return;
        netTestCheckedAt = now;
        ComputerDetails pc = streamComputer();
        Status s = link.lastStatus();
        NetworkState net = NetworkState.read(this);
        NetTestSchedule.Inputs in = new NetTestSchedule.Inputs();
        in.pcReachable = link.state() == LinkManager.State.ONLINE && s != null && pc != null
                && pc.pairState == PairingManager.PairState.PAIRED
                && pc.state == ComputerDetails.State.ONLINE && pc.serverCert != null;
        in.streamingHere = starting;
        in.pcStreaming = s != null && NetTestSchedule.othersStreaming(s.streaming, s.sessions);
        try {
            android.net.ConnectivityManager cm = (android.net.ConnectivityManager) getSystemService(CONNECTIVITY_SERVICE);
            in.metered = cm != null && cm.isActiveNetworkMetered();
        } catch (RuntimeException e) {
            in.metered = false;
        }
        String key = null;
        if (in.pcReachable) {
            key = NetTestRunner.networkKey(this, net, pc, store.hostAddress());
            NetTestStore st = NetTestRunner.store(this);
            NetTestStore.Entry e = st.get(key);
            long wall = System.currentTimeMillis();
            ca.pyrovision.tv.stream.LinkModes.Store modes = new ca.pyrovision.tv.stream.LinkModes.Store(
                    new ca.pyrovision.tv.settings.AndroidPrefs(getSharedPreferences(
                            ca.pyrovision.tv.stream.LinkModes.Store.FILE, MODE_PRIVATE)));
            in.hasResult = e != null;
            in.sameLink = st.sameLinkAs(key, net.network, net.iface, pc.uuid);
            in.resultAgeMs = e != null ? wall - e.result.testedAtMs : 0;
            in.linkSpeedChanged = net.ethernet && !net.wifi
                    && modes.adapterChanged(key, ca.pyrovision.tv.stream.LinkAnnouncement.adapterMbps(net.iface));
            in.troubleStreams = modes.troubleStreams(key);
            long last = st.lastAttemptMs(key);
            in.sinceLastAttemptMs = last < 0 ? -1 : Math.max(0, wall - last);
        }
        NetTestSchedule.Decision d = NetTestSchedule.decide(in);
        if (d != NetTestSchedule.Decision.RUN) {
            if (d == NetTestSchedule.Decision.OTHER_DEVICE_STREAMING) {
                ca.pyrovision.tv.core.LimeLog.info("Pyrovision: background network test deferred: the PC is streaming");
            }
            return;
        }
        final String testKey = key;
        final int token = ++netStatusToken;
        netStatus = getString(R.string.pyro_net_checking);
        onLinkState(link.state());
        netTest = NetTestRunner.start(this, pc, true, new NetTestRunner.Listener() {
            @Override
            public void onStep(int mbps, int index) {
            }

            @Override
            public void onDone(NetTestRunner.Done done) {
                netTest = null;
                ca.pyrovision.tv.core.LimeLog.info("Pyrovision: background network test on " + testKey + ": "
                        + (done.result != null ? done.result : String.valueOf(done.failure)));
                netStatus = done.result != null ? NetAdvice.headline(done.result, NetTestRunner.text(HomeActivity.this)) : null;
                if (!isFinishing()) {
                    onLinkState(link.state());
                    if (netStatus != null) hostState.postDelayed(() -> {
                        if (token != netStatusToken) return;
                        netStatus = null;
                        onLinkState(link.state());
                    }, NET_STATUS_SHOWN_MS);
                }
                if (done.result != null) maybeShowNetNotice();
            }
        });
    }

    private String netStatus;
    private int netStatusToken;
    private static final long NET_STATUS_SHOWN_MS = 30_000;

    private void maybeShowNetNotice() {
        if (!resumed || isFinishing() || engineNoticeBusy() || showing(pairAgainDialog) || otherDialogShows()) return;
        ComputerDetails pc = streamComputer();
        if (pc == null) return;
        String key = NetTestRunner.networkKey(this, NetworkState.read(this), pc, store.hostAddress());
        NetTestStore st = NetTestRunner.store(this);
        NetTest.Verdict v = st.noticeDue(key);
        NetTestStore.Entry e = v != null ? st.get(key) : null;
        if (e == null) return;
        String msg = NetAdvice.noticeMessage(e.result, ca.pyrovision.tv.pyrowave.PyroProbe.capable(this),
                NetTestRunner.text(this));
        if (msg == null) return;
        st.noticeShown(key, v);
        tipOrNotice = PyroDialogs.show(new AlertDialog.Builder(this)
                .setTitle(NetAdvice.noticeTitle(v))
                .setMessage(msg)
                .setPositiveButton(R.string.pyro_ok, null)
                .setOnDismissListener(d -> showPendingPairAgain()));
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (keyCode == KeyEvent.KEYCODE_MENU) {
            startActivity(new Intent(this, StreamSettings.class));
            return true;
        }
        return super.onKeyDown(keyCode, event);
    }
}

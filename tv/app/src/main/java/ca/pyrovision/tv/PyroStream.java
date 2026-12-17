package ca.pyrovision.tv;

import android.app.Activity;
import android.content.Intent;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.binding.PlatformBinding;
import ca.pyrovision.tv.core.computers.ComputerManagerService;
import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;
import ca.pyrovision.tv.core.nvstream.http.NvApp;
import ca.pyrovision.tv.core.nvstream.http.NvHTTP;
import ca.pyrovision.tv.core.nvstream.http.PairingManager;
import ca.pyrovision.tv.core.utils.ServerHelper;

import java.util.ArrayList;
import java.util.Collection;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;

import ca.pyrovision.tv.link.LinkModels.SourceRef;
import ca.pyrovision.tv.link.LinkStore;

public final class PyroStream {
    public static final String EXTRA_SOURCE_KIND = "ca.pyrovision.tv.SourceKind";
    public static final String EXTRA_SOURCE_ID = "ca.pyrovision.tv.SourceId";
    public static final String EXTRA_SOURCE_NAME = "ca.pyrovision.tv.SourceName";
    public static final String EXTRA_BITRATE_KBPS = "ca.pyrovision.tv.BitrateKbps";
    public static final String EXTRA_WIDTH = "ca.pyrovision.tv.Width";
    public static final String EXTRA_HEIGHT = "ca.pyrovision.tv.Height";
    public static final String EXTRA_FPS = "ca.pyrovision.tv.Fps";
    public static final String EXTRA_START_HINT_KBPS = "ca.pyrovision.tv.StartHint";
    public static final String EXTRA_AUTO_STEPPED = "ca.pyrovision.tv.AutoStepped";
    public static final String EXTRA_CODEC = "ca.pyrovision.tv.Codec";
    public static final String EXTRA_NO_LIVE = "ca.pyrovision.tv.NoLive";
    public static final String EXTRA_TV_LOST = "ca.pyrovision.tv.TvLost";
    public static final String EXTRA_PAD_KEYS_OFF = "ca.pyrovision.tv.PadKeysOff";
    public static final String EXTRA_FALLBACK_ADDRESSES = "ca.pyrovision.tv.FallbackAddresses";
    public static final String EXTRA_LINKED = "ca.pyrovision.tv.Linked";
    public static final String EXTRA_SERVER_CODECS = "ca.pyrovision.tv.ServerCodecs";
    public static final String EXTRA_START_KIND = "ca.pyrovision.tv.StartKind";
    public static final String EXTRA_SWITCHED_TO_HEVC = "ca.pyrovision.tv.SwitchedToHevc";
    public static final String EXTRA_DISPLAY_PYROWAVE = "ca.pyrovision.tv.DisplayPyroWave";
    public static final String EXTRA_RESTARTED = "ca.pyrovision.tv.Restarted";
    public static final String EXTRA_RECOVERY_SINCE = "ca.pyrovision.tv.RecoverySince";
    public static final String EXTRA_RECOVERY_TRIES = "ca.pyrovision.tv.RecoveryTries";
    public static final String EXTRA_RECOVERY_RESTARTS = "ca.pyrovision.tv.RecoveryRestarts";
    public static final String EXTRA_RECOVERY_CODE = "ca.pyrovision.tv.RecoveryCode";

    public static final String DESKTOP_APP = "Desktop";

    private PyroStream() {}

    public interface StartCallback {
        void onDone(String error);
    }

    public static List<String> addressesOf(ComputerDetails d) {
        List<String> out = new ArrayList<>();
        for (ComputerDetails.AddressTuple t : new ComputerDetails.AddressTuple[]{
                d.activeAddress, d.localAddress, d.manualAddress, d.remoteAddress, d.ipv6Address}) {
            if (t != null && t.address != null && !out.contains(t.address)) {
                out.add(t.address);
            }
        }
        return out;
    }

    public static ArrayList<String> addressesOf(Collection<ComputerDetails> computers) {
        Set<String> s = new LinkedHashSet<>();
        for (ComputerDetails d : computers) s.addAll(addressesOf(d));
        return new ArrayList<>(s);
    }

    public static boolean isLinkStream(String pcUuid, String pcAddress, String linkUuid, String linkAddress) {
        if (pcUuid != null && pcUuid.equals(linkUuid)) return true;
        return pcAddress != null && pcAddress.equals(linkAddress);
    }

    public static List<ComputerDetails> otherPcEntries(Collection<ComputerDetails> all, String linkUuid, String linkAddress) {
        List<ComputerDetails> others = new ArrayList<>();
        if (linkUuid == null) return others;
        boolean known = false;
        for (ComputerDetails d : all) {
            if (d == null || d.uuid == null) continue;
            if (linkUuid.equals(d.uuid)) known = true;
            else if (!MoonlightPinRelay.isLinkHost(d, linkUuid, linkAddress)) others.add(d);
        }
        if (!known) others.clear();
        return others;
    }

    public static boolean keepDiscovered(ComputerDetails d, String linkUuid, String linkAddress) {
        return linkUuid == null || MoonlightPinRelay.isLinkHost(d, linkUuid, linkAddress);
    }

    public enum QuitVia {
        NONE,
        LINK,
        ENGINE
    }

    public static QuitVia quitVia(boolean linkOnline, boolean linkStreaming, ComputerDetails linkPc,
                                  boolean leftHere) {
        if (!linkOnline) return QuitVia.NONE;
        if (linkStreaming) return QuitVia.LINK;
        if (leftHere && linkPc != null && linkPc.state == ComputerDetails.State.ONLINE
                && linkPc.runningGameId != 0 && linkPc.pairState == PairingManager.PairState.PAIRED) {
            return QuitVia.ENGINE;
        }
        return QuitVia.NONE;
    }

    public static QuitVia onConfirm(QuitVia offered, QuitVia now) {
        return offered == now ? offered : QuitVia.NONE;
    }

    public static ComputerDetails linkHostEntry(Collection<ComputerDetails> all, String linkUuid, String linkAddress) {
        if (linkUuid != null) {
            for (ComputerDetails d : all) if (linkUuid.equals(d.uuid)) return d;
        }
        if (linkAddress != null) {
            for (ComputerDetails d : all) if (addressesOf(d).contains(linkAddress)) return d;
        }
        return null;
    }

    public static ComputerDetails findComputer(Collection<ComputerDetails> computers, LinkStore store) {
        ComputerDetails match = linkHostEntry(computers, store.moonlightUuid(), store.hostAddress());
        if (match != null && match.uuid != null && match.pairState == PairingManager.PairState.PAIRED) {
            store.setMoonlightUuid(match.uuid);
        }
        return match;
    }

    enum NotReady {
        PC_OFF,
        CONNECTING,
        STREAM_OFFLINE,
        PAIR_STREAM
    }

    static NotReady notReady(ca.pyrovision.tv.link.LinkManager.State link, ComputerDetails pc) {
        if (link == ca.pyrovision.tv.link.LinkManager.State.CONNECTING) return NotReady.CONNECTING;
        if (link != ca.pyrovision.tv.link.LinkManager.State.ONLINE) return NotReady.PC_OFF;
        if (pc != null && pc.state != ComputerDetails.State.ONLINE) return NotReady.STREAM_OFFLINE;
        return NotReady.PAIR_STREAM;
    }

    static int notReadyMessage(ca.pyrovision.tv.link.LinkManager.State link,
                               ca.pyrovision.tv.link.LinkModels.Status status) {
        if (link == ca.pyrovision.tv.link.LinkManager.State.CONNECTING) return ca.pyrovision.tv.R.string.pyro_pc_offline;
        return offlineMessage(link, status);
    }

    static int offlineMessage(ca.pyrovision.tv.link.LinkManager.State link,
                              ca.pyrovision.tv.link.LinkModels.Status status) {
        if (link != ca.pyrovision.tv.link.LinkManager.State.ONLINE) {
            return ca.pyrovision.tv.R.string.pyro_pc_offline_asleep;
        }
        if (status != null && (ca.pyrovision.tv.link.LinkModels.Status.ENGINE_STOPPED.equals(status.engineState)
                || ca.pyrovision.tv.link.LinkModels.Status.ENGINE_UNREACHABLE.equals(status.engineState))) {
            return ca.pyrovision.tv.R.string.pyro_pc_offline_stopped;
        }
        return ca.pyrovision.tv.R.string.pyro_pc_offline;
    }

    static String startFailure(Exception e, String plain) {
        if (e instanceof ca.pyrovision.tv.core.nvstream.http.HostHttpResponseException) return e.getMessage();
        return plain;
    }

    public static void start(Activity activity, ComputerDetails computer,
                             ComputerManagerService.ComputerManagerBinder binder,
                             SourceRef pending, String pendingName, String startKind,
                             StartCallback cb) {
        if (computer.state != ComputerDetails.State.ONLINE || computer.activeAddress == null) {
            ca.pyrovision.tv.link.LinkManager link = ca.pyrovision.tv.link.LinkManager.get(activity);
            cb.onDone(activity.getString(offlineMessage(link.state(), link.lastStatus())));
            return;
        }
        new Thread(() -> {
            NvApp app = null;
            Exception failure = null;
            try {
                if (computer.runningGameId != 0) {
                    app = new NvApp(DESKTOP_APP, computer.runningGameId, false);
                } else {
                    NvHTTP http = new NvHTTP(ServerHelper.getCurrentAddressFromComputer(computer),
                            computer.httpsPort, binder.getUniqueId(), computer.serverCert,
                            PlatformBinding.getCryptoProvider(activity));
                    List<NvApp> apps = http.getAppList();
                    for (NvApp a : apps) {
                        if (DESKTOP_APP.equalsIgnoreCase(a.getAppName())) {
                            app = a;
                            break;
                        }
                    }
                    if (app == null && !apps.isEmpty()) {
                        LimeLog.warning("Pyrovision: no Desktop app, using " + apps.get(0).getAppName());
                        app = apps.get(0);
                    }
                }
            } catch (Exception e) {
                LimeLog.warning("Pyrovision: app list failed: " + e);
                failure = e;
            }
            final NvApp chosen = app;
            final Exception failed = failure;
            activity.runOnUiThread(() -> {
                if (chosen == null) {
                    ca.pyrovision.tv.link.LinkManager link = ca.pyrovision.tv.link.LinkManager.get(activity);
                    cb.onDone(failed != null
                            ? startFailure(failed, activity.getString(offlineMessage(link.state(), link.lastStatus())))
                            : activity.getString(ca.pyrovision.tv.R.string.pyro_no_desktop_app));
                    return;
                }
                Intent i = ServerHelper.createStartIntent(activity, chosen, computer, binder);
                i.putExtra(EXTRA_LINKED, true);
                if (startKind != null) i.putExtra(EXTRA_START_KIND, startKind);
                if (pending != null) {
                    i.putExtra(EXTRA_SOURCE_KIND, pending.kind);
                    i.putExtra(EXTRA_SOURCE_ID, pending.id);
                    i.putExtra(EXTRA_SOURCE_NAME, pendingName);
                }
                activity.startActivity(i);
                cb.onDone(null);
            });
        }).start();
    }

    public static Intent keepShownSource(Intent i, SourceRef shown) {
        if (shown == null) return i;
        i.putExtra(EXTRA_SOURCE_KIND, shown.kind);
        i.putExtra(EXTRA_SOURCE_ID, shown.id);
        String startKind = i.getStringExtra(EXTRA_START_KIND);
        ca.pyrovision.tv.stream.SessionSettings.RestartSource r = ca.pyrovision.tv.stream.SessionSettings.restartSource(
                startKind, shown.kind, i.getStringExtra(ca.pyrovision.tv.core.Game.EXTRA_APP_NAME));
        if (r.startKind != null) i.putExtra(EXTRA_START_KIND, r.startKind);
        if (r.dropOverrides) {
            LimeLog.info("Pyrovision: the stream switched from " + startKind + " to " + shown.kind
                    + "; the reconnect plans its codec, bitrate and size afresh");
            i.removeExtra(EXTRA_BITRATE_KBPS);
            i.removeExtra(EXTRA_WIDTH);
            i.removeExtra(EXTRA_HEIGHT);
            i.removeExtra(EXTRA_FPS);
        }
        return i;
    }

    public static Intent restartIntent(Intent current, int bitrateKbps, int width, int height, boolean autoStepped,
                                       boolean noLive) {
        Intent i = new Intent(current);
        i.setFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        if (bitrateKbps > 0) i.putExtra(EXTRA_BITRATE_KBPS, bitrateKbps);
        else i.removeExtra(EXTRA_BITRATE_KBPS);
        if (width > 0 && height > 0) {
            i.putExtra(EXTRA_WIDTH, width);
            i.putExtra(EXTRA_HEIGHT, height);
        }
        i.putExtra(EXTRA_AUTO_STEPPED, autoStepped);
        i.removeExtra(EXTRA_START_HINT_KBPS);
        if (noLive) i.putExtra(EXTRA_NO_LIVE, true);
        i.removeExtra(EXTRA_SOURCE_KIND);
        i.removeExtra(EXTRA_SOURCE_ID);
        ca.pyrovision.tv.stream.CodecSwitch.reconnecting(extras(i));
        i.putExtra(EXTRA_RESTARTED, true);
        i.removeExtra(EXTRA_RECOVERY_SINCE);
        i.removeExtra(EXTRA_RECOVERY_TRIES);
        i.removeExtra(EXTRA_RECOVERY_RESTARTS);
        i.removeExtra(EXTRA_RECOVERY_CODE);
        return i;
    }

    public static Intent putRecovery(Intent i, ca.pyrovision.tv.stream.StreamRecovery.Series s, int code) {
        i.putExtra(EXTRA_RECOVERY_SINCE, s.since);
        i.putExtra(EXTRA_RECOVERY_TRIES, s.tries);
        i.putExtra(EXTRA_RECOVERY_RESTARTS, s.restarts);
        i.putExtra(EXTRA_RECOVERY_CODE, code);
        return i;
    }

    public static ca.pyrovision.tv.stream.StreamRecovery.Series recovery(Intent i) {
        if (!i.hasExtra(EXTRA_RECOVERY_SINCE)) return null;
        return new ca.pyrovision.tv.stream.StreamRecovery.Series(i.getLongExtra(EXTRA_RECOVERY_SINCE, 0),
                i.getIntExtra(EXTRA_RECOVERY_TRIES, 0), i.getIntExtra(EXTRA_RECOVERY_RESTARTS, 0));
    }

    public static ca.pyrovision.tv.stream.CodecSwitch.Extras extras(Intent i) {
        return new ca.pyrovision.tv.stream.CodecSwitch.Extras() {
            @Override
            public boolean get(String key) {
                return i.getBooleanExtra(key, false);
            }

            @Override
            public void set(String key, boolean on) {
                if (on) i.putExtra(key, true);
                else i.removeExtra(key);
            }
        };
    }
}

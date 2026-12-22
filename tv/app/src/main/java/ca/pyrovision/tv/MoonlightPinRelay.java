package ca.pyrovision.tv;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;
import ca.pyrovision.tv.core.nvstream.http.HostHttpResponseException;

import ca.pyrovision.tv.link.LinkException;
import ca.pyrovision.tv.link.LinkManager;
import ca.pyrovision.tv.link.LinkStore;

public final class MoonlightPinRelay {
    static final long SEND_DELAY_MS = 1500;

    interface Sender {
        void send(String pin, LinkManager.Callback<Void> cb);
    }

    interface Delayer {
        void postDelayed(Runnable r, long ms);
    }

    private final Runnable showDialog;
    private boolean finished;
    private boolean sent;
    private boolean fellBack;

    private MoonlightPinRelay(Runnable showDialog) {
        this.showDialog = showDialog;
    }

    public static MoonlightPinRelay start(Context context, ComputerDetails computer, String pin,
                                          Runnable showDialog) {
        LinkManager link = LinkManager.get(context);
        LinkStore store = link.store();
        if (!link.isPaired() || !isLinkHost(computer, store.moonlightUuid(), store.hostAddress())) {
            return null;
        }
        return start(pin, showDialog, (p, cb) -> link.moonlightPin(p, null, cb),
                new Handler(Looper.getMainLooper())::postDelayed);
    }

    static MoonlightPinRelay start(String pin, Runnable showDialog, Sender sender, Delayer delayer) {
        final MoonlightPinRelay relay = new MoonlightPinRelay(showDialog);
        delayer.postDelayed(() -> relay.send(pin, sender), SEND_DELAY_MS);
        return relay;
    }

    private void send(String pin, Sender sender) {
        synchronized (this) {
            if (finished) return;
            sent = true;
        }
        LimeLog.info("Pyrovision: sending the Moonlight PIN through the link");
        sender.send(pin, new LinkManager.Callback<Void>() {
            @Override
            public void onResult(Void result) {
                LimeLog.info("Pyrovision: the host entered the Moonlight PIN");
            }

            @Override
            public void onError(Exception e) {
                LimeLog.warning("Pyrovision: PIN via link failed (" + reason(e) + "), showing the PIN dialog");
                fallBack();
            }
        });
    }

    static String reason(Exception e) {
        if (e instanceof LinkException) {
            LinkException le = (LinkException) e;
            if (le.isNotFound()) return "host too old for single pairing";
            // The Host could not match this TV's certificate to the waiting pairing.
            if ("confirm_on_pc".equals(le.code)) return "the PC asks for the code";
        }
        return e.getMessage();
    }

    public static boolean isLinkHost(ComputerDetails computer, String moonlightUuid, String hostAddress) {
        if (computer == null) return false;
        if (moonlightUuid != null && moonlightUuid.equals(computer.uuid)) return true;
        return hostAddress != null && PyroStream.addressesOf(computer).contains(hostAddress);
    }

    public static boolean isStaleHost(boolean linkOnline, ComputerDetails entry, String advertisedUuid) {
        return linkOnline && entry != null && entry.uuid != null
                && entry.state != ComputerDetails.State.ONLINE
                && advertisedUuid != null && !advertisedUuid.equals(entry.uuid);
    }

    public static boolean mayReplace(boolean pinned, ca.pyrovision.tv.link.PinnedEngine.Answer pinCheck,
                                     String entryUuid) {
        if (!pinned) return true;
        if (pinCheck == null) return false;
        switch (pinCheck.result) {
            case OTHER_CERTIFICATE:
                return true;
            case PROVEN:
                return pinCheck.refusesThisDevice
                        || pinCheck.uuid != null && entryUuid != null && !pinCheck.uuid.equals(entryUuid);
            default:
                return false;
        }
    }

    public static boolean isStalePairing(Throwable e) {
        return e instanceof HostHttpResponseException
                && ((HostHttpResponseException) e).getErrorCode() == 409;
    }

    private void fallBack() {
        synchronized (this) {
            if (finished || fellBack) return;
            fellBack = true;
        }
        showDialog.run();
    }

    public synchronized void finish() {
        finished = true;
    }

    synchronized boolean sent() {
        return sent;
    }
}

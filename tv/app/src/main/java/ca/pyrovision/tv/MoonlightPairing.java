package ca.pyrovision.tv;

import android.app.Activity;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.binding.PlatformBinding;
import ca.pyrovision.tv.core.computers.ComputerManagerService;
import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;
import ca.pyrovision.tv.core.nvstream.http.NvHTTP;
import ca.pyrovision.tv.core.nvstream.http.PairingManager;
import ca.pyrovision.tv.core.nvstream.http.PairingManager.PairState;
import ca.pyrovision.tv.core.utils.Dialog;
import ca.pyrovision.tv.core.utils.ServerHelper;

public final class MoonlightPairing {
    private MoonlightPairing() {}

    public interface Done {
        void onDone(boolean paired, String message);
    }

    public static void pair(Activity activity, ComputerDetails computer,
                            ComputerManagerService.ComputerManagerBinder binder, Done done) {
        if (computer.state != ComputerDetails.State.ONLINE || computer.activeAddress == null) {
            done.onDone(false, activity.getString(R.string.pair_pc_offline));
            return;
        }
        new Thread(() -> {
            boolean paired = false;
            String message;
            try {
                binder.stopPolling();
                binder.waitForPollingStopped();
                NvHTTP http = new NvHTTP(ServerHelper.getCurrentAddressFromComputer(computer),
                        computer.httpsPort, binder.getUniqueId(), computer.serverCert,
                        PlatformBinding.getCryptoProvider(activity));
                if (http.getPairState() == PairState.PAIRED) {
                    paired = true;
                    message = null;
                    computer.pairState = PairState.PAIRED;
                } else {
                    final String pin = PairingManager.generatePinString();
                    Runnable dialog = () -> Dialog.displayDialog(activity,
                            activity.getString(R.string.pair_pairing_title),
                            activity.getString(R.string.pair_pairing_msg) + " " + pin + "\n\n"
                                    + activity.getString(R.string.pair_pairing_help), false);
                    String serverInfo = http.getServerInfo(true);
                    PairingManager pm = http.getPairingManager();
                    MoonlightPinRelay relay = MoonlightPinRelay.start(activity, computer, pin, dialog);
                    if (relay == null) dialog.run();
                    PairState state;
                    try {
                        state = pm.pair(serverInfo, pin);
                    } finally {
                        if (relay != null) relay.finish();
                    }
                    switch (state) {
                        case PAIRED:
                            paired = true;
                            message = null;
                            ComputerDetails stored = binder.getComputer(computer.uuid);
                            if (stored != null) stored.serverCert = pm.getPairedCert();
                            computer.serverCert = pm.getPairedCert();
                            computer.pairState = PairState.PAIRED;
                            binder.invalidateStateForComputer(computer.uuid);
                            break;
                        case PIN_WRONG:
                            message = activity.getString(R.string.pair_incorrect_pin);
                            break;
                        case ALREADY_IN_PROGRESS:
                            message = activity.getString(R.string.pair_already_in_progress);
                            break;
                        default:
                            message = activity.getString(computer.runningGameId != 0
                                    ? R.string.pair_pc_ingame : R.string.pair_fail);
                            break;
                    }
                }
            } catch (Exception e) {
                LimeLog.warning("Pyrovision: Moonlight pairing failed: " + e);
                if (MoonlightPinRelay.isStalePairing(e)) {
                    message = activity.getString(R.string.pyro_pair_stale);
                } else {
                        message = e.getMessage() != null ? e.getMessage() : activity.getString(R.string.pair_fail);
                }
            }
            Dialog.closeDialogs();
            final boolean ok = paired;
            final String msg = message;
            activity.runOnUiThread(() -> done.onDone(ok, msg));
        }, "pyro-moonlight-pair").start();
    }
}

package ca.pyrovision.tv.netcheck;

import android.app.Activity;
import android.app.AlertDialog;
import android.widget.Button;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;
import ca.pyrovision.tv.pyrowave.PyroProbe;
import ca.pyrovision.tv.settings.SettingsLogic;
import ca.pyrovision.tv.ui.PyroDialogs;

public final class NetTestDialog implements NetTestRunner.Listener {
    private final Activity activity;
    private final Runnable onResult;
    private final SettingsLogic.Text text;
    private AlertDialog dialog;
    private NetTestRunner runner;

    private NetTestDialog(Activity activity, Runnable onResult) {
        this.activity = activity;
        this.onResult = onResult;
        this.text = NetTestRunner.text(activity);
    }

    public static void show(Activity activity, Runnable onResult) {
        NetTestDialog d = new NetTestDialog(activity, onResult);
        d.dialog = PyroDialogs.show(new AlertDialog.Builder(activity, R.style.PyroDialog)
                .setTitle(R.string.pyro_set_net_test)
                .setMessage(R.string.pyro_net_starting)
                .setPositiveButton(R.string.pyro_close, null)
                .setNeutralButton(R.string.pyro_net_again, null));
        Button again = d.dialog.getButton(AlertDialog.BUTTON_NEUTRAL);
        again.setOnClickListener(v -> d.start());
        d.dialog.setOnDismissListener(x -> {
            if (d.runner != null) d.runner.cancel();
        });
        d.start();
    }

    private void start() {
        if (NetTestRunner.running()) {
            NetTestRunner.cancelRunning();
        }
        runner = NetTestRunner.start(activity, null, false, this);
        if (runner == null) {
            dialog.getWindow().getDecorView().postDelayed(this::start, 300);
            return;
        }
        dialog.setMessage(activity.getString(R.string.pyro_net_starting));
        dialog.getButton(AlertDialog.BUTTON_NEUTRAL).setEnabled(false);
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).requestFocus();
    }

    @Override
    public void onStep(int mbps, int index) {
        if (dialog.isShowing()) dialog.setMessage(activity.getString(R.string.pyro_net_running, mbps));
    }

    @Override
    public void onDone(NetTestRunner.Done done) {
        runner = null;
        if (activity.isFinishing() || !dialog.isShowing()) return;
        Button again = dialog.getButton(AlertDialog.BUTTON_NEUTRAL);
        again.setEnabled(true);
        if (done.result == null) {
            if (done.failure == NetTestRunner.Failure.CANCELLED) return;
            dialog.setMessage(failureText(done));
            again.requestFocus();
            return;
        }
        dialog.setMessage(resultText(done));
        again.requestFocus();
        if (onResult != null) onResult.run();
    }

    private String failureText(NetTestRunner.Done done) {
        switch (done.failure) {
            case NO_PC: return activity.getString(R.string.pyro_net_no_pc);
            case BUSY: return activity.getString(R.string.pyro_net_busy);
            case UNSUPPORTED: return activity.getString(R.string.pyro_net_unsupported);
            case NO_DATA: return activity.getString(R.string.pyro_net_no_data);
            default: return activity.getString(R.string.pyro_net_failed);
        }
    }

    private String resultText(NetTestRunner.Done done) {
        NetTest.Result r = done.result;
        PreferenceConfiguration prefs = PreferenceConfiguration.readPreferences(activity);
        boolean pyrowave = PyroProbe.capable(activity);
        StringBuilder sb = new StringBuilder();
        sb.append(NetAdvice.headline(r, text)).append("\n\n");
        sb.append(NetAdvice.meaning(r, pyrowave, prefs.width, prefs.height, prefs.fps, text));
        String advice = NetAdvice.noticeMessage(r, pyrowave, text);
        if (advice != null) {
            sb.append("\n\n").append(advice);
            NetTestRunner.store(activity).noticeShown(done.networkKey, NetTest.verdict(r));
        }
        sb.append("\n\n").append(NetAdvice.steps(r, text));
        return sb.toString();
    }
}

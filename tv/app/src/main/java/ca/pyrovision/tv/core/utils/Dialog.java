package ca.pyrovision.tv.core.utils;

import java.util.ArrayList;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.DialogInterface;
import android.widget.Button;

import ca.pyrovision.tv.R;

public class Dialog implements Runnable {
    private final String title;
    private final CharSequence message;
    private final Activity activity;
    private final Runnable runOnDismiss;
    private final boolean help;

    private AlertDialog alert;

    private static final ArrayList<Dialog> rundownDialogs = new ArrayList<>();

    private Dialog(Activity activity, String title, CharSequence message, boolean help, Runnable runOnDismiss)
    {
        this.activity = activity;
        this.title = title;
        this.message = message;
        this.help = help;
        this.runOnDismiss = runOnDismiss;
    }

    public static void closeDialogs()
    {
        synchronized (rundownDialogs) {
            for (Dialog d : rundownDialogs) {
                if (d.alert.isShowing()) {
                    d.alert.dismiss();
                }
            }

            rundownDialogs.clear();
        }
    }

    public static void displayDialog(final Activity activity, String title, String message, final boolean endAfterDismiss)
    {
        activity.runOnUiThread(new Dialog(activity, title, message, true, new Runnable() {
            @Override
            public void run() {
                if (endAfterDismiss) {
                    activity.finish();
                }
            }
        }));
    }

    public static void displayDialog(Activity activity, String title, String message, Runnable runOnDismiss)
    {
        activity.runOnUiThread(new Dialog(activity, title, message, true, runOnDismiss));
    }

    public static void displayDialog(Activity activity, String title, CharSequence message, boolean help, Runnable runOnDismiss)
    {
        activity.runOnUiThread(new Dialog(activity, title, message, help, runOnDismiss));
    }

    @Override
    public void run() {
        if (activity.isFinishing())
            return;

        alert = new AlertDialog.Builder(activity, R.style.PyroDialog).create();

        alert.setTitle(title);
        alert.setMessage(message);
        // Back does what OK does; closeDialogs() dismisses and so never comes here
        alert.setCancelable(true);
        alert.setCanceledOnTouchOutside(false);
        alert.setOnCancelListener(dialog -> {
            synchronized (rundownDialogs) {
                rundownDialogs.remove(Dialog.this);
            }
            runOnDismiss.run();
        });
 
        alert.setButton(AlertDialog.BUTTON_POSITIVE, activity.getResources().getText(R.string.pyro_ok), new DialogInterface.OnClickListener() {
              public void onClick(DialogInterface dialog, int which) {
                  synchronized (rundownDialogs) {
                      rundownDialogs.remove(Dialog.this);
                      alert.dismiss();
                  }

                  runOnDismiss.run();
              }
        });
        if (help) alert.setButton(AlertDialog.BUTTON_NEUTRAL, activity.getResources().getText(R.string.help), new DialogInterface.OnClickListener() {
            public void onClick(DialogInterface dialog, int which) {
                synchronized (rundownDialogs) {
                    rundownDialogs.remove(Dialog.this);
                    alert.dismiss();
                }

                runOnDismiss.run();

                activity.startActivity(new android.content.Intent(activity, ca.pyrovision.tv.core.preferences.StreamSettings.class)
                        .putExtra(ca.pyrovision.tv.core.preferences.StreamSettings.EXTRA_SHOW_HELP, true));
            }
        });
        alert.setOnShowListener(new DialogInterface.OnShowListener(){

            @Override
            public void onShow(DialogInterface dialog) {
                Button button = alert.getButton(AlertDialog.BUTTON_POSITIVE);
                button.setFocusable(true);
                button.setFocusableInTouchMode(true);
                button.requestFocus();
            }
        });

        synchronized (rundownDialogs) {
            rundownDialogs.add(this);
            alert.show();
            ca.pyrovision.tv.ui.PyroDialogs.style(alert);
        }
    }

}

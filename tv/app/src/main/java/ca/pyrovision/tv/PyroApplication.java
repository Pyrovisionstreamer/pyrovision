package ca.pyrovision.tv;

import android.app.Application;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.link.LinkManager;
import ca.pyrovision.tv.link.LinkStore;
import ca.pyrovision.tv.stream.NetBinding;

public class PyroApplication extends Application {
    @Override
    public void onCreate() {
        super.onCreate();
        if (!getPackageName().equals(getProcessName())) return;
        String pc = null;
        try {
            pc = new LinkStore(this).hostAddress();
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: no linked PC address at start: " + e);
        }
        NetBinding.start(this, pc, LinkManager::onProcessNetworkChanged);
    }
}

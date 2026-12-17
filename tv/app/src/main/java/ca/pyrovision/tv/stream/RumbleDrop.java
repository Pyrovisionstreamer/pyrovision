package ca.pyrovision.tv.stream;

import java.util.HashSet;
import java.util.Locale;
import java.util.Set;

public final class RumbleDrop {
    private final Set<Integer> padsLogged = new HashSet<>();
    private boolean noted;

    public synchronized boolean firstForPad(int deviceId) {
        return padsLogged.add(deviceId);
    }

    public synchronized boolean firstForStream() {
        if (noted) return false;
        noted = true;
        return true;
    }

    public static boolean dropped(boolean motorlessDevice, boolean vibrated, boolean fallbackPlays) {
        return motorlessDevice && !vibrated && !fallbackPlays;
    }

    public static String logLine(int controllerNumber, String name, int vendorId, int productId) {
        return String.format(Locale.ROOT,
                "Pyrovision: gamepad %d \"%s\" (%04x:%04x): Android reports no vibration motor for this "
                        + "controller; rumble from the PC is dropped",
                controllerNumber, name, vendorId & 0xFFFF, productId & 0xFFFF);
    }
}

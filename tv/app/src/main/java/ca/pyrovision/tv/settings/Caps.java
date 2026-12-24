package ca.pyrovision.tv.settings;

import java.util.ArrayList;
import java.util.List;

public final class Caps {
    public int sdk = 30;
    public boolean touchscreen;
    public boolean television = true;
    public boolean fireOs;
    public boolean shield;
    public boolean pip;
    public boolean usbHost;
    public boolean vibrator;
    public boolean vibratorAmplitude;
    public boolean motionSensors;
    public boolean hdr10;
    public boolean shieldBrokenHdr;
    public boolean av1Decoder = true;
    public boolean ac3Output;
    public boolean pyrowave;
    public boolean pyrowaveRecheck;
    public boolean pyrowaveSlow;
    public boolean pyrowaveUnchecked;
    public boolean pyrowaveChecking;
    public ca.pyrovision.tv.pyrowave.PyroModes.DecodeTimes pyrowaveDecode =
            ca.pyrovision.tv.pyrowave.PyroModes.DecodeTimes.NONE;
    public int displayLong, displayShort;
    public String storedVideoFormat;
    public int storedBitrateKbps = ca.pyrovision.tv.link.LinkStore.BITRATE_AUTO;

    public int maxResolutionWidth;
    public float maxFps;
    public final List<String> nativeResolutions = new ArrayList<>();
    public boolean unlockFps;
    public String pairedPcName;
    public String pairedPcAddress;
    public String autoResolutionText, autoFpsText;
    public String netTestSummary;
    public String reportSummary;
    public String versionName = "";
    public String[] languageNames = new String[0];
    public String[] languageValues = new String[0];

    public boolean touchOnly() {
        return ca.pyrovision.tv.ui.TouchUi.touchOnly(touchscreen, television);
    }

    public static Caps fireTv() {
        Caps c = new Caps();
        c.sdk = 30;
        c.television = true;
        c.fireOs = true;
        c.touchscreen = false;
        c.pip = true;
        c.usbHost = false;
        c.vibrator = false;
        c.motionSensors = false;
        c.hdr10 = true;
        c.av1Decoder = false;
        c.maxResolutionWidth = 3840;
        c.maxFps = 60f;
        return c;
    }

    public static Caps everything() {
        Caps c = new Caps();
        c.sdk = 34;
        c.television = false;
        c.touchscreen = true;
        c.pip = true;
        c.usbHost = true;
        c.vibrator = true;
        c.vibratorAmplitude = true;
        c.motionSensors = true;
        c.hdr10 = true;
        c.maxResolutionWidth = 3840;
        c.maxFps = 120f;
        return c;
    }
}

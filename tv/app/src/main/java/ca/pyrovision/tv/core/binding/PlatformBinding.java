package ca.pyrovision.tv.core.binding;

import android.content.Context;

import ca.pyrovision.tv.core.binding.audio.AndroidAudioRenderer;
import ca.pyrovision.tv.core.binding.crypto.AndroidCryptoProvider;
import ca.pyrovision.tv.core.nvstream.av.audio.AudioRenderer;
import ca.pyrovision.tv.core.nvstream.http.LimelightCryptoProvider;

public class PlatformBinding {
    public static LimelightCryptoProvider getCryptoProvider(Context c) {
        return new AndroidCryptoProvider(c);
    }
}

package ca.pyrovision.tv.stream;

import android.media.AudioAttributes;
import android.media.AudioDeviceInfo;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioProfile;
import android.media.AudioTrack;
import android.os.Build;

import ca.pyrovision.tv.core.LimeLog;

public final class SurroundProbe {
    private SurroundProbe() {}

    static AudioAttributes gameAttributes() {
        return new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_GAME).build();
    }

    static AudioFormat ac3Format(int sampleRate) {
        return new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_AC3)
                .setSampleRate(sampleRate).setChannelMask(AudioFormat.CHANNEL_OUT_5POINT1).build();
    }

    public static SurroundRoute.Route read(int sampleRate, boolean encoderAvailable,
                                           boolean hearingConfirmed) {
        SurroundRoute.Route r = new SurroundRoute.Route();
        r.sdk = Build.VERSION.SDK_INT;
        r.encoderAvailable = encoderAvailable;
        r.hearingConfirmed = hearingConfirmed;
        AudioDeviceInfo dev = routedDevice(sampleRate);
        if (dev != null) {
            r.deviceType = dev.getType();
            r.encodings = dev.getEncodings();
            if (r.sdk >= 31) {
                for (AudioProfile p : dev.getAudioProfiles()) {
                    if (!isPcm(p.getFormat())) {
                        continue;
                    }
                    for (int mask : p.getChannelMasks()) {
                        if (Integer.bitCount(mask) >= SurroundRoute.AC3_CHANNELS) {
                            r.pcmProfileSixOrMore = true;
                        }
                    }
                }
            }
        }
        try {
            if (r.sdk >= 33) {
                r.directPlaybackSupport = AudioManager.getDirectPlaybackSupport(ac3Format(sampleRate), gameAttributes());
            } else {
                r.ac3DirectLegacy = AudioTrack.isDirectPlaybackSupported(ac3Format(sampleRate), gameAttributes());
            }
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: AC-3 passthrough query failed: " + e);
        }
        return r;
    }

    private static AudioDeviceInfo routedDevice(int sampleRate) {
        AudioTrack t = null;
        try {
            AudioFormat pcm = new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(sampleRate).setChannelMask(AudioFormat.CHANNEL_OUT_5POINT1).build();
            int bytes = sampleRate / 100 * SurroundRoute.AC3_CHANNELS * 2;
            t = new AudioTrack.Builder().setAudioAttributes(gameAttributes()).setAudioFormat(pcm)
                    .setTransferMode(AudioTrack.MODE_STREAM).setBufferSizeInBytes(bytes * 4).build();
            t.play();
            t.write(new byte[bytes], 0, bytes, AudioTrack.WRITE_NON_BLOCKING);
            return t.getRoutedDevice();
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: audio route probe failed: " + e);
            return null;
        } finally {
            if (t != null) {
                try {
                    t.stop();
                } catch (RuntimeException ignored) {
                }
                t.release();
            }
        }
    }

    private static boolean isPcm(int encoding) {
        return encoding == AudioFormat.ENCODING_PCM_16BIT || encoding == AudioFormat.ENCODING_PCM_8BIT
                || encoding == AudioFormat.ENCODING_PCM_FLOAT || encoding == AudioFormat.ENCODING_PCM_24BIT_PACKED
                || encoding == AudioFormat.ENCODING_PCM_32BIT;
    }
}

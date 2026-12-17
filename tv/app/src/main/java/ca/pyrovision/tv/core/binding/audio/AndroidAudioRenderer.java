package ca.pyrovision.tv.core.binding.audio;

import android.content.Context;
import android.content.Intent;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioTrack;
import android.media.audiofx.AudioEffect;
import android.os.Build;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.nvstream.av.audio.AudioRenderer;
import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;
import ca.pyrovision.tv.stream.Ac3Encoder;
import ca.pyrovision.tv.stream.Ac3Path;
import ca.pyrovision.tv.stream.BoundedAudioWrite;

public class AndroidAudioRenderer implements AudioRenderer {

    private final Context context;
    private final boolean enableAudioFx;

    private volatile AudioTrack track;
    private int pyroChannelConfig, pyroSampleRate, pyroBytesPerFrame, pyroChannels;
    private long pyroSamplesWritten;
    private int pyroLastWriteError;
    private long pyroLastRebuildMs = -1;
    private long pyroLastErrorLogMs = -1;
    private boolean pyroAudioFxOpen;
    private boolean pyroStopped;
    private final BoundedAudioWrite writer = new BoundedAudioWrite(
            (data, off, len) -> {
                int n = track.write(data, off, len, AudioTrack.WRITE_NON_BLOCKING);
                if (n > 0) {
                    pyroSamplesWritten += n;
                } else if (n < 0) {
                    pyroLastWriteError = n;
                }
                return n;
            },
            BoundedAudioWrite.SYSTEM_CLOCK, 50);
    private long lastPendingLogNs = System.nanoTime() - 2_000_000_000L;

    private final boolean wantAc3;
    private Ac3Path ac3Path;
    private volatile AudioTrack ac3Track;
    private int ac3BufferBytes, ac3FrameBytes;

    public AndroidAudioRenderer(Context context, boolean enableAudioFx) {
        this(context, enableAudioFx, false);
    }

    public AndroidAudioRenderer(Context context, boolean enableAudioFx, boolean wantAc3) {
        this.context = context;
        this.enableAudioFx = enableAudioFx;
        this.wantAc3 = wantAc3;
    }

    private AudioTrack createAudioTrack(int channelConfig, int sampleRate, int bufferSize, boolean lowLatency) {
        AudioAttributes.Builder attributesBuilder = new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_GAME);
        AudioFormat format = new AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(sampleRate)
                .setChannelMask(channelConfig)
                .build();

        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            if (lowLatency) {
                attributesBuilder.setFlags(AudioAttributes.FLAG_LOW_LATENCY);
            }
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            AudioTrack.Builder trackBuilder = new AudioTrack.Builder()
                    .setAudioFormat(format)
                    .setAudioAttributes(attributesBuilder.build())
                    .setTransferMode(AudioTrack.MODE_STREAM)
                    .setBufferSizeInBytes(bufferSize);

            if (lowLatency) {
                trackBuilder.setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY);
            }

            return trackBuilder.build();
        }
        else {
            return new AudioTrack(attributesBuilder.build(),
                    format,
                    bufferSize,
                    AudioTrack.MODE_STREAM,
                    AudioManager.AUDIO_SESSION_ID_GENERATE);
        }
    }

    @Override
    public int setup(MoonBridge.AudioConfiguration audioConfiguration, int sampleRate, int samplesPerFrame) {
        int channelConfig;
        int bytesPerFrame;

        switch (audioConfiguration.channelCount)
        {
            case 2:
                channelConfig = AudioFormat.CHANNEL_OUT_STEREO;
                break;
            case 4:
                channelConfig = AudioFormat.CHANNEL_OUT_QUAD;
                break;
            case 6:
                channelConfig = AudioFormat.CHANNEL_OUT_5POINT1;
                break;
            case 8:
                channelConfig = 0x000018fc;
                break;
            default:
                LimeLog.severe("Decoder returned unhandled channel count");
                return -1;
        }

        LimeLog.info("Audio channel config: "+String.format("0x%X", channelConfig));

        bytesPerFrame = audioConfiguration.channelCount * samplesPerFrame * 2;

        pyroChannelConfig = channelConfig;
        pyroSampleRate = sampleRate;
        pyroBytesPerFrame = bytesPerFrame;
        pyroChannels = audioConfiguration.channelCount;
        if (wantAc3) {
            String why = openAc3(audioConfiguration.channelCount, sampleRate);
            if (why == null) {
                return 0;
            }
            LimeLog.warning("Pyrovision: surround: AC-3 output unavailable, using PCM: " + why);
        }
        return buildTrack();
    }

    private String openAc3(int channels, int sampleRate) {
        if (channels != Ac3Path.CHANNELS) {
            return "the stream has " + channels + " channels, not 6";
        }
        int frameBytes = Ac3Path.frameBytes(Ac3Path.BIT_RATE, sampleRate);
        if (frameBytes == 0) {
            return "sample rate " + sampleRate + " Hz";
        }
        Ac3Encoder enc = Ac3Encoder.open(sampleRate, Ac3Path.BIT_RATE);
        if (enc == null) {
            return "the encoder did not open";
        }
        if (enc.frameBytes() != frameBytes) {
            enc.close();
            return "encoder frame size " + enc.frameBytes() + ", expected " + frameBytes;
        }
        AudioTrack t = null;
        int bufferBytes = 0;
        int[] masks = {AudioFormat.CHANNEL_OUT_5POINT1, AudioFormat.CHANNEL_OUT_STEREO};
        for (int mask : masks) {
            for (int frames : new int[]{2, 4}) {
                bufferBytes = frameBytes * frames;
                try {
                    t = new AudioTrack.Builder()
                            .setAudioAttributes(new AudioAttributes.Builder()
                                    .setUsage(AudioAttributes.USAGE_GAME).build())
                            .setAudioFormat(new AudioFormat.Builder()
                                    .setEncoding(AudioFormat.ENCODING_AC3)
                                    .setSampleRate(sampleRate)
                                    .setChannelMask(mask).build())
                            .setTransferMode(AudioTrack.MODE_STREAM)
                            .setBufferSizeInBytes(bufferBytes)
                            .build();
                    t.play();
                    LimeLog.info("Pyrovision: surround: AC-3 track, mask " + String.format("0x%X", mask)
                            + ", " + frames + " frames (" + bufferBytes + " bytes), added delay before the track "
                            + String.format(java.util.Locale.ROOT, "%.1f", Ac3Path.addedDelayMs(sampleRate))
                            + " ms + encode");
                    break;
                } catch (RuntimeException e) {
                    LimeLog.info("Pyrovision: surround: AC-3 track variant failed: " + e);
                    if (t != null) {
                        t.release();
                        t = null;
                    }
                }
            }
            if (t != null) {
                break;
            }
        }
        if (t == null) {
            enc.close();
            return "no AC-3 track could be created";
        }
        final AudioTrack at = t;
        ac3Track = at;
        ac3BufferBytes = bufferBytes;
        ac3FrameBytes = frameBytes;
        ac3Path = new Ac3Path(enc, (data, off, len) -> at.write(data, off, len, AudioTrack.WRITE_NON_BLOCKING),
                BoundedAudioWrite.SYSTEM_CLOCK, 100);
        return null;
    }

    private void fallbackToPcm(String why) {
        LimeLog.warning("Pyrovision: surround: AC-3 output failed, using PCM for this session: " + why);
        Ac3Path p = ac3Path;
        AudioTrack t = ac3Track;
        ac3Path = null;
        ac3Track = null;
        if (p != null) {
            p.close();
        }
        if (t != null) {
            try {
                t.release();
            } catch (RuntimeException ignored) {
            }
        }
        if (buildTrack() == 0) {
            synchronized (this) {
                if (!pyroStopped) {
                    setAudioFxSession(track, true);
                }
            }
        }
    }

    private boolean ac3PlayNow(int pendingNetworkMs) {
        if (pendingNetworkMs < ca.pyrovision.tv.stream.AudioRecovery.LATE_MS) {
            return true;
        }
        AudioTrack t = ac3Track;
        if (t == null || ac3FrameBytes <= 0) {
            return false;
        }
        try {
            int bufferFrames = ac3BufferBytes / ac3FrameBytes * Ac3Path.FRAME_SAMPLES;
            long held = ca.pyrovision.tv.stream.AudioRecovery.heldFrames(
                    ac3Path.framesWritten() * Ac3Path.FRAME_SAMPLES, t.getPlaybackHeadPosition(), bufferFrames)
                    + ac3Path.pendingSamples();
            return ca.pyrovision.tv.stream.AudioRecovery.play(pendingNetworkMs, held, bufferFrames, pyroSampleRate);
        } catch (RuntimeException e) {
            return false;
        }
    }

    private int buildTrack() {
        int channelConfig = pyroChannelConfig;
        int sampleRate = pyroSampleRate;
        int bytesPerFrame = pyroBytesPerFrame;
        AudioTrack track = null;

        for (int i = 0; i < 4; i++) {
            boolean lowLatency;
            int bufferSize;

            switch (i) {
                case 0:
                case 1:
                    lowLatency = true;
                    break;
                case 2:
                case 3:
                    lowLatency = false;
                    break;
                default:
                    throw new IllegalStateException();
            }

            switch (i) {
                case 0:
                case 2:
                    bufferSize = bytesPerFrame * 2;
                    break;

                case 1:
                case 3:
                    bufferSize = Math.max(AudioTrack.getMinBufferSize(sampleRate,
                            channelConfig,
                            AudioFormat.ENCODING_PCM_16BIT),
                            bytesPerFrame * 2);

                    bufferSize = (((bufferSize + (bytesPerFrame - 1)) / bytesPerFrame) * bytesPerFrame);
                    break;
                default:
                    throw new IllegalStateException();
            }

            if (AudioTrack.getNativeOutputSampleRate(AudioManager.STREAM_MUSIC) != sampleRate && lowLatency) {
                continue;
            }

            if (enableAudioFx && lowLatency) {
                continue;
            }

            try {
                track = createAudioTrack(channelConfig, sampleRate, bufferSize, lowLatency);
                track.play();

                LimeLog.info("Audio track configuration: "+bufferSize+" "+lowLatency
                        + " (buffer " + track.getBufferSizeInFrames() + " frames)");
                break;
            } catch (Exception e) {
                e.printStackTrace();
                try {
                    if (track != null) {
                        track.release();
                        track = null;
                    }
                } catch (Exception ignored) {}
            }
        }

        if (track == null) {
            return -2;
        }

        pyroSamplesWritten = 0;
        this.track = track;
        return 0;
    }

    private void rebuildTrack() {
        AudioTrack old = track;
        LimeLog.warning("Pyrovision: audio write failed (" + pyroLastWriteError + "); rebuilding the audio output");
        boolean fxWasOpen;
        synchronized (this) {
            fxWasOpen = pyroAudioFxOpen;
            setAudioFxSession(old, false);
        }
        track = null;
        if (old != null) {
            try {
                old.release();
            } catch (RuntimeException e) {
                LimeLog.warning("Pyrovision: releasing the old audio track: " + e);
            }
        }
        if (buildTrack() != 0) {
            LimeLog.warning("Pyrovision: no audio output yet; trying again in a second");
            return;
        }
        LimeLog.info("Pyrovision: audio output rebuilt");
        if (fxWasOpen) {
            setAudioFxSession(track, true);
        }
    }

    @Override
    public void playDecodedAudio(short[] audioData) {
        Ac3Path p = ac3Path;
        if (p != null) {
            if (!ac3PlayNow(MoonBridge.getPendingAudioDuration())) {
                p.dropPending();
                return;
            }
            if (!p.play(audioData, audioData.length)) {
                fallbackToPcm(p.failure());
            }
            return;
        }
        if (track == null) {
            long now = android.os.SystemClock.uptimeMillis();
            if (!ca.pyrovision.tv.stream.AudioRecovery.rebuildNow(now, pyroLastRebuildMs)) {
                return;
            }
            pyroLastRebuildMs = now;
            rebuildTrack();
            if (track == null) {
                return;
            }
        }

        if (pyroPlayNow(MoonBridge.getPendingAudioDuration())) {
            boolean wasStalled = writer.isStalled();
            BoundedAudioWrite.Result r = writer.write(audioData);
            if (r == BoundedAudioWrite.Result.DROPPED && !wasStalled) {
                LimeLog.warning("Pyrovision: audio output is not draining; dropping audio until it does");
            } else if (r == BoundedAudioWrite.Result.WRITTEN && wasStalled) {
                LimeLog.info("Pyrovision: audio output draining again");
            } else if (r == BoundedAudioWrite.Result.ERROR) {
                long now = android.os.SystemClock.uptimeMillis();
                if (ca.pyrovision.tv.stream.AudioRecovery.rebuildNow(now, pyroLastRebuildMs)) {
                    pyroLastRebuildMs = now;
                    rebuildTrack();
                } else if (ca.pyrovision.tv.stream.AudioRecovery.rebuildNow(now, pyroLastErrorLogMs)) {
                    pyroLastErrorLogMs = now;
                    LimeLog.warning("Pyrovision: audio write failed (" + pyroLastWriteError + ")");
                }
            }
        }
        else {
            long now = System.nanoTime();
            if (now - lastPendingLogNs > 1_000_000_000L) {
                lastPendingLogNs = now;
                LimeLog.info("Too much pending audio data: " + MoonBridge.getPendingAudioDuration() +" ms");
            }
        }
    }

    private boolean pyroPlayNow(int pendingNetworkMs) {
        if (pendingNetworkMs < ca.pyrovision.tv.stream.AudioRecovery.LATE_MS) {
            return true;
        }
        AudioTrack t = track;
        if (t == null || pyroChannels <= 0) {
            return false;
        }
        try {
            int bufferFrames = t.getBufferSizeInFrames();
            long held = ca.pyrovision.tv.stream.AudioRecovery.heldFrames(pyroSamplesWritten / pyroChannels,
                    t.getPlaybackHeadPosition(), bufferFrames);
            return ca.pyrovision.tv.stream.AudioRecovery.play(pendingNetworkMs, held, bufferFrames, pyroSampleRate);
        } catch (RuntimeException e) {
            return false;
        }
    }

    private synchronized void setAudioFxSession(AudioTrack t, boolean open) {
        if (!enableAudioFx || t == null || pyroAudioFxOpen == open || open && pyroStopped) {
            return;
        }
        Intent i = new Intent(open ? AudioEffect.ACTION_OPEN_AUDIO_EFFECT_CONTROL_SESSION
                : AudioEffect.ACTION_CLOSE_AUDIO_EFFECT_CONTROL_SESSION);
        i.putExtra(AudioEffect.EXTRA_AUDIO_SESSION, t.getAudioSessionId());
        i.putExtra(AudioEffect.EXTRA_PACKAGE_NAME, context.getPackageName());
        if (open) {
            i.putExtra(AudioEffect.EXTRA_CONTENT_TYPE, AudioEffect.CONTENT_TYPE_GAME);
        }
        context.sendBroadcast(i);
        pyroAudioFxOpen = open;
    }

    @Override
    public void start() {
        synchronized (this) {
            pyroStopped = false;
        }
        setAudioFxSession(track, true);
    }

    @Override
    public void stop() {
        synchronized (this) {
            pyroStopped = true;
            setAudioFxSession(track, false);
        }
    }

    @Override
    public void cleanup() {
        Ac3Path p = ac3Path;
        AudioTrack at = ac3Track;
        ac3Path = null;
        ac3Track = null;
        if (at != null) {
            try {
                at.pause();
                at.flush();
                at.release();
            } catch (RuntimeException ignored) {
            }
        }
        if (p != null) {
            p.close();
        }
        AudioTrack t = track;
        if (t == null) {
            return;
        }
        t.pause();
        t.flush();

        t.release();
    }
}

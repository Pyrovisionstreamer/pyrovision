package ca.pyrovision.tv.core.nvstream.av.video;

public abstract class VideoDecoderRenderer {
    public abstract int setup(int format, int width, int height, int redrawRate);

    public abstract void start();

    public abstract void stop();

    public abstract int submitDecodeUnit(byte[] decodeUnitData, int decodeUnitLength, int decodeUnitType,
                                         int frameNumber, int frameType, char frameHostProcessingLatency,
                                         long receiveTimeUs, long enqueueTimeUs, long lastPacketReceiveTimeUs,
                                         int rtpTimestamp);
    
    public abstract void cleanup();

    public abstract int getCapabilities();

    public abstract void setHdrMode(boolean enabled, byte[] hdrMetadata);

    public void onServerCodecModeSupport(long serverCodecModeSupport) {
    }

    public void onPyroWaveFrame(int frameNumber, char frameHostProcessingLatency, long receiveTimeUs,
                                long enqueueTimeUs, long lastPacketReceiveTimeUs, int status, boolean partial, int lostPackets,
                                int cpuUs, int gpuDecodeUs, int rtpTimestamp, long submitNs, long doneNs) {
    }
}

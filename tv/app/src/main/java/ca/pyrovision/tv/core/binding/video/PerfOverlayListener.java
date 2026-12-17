package ca.pyrovision.tv.core.binding.video;

import ca.pyrovision.tv.stream.PerfStats;

public interface PerfOverlayListener {
    void onPerfUpdate(final String text);

    default void onPerfStats(PerfStats stats) {}

    default void onPyroWaveFailed(String why) {}
}

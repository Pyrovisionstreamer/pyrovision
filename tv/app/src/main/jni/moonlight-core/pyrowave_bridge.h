// Pyrovision: moonlight-core's side of the PyroWave hand-off (see pyrowave_sink.h). Pure C over
// Limelight.h types so tv/tools/test-pyrowave-native.sh can test it on the PC.
#pragma once

#include <stdbool.h>
#include <stdint.h>

#include <Limelight.h>

#include "pyrowave_sink.h"

#ifdef __cplusplus
extern "C" {
#endif

// Reused across frames (decoder thread only).
typedef struct {
    uint8_t *data;
    uint32_t capacity;
    PV_PYRO_SEGMENT *segments;
    uint32_t segmentCapacity;
} PV_PYRO_BRIDGE;

// Builds the contiguous frame and its packet map from a decode unit. Returns false when the
// unit is empty or memory runs out (the frame is then dropped).
bool PvPyroBuildFrame(PV_PYRO_BRIDGE *bridge, const DECODE_UNIT *du, PV_PYRO_FRAME *frame);

void PvPyroFreeBridge(PV_PYRO_BRIDGE *bridge);

// Every PyroWave frame is independent, so a frame that waited more than two frame periods while
// a newer one is already queued is skipped unopened instead of costing GPU time the queue needs
// to drain (moonlight-qt does the same).
bool PvPyroShouldSkip(uint64_t nowUs, uint64_t enqueueTimeUs, uint32_t framePeriodUs, int pendingFrames);

#ifdef __cplusplus
}
#endif

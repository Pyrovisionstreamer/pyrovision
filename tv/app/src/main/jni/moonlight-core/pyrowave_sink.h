// Pyrovision: the native hand-off of PyroWave frames from moonlight-core (libmoonlight-core.so)
// to the optional PyroWave renderer (libpyrowave-renderer.so, 64-bit builds only).
//
// moonlight-core cannot link the renderer (it is absent on 32-bit ABIs), so the renderer gives
// Java the address of a PvPyroSubmitFn and a context (PyroWaveNative.nativeSink), and Java hands
// both to moonlight-core (MoonBridge.setPyroWaveSink) before the connection starts. While a
// PyroWave format is negotiated, moonlight-core then passes every decode unit here instead of
// flattening it into a Java byte[]: one copy instead of three, and the per-packet information
// partial-frame recovery needs (lost packets, record starts, critical packet count) survives.
//
// Plain C, shared by both libraries; keep the layout stable between them (both are built from
// this tree into one APK).
#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PV_PYRO_SINK_VERSION 1

// One RTP payload of the frame (one moonlight-common-c buffer).
typedef struct {
    uint32_t offset;
    uint32_t length;
    uint8_t lost;         // BUFFER_TYPE_LOST: zero-filled stand-in for a packet that never arrived
    uint8_t recordStart;  // BUFFER_TYPE_RECORD_START: the host flagged it as starting with a record
    uint16_t reserved;
} PV_PYRO_SEGMENT;

typedef struct {
    const uint8_t *data;              // the frame, contiguous
    uint32_t length;
    const PV_PYRO_SEGMENT *segments;  // tiles [0, length) in order
    uint32_t segmentCount;
    uint32_t criticalPackets;         // DECODE_UNIT.pyrowaveCriticalPackets (0 = not announced)
    uint32_t lostPackets;             // segments with lost set
    int32_t frameNumber;
} PV_PYRO_FRAME;

// What the renderer did with a frame. After PV_PYRO_ERROR or PV_PYRO_SURFACE_LOST the renderer
// is dead: every later frame gets the same status at once, without touching the GPU.
#define PV_PYRO_PRESENTED 0       // decoded (whole or partial) and presented
#define PV_PYRO_DROPPED 1         // not decodable: parse error, coarse level lost, decoder refused
#define PV_PYRO_NOT_SHOWN 2       // decoded but not presented (no swapchain image in time), or
                                  // skipped (stale, or the stream is stopping)
#define PV_PYRO_SURFACE_LOST 3    // the surface went away (app in the background, TV unplugged):
                                  // nothing more is shown, but the renderer did not fail
#define PV_PYRO_ERROR (-1)        // the renderer failed (Vulkan error); the stream should end

typedef struct {
    int32_t status;        // PV_PYRO_*
    uint8_t partial;       // decoded with records missing
    uint8_t reserved[3];
    uint32_t cpuUs;        // time spent in the sink (parse, push, record, submit, present)
    uint32_t gpuDecodeUs;  // GPU decode time of the last completed frame, 0 if unknown
} PV_PYRO_RESULT;

// Called on moonlight-common-c's video decoder thread, never concurrently.
typedef void (*PvPyroSubmitFn)(void *ctx, const PV_PYRO_FRAME *frame, PV_PYRO_RESULT *result);

#ifdef __cplusplus
}
#endif

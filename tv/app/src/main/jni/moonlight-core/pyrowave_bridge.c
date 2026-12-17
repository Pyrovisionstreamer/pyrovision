// Pyrovision: see pyrowave_bridge.h.
#include "pyrowave_bridge.h"

#include <stdlib.h>
#include <string.h>

static bool reserve(void **buf, uint32_t *capacity, uint32_t needed, size_t elementSize) {
    if (needed <= *capacity) {
        return true;
    }
    uint32_t grown = *capacity ? *capacity : 64;
    while (grown < needed) {
        if (grown > UINT32_MAX / 2) {
            return false;
        }
        grown *= 2;
    }
    void *p = realloc(*buf, (size_t)grown * elementSize);
    if (p == NULL) {
        return false;
    }
    *buf = p;
    *capacity = grown;
    return true;
}

bool PvPyroBuildFrame(PV_PYRO_BRIDGE *bridge, const DECODE_UNIT *du, PV_PYRO_FRAME *frame) {
    uint32_t count = 0;
    uint64_t total = 0;
    for (PLENTRY e = du->bufferList; e != NULL; e = e->next) {
        if (e->length <= 0) {
            return false;
        }
        count++;
        total += (uint64_t)e->length;
    }
    if (count == 0 || total > UINT32_MAX) {
        return false;
    }
    if (!reserve((void **)&bridge->data, &bridge->capacity, (uint32_t)total, 1) ||
        !reserve((void **)&bridge->segments, &bridge->segmentCapacity, count, sizeof(PV_PYRO_SEGMENT))) {
        return false;
    }

    uint32_t offset = 0, i = 0, lost = 0;
    for (PLENTRY e = du->bufferList; e != NULL; e = e->next, i++) {
        memcpy(bridge->data + offset, e->data, (size_t)e->length);
        PV_PYRO_SEGMENT *s = &bridge->segments[i];
        s->offset = offset;
        s->length = (uint32_t)e->length;
        s->lost = e->bufferType == BUFFER_TYPE_LOST;
        s->recordStart = e->bufferType == BUFFER_TYPE_RECORD_START;
        s->reserved = 0;
        lost += s->lost;
        offset += (uint32_t)e->length;
    }

    frame->data = bridge->data;
    frame->length = offset;
    frame->segments = bridge->segments;
    frame->segmentCount = count;
    frame->criticalPackets = du->pyrowaveCriticalPackets;
    frame->lostPackets = lost;
    frame->frameNumber = du->frameNumber;
    return true;
}

void PvPyroFreeBridge(PV_PYRO_BRIDGE *bridge) {
    free(bridge->data);
    free(bridge->segments);
    memset(bridge, 0, sizeof(*bridge));
}

bool PvPyroShouldSkip(uint64_t nowUs, uint64_t enqueueTimeUs, uint32_t framePeriodUs, int pendingFrames) {
    if (pendingFrames <= 0 || framePeriodUs == 0 || nowUs <= enqueueTimeUs) {
        return false;
    }
    return nowUs - enqueueTimeUs > 2ull * framePeriodUs;
}

// Host (gcc) test of pyrowave_bridge.c with fake decode units; run by
// tv/tools/test-pyrowave-native.sh. Gradle does not build it.
#include "../pyrowave_bridge.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int failures, checks;
#define CHECK(c) do { checks++; if (!(c)) { failures++; fprintf(stderr, "FAIL %s:%d %s\n", __FILE__, __LINE__, #c); } } while (0)

static LENTRY entry(char *data, int len, int type, LENTRY *next) {
    LENTRY e;
    memset(&e, 0, sizeof(e));
    e.data = data;
    e.length = len;
    e.bufferType = type;
    e.next = next;
    return e;
}

int main(void) {
    PV_PYRO_BRIDGE bridge;
    memset(&bridge, 0, sizeof(bridge));

    char a[100], b[1376], c[60];
    memset(a, 1, sizeof(a));
    memset(b, 0, sizeof(b));     // a lost payload arrives zero-filled
    memset(c, 3, sizeof(c));
    LENTRY e3 = entry(c, sizeof(c), BUFFER_TYPE_RECORD_START, NULL);
    LENTRY e2 = entry(b, sizeof(b), BUFFER_TYPE_LOST, &e3);
    LENTRY e1 = entry(a, sizeof(a), BUFFER_TYPE_RECORD_START, &e2);

    DECODE_UNIT du;
    memset(&du, 0, sizeof(du));
    du.bufferList = &e1;
    du.fullLength = sizeof(a) + sizeof(b) + sizeof(c);
    du.frameNumber = 77;
    du.pyrowaveCriticalPackets = 1;

    PV_PYRO_FRAME f;
    CHECK(PvPyroBuildFrame(&bridge, &du, &f));
    CHECK(f.length == sizeof(a) + sizeof(b) + sizeof(c));
    CHECK(f.segmentCount == 3);
    CHECK(f.segments[0].offset == 0 && f.segments[0].length == 100 && f.segments[0].recordStart && !f.segments[0].lost);
    CHECK(f.segments[1].offset == 100 && f.segments[1].length == 1376 && f.segments[1].lost && !f.segments[1].recordStart);
    CHECK(f.segments[2].offset == 1476 && f.segments[2].recordStart);
    CHECK(f.lostPackets == 1);
    CHECK(f.criticalPackets == 1);
    CHECK(f.frameNumber == 77);
    CHECK(f.data[0] == 1 && f.data[100] == 0 && f.data[1476] == 3 && f.data[f.length - 1] == 3);

    // a bigger frame reuses and grows the buffers
    static char big[200000];
    memset(big, 9, sizeof(big));
    LENTRY g = entry(big, sizeof(big), BUFFER_TYPE_PICDATA, NULL);
    du.bufferList = &g;
    du.pyrowaveCriticalPackets = 0;
    CHECK(PvPyroBuildFrame(&bridge, &du, &f));
    CHECK(f.length == sizeof(big) && f.segmentCount == 1 && !f.segments[0].recordStart && !f.segments[0].lost);
    CHECK(f.data[199999] == 9);

    // empty units are refused
    du.bufferList = NULL;
    CHECK(!PvPyroBuildFrame(&bridge, &du, &f));
    LENTRY z = entry(a, 0, BUFFER_TYPE_PICDATA, NULL);
    du.bufferList = &z;
    CHECK(!PvPyroBuildFrame(&bridge, &du, &f));

    // stale-frame skipping
    CHECK(!PvPyroShouldSkip(100000, 90000, 16667, 1));   // 10 ms old
    CHECK(PvPyroShouldSkip(100000, 60000, 16667, 1));    // 40 ms old, one queued behind it
    CHECK(!PvPyroShouldSkip(100000, 60000, 16667, 0));   // old but nothing newer
    CHECK(!PvPyroShouldSkip(100000, 60000, 0, 3));       // unknown period
    CHECK(!PvPyroShouldSkip(50000, 60000, 16667, 3));    // clock went backwards

    PvPyroFreeBridge(&bridge);
    CHECK(bridge.data == NULL && bridge.capacity == 0);
    printf("bridge_test: %d checks, %d failures\n", checks, failures);
    return failures ? 1 : 0;
}

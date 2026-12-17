// Host (gcc) test of Pyrovision's input bounds fixes in moonlight-common-c's InputStream.c
// (tv/UPSTREAM, 2026-11-09): a motion type of 0 and a negative controller number are refused
// instead of indexing before their state tables, and a relative move sent as an absolute
// position starts from the position last sent (scaled by width - 1, as it was stored). Drives
// the real input send thread under AddressSanitizer; the control stream is replaced by a
// recorder. Run by tools/test-pyrowave-native.sh.
#include "Limelight-internal.h"
#include "Input.h"

#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static int failures, checks;
#define CHECK(c) do { checks++; if (!(c)) { failures++; fprintf(stderr, "FAIL %s:%d %s\n", __FILE__, __LINE__, #c); } } while (0)
#define CHECK_EQ(a, b) do { checks++; if ((long long)(a) != (long long)(b)) { failures++; \
    fprintf(stderr, "FAIL %s:%d %s == %lld, expected %lld\n", __FILE__, __LINE__, #a, (long long)(a), (long long)(b)); } } while (0)

// What InputStream.c and Platform.c need from the rest of the library: a Sunshine host
// (AppVersionQuad[3] < 0) on GFE 7.1.431+ that takes controller motion events
int AppVersionQuad[4] = {7, 1, 431, -1};
STREAM_CONFIGURATION StreamConfig;
CONNECTION_LISTENER_CALLBACKS ListenerCallbacks;
struct sockaddr_storage RemoteAddr;
SOCKADDR_LEN AddrLen;
uint32_t EncryptionFeaturesEnabled;
uint32_t SunshineFeatureFlags = LI_FF_CONTROLLER_TOUCH_EVENTS;
int initializePlatformSockets(void) { return 0; }
void cleanupPlatformSockets(void) {}
void closeSocket(SOCKET s) { (void)s; }
SOCKET connectTcpSocket(struct sockaddr_storage* d, SOCKADDR_LEN l, unsigned short p, int t) { (void)d; (void)l; (void)p; (void)t; return INVALID_SOCKET; }
int enableNoDelay(SOCKET s) { (void)s; return 0; }
void shutdownTcpSocket(SOCKET s) { (void)s; }
int enet_initialize(void) { return 0; }
void enet_deinitialize(void) {}
void enterLowLatencyMode(void) {}
void exitLowLatencyMode(void) {}
void flushInputOnControlStream(void) {}
bool isControlDataInTransit(void) { return false; }
static void logNothing(const char* format, ...) { (void)format; }

// The control stream: the last absolute mouse position and how many motion packets went out
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static int absPackets, motionPackets, lastX = -1, lastY = -1;

int sendInputPacketOnControlStream(unsigned char* data, unsigned int length, uint8_t channelId, uint32_t flags, bool moreData) {
    (void)channelId; (void)flags; (void)moreData;
    if (length < sizeof(NV_INPUT_HEADER)) {
        return 0;
    }
    NV_INPUT_HEADER* header = (NV_INPUT_HEADER*)data;
    pthread_mutex_lock(&lock);
    if (LE32(header->magic) == MOUSE_MOVE_ABS_MAGIC) {
        PNV_ABS_MOUSE_MOVE_PACKET packet = (PNV_ABS_MOUSE_MOVE_PACKET)data;
        lastX = (short)BE16(packet->x);
        lastY = (short)BE16(packet->y);
        absPackets++;
    }
    else if (LE32(header->magic) == SS_CONTROLLER_MOTION_MAGIC) {
        motionPackets++;
    }
    pthread_mutex_unlock(&lock);
    return 0;
}

// MAX_MOTION_EVENTS in InputStream.c (accelerometer and gyroscope)
#define MAX_MOTION_EVENTS_FOR_TEST 2

static int absSent(void) {
    pthread_mutex_lock(&lock);
    int n = absPackets;
    pthread_mutex_unlock(&lock);
    return n;
}

// Waits up to 5 s for the send thread to hand over an absolute position after the first `before`
static void waitForPacketAfter(int before) {
    for (int waited = 0; waited < 5000 && absSent() <= before; waited++) {
        struct timespec ms = {0, 1000000};
        nanosleep(&ms, NULL);
    }
}

static void checkMove(short fromX, short fromY, short dx, short dy, int toX, int toY) {
    int before = absSent();
    CHECK_EQ(LiSendMousePositionEvent(fromX, fromY, 1920, 1080), 0);
    waitForPacketAfter(before);   // sent on its own, not merged with the move
    before = absSent();
    CHECK_EQ(LiSendMouseMoveAsMousePositionEvent(dx, dy, 1920, 1080), 0);
    waitForPacketAfter(before);
    pthread_mutex_lock(&lock);
    CHECK_EQ(lastX, toX);
    CHECK_EQ(lastY, toY);
    pthread_mutex_unlock(&lock);
}

int main(void) {
    ListenerCallbacks.logMessage = logNothing;
    CHECK(IS_SUNSHINE());
    CHECK_EQ(initializeInputStream(), 0);
    CHECK_EQ(startInputStream(), 0);

    // 1. Motion types are 1-based: 0 (and 3) are refused before any state is touched; upstream
    //    let 0 through and wrote currentGamepadSensorState[0][-1] (ASan: global-buffer-overflow)
    CHECK_EQ(LiSendControllerMotionEvent(0, 0, 1.0f, 2.0f, 3.0f), -3);
    CHECK_EQ(LiSendControllerMotionEvent(0, MAX_MOTION_EVENTS_FOR_TEST + 1, 1.0f, 2.0f, 3.0f), -3);
    CHECK_EQ(LiSendControllerMotionEvent(0, LI_MOTION_TYPE_ACCEL, 1.0f, 2.0f, 3.0f), 0);
    CHECK_EQ(LiSendControllerMotionEvent(1, LI_MOTION_TYPE_GYRO, 1.0f, 2.0f, 3.0f), 0);

    // 2. A negative controller number is refused (it indexed before the batch table)
    CHECK_EQ(LiSendMultiControllerEvent(-1, 1, 0x1000, 0, 0, 0, 0, 0, 0), -3);
    CHECK_EQ(LiSendMultiControllerEvent(-17, 1, 0x1000, 0, 0, 0, 0, 0, 0), -3);

    // 3. Relative moves sent as absolute positions start where the last position was
    checkMove(960, 540, 10, -10, 970, 530);
    checkMove(0, 0, -1, -1, 0, 0);
    // from the far edge one step back is one pixel back (upstream: no move, 1920 - 1)
    checkMove(1919, 1079, -1, -1, 1918, 1078);
    checkMove(1919, 1079, 0, 0, 1919, 1079);
    // a move past the far edge stops on its last pixel (upstream: 1920 x 1080 itself)
    checkMove(1919, 1079, 5, 5, 1919, 1079);
    checkMove(1900, 1070, 100, 100, 1919, 1079);

    stopInputStream();
    destroyInputStream();
    pthread_mutex_lock(&lock);
    CHECK(absPackets >= 4);
    CHECK(motionPackets >= 1);
    pthread_mutex_unlock(&lock);
    printf("input_bounds_test: %d checks, %d failures\n", checks, failures);
    return failures ? 1 : 0;
}

// Host (gcc) test of Pyrovision's UTF-8 text change in moonlight-common-c's InputStream.c
// (PYROVISION_PACK_UTF8_TEXT 0, tv/UPSTREAM): one LiSendUtf8TextEvent call takes one input
// queue slot however long its text, and reaches a Sunshine host as one packet per code point,
// the packets of one string batched (moreData) up to its last. Drives the real input send
// thread; the control stream is replaced by a recorder. Run by tools/test-pyrowave-native.sh.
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
// (AppVersionQuad[3] < 0) on GFE 7.1.431+, so input goes over the (encrypted) control stream
int AppVersionQuad[4] = {7, 1, 431, -1};
STREAM_CONFIGURATION StreamConfig;
CONNECTION_LISTENER_CALLBACKS ListenerCallbacks;
struct sockaddr_storage RemoteAddr;
SOCKADDR_LEN AddrLen;
uint32_t EncryptionFeaturesEnabled;
uint32_t SunshineFeatureFlags;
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

// The control stream: every text packet as the send thread hands it over (plaintext)
#define MAX_RECORDED 2048
static struct {
    uint32_t magic, textLength;
    char text[UTF8_TEXT_EVENT_MAX_COUNT];
    uint8_t channelId;
    bool moreData;
    bool lengthMatches;   // the length handed over is the header's size plus the header
} recorded[MAX_RECORDED];
static int recordedCount, otherPackets;
static pthread_mutex_t recordedLock = PTHREAD_MUTEX_INITIALIZER;

int sendInputPacketOnControlStream(unsigned char* data, unsigned int length, uint8_t channelId, uint32_t flags, bool moreData) {
    (void)flags;
    PNV_UNICODE_PACKET packet = (PNV_UNICODE_PACKET)data;
    pthread_mutex_lock(&recordedLock);
    if (length < sizeof(NV_INPUT_HEADER) || LE32(packet->header.magic) != UTF8_TEXT_EVENT_MAGIC) {
        otherPackets++;   // startInputStream's enable-haptics packet
    }
    else if (recordedCount < MAX_RECORDED) {
        uint32_t size = BE32(packet->header.size);
        recorded[recordedCount].magic = LE32(packet->header.magic);
        recorded[recordedCount].textLength = size - sizeof(uint32_t);
        recorded[recordedCount].channelId = channelId;
        recorded[recordedCount].moreData = moreData;
        recorded[recordedCount].lengthMatches = length == sizeof(NV_INPUT_HEADER) + recorded[recordedCount].textLength;
        if (recorded[recordedCount].textLength <= UTF8_TEXT_EVENT_MAX_COUNT) {
            memcpy(recorded[recordedCount].text, packet->text, recorded[recordedCount].textLength);
        }
        recordedCount++;
    }
    pthread_mutex_unlock(&recordedLock);
    return 0;
}

static int recordedSoFar(void) {
    pthread_mutex_lock(&recordedLock);
    int n = recordedCount;
    pthread_mutex_unlock(&recordedLock);
    return n;
}

// Waits up to 5 s for the send thread to hand over `count` packets in all
static void waitForPackets(int count) {
    for (int waited = 0; waited < 5000 && recordedSoFar() < count; waited++) {
        struct timespec ms = {0, 1000000};
        nanosleep(&ms, NULL);
    }
}

// The four UTF-8 lengths: a, é (U+00E9), 中 (U+4E2D), U+1F600
static const char* const CODE_POINTS[] = {"a", "\xC3\xA9", "\xE4\xB8\xAD", "\xF0\x9F\x98\x80"};

// Checks packets [first, first + n) against code points CODE_POINTS[(start + i) % 4]
static void checkOneCodePointEach(int first, int n, int start) {
    for (int i = 0; i < n; i++) {
        const char* expected = CODE_POINTS[(start + i) % 4];
        CHECK_EQ(recorded[first + i].magic, UTF8_TEXT_EVENT_MAGIC);
        CHECK(recorded[first + i].lengthMatches);
        CHECK_EQ(recorded[first + i].channelId, CTRL_CHANNEL_KEYBOARD);
        CHECK_EQ(recorded[first + i].textLength, strlen(expected));
        CHECK(memcmp(recorded[first + i].text, expected, strlen(expected)) == 0);
        // the packets of one string go out batched, the last one flushes
        CHECK_EQ(recorded[first + i].moreData, i + 1 < n);
    }
}

int main(void) {
    ListenerCallbacks.logMessage = logNothing;
    CHECK(IS_SUNSHINE());
    CHECK_EQ(initializeInputStream(), 0);
    CHECK_EQ(startInputStream(), 0);

    // 1. 400 code points of 1 to 4 bytes (1000 bytes of UTF-8) in one call: accepted (one queue
    //    slot of 150), and 400 packets of one code point each, none packed, nothing refused
    char text[1000];
    size_t length = 0;
    for (int i = 0; i < 400; i++) {
        const char* cp = CODE_POINTS[i % 4];
        memcpy(&text[length], cp, strlen(cp));
        length += strlen(cp);
    }
    CHECK_EQ(length, sizeof(text));
    CHECK_EQ(LiSendUtf8TextEvent(text, (unsigned int)length), 0);
    waitForPackets(400);
    CHECK_EQ(recordedSoFar(), 400);
    checkOneCodePointEach(0, 400, 0);

    // 2. Three one-code-point strings in a row: one packet each, each the last of its string
    int refused = 0;
    for (int s = 0; s < 3; s++) {
        if (LiSendUtf8TextEvent(CODE_POINTS[s], (unsigned int)strlen(CODE_POINTS[s])) != 0) refused++;
    }
    CHECK_EQ(refused, 0);
    waitForPackets(403);
    CHECK_EQ(recordedSoFar(), 403);
    for (int s = 0; s < 3; s++) {
        checkOneCodePointEach(400 + s, 1, s);   // one string, one packet, moreData false
    }

    stopInputStream();
    destroyInputStream();
    CHECK_EQ(otherPackets, 1);
    printf("text_packets_test: %d checks, %d failures\n", checks, failures);
    return failures ? 1 : 0;
}

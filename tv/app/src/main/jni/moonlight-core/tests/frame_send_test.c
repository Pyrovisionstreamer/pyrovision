// Host (gcc) test of Pyrovision's Frame send measurement in moonlight-common-c's RtpVideoQueue.c:
// every packet of a delivered frame carries frameLastRecvTimeUs, the arrival of the last packet
// the frame used, on the clock of receiveTimeUs (the first packet's arrival, which the
// depacketizer puts in DECODE_UNIT.receiveTimeUs; VideoDepacketizer.c copies this one into
// DECODE_UNIT.lastPacketReceiveTimeUs). A settable clock stands for the packets' arrival times.
// Run by tv/tools/test-pyrowave-native.sh; Gradle does not build it.
#include "Limelight-internal.h"
#include "RtpVideoQueue.h"
#include "rs.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int failures, checks;
#define CHECK(c) do { checks++; if (!(c)) { failures++; fprintf(stderr, "FAIL %s:%d %s\n", __FILE__, __LINE__, #c); } } while (0)
#define CHECK_EQ(a, b) do { checks++; if ((long long)(a) != (long long)(b)) { failures++; \
    fprintf(stderr, "FAIL %s:%d %s == %lld, expected %lld\n", __FILE__, __LINE__, #a, (long long)(a), (long long)(b)); } } while (0)

// What RtpVideoQueue.c needs from the rest of the library
int AppVersionQuad[4] = {7, 1, 431, 0};
STREAM_CONFIGURATION StreamConfig;
CONNECTION_LISTENER_CALLBACKS ListenerCallbacks;
int NegotiatedVideoFormat = VIDEO_FORMAT_H265;
static uint64_t nowUs = 1000000;
bool isReferenceFrameInvalidationEnabled(void) { return true; }
// Every clock read the queue makes: Frame send must add none per packet outside a frame's last
// FEC block (owner's rule), so the cases below count them per frame
static int clockReads;
uint64_t PltGetMicroseconds(void) { clockReads++; return nowUs; }
void connectionSawFrame(uint32_t frameIndex) { (void)frameIndex; }
void connectionSendFrameFecStatus(PSS_FRAME_FEC_STATUS fecStatus) { (void)fecStatus; }
void notifyFrameLost(unsigned int frameNumber, bool speculative) { (void)frameNumber; (void)speculative; }
static void logNothing(const char *format, ...) { (void)format; }

// The depacketizer's side: what it would see of each delivered frame
static int framesDelivered;
static uint32_t frameIndexSeen;
static uint64_t frameFirstUs, frameLastUs;
static bool stampsAgree = true;
void queueRtpPacket(PRTPV_QUEUE_ENTRY entry) {
    int dataOffset = sizeof(RTP_PACKET) + ((entry->packet->header & FLAG_EXTENSION) ? 4 : 0);
    PNV_VIDEO_PACKET nv = (PNV_VIDEO_PACKET)(((char*)entry->packet) + dataOffset);
    if (!framesDelivered || nv->frameIndex != frameIndexSeen) {
        // the frame's first packet: VideoDepacketizer.c takes its receiveTimeUs as the frame's
        framesDelivered++;
        frameIndexSeen = nv->frameIndex;
        frameFirstUs = entry->receiveTimeUs;
        frameLastUs = entry->frameLastRecvTimeUs;
    }
    else if (entry->frameLastRecvTimeUs != frameLastUs) {
        stampsAgree = false;  // every packet of a frame must carry the same last time
    }
    free(entry->packet);
}

static long long frameSendUs(void) {
    return (long long)(frameLastUs - frameFirstUs);
}

#define PACKET_SIZE 1392
#define RECEIVE_SIZE (PACKET_SIZE + MAX_RTP_HEADER_SIZE)
#define MAX_TOTAL 64

static RTP_VIDEO_QUEUE queue;
// The first frame's sequence numbers wrap (65530 .. 5)
static uint16_t nextSeq = 65530;
static uint32_t nextStreamIndex = 1;
static uint8_t shards[MAX_TOTAL][RECEIVE_SIZE];

// One FEC block of `data` data packets and fecPct % parity, laid out as the host does
// (rtp_counters_test.c makeBlock): returns the packet count. PyroWave's first packet of a frame
// starts a record with the short frame header (0x01) that announces 1 critical packet.
static int makeBlock(uint32_t frameIndex, int block, int lastBlock, int data, int fecPct) {
    int parity = (data * fecPct + 99) / 100;
    int total = data + parity;
    uint16_t low = nextSeq;
    nextSeq = (uint16_t)(nextSeq + total);
    memset(shards, 0, sizeof(shards));
    for (int i = 0; i < data; i++) {
        PNV_VIDEO_PACKET nv = (PNV_VIDEO_PACKET)(shards[i] + MAX_RTP_HEADER_SIZE);
        nv->streamPacketIndex = nextStreamIndex++ << 8;
        // Sunshine marks the first and last data packet of every block
        nv->flags = FLAG_CONTAINS_PIC_DATA | (i == 0 ? FLAG_SOF : 0) | (i == data - 1 ? FLAG_EOF : 0);
        nv->multiFecFlags = 0x10;
        uint8_t *payload = (uint8_t *)(nv + 1);
        for (int b = 0; b < PACKET_SIZE - (int)sizeof(NV_VIDEO_PACKET); b++) {
            payload[b] = (uint8_t)(frameIndex * 31 + block * 13 + i * 7 + b);
        }
        if (block == 0 && i == 0) {
            nv->extraFlags = (NegotiatedVideoFormat & VIDEO_FORMAT_MASK_PYROWAVE) ? NV_VIDEO_PACKET_EXTRA_FLAG_PYROWAVE_RECORD_START : 0;
            memset(payload, 0, 8);
            payload[0] = 0x01;
            payload[3] = 2;
            payload[6] = 1;  // critical packets
        }
    }
    if (parity > 0) {
        uint8_t *ptrs[MAX_TOTAL];
        for (int i = 0; i < total; i++) ptrs[i] = shards[i];
        reed_solomon *rs = reed_solomon_new(data, parity);
        CHECK(rs != NULL);
        CHECK_EQ(reed_solomon_encode(rs, ptrs, total, RECEIVE_SIZE), 0);
        reed_solomon_release(rs);
    }
    for (int i = 0; i < total; i++) {
        PRTP_PACKET rtp = (PRTP_PACKET)shards[i];
        rtp->header = 0x80 | FLAG_EXTENSION;
        rtp->sequenceNumber = (uint16_t)(low + i);
        rtp->timestamp = frameIndex * 1500;
        PNV_VIDEO_PACKET nv = (PNV_VIDEO_PACKET)(shards[i] + MAX_RTP_HEADER_SIZE);
        nv->frameIndex = frameIndex;
        nv->multiFecBlocks = (uint8_t)((block << 4) | (lastBlock << 6));
        nv->fecInfo = ((uint32_t)data << 22) | ((uint32_t)i << 12) | ((uint32_t)fecPct << 4);
    }
    return total;
}

// Packet i of the block made last arrives at the current time
static void arrive(int i) {
    uint8_t *buffer = malloc(RECEIVE_SIZE + sizeof(RTPV_QUEUE_ENTRY));
    memcpy(buffer, shards[i], RECEIVE_SIZE);
    if (RtpvAddPacket(&queue, (PRTP_PACKET)buffer, RECEIVE_SIZE, (PRTPV_QUEUE_ENTRY)&buffer[RECEIVE_SIZE]) != RTPF_RET_QUEUED) {
        free(buffer);
    }
}

// Sends a block in order, one packet every `stepUs`, without the packets in `dropMask`;
// returns the arrival time of the last packet sent
static uint64_t sendBlock(uint32_t frameIndex, int block, int lastBlock, int data, int fecPct,
                          uint64_t dropMask, uint64_t stepUs) {
    int total = makeBlock(frameIndex, block, lastBlock, data, fecPct);
    uint64_t last = 0;
    for (int i = 0; i < total; i++) {
        if (dropMask & (1ull << i)) continue;
        if (last != 0) nowUs += stepUs;
        arrive(i);
        last = nowUs;
    }
    return last;
}

static uint64_t sendFrame(uint32_t frameIndex, int data, int fecPct, uint64_t dropMask, uint64_t stepUs) {
    return sendBlock(frameIndex, 0, 0, data, fecPct, dropMask, stepUs);
}

int main(void) {
    reed_solomon_init();
    StreamConfig.packetSize = PACKET_SIZE;
    ListenerCallbacks.logMessage = logNothing;
    RtpvInitializeQueue(&queue);
    // as if the stream had run for a while: the queue expects the first frame's sequence numbers
    queue.nextContiguousSequenceNumber = nextSeq;

    // --- HEVC (FEC 20 %) ---

    // 1. A whole frame: 10 data packets 100 us apart, then its parity (rejected: the frame is
    //    done at the last data packet, which is the last one used). 9 gaps: 900 us. Its
    //    sequence numbers wrap: 65530 .. 65535, 0 .. 5.
    uint64_t start = nowUs;
    int delivered = framesDelivered;
    makeBlock(1, 0, 0, 10, 20);
    for (int i = 0; i < 12; i++) {
        if (i > 0) nowUs += 100;
        arrive(i);
    }
    CHECK_EQ(framesDelivered - delivered, 1);
    CHECK_EQ(frameFirstUs, start);
    CHECK_EQ(frameSendUs(), 900);
    CHECK(stampsAgree);
    CHECK_EQ(nextSeq, 6);

    // 2. Out of order: data 0, 2, 1, 4, 3, 6, 5, 8, 7, 9; the last one used is the last to arrive
    nowUs += 5000;
    start = nowUs;
    makeBlock(2, 0, 0, 10, 20);
    int order[10] = {0, 2, 1, 4, 3, 6, 5, 8, 7, 9};
    for (int k = 0; k < 10; k++) {
        if (k > 0) nowUs += 50;
        arrive(order[k]);
    }
    CHECK_EQ(frameFirstUs, start);
    CHECK_EQ(frameSendUs(), 450);
    // and when the frame's first data packet comes late: the first to arrive starts the time
    nowUs += 5000;
    start = nowUs;
    makeBlock(3, 0, 0, 10, 20);
    for (int k = 9; k >= 0; k--) {
        if (k < 9) nowUs += 40;
        arrive(k);
    }
    CHECK_EQ(frameIndexSeen, 3);
    CHECK_EQ(frameSendUs(), 360);

    // 3. FEC: data 3 lost; parity 0 completes the block and is the last packet used
    nowUs += 5000;
    uint64_t last = sendFrame(4, 10, 20, 1ull << 3, 100);
    CHECK_EQ(frameIndexSeen, 4);
    CHECK_EQ(frameSendUs(), 900);  // 9 data + 1 parity: 10 packets, 9 gaps
    CHECK_EQ(frameLastUs, last - 100);  // parity 1 came after the frame was done: not used

    // 4. Two FEC blocks: from block 0's first packet to block 1's last data packet
    nowUs += 5000;
    start = nowUs;
    sendBlock(5, 0, 1, 10, 20, 0, 100);   // block 0 done at 900; its parity is rejected
    nowUs += 100;
    sendBlock(5, 1, 1, 10, 20, 0, 100);
    CHECK_EQ(frameIndexSeen, 5);
    CHECK_EQ(frameFirstUs, start);
    // block 0: 12 packets (11 gaps), +100, block 1's data: 9 gaps
    CHECK_EQ(frameSendUs(), 1100 + 100 + 900);
    CHECK(stampsAgree);

    // 5. A one-packet frame takes 0 ms
    nowUs += 5000;
    sendFrame(6, 1, 20, 0, 100);
    CHECK_EQ(frameIndexSeen, 6);
    CHECK_EQ(frameSendUs(), 0);

    // 6. More lost than FEC rebuilds: never delivered (a dropped frame isn't measured), and the
    //    next frame's time is its own
    nowUs += 5000;
    delivered = framesDelivered;
    sendFrame(7, 10, 20, (1ull << 1) | (1ull << 2) | (1ull << 5), 100);
    nowUs += 7000;
    sendFrame(8, 10, 20, 0, 30);
    CHECK_EQ(framesDelivered - delivered, 1);
    CHECK_EQ(frameIndexSeen, 8);
    CHECK_EQ(frameSendUs(), 270);

    // --- PyroWave ---
    NegotiatedVideoFormat = VIDEO_FORMAT_PYROWAVE;

    // 7. Whole, no parity: done at the last data packet
    nowUs += 5000;
    sendFrame(10, 20, 0, 0, 200);
    CHECK_EQ(frameIndexSeen, 10);
    CHECK_EQ(frameSendUs(), 19 * 200);

    // 8. An interior hole (packet 7 lost): the final packet arrives, the queue waits 1 ms of
    //    silence and delivers the frame with the hole. Send time ends at the final packet.
    nowUs += 5000;
    start = nowUs;
    delivered = framesDelivered;
    last = sendFrame(11, 20, 0, 1ull << 7, 200);
    CHECK_EQ(framesDelivered - delivered, 0);  // waiting for the hole
    CHECK(!RtpvExpirePendingFrame(&queue, nowUs + 500));
    nowUs += 1000;
    CHECK(RtpvExpirePendingFrame(&queue, nowUs));
    CHECK_EQ(framesDelivered - delivered, 1);
    CHECK_EQ(frameIndexSeen, 11);
    CHECK_EQ(frameFirstUs, start);
    CHECK_EQ(frameLastUs, last);
    CHECK_EQ(frameSendUs(), 18 * 200);       // 19 packets arrived
    CHECK(frameLastUs < nowUs);              // the silence is not in it
    CHECK(stampsAgree);

    // 9. The tail is lost (packets 17-19): released after 3 ms of silence; the last packet that
    //     arrived ends the send time
    nowUs += 5000;
    start = nowUs;
    last = sendFrame(12, 20, 0, (1ull << 17) | (1ull << 18) | (1ull << 19), 150);
    CHECK(!RtpvExpirePendingFrame(&queue, nowUs + 2000));
    nowUs += 3000;
    CHECK(RtpvExpirePendingFrame(&queue, nowUs));
    CHECK_EQ(frameIndexSeen, 12);
    CHECK_EQ(frameLastUs, last);
    CHECK_EQ(frameSendUs(), 16 * 150);

    // 10. With parity and more lost than it rebuilds: delivered with holes when the next frame
    //     starts. Its last packet is its own last parity packet, not the next frame's first.
    nowUs += 5000;
    start = nowUs;
    last = sendFrame(13, 10, 20, (1ull << 1) | (1ull << 2) | (1ull << 5), 100);
    nowUs += 8000;  // the gap until the next frame
    makeBlock(14, 0, 0, 10, 20);
    arrive(0);
    CHECK_EQ(frameIndexSeen, 13);
    CHECK_EQ(frameFirstUs, start);
    CHECK_EQ(frameLastUs, last);
    CHECK_EQ(frameSendUs(), 800);  // 7 data + 2 parity: 9 packets, 8 gaps
    for (int i = 1; i < 10; i++) {
        nowUs += 10;
        arrive(i);
    }
    CHECK_EQ(frameIndexSeen, 14);
    CHECK_EQ(frameSendUs(), 90);

    // 11. A one-packet PyroWave frame takes 0 ms
    nowUs += 5000;
    sendFrame(15, 1, 0, 0, 100);
    CHECK_EQ(frameIndexSeen, 15);
    CHECK_EQ(frameSendUs(), 0);
    CHECK(stampsAgree);

    // --- Clock reads, more block layouts, duplicates ---
    // A frame reads the clock once per FEC block when the block starts (upstream's
    // bufferFirstRecvTimeUs); Frame send adds, in the frame's last block only, one read for
    // HEVC/AV1 (when the block can complete) and one per later accepted packet for PyroWave.
    int reads;

    // 12. Case 11's one-packet PyroWave frame, fresh: one clock read (its block's start)
    nowUs += 5000;
    reads = clockReads;
    sendFrame(16, 1, 0, 0, 100);
    CHECK_EQ(clockReads - reads, 1);
    CHECK_EQ(frameSendUs(), 0);

    // 13. PyroWave: block 0 carries the critical data with FEC, the last block none (the
    //     engine's layout): block 0 reads only at its start, the last block at its start and
    //     for each of its 9 later packets: 2 + 9
    nowUs += 5000;
    start = nowUs;
    reads = clockReads;
    sendBlock(17, 0, 1, 10, 20, 0, 100);    // done at its 10th packet; parity rejected
    nowUs += 100;
    last = sendBlock(17, 1, 1, 10, 0, 0, 100);
    CHECK_EQ(frameIndexSeen, 17);
    CHECK_EQ(clockReads - reads, 2 + 9);
    CHECK_EQ(frameFirstUs, start);
    CHECK_EQ(frameLastUs, last);
    CHECK_EQ(frameSendUs(), 1100 + 100 + 900);
    CHECK(stampsAgree);

    // 14. PyroWave, two blocks: block 0 loses more than its parity rebuilds and is delivered
    //     with holes when block 1 starts (the next-block boundary); the frame ends at block 1's
    //     last packet and block 0 reads no clock beyond its start
    nowUs += 5000;
    start = nowUs;
    reads = clockReads;
    delivered = framesDelivered;
    sendBlock(18, 0, 1, 10, 20, (1ull << 1) | (1ull << 2) | (1ull << 5), 100);  // 9 packets
    nowUs += 300;
    last = sendBlock(18, 1, 1, 10, 0, 0, 100);
    CHECK_EQ(framesDelivered - delivered, 1);
    CHECK_EQ(frameIndexSeen, 18);
    CHECK_EQ(clockReads - reads, 2 + 9);
    CHECK_EQ(frameFirstUs, start);
    CHECK_EQ(frameLastUs, last);
    CHECK_EQ(frameSendUs(), 800 + 300 + 900);

    // 15. PyroWave duplicate: the final packet comes again after it (rejected): the frame still
    //     ends at the first copy, the duplicate reads no clock and doesn't extend the silence
    nowUs += 5000;
    start = nowUs;
    last = sendFrame(19, 10, 0, 1ull << 4, 100);   // a hole: waits for silence
    reads = clockReads;
    nowUs += 500;
    arrive(9);                                       // the duplicate
    CHECK_EQ(clockReads - reads, 0);
    CHECK(RtpvExpirePendingFrame(&queue, last + 1000));
    CHECK_EQ(frameIndexSeen, 19);
    CHECK_EQ(frameLastUs, last);
    CHECK_EQ(frameSendUs(), 800);

    // --- HEVC again ---
    NegotiatedVideoFormat = VIDEO_FORMAT_H265;

    // 16. One block, in order: its start, then one read when it can complete
    nowUs += 5000;
    reads = clockReads;
    sendFrame(20, 10, 20, 0, 100);
    CHECK_EQ(frameIndexSeen, 20);
    CHECK_EQ(clockReads - reads, 2);
    CHECK_EQ(frameSendUs(), 900);

    // 17. A duplicate data packet in the middle changes nothing
    nowUs += 5000;
    start = nowUs;
    reads = clockReads;
    makeBlock(21, 0, 0, 10, 20);
    for (int i = 0; i < 10; i++) {
        if (i > 0) nowUs += 100;
        arrive(i);
        if (i == 4) { nowUs += 50; arrive(3); }   // data 3 again
    }
    CHECK_EQ(frameIndexSeen, 21);
    CHECK_EQ(clockReads - reads, 2);
    CHECK_EQ(frameSendUs(), 950);

    // 18. Three blocks, and four: one read per block start plus one for the frame
    for (int blocks = 3; blocks <= 4; blocks++) {
        uint32_t frame = (uint32_t)(19 + blocks);   // 22, 23
        nowUs += 5000;
        start = nowUs;
        reads = clockReads;
        for (int b = 0; b < blocks; b++) {
            if (b > 0) nowUs += 100;
            last = sendBlock(frame, b, blocks - 1, 10, 20, 0, 100);
        }
        CHECK_EQ(frameIndexSeen, frame);
        CHECK_EQ(clockReads - reads, blocks + 1);
        CHECK_EQ(frameFirstUs, start);
        // each earlier block: 12 packets (11 gaps) + 100; the last block's data: 9 gaps
        CHECK_EQ(frameSendUs(), (blocks - 1) * (1100 + 100) + 900);
        CHECK(stampsAgree);
    }

    // 19. FEC rebuilds the last block of a two-block frame: its parity 0 is the last packet
    //     used (its parity 1 arrives later, after the frame is done)
    nowUs += 5000;
    start = nowUs;
    reads = clockReads;
    sendBlock(24, 0, 1, 10, 20, 0, 100);
    nowUs += 100;
    last = sendBlock(24, 1, 1, 10, 20, 1ull << 4, 100);
    CHECK_EQ(frameIndexSeen, 24);
    CHECK_EQ(clockReads - reads, 2 + 1);
    CHECK_EQ(frameLastUs, last - 100);
    CHECK_EQ(frameSendUs(), 1100 + 100 + 900);

    RtpvCleanupQueue(&queue);
    printf("frame_send_test: %d checks, %d failures\n", checks, failures);
    return failures ? 1 : 0;
}

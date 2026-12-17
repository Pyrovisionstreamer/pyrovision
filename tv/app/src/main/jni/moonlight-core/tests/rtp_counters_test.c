// Host (gcc) test of Pyrovision's video network counters in moonlight-common-c's
// RtpVideoQueue.c (RTP_VIDEO_STATS pv*, packetCountFecRecovered/Failed): synthetic HEVC FEC
// blocks with real Reed-Solomon parity, sent clean, with a hole FEC repairs, with more loss
// than parity, with a lost tail and with a whole frame missing; then frames of several FEC
// blocks with a whole block lost (pvFrameCountDropped), and a frame FEC can't rebuild without
// RFI (upstream 62e0663: no speculative loss report then), and the same loss on PyroWave, whose
// frames are delivered with holes instead (5862e83). Run by tv/tools/test-pyrowave-native.sh;
// Gradle does not build it.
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
static uint64_t fakeNowUs = 1000;
static int framesLostReported, speculativeLossReports, packetsSubmitted, lostPacketsSubmitted;
static bool rfiEnabled = true;
bool isReferenceFrameInvalidationEnabled(void) { return rfiEnabled; }
uint64_t PltGetMicroseconds(void) { return fakeNowUs++; }
void connectionSawFrame(uint32_t frameIndex) { (void)frameIndex; }
void connectionSendFrameFecStatus(PSS_FRAME_FEC_STATUS fecStatus) { (void)fecStatus; }
void notifyFrameLost(unsigned int frameNumber, bool speculative) { (void)frameNumber; framesLostReported++; speculativeLossReports += speculative; }
void queueRtpPacket(PRTPV_QUEUE_ENTRY queueEntry) { packetsSubmitted++; lostPacketsSubmitted += queueEntry->isLost; free(queueEntry->packet); }
static void logNothing(const char *format, ...) { (void)format; }

#define PACKET_SIZE 1392
#define RECEIVE_SIZE (PACKET_SIZE + MAX_RTP_HEADER_SIZE)
#define DATA 10
#define FEC_PCT 20
#define PARITY ((DATA * FEC_PCT + 99) / 100)
#define TOTAL (DATA + PARITY)

static RTP_VIDEO_QUEUE queue;
static uint16_t nextSeq = 100;

// One FEC block of DATA data packets + PARITY parity packets: block `block` of a frame whose
// last block is `lastBlock`, as the host lays them out (Vibepollo stream.cpp): the data
// packets' flags and stream index are set before the parity is computed over whole receive
// buffers; then every packet, parity included, gets its RTP header, fecInfo, multiFecBlocks and
// frameIndex, which FEC recovery patches back. Each block has its own sequence numbers.
static void makeBlock(uint32_t frameIndex, int block, int lastBlock, uint8_t shards[TOTAL][RECEIVE_SIZE]) {
    uint16_t low = nextSeq;
    nextSeq = (uint16_t)(nextSeq + TOTAL);
    memset(shards, 0, (size_t)TOTAL * RECEIVE_SIZE);
    for (int i = 0; i < DATA; i++) {
        PNV_VIDEO_PACKET nv = (PNV_VIDEO_PACKET)(shards[i] + MAX_RTP_HEADER_SIZE);
        nv->streamPacketIndex = (uint32_t)(low + i) << 8;
        nv->flags = FLAG_CONTAINS_PIC_DATA | (block == 0 && i == 0 ? FLAG_SOF : 0) |
                    (block == lastBlock && i == DATA - 1 ? FLAG_EOF : 0);
        nv->multiFecFlags = 0x10;
        for (int b = MAX_RTP_HEADER_SIZE + (int)sizeof(NV_VIDEO_PACKET); b < RECEIVE_SIZE; b++) {
            shards[i][b] = (uint8_t)(frameIndex * 31 + block * 13 + i * 7 + b);
        }
    }
    uint8_t *ptrs[TOTAL];
    for (int i = 0; i < TOTAL; i++) ptrs[i] = shards[i];
    reed_solomon *rs = reed_solomon_new(DATA, PARITY);
    CHECK(rs != NULL);
    CHECK_EQ(reed_solomon_encode(rs, ptrs, TOTAL, RECEIVE_SIZE), 0);
    reed_solomon_release(rs);
    for (int i = 0; i < TOTAL; i++) {
        PRTP_PACKET rtp = (PRTP_PACKET)shards[i];
        rtp->header = 0x80 | FLAG_EXTENSION;
        rtp->sequenceNumber = (uint16_t)(low + i);
        rtp->timestamp = frameIndex * 1500;
        PNV_VIDEO_PACKET nv = (PNV_VIDEO_PACKET)(shards[i] + MAX_RTP_HEADER_SIZE);
        nv->frameIndex = frameIndex;
        nv->multiFecBlocks = (uint8_t)((block << 4) | (lastBlock << 6));
        nv->fecInfo = ((uint32_t)DATA << 22) | ((uint32_t)i << 12) | ((uint32_t)FEC_PCT << 4);
    }
}

// One frame of a single FEC block
static void makeFrame(uint32_t frameIndex, uint8_t shards[TOTAL][RECEIVE_SIZE]) {
    makeBlock(frameIndex, 0, 0, shards);
}

static void sendPacket(uint8_t shard[RECEIVE_SIZE]) {
    uint8_t *buffer = malloc(RECEIVE_SIZE + sizeof(RTPV_QUEUE_ENTRY));
    memcpy(buffer, shard, RECEIVE_SIZE);
    if (RtpvAddPacket(&queue, (PRTP_PACKET)buffer, RECEIVE_SIZE, (PRTPV_QUEUE_ENTRY)&buffer[RECEIVE_SIZE]) != RTPF_RET_QUEUED) {
        free(buffer);
    }
}

// Sends frame `frameIndex` without the packets whose bit is set in `dropMask` (bit i = packet i)
static void sendFrame(uint32_t frameIndex, uint32_t dropMask) {
    static uint8_t shards[TOTAL][RECEIVE_SIZE];
    makeFrame(frameIndex, shards);
    for (int i = 0; i < TOTAL; i++) {
        if (!(dropMask & (1u << i))) sendPacket(shards[i]);
    }
}

// Sends frame `frameIndex` of `blocks` FEC blocks; dropMasks[b] as in sendFrame for block b
// (ALL: the whole block is lost). Every block's sequence numbers are used, sent or not.
#define ALL 0xffffffffu
static void sendBlocks(uint32_t frameIndex, int blocks, const uint32_t *dropMasks) {
    static uint8_t shards[TOTAL][RECEIVE_SIZE];
    for (int b = 0; b < blocks; b++) {
        makeBlock(frameIndex, b, blocks - 1, shards);
        for (int i = 0; i < TOTAL; i++) {
            if (!(dropMasks[b] & (1u << i))) sendPacket(shards[i]);
        }
    }
}

int main(void) {
    reed_solomon_init();
    StreamConfig.packetSize = PACKET_SIZE;
    ListenerCallbacks.logMessage = logNothing;
    RtpvInitializeQueue(&queue);
    const RTP_VIDEO_STATS *s = &queue.stats;

    // 1. Clean: complete as soon as the data is in; the late parity is rejected, never lost.
    sendFrame(1, 0);
    CHECK_EQ(s->pvPacketCountReceived, 0);   // counted when the queue moves past the block
    sendFrame(2, 0);
    CHECK_EQ(s->pvPacketCountReceived, DATA);
    CHECK_EQ(s->pvPacketCountLost, 0);
    CHECK_EQ(s->packetCountFecRecovered, 0);
    CHECK_EQ(s->packetCountFecFailed, 0);
    int submitted = packetsSubmitted;
    CHECK_EQ(submitted, 2 * DATA);

    // 2. Data packet 3 lost: one parity packet rebuilds it (frame 3)
    sendFrame(3, 1u << 3);
    CHECK_EQ(packetsSubmitted - submitted, DATA);  // the whole frame reached the depacketizer
    sendFrame(4, 0);
    CHECK_EQ(s->pvPacketCountReceived, DATA + DATA + DATA);  // frames 1, 2, 3 (9 data + 1 parity)
    CHECK_EQ(s->pvPacketCountLost, 1);
    CHECK_EQ(s->packetCountFecRecovered, 1);
    CHECK_EQ(s->packetCountFecFailed, 0);
    CHECK_EQ(s->pvPacketCountDataUnrecovered, 0);

    // 3. Four data packets lost, only two parity packets: frame 5 cannot be rebuilt
    framesLostReported = 0;
    sendFrame(5, (1u << 1) | (1u << 2) | (1u << 5) | (1u << 6));
    sendFrame(6, 0);
    CHECK_EQ(s->pvPacketCountReceived, 4 * DATA + (DATA - 4 + PARITY));  // frames 1-4, frame 5's 8
    CHECK_EQ(s->pvPacketCountLost, 1 + 4);
    CHECK_EQ(s->packetCountFecRecovered, 1);
    CHECK_EQ(s->packetCountFecFailed, 1);
    CHECK_EQ(s->pvPacketCountDataUnrecovered, 4);
    CHECK(framesLostReported > 0);  // upstream's own loss report still happens
    CHECK(speculativeLossReports > 0);  // with RFI, ahead of the next frame

    // 4. The tail is lost (last two data packets and all parity): it never completes, and
    //    everything after the highest packet received counts as lost when frame 8 starts
    uint32_t tail = (1u << (DATA - 2)) | (1u << (DATA - 1));
    for (int p = 0; p < PARITY; p++) tail |= 1u << (DATA + p);
    sendFrame(7, tail);
    uint32_t lostBefore = s->pvPacketCountLost;
    uint32_t receivedBefore = s->pvPacketCountReceived;
    sendFrame(8, 0);
    CHECK_EQ(s->pvPacketCountReceived - receivedBefore, DATA - 2);  // frame 7's 8 (frame 6 counted when 7 began)
    CHECK_EQ(s->pvPacketCountLost - lostBefore, 2 + PARITY);
    CHECK_EQ(s->pvPacketCountDataUnrecovered, 4 + 2);
    CHECK_EQ(s->packetCountFecFailed, 2);

    // 5. Frame 9 never arrives at all, frame 10 does
    CHECK_EQ(s->pvFrameCountUnseen, 0);
    sendFrame(10, 0);
    CHECK_EQ(s->pvFrameCountUnseen, 1);
    sendFrame(11, 0);
    CHECK_EQ(s->pvFrameCountUnseen, 1);

    // 6. Reordered: parity 0 overtakes data 9. With 9 data + 1 parity the block completes by
    //    FEC at once, and data 9 arrives after the frame is done: it counts as lost (too late
    //    to use), and as recovered. Vibepollo sends in order; Wi-Fi rarely reorders.
    lostBefore = s->pvPacketCountLost;
    {
        static uint8_t shards[TOTAL][RECEIVE_SIZE];
        makeFrame(12, shards);
        for (int i = 0; i < DATA - 1; i++) sendPacket(shards[i]);
        sendPacket(shards[DATA]);
        sendPacket(shards[DATA - 1]);  // rejected: the frame is done
    }
    sendFrame(13, 0);
    CHECK_EQ(s->pvPacketCountLost - lostBefore, 1);
    CHECK_EQ(s->packetCountFecRecovered, 2);

    // --- Frames of several FEC blocks ---
    CHECK_EQ(s->pvFrameCountDropped, 0);
    uint32_t unseenBefore = s->pvFrameCountUnseen;

    // 7. Clean, three blocks: delivered whole, every block counted, nothing dropped
    uint32_t clean3[3] = {0, 0, 0};
    submitted = packetsSubmitted;
    receivedBefore = s->pvPacketCountReceived;
    lostBefore = s->pvPacketCountLost;
    sendBlocks(14, 3, clean3);
    CHECK_EQ(packetsSubmitted - submitted, 3 * DATA);
    sendFrame(15, 0);
    CHECK_EQ(s->pvPacketCountReceived - receivedBefore, DATA + 3 * DATA);  // frame 13, then 14's three blocks
    CHECK_EQ(s->pvPacketCountLost, lostBefore);
    CHECK_EQ(s->pvFrameCountDropped, 0);

    // 8. The middle block of frame 16 is lost whole: block 2's first packet finds block 1
    //    missing, the frame is given up and the rest of it is rejected as behind. Block 0's
    //    packets count as received; the frame counts as dropped, once; nothing is unseen.
    uint32_t lostMiddle[3] = {0, ALL, 0};
    framesLostReported = 0;
    submitted = packetsSubmitted;
    receivedBefore = s->pvPacketCountReceived;
    sendBlocks(16, 3, lostMiddle);
    CHECK_EQ(s->pvFrameCountDropped, 1);
    CHECK_EQ(packetsSubmitted - submitted, 0);
    CHECK(framesLostReported > 0);
    sendFrame(17, 0);
    sendFrame(18, 0);
    CHECK_EQ(s->pvPacketCountReceived - receivedBefore, DATA + DATA + DATA);  // 15, 16's block 0, 17
    CHECK_EQ(s->pvPacketCountLost, lostBefore);
    CHECK_EQ(s->pvFrameCountDropped, 1);
    CHECK_EQ(s->pvFrameCountUnseen, unseenBefore);
    CHECK_EQ(packetsSubmitted - submitted, 2 * DATA);  // the next clean frames still get through

    // 9. The last block of frame 19 is lost whole: the next frame starts with block 1 never
    //    seen, and the completed block 0 is purged. Dropped once.
    uint32_t lostLast[2] = {0, ALL};
    receivedBefore = s->pvPacketCountReceived;
    sendBlocks(19, 2, lostLast);
    CHECK_EQ(s->pvFrameCountDropped, 1);   // not known until the next frame starts
    sendFrame(20, 0);
    CHECK_EQ(s->pvFrameCountDropped, 2);
    sendFrame(21, 0);
    CHECK_EQ(s->pvPacketCountReceived - receivedBefore, DATA + DATA + DATA);  // 18, 19's block 0, 20
    CHECK_EQ(s->pvPacketCountLost, lostBefore);
    CHECK_EQ(s->pvFrameCountUnseen, unseenBefore);

    // 10. Block 0 of frame 22 is lost whole: nothing of the frame was assembled, so it is
    //     counted once, as unseen (when frame 23 starts), not as dropped
    uint32_t lostFirst[2] = {ALL, 0};
    sendBlocks(22, 2, lostFirst);
    sendFrame(23, 0);
    CHECK_EQ(s->pvFrameCountDropped, 2);
    CHECK_EQ(s->pvFrameCountUnseen, unseenBefore + 1);

    // 11. A burst over a frame boundary: frame 24 loses its last block, frame 25 its first.
    //     Frame 24 is dropped, frame 25 unseen: each counted once.
    sendBlocks(24, 2, lostLast);
    sendBlocks(25, 2, lostFirst);
    sendFrame(26, 0);
    CHECK_EQ(s->pvFrameCountDropped, 3);
    CHECK_EQ(s->pvFrameCountUnseen, unseenBefore + 2);

    // 12. Frame 27: block 1 arrives in part (its tail lost), block 2 not at all, block 3 does.
    //     Block 1's lost packets are counted as lost, and the frame as dropped for block 2.
    uint32_t partial = 0;
    for (int i = 5; i < TOTAL; i++) partial |= 1u << i;
    uint32_t partialThenLost[4] = {0, partial, ALL, 0};
    lostBefore = s->pvPacketCountLost;
    sendBlocks(27, 4, partialThenLost);
    CHECK_EQ(s->pvFrameCountDropped, 4);
    CHECK_EQ(s->pvPacketCountLost - lostBefore, TOTAL - 5);

    // 13. Frame 28: block 1 arrives in part and block 2 whole. HEVC can't use the frame, but no
    //     block is missing whole: its loss is block 1's lost packets, and nothing is dropped.
    uint32_t partialMiddle[3] = {0, partial, 0};
    lostBefore = s->pvPacketCountLost;
    sendBlocks(28, 3, partialMiddle);
    sendFrame(29, 0);
    CHECK_EQ(s->pvFrameCountDropped, 4);
    CHECK_EQ(s->pvPacketCountLost - lostBefore, TOTAL - 5);
    CHECK_EQ(s->pvFrameCountUnseen, unseenBefore + 2);

    // 14. Case 3 without RFI (upstream 62e0663): the queue no longer reports the frame lost
    //     ahead of time (speculatively), only once the next frame starts; the counters are the
    //     same as with RFI.
    rfiEnabled = false;
    framesLostReported = 0;
    speculativeLossReports = 0;
    lostBefore = s->pvPacketCountLost;
    uint32_t failedBefore = s->packetCountFecFailed, unrecoveredBefore = s->pvPacketCountDataUnrecovered;
    sendFrame(30, (1u << 1) | (1u << 2) | (1u << 5) | (1u << 6));
    sendFrame(31, 0);
    CHECK_EQ(speculativeLossReports, 0);
    CHECK_EQ(framesLostReported, 1);
    CHECK_EQ(s->packetCountFecFailed - failedBefore, 1);
    CHECK_EQ(s->pvPacketCountDataUnrecovered - unrecoveredBefore, 4);
    CHECK_EQ(s->pvPacketCountLost - lostBefore, 4);
    rfiEnabled = true;

    // 15. Case 3 on PyroWave with RFI (RtpVideoQueue.c reconstructFrame: upstream 62e0663's RFI
    //     condition and 5862e83's PyroWave one, both kept by the rebase): frame 32 loses four
    //     data packets, more than its parity rebuilds. No speculative loss report; when frame
    //     33 starts, frame 32 is delivered whole with the four holes zero-filled
    //     (completeBlockWithLostPackets), so no loss is reported at all. The counters see the
    //     block like any other given up.
    NegotiatedVideoFormat = VIDEO_FORMAT_PYROWAVE;
    rfiEnabled = true;
    framesLostReported = 0;
    speculativeLossReports = 0;
    submitted = packetsSubmitted;
    int lostSubmittedBefore = lostPacketsSubmitted;
    lostBefore = s->pvPacketCountLost;
    failedBefore = s->packetCountFecFailed;
    unrecoveredBefore = s->pvPacketCountDataUnrecovered;
    sendFrame(32, (1u << 1) | (1u << 2) | (1u << 5) | (1u << 6));
    CHECK_EQ(speculativeLossReports, 0);
    CHECK_EQ(packetsSubmitted - submitted, 0);  // held until the next frame starts
    sendFrame(33, 0);
    CHECK_EQ(speculativeLossReports, 0);
    CHECK_EQ(framesLostReported, 0);
    CHECK_EQ(lostPacketsSubmitted - lostSubmittedBefore, 4);  // the holes, zero-filled
    CHECK_EQ(packetsSubmitted - submitted, DATA + DATA);       // frame 32 (6 + 4) and frame 33
    CHECK_EQ(s->packetCountFecFailed - failedBefore, 1);
    CHECK_EQ(s->pvPacketCountDataUnrecovered - unrecoveredBefore, 4);
    CHECK_EQ(s->pvPacketCountLost - lostBefore, 4);
    NegotiatedVideoFormat = VIDEO_FORMAT_H265;

    RtpvCleanupQueue(&queue);
    printf("rtp_counters_test: %d checks, %d failures\n", checks, failures);
    return failures ? 1 : 0;
}

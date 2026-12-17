#pragma once

// Pyrovision: ported from Nonary's moonlight-qt (GPL-3.0),
// app/streaming/video/pyrowave/pyrowaveframing.h at b35ce457 (2026-10). Changes: the
// retired LZ4 detail compression is removed (a compressed group is rejected like any
// other unknown record), and the parse() overloads are reduced to the one we call.

#include <cstddef>
#include <cstdint>
#include <string>
#include <vector>

namespace PyroWaveFraming {

enum class Framing {
    Records,
    LengthPrefixed,
};

struct Span {
    size_t offset;
    size_t size;
};

struct Segment {
    size_t offset;
    size_t size;
    bool lost;
    bool recordStart;
};

struct StreamGeometry {
    int width;
    int height;
    bool chroma444;
};

struct Frame {
    Framing framing = Framing::Records;
    std::vector<Span> spans;
    uint32_t blockRecords = 0;
    uint32_t announcedBlocks = 0;
    bool sequenceHeaderSeen = false;
    uint32_t paddingBytes = 0;
    bool partial = false;
    bool coarseLevelIntact = true;
};

constexpr uint32_t k_PaddingMagic = 0xFFFFFFFFu;

uint32_t maxBlockCount(const StreamGeometry& geometry);

uint32_t coarseBlockCount(const StreamGeometry& geometry);

bool parse(const uint8_t* data, size_t size, const std::vector<Segment>& segments,
           size_t criticalPackets, const StreamGeometry& geometry, Frame& frame, std::string& error);

}

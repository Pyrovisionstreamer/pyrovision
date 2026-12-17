#include "../pyrowave_framing.h"

#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <map>
#include <random>
#include <set>
#include <string>
#include <vector>

#ifdef PV_HOST_PACKER
#include "pyrowave_policy.h"
#endif

using namespace PyroWaveFraming;

static int g_failures = 0;
static int g_checks = 0;
static std::string g_test;

#define CHECK(cond) do { ++g_checks; if (!(cond)) { ++g_failures; \
    std::fprintf(stderr, "FAIL %s:%d [%s] %s\n", __FILE__, __LINE__, g_test.c_str(), #cond); } } while (0)

namespace {

void put32(std::vector<uint8_t>& v, uint32_t w) {
    v.push_back(uint8_t(w)); v.push_back(uint8_t(w >> 8)); v.push_back(uint8_t(w >> 16)); v.push_back(uint8_t(w >> 24));
}
uint32_t get32(const uint8_t* p) {
    return uint32_t(p[0]) | (uint32_t(p[1]) << 8) | (uint32_t(p[2]) << 16) | (uint32_t(p[3]) << 24);
}

constexpr StreamGeometry kGeo{256, 256, false};
constexpr uint32_t kSeq = 3;

uint32_t seqWord0(int w, int h, uint32_t seq) {
    return 0x80000000u | (seq << 28) | (uint32_t(h - 1) << 14) | uint32_t(w - 1);
}
uint32_t seqWord1(uint32_t blocks, uint32_t code = 0, bool c444 = false) {
    return blocks | (code << 24) | (uint32_t(c444) << 26);
}

struct Record {
    uint32_t block;
    std::vector<uint8_t> bytes;
};

Record makeRecord(uint32_t block, size_t bytes, std::mt19937& rng, uint32_t seq = kSeq) {
    Record r{block, {}};
    put32(r.bytes, (uint32_t(bytes / 4) << 16) | (seq << 28) | 0x0123u);
    put32(r.bytes, (block << 8) | 0x45u);
    while (r.bytes.size() < bytes) r.bytes.push_back(uint8_t(rng()));
    return r;
}

struct Bitstream {
    std::vector<Record> records;
    std::vector<uint8_t> bytes;
};

Bitstream makeBitstream(std::mt19937& rng, std::vector<size_t> oversizedFine = {296, 520}, uint32_t blocks = 114,
                        uint32_t seq = kSeq) {
    Bitstream b;
    put32(b.bytes, seqWord0(kGeo.width, kGeo.height, seq));
    put32(b.bytes, seqWord1(blocks));
    for (uint32_t i = 0; i < blocks; i++) {
        size_t size = 8 * (2 + rng() % 7);
        if (i >= 12 && i - 12 < oversizedFine.size()) size = oversizedFine[i - 12];
        b.records.push_back(makeRecord(i, size, rng, seq));
        b.bytes.insert(b.bytes.end(), b.records.back().bytes.begin(), b.records.back().bytes.end());
    }
    return b;
}

void putPadding(std::vector<uint8_t>& out, size_t bytes) {
    put32(out, 0xFFFFFFFFu);
    put32(out, uint32_t((bytes - 8) / 4));
    out.resize(out.size() + bytes - 8, 0);
}

struct Wire {
    std::vector<uint8_t> frame;
    std::set<size_t> recordStarts;
    size_t criticalBytes = 0;
};

Wire packSimple(const Bitstream& b, size_t shard) {
    Wire w;
    w.frame.insert(w.frame.end(), b.bytes.begin(), b.bytes.begin() + 8);
    w.recordStarts.insert(0);
    auto room = [&]() { size_t pos = w.frame.size() + 8; return shard - pos % shard; };
    auto place = [&](const Record& r) {
        w.recordStarts.insert(w.frame.size());
        w.frame.insert(w.frame.end(), r.bytes.begin(), r.bytes.end());
    };
    for (int group = 0; group < 2; group++) {
        std::vector<const Record*> ordinary;
        for (const auto& r : b.records) {
            bool coarse = r.block < 12;
            if (coarse != (group == 0)) continue;
            if (r.bytes.size() + 8 > shard) place(r); else ordinary.push_back(&r);
        }
        for (const Record* r : ordinary) {
            if (r->bytes.size() > room()) {
                w.recordStarts.insert(w.frame.size());
                putPadding(w.frame, room());
            }
            place(*r);
        }
        if (group == 0) w.criticalBytes = w.frame.size();
    }
    return w;
}

#ifdef PV_HOST_PACKER
Wire packHost(const Bitstream& b, size_t shard) {
    Wire w;
    auto stats = pyrowave::policy::write_record_frame(b.bytes, shard, w.frame);
    if (!stats) { std::fprintf(stderr, "host packer refused the bitstream\n"); std::exit(2); }
    w.criticalBytes = stats->critical_bytes;
    for (size_t pos = 0; pos < w.frame.size();) {
        w.recordStarts.insert(pos);
        uint32_t w0 = get32(&w.frame[pos]), w1 = get32(&w.frame[pos + 4]);
        if (w0 == 0xFFFFFFFFu) pos += 8 + size_t(w1) * 4;
        else if (w0 & 0x80000000u) pos += 8;
        else pos += size_t((w0 >> 16) & 0xFFF) * 4;
    }
    return w;
}
#endif

std::vector<Segment> split(const Wire& w, size_t shard, bool flags = true) {
    std::vector<Segment> segs;
    size_t pos = 0, first = shard - 8;
    while (pos < w.frame.size()) {
        size_t len = std::min(pos == 0 ? first : shard, w.frame.size() - pos);
        segs.push_back({pos, len, false, flags && w.recordStarts.count(pos) != 0});
        pos += len;
    }
    return segs;
}

size_t criticalPackets(const Wire& w, size_t shard) {
    return (w.criticalBytes + 8 - 1) / shard + 1;
}

void lose(std::vector<uint8_t>& frame, std::vector<Segment>& segs, size_t i) {
    segs[i].lost = true;
    segs[i].recordStart = false;
    std::fill(frame.begin() + segs[i].offset, frame.begin() + segs[i].offset + segs[i].size, 0);
}

std::map<uint32_t, bool> decodedBlocks(const std::vector<uint8_t>& frame, const Frame& f, const Bitstream& b) {
    std::map<uint32_t, bool> out;
    for (const auto& s : f.spans) {
        for (size_t pos = s.offset; pos < s.offset + s.size;) {
            uint32_t w0 = get32(&frame[pos]), w1 = get32(&frame[pos + 4]);
            if (w0 & 0x80000000u) { pos += 8; continue; }
            size_t len = size_t((w0 >> 16) & 0xFFF) * 4;
            uint32_t block = w1 >> 8;
            const auto& r = b.records.at(block);
            out[block] = len == r.bytes.size() && std::memcmp(&frame[pos], r.bytes.data(), len) == 0;
            pos += len;
        }
    }
    return out;
}

std::set<uint32_t> intactBlocks(const Wire& w, const std::vector<Segment>& segs) {
    std::set<uint32_t> out;
    for (size_t pos : w.recordStarts) {
        uint32_t w0 = get32(&w.frame[pos]), w1 = get32(&w.frame[pos + 4]);
        if (w0 & 0x80000000u) continue;
        size_t end = pos + size_t((w0 >> 16) & 0xFFF) * 4;
        bool ok = true;
        for (const auto& s : segs) if (s.lost && s.offset < end && s.offset + s.size > pos) ok = false;
        if (ok) out.insert(w1 >> 8);
    }
    return out;
}

size_t segmentOf(const std::vector<Segment>& segs, size_t offset) {
    for (size_t i = 0; i < segs.size(); i++) if (offset < segs[i].offset + segs[i].size) return i;
    return segs.size();
}

bool parseOk(const std::vector<uint8_t>& frame, const std::vector<Segment>& segs, size_t critical, Frame& f,
             std::string& err, StreamGeometry geo = kGeo) {
    err.clear();
    bool ok = parse(frame.data(), frame.size(), segs, critical, geo, f, err);
    if (!ok && std::getenv("PV_VERBOSE")) std::fprintf(stderr, "  [%s] parse error: %s\n", g_test.c_str(), err.c_str());
    return ok;
}

void intactFrames(const std::function<Wire(const Bitstream&, size_t)>& pack, const char* name) {
    for (size_t shard : {size_t(128), size_t(256), size_t(1376)}) {
        for (int seed = 1; seed <= 20; seed++) {
            g_test = std::string(name) + " intact shard " + std::to_string(shard) + " seed " + std::to_string(seed);
            std::mt19937 rng(seed);
            Bitstream b = makeBitstream(rng);
            Wire w = pack(b, shard);
            auto segs = split(w, shard);
            Frame f; std::string err;
            CHECK(parseOk(w.frame, segs, criticalPackets(w, shard), f, err));
            CHECK(err.empty());
            CHECK(f.framing == Framing::Records);
            CHECK(!f.partial);
            CHECK(f.coarseLevelIntact);
            CHECK(f.blockRecords == 114 && f.announcedBlocks == 114);
            auto got = decodedBlocks(w.frame, f, b);
            CHECK(got.size() == 114);
            CHECK(std::all_of(got.begin(), got.end(), [](auto& kv) { return kv.second; }));
            CHECK(parseOk(w.frame, {}, 0, f, err));
            CHECK(f.blockRecords == 114 && !f.partial);
        }
    }
}

void lostDetail(const std::function<Wire(const Bitstream&, size_t)>& pack, const char* name, bool flags) {
    const size_t shard = 128;
    int partialFrames = 0;
    for (int seed = 1; seed <= 30; seed++) {
        std::mt19937 rng(seed);
        Bitstream b = makeBitstream(rng);
        Wire w = pack(b, shard);
        auto segs = split(w, shard, flags);
        size_t crit = criticalPackets(w, shard);
        size_t i = segs.size() - 1 - (seed % std::max<size_t>(1, segs.size() / 3));
        if (i < crit + 6) continue;
        g_test = std::string(name) + (flags ? " flagged" : " unflagged") + " detail loss seed " + std::to_string(seed);
        lose(w.frame, segs, i);
        Frame f; std::string err;
        CHECK(parseOk(w.frame, segs, flags ? crit : 0, f, err));
        CHECK(f.partial);
        CHECK(f.coarseLevelIntact);
        auto got = decodedBlocks(w.frame, f, b);
        CHECK(std::all_of(got.begin(), got.end(), [](auto& kv) { return kv.second; }));
        auto intact = intactBlocks(w, segs);
        for (auto& kv : got) CHECK(intact.count(kv.first) == 1);
        for (uint32_t c = 0; c < 12; c++) CHECK(got.count(c) == 1);
        size_t recovered = 0;
        for (uint32_t blk : intact) if (got.count(blk)) recovered++;
        CHECK(recovered + 1 >= intact.size() || !flags);
        if (flags) CHECK(recovered == intact.size());
        partialFrames++;
    }
    CHECK(partialFrames > 10);
}

void lostCritical(const std::function<Wire(const Bitstream&, size_t)>& pack, const char* name) {
    const size_t shard = 128;
    std::mt19937 rng(7);
    Bitstream b = makeBitstream(rng);
    Wire w = pack(b, shard);
    auto segs = split(w, shard);
    size_t crit = criticalPackets(w, shard);
    CHECK(crit >= 2);
    g_test = std::string(name) + " critical loss announced";
    {
        auto frame = w.frame; auto s = segs;
        lose(frame, s, crit - 1);
        Frame f; std::string err;
        CHECK(parseOk(frame, s, crit, f, err));
        CHECK(f.partial);
        CHECK(!f.coarseLevelIntact);
    }
    g_test = std::string(name) + " critical loss unannounced";
    {
        auto frame = w.frame; auto s = segs;
        lose(frame, s, crit - 1);
        Frame f; std::string err;
        CHECK(parseOk(frame, s, 0, f, err));
        CHECK(f.partial);
        CHECK(!f.coarseLevelIntact);
    }
    g_test = std::string(name) + " first payload lost";
    {
        auto frame = w.frame; auto s = segs;
        lose(frame, s, 0);
        Frame f; std::string err;
        CHECK(!parseOk(frame, s, crit, f, err));
        CHECK(err == "the frame's first packet was lost");
    }
    g_test = std::string(name) + " last payload lost, nothing after the coarse level announced";
    {
        auto frame = w.frame; auto s = segs;
        lose(frame, s, s.size() - 1);
        Frame f; std::string err;
        CHECK(parseOk(frame, s, 0, f, err));
        CHECK(f.partial);
        CHECK(f.coarseLevelIntact);
    }
}

void lostOversized(const std::function<Wire(const Bitstream&, size_t)>& pack, const char* name) {
    const size_t shard = 128;
    std::mt19937 rng(11);
    Bitstream b = makeBitstream(rng, {520, 296});
    Wire w = pack(b, shard);
    auto segs = split(w, shard);
    size_t crit = criticalPackets(w, shard);
    size_t start = 0;
    for (size_t pos : w.recordStarts) if (get32(&w.frame[pos + 4]) >> 8 == 12 && !(get32(&w.frame[pos]) & 0x80000000u)) start = pos;
    size_t first = segmentOf(segs, start);
    g_test = std::string(name) + " oversized payload lost";
    {
        auto frame = w.frame; auto s = segs;
        lose(frame, s, first + 2);
        Frame f; std::string err;
        CHECK(parseOk(frame, s, crit, f, err));
        CHECK(f.partial && f.coarseLevelIntact);
        auto got = decodedBlocks(frame, f, b);
        CHECK(got.count(12) == 0);
        CHECK(got.count(13) == 1);
        CHECK(std::all_of(got.begin(), got.end(), [](auto& kv) { return kv.second; }));
    }
    g_test = std::string(name) + " oversized header lost, flagged";
    {
        auto frame = w.frame; auto s = segs;
        lose(frame, s, first);
        Frame f; std::string err;
        CHECK(parseOk(frame, s, crit, f, err));
        CHECK(f.partial);
        CHECK(f.coarseLevelIntact == (first >= crit));
        auto got = decodedBlocks(frame, f, b);
        CHECK(got.count(12) == 0);
        CHECK(std::all_of(got.begin(), got.end(), [](auto& kv) { return kv.second; }));
        CHECK(got.size() > 50);
    }
    g_test = std::string(name) + " oversized header lost, unflagged";
    {
        auto frame = w.frame; auto s = split(w, shard, false);
        lose(frame, s, first);
        Frame f; std::string err;
        CHECK(parseOk(frame, s, 0, f, err));
        CHECK(f.partial);
        CHECK(!f.coarseLevelIntact);
        auto got = decodedBlocks(frame, f, b);
        for (auto& kv : got) CHECK(kv.first < 12);
    }
}

std::vector<uint8_t> simpleFrame(std::vector<std::vector<uint8_t>> records) {
    std::vector<uint8_t> f;
    for (auto& r : records) f.insert(f.end(), r.begin(), r.end());
    return f;
}
std::vector<uint8_t> seqHeader(int w = 256, int h = 256, uint32_t blocks = 1, uint32_t code = 0, bool c444 = false,
                               uint32_t seq = kSeq) {
    std::vector<uint8_t> v; put32(v, seqWord0(w, h, seq)); put32(v, seqWord1(blocks, code, c444)); return v;
}
std::vector<uint8_t> block(uint32_t index, uint32_t words, uint32_t seq = kSeq, size_t actualBytes = 0) {
    std::vector<uint8_t> v; put32(v, (words << 16) | (seq << 28)); put32(v, index << 8);
    v.resize(actualBytes ? actualBytes : std::max<size_t>(8, words * 4), 0x11);
    return v;
}
std::vector<uint8_t> padding(uint32_t words) { std::vector<uint8_t> v; putPadding(v, 8 + words * 4); return v; }

void rejectOne(const char* name, const std::vector<uint8_t>& frame, const char* expect,
               std::vector<Segment> segs = {}, StreamGeometry geo = kGeo) {
    g_test = std::string("reject ") + name;
    Frame f; std::string err;
    CHECK(!parse(frame.data(), frame.size(), segs, 0, geo, f, err));
    if (err.find(expect) == std::string::npos) {
        ++g_failures;
        std::fprintf(stderr, "FAIL [%s] error \"%s\" lacks \"%s\"\n", g_test.c_str(), err.c_str(), expect);
    }
}

void rejections() {
    rejectOne("short block", simpleFrame({seqHeader(), block(0, 1, kSeq, 8)}), "shorter than its header");
    rejectOne("record past end", simpleFrame({seqHeader(), block(0, 40, kSeq, 16)}), "runs past the end");
    rejectOne("size mismatch", simpleFrame({seqHeader(320, 256), block(0, 4)}), "differs from the stream");
    rejectOne("chroma mismatch", simpleFrame({seqHeader(256, 256, 1, 0, true), block(0, 4)}), "chroma");
    rejectOne("code 1", simpleFrame({seqHeader(256, 256, 1, 1), block(0, 4)}), "unsupported sequence header code");
    rejectOne("too many blocks", simpleFrame({seqHeader(256, 256, 115), block(0, 4)}), "more blocks");
    rejectOne("second sequence header", simpleFrame({seqHeader(), block(0, 4), seqHeader()}), "second sequence header");
    rejectOne("block before header", simpleFrame({padding(1), block(0, 4), seqHeader()}), "before the sequence header");
    rejectOne("other sequence", simpleFrame({seqHeader(256, 256, 2), block(0, 4), block(1, 4, kSeq + 1)}), "another frame");
    rejectOne("block index", simpleFrame({seqHeader(), block(114, 4)}), "out of range");
    rejectOne("padding past end", simpleFrame({seqHeader(), block(0, 4), padding(10)}).size() > 0 ?
              [] { auto f = simpleFrame({seqHeader(), block(0, 4), padding(10)}); f.resize(f.size() - 8); return f; }() :
              std::vector<uint8_t>{}, "padding record runs past");
    rejectOne("not word aligned", [] { auto f = simpleFrame({seqHeader(), block(0, 4)}); f.push_back(0); return f; }(),
              "not word aligned");
    rejectOne("missing blocks", simpleFrame({seqHeader(256, 256, 3), block(0, 4), block(1, 4)}), "2 of 3 announced");
    rejectOne("no sequence header", [] { std::vector<uint8_t> f; put32(f, 1); put32(f, 8); auto b = block(0, 2);
                                          f.insert(f.end(), b.begin(), b.end()); return f; }(), "no sequence header");
    {
        auto f = simpleFrame({seqHeader(256, 256, 1), block(0, 4)});
        rejectOne("map not tiling", f, "does not tile", {{0, 8, false, true}, {12, f.size() - 12, false, false}});
        rejectOne("map too short", f, "does not tile", {{0, 8, false, true}});
    }
    rejectOne("trailing word", [] { auto f = simpleFrame({seqHeader(256, 256, 1), block(0, 4)}); put32(f, 0); return f; }(),
              "trailing bytes");
}

void accepted() {
    g_test = "padding anywhere";
    auto f = simpleFrame({padding(0), seqHeader(256, 256, 2), padding(3), block(5, 4), padding(1), block(40, 6), padding(0)});
    Frame fr; std::string err;
    CHECK(parse(f.data(), f.size(), {}, 0, kGeo, fr, err));
    CHECK(fr.blockRecords == 2 && fr.paddingBytes == 8 + 20 + 12 + 8);
    size_t spanBytes = 0; for (auto& s : fr.spans) spanBytes += s.size;
    CHECK(spanBytes == 8 + 16 + 24);

    g_test = "4:4:4 geometry";
    StreamGeometry g444{1920, 1080, true};
    CHECK(maxBlockCount(g444) > maxBlockCount({1920, 1080, false}));
    CHECK(coarseBlockCount({1920, 1080, false}) == 12 * 2 * 2);
    CHECK(coarseBlockCount({2560, 1440, false}) == 12 * 3 * 2);
    CHECK(coarseBlockCount({3840, 2160, false}) == 12 * 4 * 3);
    auto f4 = simpleFrame({seqHeader(1920, 1080, 1, 0, true), block(0, 4)});
    CHECK(parse(f4.data(), f4.size(), {}, 0, g444, fr, err));
}

void lengthPrefixed() {
    std::mt19937 rng(5);
    Bitstream b = makeBitstream(rng, {}, 30);
    std::vector<uint8_t> p1(b.bytes.begin(), b.bytes.begin() + 8), p2;
    for (int i = 0; i < 30; i++) (i < 15 ? p1 : p2).insert((i < 15 ? p1 : p2).end(), b.records[i].bytes.begin(), b.records[i].bytes.end());
    std::vector<uint8_t> frame; put32(frame, 2); put32(frame, uint32_t(p1.size())); frame.insert(frame.end(), p1.begin(), p1.end());
    put32(frame, uint32_t(p2.size())); frame.insert(frame.end(), p2.begin(), p2.end());
    g_test = "length-prefixed intact";
    Frame f; std::string err;
    CHECK(parse(frame.data(), frame.size(), {}, 0, kGeo, f, err));
    CHECK(f.framing == Framing::LengthPrefixed && f.blockRecords == 30 && f.spans.size() == 2);
    g_test = "length-prefixed loss";
    std::vector<Segment> segs{{0, 64, false, false}, {64, frame.size() - 64, true, false}};
    CHECK(!parse(frame.data(), frame.size(), segs, 0, kGeo, f, err));
    CHECK(err == "packet loss in a length-prefixed frame");
    g_test = "length-prefixed trailing";
    auto extra = frame; put32(extra, 0);
    CHECK(!parse(extra.data(), extra.size(), {}, 0, kGeo, f, err));
    g_test = "length-prefixed padding inside";
    std::vector<uint8_t> bad; put32(bad, 1); auto inner = simpleFrame({seqHeader(256, 256, 0), padding(0)});
    put32(bad, uint32_t(inner.size())); bad.insert(bad.end(), inner.begin(), inner.end());
    CHECK(!parse(bad.data(), bad.size(), {}, 0, kGeo, f, err));
    CHECK(err.find("padding record inside") != std::string::npos);
    g_test = "length-prefixed bad count";
    std::vector<uint8_t> cnt; put32(cnt, 1000); put32(cnt, 8);
    CHECK(!parse(cnt.data(), cnt.size(), {}, 0, kGeo, f, err));
}

void reuse() {
    g_test = "state reset";
    std::mt19937 rng(3);
    Bitstream b = makeBitstream(rng);
    Wire w = packSimple(b, 128);
    auto segs = split(w, 128);
    Frame f; std::string err;
    auto bad = simpleFrame({seqHeader(), block(0, 1, kSeq, 8)});
    CHECK(!parse(bad.data(), bad.size(), {}, 0, kGeo, f, err));
    CHECK(parseOk(w.frame, segs, criticalPackets(w, 128), f, err));
    CHECK(!f.partial && f.blockRecords == 114);
}

void realFrames(const char* path, StreamGeometry geo) {
    FILE* f = std::fopen(path, "rb");
    if (!f) { std::fprintf(stderr, "cannot open %s\n", path); ++g_failures; return; }
    auto u32 = [&](uint32_t& v) { uint8_t b[4]; if (std::fread(b, 1, 4, f) != 4) return false; v = get32(b); return true; };
    int n = 0, partialOk = 0, criticalSeen = 0;
    std::mt19937 rng(42);
    for (;;) {
        char magic[4];
        if (std::fread(magic, 1, 4, f) != 4) break;
        uint32_t length = 0, critical = 0, count = 0;
        if (std::memcmp(magic, "PVFR", 4) != 0 || !u32(length) || !u32(critical) || !u32(count)) { ++g_failures; break; }
        std::vector<Segment> segs;
        size_t off = 0;
        for (uint32_t i = 0; i < count; i++) {
            uint32_t len = 0, type = 0;
            u32(len); u32(type);
            segs.push_back({off, len, type == 0x04, type == 0x05});
            off += len;
        }
        std::vector<uint8_t> frame(length);
        if (off != length || std::fread(frame.data(), 1, length, f) != length) { ++g_failures; break; }
        g_test = "real frame " + std::to_string(n);
        Frame fr; std::string err;
        CHECK(parseOk(frame, segs, critical, fr, err, geo));
        CHECK(!fr.partial && fr.framing == Framing::Records && fr.blockRecords == fr.announcedBlocks);
        CHECK(segs[0].recordStart);
        if (critical) criticalSeen++;
        if (segs.size() > critical + 2) {
            size_t i = critical + rng() % (segs.size() - critical);
            auto damaged = frame; auto s = segs;
            lose(damaged, s, i);
            Frame p;
            CHECK(parseOk(damaged, s, critical, p, err, geo));
            CHECK(p.partial && p.coarseLevelIntact);
            CHECK(p.blockRecords < fr.blockRecords);
            if (p.partial && p.coarseLevelIntact) partialOk++;
            if (critical >= 2) {
                damaged = frame; s = segs;
                lose(damaged, s, critical - 1);
                CHECK(parseOk(damaged, s, critical, p, err, geo));
                CHECK(!p.coarseLevelIntact);
            }
        }
        n++;
    }
    std::fclose(f);
    g_test = "real frames";
    CHECK(n > 0);
    CHECK(criticalSeen == n);
    std::printf("framing_test: %d real engine frames (%d with a simulated detail loss decodable)\n", n, partialOk);
}

}

int main() {
    if (const char* real = std::getenv("PV_FRAMES")) {
        const char* wh = std::getenv("PV_FRAMES_SIZE");
        int w = 1280, h = 720;
        if (wh) std::sscanf(wh, "%dx%d", &w, &h);
        realFrames(real, {w, h, false});
    }
    rejections();
    accepted();
    lengthPrefixed();
    reuse();
    intactFrames(packSimple, "simple");
    lostDetail(packSimple, "simple", true);
    lostDetail(packSimple, "simple", false);
    lostCritical(packSimple, "simple");
    lostOversized(packSimple, "simple");
#ifdef PV_HOST_PACKER
    intactFrames(packHost, "host");
    lostDetail(packHost, "host", true);
    lostDetail(packHost, "host", false);
    lostCritical(packHost, "host");
    lostOversized(packHost, "host");
    std::printf("framing_test: with the Vibepollo host packer\n");
#else
    std::printf("framing_test: without the Vibepollo host packer (engine/work/vibepollo not found)\n");
#endif
    std::printf("framing_test: %d checks, %d failures\n", g_checks, g_failures);
    return g_failures == 0 ? 0 : 1;
}

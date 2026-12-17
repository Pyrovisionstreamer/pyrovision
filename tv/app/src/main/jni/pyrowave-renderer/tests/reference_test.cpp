#include "../pyrowave_reference.h"
#include "../pyrowave_reference_data.h"

#include <cstdio>
#include <cstring>
#include <set>
#include <string>
#include <vector>

using namespace PyroReference;

static int g_failures = 0;
static int g_checks = 0;
static std::string g_test;

#define CHECK(cond) do { ++g_checks; if (!(cond)) { ++g_failures; \
    std::fprintf(stderr, "FAIL %s:%d [%s] %s\n", __FILE__, __LINE__, g_test.c_str(), #cond); } } while (0)

namespace {

constexpr Thresholds kTest = uniformLevels(40.0, 38.0);

void copy(const std::vector<uint8_t> from[3], std::vector<uint8_t> to[3]) {
    for (int p = 0; p < 3; p++) to[p] = from[p];
}

void sourceIsDetailedToTheEdges() {
    g_test = "source";
    std::vector<uint8_t> a[3], b[3];
    generate(a);
    generate(b);
    for (int p = 0; p < 3; p++) {
        const int pw = planeWidth(p, kWidth), ph = planeHeight(p, kHeight);
        CHECK(a[p].size() == size_t(pw) * size_t(ph));
        CHECK(a[p] == b[p]);
        for (int r = Top; r < RegionCount; r++) {
            std::set<int> values;
            int changes = 0, samples = 0;
            for (int y = 0; y < ph; y++) {
                for (int x = 0; x < pw; x++) {
                    const bool in = r == Top ? y < kStripWidth : r == Bottom ? y >= ph - kStripWidth
                                  : r == Left ? x < kStripWidth : x >= pw - kStripWidth;
                    if (!in) continue;
                    const int v = a[p][size_t(y) * pw + x];
                    values.insert(v);
                    CHECK(v >= 16 && v <= 240);
                    if (x + 1 < pw) {
                        samples++;
                        if (v != a[p][size_t(y) * pw + x + 1]) changes++;
                    }
                }
            }
            if (values.size() < 20 || changes * 2 < samples) {
                std::fprintf(stderr, "  plane %s %s: %zu values, %d of %d neighbours differ\n", planeName(p), regionName(r),
                             values.size(), changes, samples);
            }
            CHECK(values.size() >= 20);
            CHECK(changes * 2 >= samples);
        }
    }
    CHECK(kWidth % 32 != 0 || kHeight % 32 != 0);
    CHECK(kWidth % 2 == 0 && kHeight % 2 == 0);
}

void identicalAndUniformError() {
    g_test = "psnr";
    std::vector<uint8_t> src[3], dec[3];
    generate(src);
    Scores same = score(src, src, kWidth, kHeight);
    for (int p = 0; p < 3; p++) {
        for (int r = 0; r < RegionCount; r++) {
            CHECK(same.db[p][r] == kNoErrorDb);
            CHECK(same.maxError[p][r] == 0);
        }
    }
    Judgement j = judge(same, kTest);
    CHECK(j.pass);
    CHECK(j.fail.empty());
    CHECK(j.marginDb > 50.0);

    copy(src, dec);
    for (int p = 0; p < 3; p++) {
        for (auto &v : dec[p]) v = uint8_t(v + 1);
    }
    Scores one = score(dec, src, kWidth, kHeight);
    for (int p = 0; p < 3; p++) {
        for (int r = 0; r < RegionCount; r++) {
            CHECK(one.db[p][r] > 48.12 && one.db[p][r] < 48.14);
            CHECK(one.maxError[p][r] == 1);
        }
    }
    CHECK(psnr(0, 0) == 0.0);
}

void damagedEdgeStripFailsWholeFramePasses() {
    g_test = "edge strip";
    std::vector<uint8_t> src[3], dec[3];
    generate(src);
    copy(src, dec);
    const int w = kWidth;
    for (int x = kStripWidth; x < w - kStripWidth; x++) {
        uint8_t &v = dec[0][size_t(1) * w + x];
        v = uint8_t(x & 1 ? v - 15 : v + 15);
    }
    for (int y = kStripWidth; y < kHeight - kStripWidth; y++) {
        uint8_t &v = dec[0][size_t(y) * w + 1];
        v = uint8_t(y & 1 ? v - 15 : v + 15);
    }
    Scores s = score(dec, src, kWidth, kHeight);
    CHECK(s.db[0][Whole] >= kTest.level[0][Whole]);
    CHECK(s.db[0][Top] < kTest.level[0][Top]);
    CHECK(s.db[0][Left] < kTest.level[0][Top]);
    CHECK(s.db[0][Bottom] == kNoErrorDb);
    CHECK(s.db[0][Right] == kNoErrorDb);
    CHECK(s.maxError[0][Top] == 15);
    CHECK(s.db[1][Whole] == kNoErrorDb);
    Judgement j = judge(s, kTest);
    CHECK(!j.pass);
    CHECK(j.marginDb < -4.0);
    CHECK(j.fail.find("Y top ") == 0);
    CHECK(j.fail.find("; Y left ") != std::string::npos);
    CHECK(j.fail.find("whole") == std::string::npos);
    std::printf("  damaged luma strips: whole %.2f dB, top %.2f dB, left %.2f dB -> \"%s\"\n", s.db[0][Whole],
                s.db[0][Top], s.db[0][Left], j.fail.c_str());

    std::vector<uint8_t> dec2[3];
    copy(src, dec2);
    const int cw = planeWidth(2, kWidth), ch = planeHeight(2, kHeight);
    for (int y = 0; y < ch; y++) {
        uint8_t &v = dec2[2][size_t(y) * cw + cw - 2];
        v = uint8_t(y & 1 ? v - 15 : v + 15);
    }
    Scores c = score(dec2, src, kWidth, kHeight);
    Judgement jc = judge(c, kTest);
    CHECK(!jc.pass);
    CHECK(c.db[2][Whole] >= kTest.level[2][Whole]);
    CHECK(jc.fail.find("V right ") == 0);
    CHECK(jc.fail.find(';') == std::string::npos);
}

void garbageFailsEverything() {
    g_test = "garbage";
    std::vector<uint8_t> src[3], dec[3];
    generate(src);
    copy(src, dec);
    for (int p = 0; p < 3; p++) {
        for (size_t i = 0; i < dec[p].size(); i++) dec[p][i] = uint8_t(i * 2654435761u >> 24);
    }
    Judgement j = judge(score(dec, src, kWidth, kHeight), kTest);
    CHECK(!j.pass);
    CHECK(j.fail.find("Y whole") == 0);
    CHECK(j.fail.find("V right") != std::string::npos);
}

void sharedNearLevelFailures() {
    g_test = "near level";
    Scores a, b;
    for (int p = 0; p < 3; p++) {
        for (int r = 0; r < RegionCount; r++) a.db[p][r] = b.db[p][r] = 45.0;
    }
    CHECK(sharedNearLevel(a, b, kTest, kNearLevelDb).empty());
    a.db[0][Top] = 36.5;
    b.db[0][Top] = 35.5;
    CHECK(sharedNearLevel(a, b, kTest, kNearLevelDb) == "Y top");
    b.db[0][Top] = 31.9;
    CHECK(sharedNearLevel(a, b, kTest, kNearLevelDb).empty());
    b.db[0][Top] = 45.0;
    CHECK(sharedNearLevel(a, b, kTest, kNearLevelDb).empty());
    a.db[1][Whole] = b.db[1][Whole] = 39.0;
    a.db[0][Top] = b.db[0][Top] = 37.0;
    CHECK(sharedNearLevel(a, b, kTest, kNearLevelDb) == "Y top, U whole");
}

void keyValueLines() {
    g_test = "lines";
    std::vector<uint8_t> src[3];
    generate(src);
    std::string out;
    appendScores(out, "ref", score(src, src, kWidth, kHeight));
    size_t lines = 0;
    for (char c : out) lines += c == '\n';
    CHECK(lines == 2 * 3 * RegionCount);
    CHECK(out.find("ref.Y.whole=99.00\n") == 0);
    CHECK(out.find("ref.V.right.max=0\n") != std::string::npos);
    std::string j;
    Judgement bad;
    bad.pass = false;
    bad.marginDb = -3.25;
    bad.fail = "U top 30.0 dB < 33.3";
    appendJudgement(j, "ref", bad);
    CHECK(j == "ref.pass=0\nref.marginDb=-3.25\nref.fail=U top 30.0 dB < 33.3\n");
}

void dataHeaderIsConsistent() {
    g_test = "data";
    CHECK(std::strlen(kSourceSha256) == 64);
    CHECK(kAgreementDb > 32.5);
    if (kHaveReference) {
        CHECK(kBitstreamBytes > 0);
        CHECK(kBitstreamBytes <= sizeof(kBitstreamWords));
        CHECK(sizeof(kBitstreamWords) - kBitstreamBytes < 4);
        CHECK(std::strlen(kBitstreamSha256) == 64);
        for (int p = 0; p < 3; p++) {
            for (int r = 0; r < RegionCount; r++) CHECK(kSource.level[p][r] >= 20.0);
        }
    } else {
        CHECK(kBitstreamBytes == 0);
        CHECK(std::strlen(kBitstreamSha256) == 0);
        std::printf("  WARNING: pyrowave_reference_data.h is the PLACEHOLDER (no bitstream yet)\n");
    }
}

}

int main(int argc, char **argv) {
    if (argc == 3 && std::strcmp(argv[1], "--dump-source") == 0) {
        std::vector<uint8_t> src[3];
        generate(src);
        FILE *f = std::fopen(argv[2], "wb");
        if (f == nullptr) return 2;
        for (auto &p : src) std::fwrite(p.data(), 1, p.size(), f);
        return std::fclose(f) == 0 ? 0 : 2;
    }
    if (argc == 3 && std::strcmp(argv[1], "--sample-scores") == 0) {
        std::vector<uint8_t> src[3], dec[3];
        generate(src);
        copy(src, dec);
        for (int p = 0; p < 3; p++) {
            for (size_t i = 0; i < dec[p].size(); i += 3) dec[p][i] = uint8_t(dec[p][i] + 2);
        }
        std::string out;
        appendScores(out, "compute.src", score(dec, src, kWidth, kHeight));
        appendScores(out, "fragment.src", score(dec, src, kWidth, kHeight));
        appendScores(out, "agree", score(src, src, kWidth, kHeight));
        FILE *f = std::fopen(argv[2], "w");
        if (f == nullptr) return 2;
        std::fputs(out.c_str(), f);
        return std::fclose(f) == 0 ? 0 : 2;
    }
    if (argc != 1) {
        std::fprintf(stderr, "usage: reference_test [--dump-source FILE | --sample-scores FILE]\n");
        return 2;
    }
    sourceIsDetailedToTheEdges();
    identicalAndUniformError();
    damagedEdgeStripFailsWholeFramePasses();
    garbageFailsEverything();
    sharedNearLevelFailures();
    keyValueLines();
    dataHeaderIsConsistent();
    std::printf("reference_test: %d checks, %d failures\n", g_checks, g_failures);
    return g_failures ? 1 : 0;
}

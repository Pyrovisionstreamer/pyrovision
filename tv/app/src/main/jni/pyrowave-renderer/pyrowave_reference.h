#pragma once

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <string>
#include <vector>

namespace PyroReference {

constexpr int kWidth = 360;
constexpr int kHeight = 216;
constexpr int kStripWidth = 8;
constexpr unsigned kBorderBand = 16;

enum Region { Whole, Top, Bottom, Left, Right, RegionCount };
inline const char *regionName(int r) {
    static const char *const names[] = {"whole", "top", "bottom", "left", "right"};
    return names[r];
}
inline const char *planeName(int p) {
    static const char *const names[] = {"Y", "U", "V"};
    return names[p];
}

inline int planeWidth(int plane, int w) { return plane ? w / 2 : w; }
inline int planeHeight(int plane, int h) { return plane ? h / 2 : h; }

inline unsigned tri(unsigned t, unsigned period) {
    const unsigned m = t % period;
    return m < period / 2 ? m : period - m;
}

inline uint8_t sourcePixel(int plane, unsigned x, unsigned y, unsigned w, unsigned h) {
    const unsigned d = std::min(std::min(x, y), std::min(w - 1 - x, h - 1 - y));
    const bool band = d < kBorderBand;
    const bool step = ((x / 24 + y / 24) & 1u) != 0;
    int v;
    switch (plane) {
        case 0:
            v = 48 + int(tri(3 * x + 2 * y, 128) * 96 / 64) + int(tri(x + 5 * y + 17, 46) * 40 / 23) + (step ? 12 : 0);
            if (band) v += int(tri(2 * x + 3 * y, 10) * 6) - 15;
            break;
        case 1:
            v = 104 + int(tri(2 * x + 7 * y + 5, 60) * 48 / 30) + (step ? 0 : 8);
            if (band) v += int(tri(3 * x + y, 8) * 4) - 8;
            break;
        default:
            v = 152 - int(tri(5 * x + 3 * y + 11, 52) * 44 / 26) + (step ? 6 : 0);
            if (band) v += int(tri(x + 3 * y + 1, 8) * 4) - 8;
            break;
    }
    return uint8_t(v < 16 ? 16 : v > 240 ? 240 : v);
}

inline void generate(std::vector<uint8_t> planes[3], int w = kWidth, int h = kHeight) {
    for (int p = 0; p < 3; p++) {
        const int pw = planeWidth(p, w), ph = planeHeight(p, h);
        planes[p].resize(size_t(pw) * size_t(ph));
        for (int y = 0; y < ph; y++) {
            for (int x = 0; x < pw; x++) {
                planes[p][size_t(y) * size_t(pw) + size_t(x)] = sourcePixel(p, unsigned(x), unsigned(y), unsigned(pw), unsigned(ph));
            }
        }
    }
}

struct Scores {
    double db[3][RegionCount] = {};
    int maxError[3][RegionCount] = {};
};

constexpr double kNoErrorDb = 99.0;

inline double psnr(uint64_t sse, uint64_t n) {
    if (n == 0) return 0.0;
    if (sse == 0) return kNoErrorDb;
    const double mse = double(sse) / double(n);
    double db = 10.0 * std::log10(255.0 * 255.0 / mse);
    return db > kNoErrorDb ? kNoErrorDb : db;
}

inline Scores score(const uint8_t *const a[3], const uint8_t *const b[3], int w, int h) {
    Scores s;
    for (int p = 0; p < 3; p++) {
        const int pw = planeWidth(p, w), ph = planeHeight(p, h);
        uint64_t sse[RegionCount] = {}, n[RegionCount] = {};
        int maxError[RegionCount] = {};
        for (int y = 0; y < ph; y++) {
            for (int x = 0; x < pw; x++) {
                const size_t i = size_t(y) * size_t(pw) + size_t(x);
                const int diff = int(a[p][i]) - int(b[p][i]);
                const uint64_t e = uint64_t(diff * diff);
                const int ad = diff < 0 ? -diff : diff;
                const bool in[RegionCount] = {true, y < kStripWidth, y >= ph - kStripWidth, x < kStripWidth, x >= pw - kStripWidth};
                for (int r = 0; r < RegionCount; r++) {
                    if (!in[r]) continue;
                    sse[r] += e;
                    n[r]++;
                    if (ad > maxError[r]) maxError[r] = ad;
                }
            }
        }
        for (int r = 0; r < RegionCount; r++) {
            s.db[p][r] = psnr(sse[r], n[r]);
            s.maxError[p][r] = maxError[r];
        }
    }
    return s;
}

inline Scores score(const std::vector<uint8_t> a[3], const std::vector<uint8_t> b[3], int w, int h) {
    const uint8_t *const pa[3] = {a[0].data(), a[1].data(), a[2].data()};
    const uint8_t *const pb[3] = {b[0].data(), b[1].data(), b[2].data()};
    return score(pa, pb, w, h);
}

struct Thresholds {
    double level[3][RegionCount];
};

constexpr Thresholds uniformLevels(double whole, double strip) {
    Thresholds t = {};
    for (int p = 0; p < 3; p++) {
        for (int r = 0; r < RegionCount; r++) t.level[p][r] = r == Whole ? whole : strip;
    }
    return t;
}

struct Judgement {
    bool pass = true;
    double marginDb = kNoErrorDb;
    std::string fail;
};

inline Judgement judge(const Scores &s, const Thresholds &t) {
    Judgement j;
    char item[96];
    for (int p = 0; p < 3; p++) {
        for (int r = 0; r < RegionCount; r++) {
            const double level = t.level[p][r];
            const double margin = s.db[p][r] - level;
            if (margin < j.marginDb) j.marginDb = margin;
            if (margin < 0) {
                j.pass = false;
                std::snprintf(item, sizeof(item), "%s%s %s %.1f dB < %.1f", j.fail.empty() ? "" : "; ", planeName(p),
                              regionName(r), s.db[p][r], level);
                j.fail += item;
            }
        }
    }
    return j;
}

constexpr double kAgreementDb = 40.0;
constexpr Thresholds kAgreement = uniformLevels(kAgreementDb, kAgreementDb);

constexpr double kNearLevelDb = 3.0;

inline std::string sharedNearLevel(const Scores &a, const Scores &b, const Thresholds &t, double within) {
    std::string out;
    for (int p = 0; p < 3; p++) {
        for (int r = 0; r < RegionCount; r++) {
            const double level = t.level[p][r];
            const bool near = a.db[p][r] < level && b.db[p][r] < level && a.db[p][r] >= level - within &&
                              b.db[p][r] >= level - within;
            if (!near) continue;
            if (!out.empty()) out += ", ";
            out += planeName(p);
            out += ' ';
            out += regionName(r);
        }
    }
    return out;
}

inline void appendScores(std::string &out, const char *prefix, const Scores &s) {
    char line[128];
    for (int p = 0; p < 3; p++) {
        for (int r = 0; r < RegionCount; r++) {
            std::snprintf(line, sizeof(line), "%s.%s.%s=%.2f\n", prefix, planeName(p), regionName(r), s.db[p][r]);
            out += line;
        }
    }
    for (int p = 0; p < 3; p++) {
        for (int r = 0; r < RegionCount; r++) {
            std::snprintf(line, sizeof(line), "%s.%s.%s.max=%d\n", prefix, planeName(p), regionName(r), s.maxError[p][r]);
            out += line;
        }
    }
}

inline void appendJudgement(std::string &out, const char *prefix, const Judgement &j) {
    char line[160];
    std::snprintf(line, sizeof(line), "%s.pass=%d\n%s.marginDb=%.2f\n", prefix, j.pass ? 1 : 0, prefix, j.marginDb);
    out += line;
    if (!j.pass) {
        out += prefix;
        out += ".fail=";
        out += j.fail;
        out += "\n";
    }
}

}

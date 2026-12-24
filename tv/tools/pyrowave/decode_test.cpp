#include <dlfcn.h>
#include <unistd.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <chrono>
#include <string>
#include <vector>
#include <chrono>
#include "vulkan/vulkan_core.h"
#include "pyrowave.h"
#include "pyrowave_reference.h"
#include "pyrowave_reference_data.h"
#include "pyrowave_vulkan_device.h"

#define PW_FUNCS(X) \
	X(pyrowave_get_api_version) X(pyrowave_create_default_device) X(pyrowave_device_destroy) \
	X(pyrowave_decoder_device_prefers_fragment_path) X(pyrowave_encoder_create) \
	X(pyrowave_encoder_encode_cpu_synchronous) X(pyrowave_encoder_compute_num_packets) \
	X(pyrowave_encoder_packetize) X(pyrowave_encoder_destroy) X(pyrowave_decoder_create) \
	X(pyrowave_decoder_clear) X(pyrowave_decoder_push_packet) X(pyrowave_decoder_decode_is_ready) \
	X(pyrowave_decoder_decode_cpu_buffer_synchronous) X(pyrowave_decoder_destroy) \
	X(pyrowave_create_device) X(pyrowave_device_set_queue_type) X(pyrowave_device_get_vk_device_handles)

// From our patches, so an --upstream library has none of these
#define PV_FUNCS(X) X(pyrowave_decoder_get_pv_decode_fixes) X(pyrowave_device_is_lost)

struct Api
{
#define DECL(f) decltype(&::f) f = nullptr;
	PW_FUNCS(DECL)
	PV_FUNCS(DECL)
#undef DECL
};

static Api api;

struct Plane
{
	int w = 0, h = 0;
	std::vector<uint8_t> px;
	uint8_t at(int x, int y) const { return px[size_t(y) * w + x]; }
};

struct Frame
{
	Plane p[3];
};

static Frame make_frame(int w, int h)
{
	Frame f;
	for (int i = 0; i < 3; i++)
	{
		auto &pl = f.p[i];
		pl.w = i ? w / 2 : w;
		pl.h = i ? h / 2 : h;
		pl.px.resize(size_t(pl.w) * pl.h);
		for (int y = 0; y < pl.h; y++)
			for (int x = 0; x < pl.w; x++)
			{
				uint32_t s = uint32_t(x) * 73856093u ^ uint32_t(y) * 19349663u ^ uint32_t(i + 1) * 83492791u;
				s ^= s >> 13;
				s *= 0x5bd1e995u;
				s ^= s >> 15;
				double v = 128.0 + 55.0 * sin(x * (0.31 + 0.07 * i) + y * 0.13) +
				           35.0 * sin(x * 0.047 - y * (0.21 - 0.05 * i)) + double(int(s & 31) - 16);
				pl.px[size_t(y) * pl.w + x] = uint8_t(v < 0 ? 0 : v > 255 ? 255 : lrint(v));
			}
	}
	return f;
}

static pyrowave_cpu_buffer cpu_buffer(Frame &f)
{
	pyrowave_cpu_buffer b = {};
	for (int i = 0; i < 3; i++)
	{
		b.data[i] = f.p[i].px.data();
		b.row_stride_in_bytes[i] = size_t(f.p[i].w);
		b.plane_size_in_bytes[i] = f.p[i].px.size();
	}
	b.width = f.p[0].w;
	b.height = f.p[0].h;
	b.format = PYROWAVE_CPU_BUFFER_FORMAT_YUV420P;
	return b;
}

struct Stat
{
	int max = 0;
	int where = -1;
	double sse = 0;
	size_t n = 0;
	void add(int a, int b, int dist)
	{
		int d = abs(a - b);
		if (d > max)
		{
			max = d;
			where = dist;
		}
		sse += double(d) * d;
		n++;
	}
	void merge(const Stat &o)
	{
		if (o.max > max)
		{
			max = o.max;
			where = o.where;
		}
		sse += o.sse;
		n += o.n;
	}
	double psnr() const
	{
		if (!n)
			return 0;
		double mse = sse / double(n);
		return mse == 0 ? INFINITY : 10.0 * log10(255.0 * 255.0 / mse);
	}
};

enum Strip { Top, Bottom, Left, Right, Interior };
static const char *strip_names[] = { "top", "bottom", "left", "right", "interior" };

static Stat compare(const Plane &a, const Plane &b, Strip s, int n)
{
	Stat st;
	for (int y = 0; y < a.h; y++)
		for (int x = 0; x < a.w; x++)
		{
			int dist;
			switch (s)
			{
			case Top: dist = y; break;
			case Bottom: dist = a.h - 1 - y; break;
			case Left: dist = x; break;
			case Right: dist = a.w - 1 - x; break;
			default:
				dist = 0;
				if (x < 64 || y < 64 || x >= a.w - 64 || y >= a.h - 64)
					continue;
			}
			if (s != Interior && dist >= n)
				continue;
			st.add(a.at(x, y), b.at(x, y), dist);
		}
	return st;
}

// What the last decoder of each path (compute, fragment) reported
static pyrowave_pv_decode_fixes path_fixes[2];

static bool decode(pyrowave_device dev, int w, int h, bool fragment, const std::vector<uint8_t> &bits,
                   const std::vector<pyrowave_packet> &packets, Frame &out)
{
	pyrowave_decoder_create_info info = {};
	info.device = dev;
	info.width = w;
	info.height = h;
	info.chroma = PYROWAVE_CHROMA_SUBSAMPLING_420;
	info.fragment_path = fragment;
	pyrowave_decoder dec = nullptr;
	if (api.pyrowave_decoder_create(&info, &dec) != PYROWAVE_SUCCESS)
	{
		fprintf(stderr, "decoder_create (%s) failed\n", fragment ? "fragment" : "compute");
		return false;
	}
	if (api.pyrowave_decoder_get_pv_decode_fixes)
		api.pyrowave_decoder_get_pv_decode_fixes(dec, &path_fixes[fragment]);
	for (auto &p : packets)
		if (api.pyrowave_decoder_push_packet(dec, bits.data() + p.offset, p.size) != PYROWAVE_SUCCESS)
		{
			fprintf(stderr, "push_packet failed\n");
			api.pyrowave_decoder_destroy(dec);
			return false;
		}
	bool ok = api.pyrowave_decoder_decode_is_ready(dec, false);
	if (!ok)
		fprintf(stderr, "decoder not ready after every packet\n");
	out = make_frame(w, h);
	for (auto &pl : out.p)
		memset(pl.px.data(), 0x5a, pl.px.size());
	auto buf = cpu_buffer(out);
	if (ok && api.pyrowave_decoder_decode_cpu_buffer_synchronous(dec, &buf) != PYROWAVE_SUCCESS)
	{
		fprintf(stderr, "decode_cpu_buffer_synchronous (%s) failed\n", fragment ? "fragment" : "compute");
		ok = false;
	}
	api.pyrowave_decoder_destroy(dec);
	return ok;
}

struct CaseResult
{
	Stat edge[2][4][2];
	Stat interior[2];
	double src_psnr[2][2];
};

static Stat plane_group(const Frame &a, const Frame &b, int group, Strip s, int n)
{
	Stat st = compare(a.p[group ? 1 : 0], b.p[group ? 1 : 0], s, n);
	if (group)
		st.merge(compare(a.p[2], b.p[2], s, n));
	return st;
}

static bool run_case(pyrowave_device dev, int w, int h, double bpp, CaseResult &r)
{
	Frame src = make_frame(w, h);
	pyrowave_encoder_create_info ei = {};
	ei.device = dev;
	ei.width = w;
	ei.height = h;
	ei.chroma = PYROWAVE_CHROMA_SUBSAMPLING_420;
	pyrowave_encoder enc = nullptr;
	if (api.pyrowave_encoder_create(&ei, &enc) != PYROWAVE_SUCCESS)
	{
		fprintf(stderr, "encoder_create failed\n");
		return false;
	}
	pyrowave_rate_control rc = { size_t(double(w) * h * bpp / 8.0) };
	auto in = cpu_buffer(src);
	std::vector<uint8_t> bits;
	std::vector<pyrowave_packet> packets;
	size_t num = 0, got = 0;
	const size_t boundary = 1400;
	bool ok = api.pyrowave_encoder_encode_cpu_synchronous(enc, &in, &rc) == PYROWAVE_SUCCESS &&
	          api.pyrowave_encoder_compute_num_packets(enc, boundary, &num) == PYROWAVE_SUCCESS;
	if (ok)
	{
		packets.resize(num);
		bits.resize(num * boundary + 4096);
		ok = api.pyrowave_encoder_packetize(enc, packets.data(), boundary, &got, bits.data(), bits.size()) ==
		     PYROWAVE_SUCCESS;
		packets.resize(got);
	}
	api.pyrowave_encoder_destroy(enc);
	if (!ok)
	{
		fprintf(stderr, "encode failed\n");
		return false;
	}
	size_t total = 0;
	for (auto &p : packets)
		total += p.size;
	printf("  %dx%d: %zu packets, %zu bytes (%.2f bits per pixel)\n", w, h, packets.size(), total,
	       8.0 * double(total) / (double(w) * h));

	Frame comp, frag;
	if (!decode(dev, w, h, false, bits, packets, comp) || !decode(dev, w, h, true, bits, packets, frag))
		return false;
	const int widths[2] = { 8, 64 };
	for (int g = 0; g < 2; g++)
	{
		for (int s = 0; s < 4; s++)
			for (int k = 0; k < 2; k++)
				r.edge[g][s][k] = plane_group(frag, comp, g, Strip(s), widths[k]);
		r.interior[g] = plane_group(frag, comp, g, Interior, 0);
		Stat cs = compare(comp.p[g ? 1 : 0], src.p[g ? 1 : 0], Top, 1 << 30);
		Stat fs = compare(frag.p[g ? 1 : 0], src.p[g ? 1 : 0], Top, 1 << 30);
		if (g)
		{
			cs.merge(compare(comp.p[2], src.p[2], Top, 1 << 30));
			fs.merge(compare(frag.p[2], src.p[2], Top, 1 << 30));
		}
		r.src_psnr[0][g] = cs.psnr();
		r.src_psnr[1][g] = fs.psnr();
	}
	return true;
}

static void fmt_stat(const Stat &s, char *buf, size_t n)
{
	double p = s.psnr();
	if (isinf(p))
		snprintf(buf, n, "max %3d        PSNR   inf", s.max);
	else
		snprintf(buf, n, "max %3d at %-3d PSNR %5.1f", s.max, s.where, p);
}

static bool decode_reference(pyrowave_device dev, bool fragment, const std::vector<uint8_t> &bits,
                             std::vector<uint8_t> out[3])
{
	std::vector<pyrowave_packet> packets = { { 0, bits.size() } };
	Frame f;
	if (!decode(dev, PyroReference::kWidth, PyroReference::kHeight, fragment, bits, packets, f))
		return false;
	for (int i = 0; i < 3; i++)
		out[i] = f.p[i].px;
	return true;
}

static Frame reference_source()
{
	using namespace PyroReference;
	std::vector<uint8_t> src[3];
	generate(src);
	Frame f;
	for (int i = 0; i < 3; i++)
	{
		f.p[i].w = planeWidth(i, kWidth);
		f.p[i].h = planeHeight(i, kHeight);
		f.p[i].px = src[i];
	}
	return f;
}

static int encode_reference(pyrowave_device dev, const char *path, double bpp)
{
	using namespace PyroReference;
	Frame src = reference_source();
	pyrowave_encoder_create_info ei = {};
	ei.device = dev;
	ei.width = kWidth;
	ei.height = kHeight;
	ei.chroma = PYROWAVE_CHROMA_SUBSAMPLING_420;
	pyrowave_encoder enc = nullptr;
	if (api.pyrowave_encoder_create(&ei, &enc) != PYROWAVE_SUCCESS)
	{
		fprintf(stderr, "encoder_create failed\n");
		return 1;
	}
	pyrowave_rate_control rc = { size_t(double(kWidth) * kHeight * bpp / 8.0) };
	auto in = cpu_buffer(src);
	size_t num = 0, got = 0;
	std::vector<pyrowave_packet> packets(1);
	std::vector<uint8_t> bits(rc.maximum_bitstream_size + 4096);
	bool ok = api.pyrowave_encoder_encode_cpu_synchronous(enc, &in, &rc) == PYROWAVE_SUCCESS &&
	          api.pyrowave_encoder_compute_num_packets(enc, size_t(1) << 30, &num) == PYROWAVE_SUCCESS && num == 1 &&
	          api.pyrowave_encoder_packetize(enc, packets.data(), size_t(1) << 30, &got, bits.data(), bits.size()) ==
	              PYROWAVE_SUCCESS && got == 1;
	api.pyrowave_encoder_destroy(enc);
	if (!ok)
	{
		fprintf(stderr, "encode failed (%zu packets)\n", num);
		return 1;
	}
	FILE *f = fopen(path, "wb");
	if (!f || fwrite(bits.data() + packets[0].offset, 1, packets[0].size, f) != packets[0].size || fclose(f) != 0)
	{
		fprintf(stderr, "can't write %s\n", path);
		return 1;
	}
	printf("reference bitstream %s: %dx%d, %zu bytes (%.2f bits per pixel, asked %.2f)\n", path, kWidth, kHeight,
	       packets[0].size, 8.0 * double(packets[0].size) / (double(kWidth) * kHeight), bpp);
	return 0;
}

static bool score_reference(pyrowave_device dev, const std::vector<uint8_t> &bits, std::string &lines,
                            PyroReference::Scores src_scores[2], PyroReference::Scores &agree)
{
	using namespace PyroReference;
	std::vector<uint8_t> src[3], dec[2][3];
	generate(src);
	for (int path = 0; path < 2; path++)
		if (!decode_reference(dev, path == 1, bits, dec[path]))
			return false;
	const char *names[2] = { "compute.src", "fragment.src" };
	for (int path = 0; path < 2; path++)
	{
		src_scores[path] = score(dec[path], src, kWidth, kHeight);
		appendScores(lines, names[path], src_scores[path]);
	}
	agree = score(dec[0], dec[1], kWidth, kHeight);
	appendScores(lines, "agree", agree);
	return true;
}

static int score_reference_file(pyrowave_device dev, const char *path)
{
	FILE *f = fopen(path, "rb");
	if (!f)
	{
		fprintf(stderr, "can't read %s\n", path);
		return 1;
	}
	std::vector<uint8_t> bits;
	uint8_t buf[65536];
	size_t n;
	while ((n = fread(buf, 1, sizeof(buf), f)) > 0)
		bits.insert(bits.end(), buf, buf + n);
	fclose(f);
	std::string lines;
	PyroReference::Scores s[2], agree;
	if (bits.empty() || !score_reference(dev, bits, lines, s, agree))
		return 1;
	fputs(lines.c_str(), stdout);
	return 0;
}

// About 1 dB below what lavapipe scores (Mesa 26.3.1, LLVM 23, the same for every
// PYROWAVE_PV_OPT). kSource leaves room for any GPU, so much that a black 16x16 block passes it.
static constexpr PyroReference::Thresholds kLavapipeSource = {
	{ { 43.6, 37.7, 38.4, 40.6, 36.8 }, { 53.5, 51.5, 54.8, 53.1, 53.8 }, { 52.6, 51.1, 54.8, 54.1, 52.5 } }
};
static constexpr PyroReference::Thresholds kLavapipeAgreement = PyroReference::uniformLevels(58.3, 58.3);

static bool lavapipe_levels_see_a_black_block()
{
	using namespace PyroReference;
	std::vector<uint8_t> src[3], bad[3];
	generate(src);
	for (int p = 0; p < 3; p++)
	{
		for (int i = 0; i < 3; i++)
			bad[i] = src[i];
		const int w = planeWidth(p, kWidth);
		for (int y = 96; y < 112 && y < planeHeight(p, kHeight); y++)
			memset(bad[p].data() + size_t(y) * w + 96, 0, 16);
		if (judge(score(bad, src, kWidth, kHeight), kLavapipeSource).pass)
			return false;
	}
	return true;
}

static int check_reference(pyrowave_device dev, const std::string &expect, bool lavapipe)
{
	using namespace PyroReference;
	const Thresholds &source = lavapipe ? kLavapipeSource : kSource;
	const Thresholds &agreement = lavapipe ? kLavapipeAgreement : kAgreement;
	if (lavapipe && !lavapipe_levels_see_a_black_block())
	{
		fprintf(stderr, "FAIL: the lavapipe levels pass a picture with a black 16x16 block\n");
		return 1;
	}
	if (!kHaveReference)
	{
		fprintf(stderr, "FAIL: pyrowave_reference_data.h is the placeholder (no reference bitstream yet): run "
		                "tv/tools/make-pyrowave-reference.sh on a PC with a Vulkan GPU\n");
		return 1;
	}
	const uint8_t *data = reinterpret_cast<const uint8_t *>(kBitstreamWords);
	std::vector<uint8_t> bits(data, data + kBitstreamBytes);
	std::string lines;
	Scores s[2], agree;
	if (!score_reference(dev, bits, lines, s, agree))
		return 1;
	const Judgement compute = judge(s[0], source), fragment = judge(s[1], source), both = judge(agree, agreement);
	appendJudgement(lines, "compute.src", compute);
	appendJudgement(lines, "fragment.src", fragment);
	appendJudgement(lines, "agree", both);
	const std::string near = sharedNearLevel(s[0], s[1], source, kNearLevelDb);
	if (!near.empty())
		lines += "src.nearLevel=1\nsrc.nearLevelChecks=" + near + "\n";
	fputs(lines.c_str(), stdout);
	printf("reference: compute %s, fragment %s, paths %s\n", compute.pass ? "correct" : "WRONG",
	       fragment.pass ? "correct" : "WRONG", both.pass ? "agree" : "DISAGREE");
	if (expect == "fixed" && !(compute.pass && fragment.pass && both.pass))
	{
		fprintf(stderr, "expected both paths correct and in agreement\n");
		return 1;
	}
	if (expect == "bug" && !(compute.pass && !fragment.pass))
	{
		fprintf(stderr, "expected the compute path correct and the fragment path rejected against the source\n");
		return 1;
	}
	return 0;
}

// The reference check once per PYROWAVE_PV_OPT value (each decoder reads it when created), and
// that the decoders took the fixes the value stands for (f3 brings f0) and no others
static int check_opt_matrix(pyrowave_device dev, const std::string &expect, bool lavapipe)
{
	if (!api.pyrowave_decoder_get_pv_decode_fixes)
	{
		fprintf(stderr, "FAIL: the library has no pyrowave_decoder_get_pv_decode_fixes (patch 0016)\n");
		return 1;
	}
	static const struct { const char *value; bool f0, f2, f3; } cases[] = {
		{ nullptr, true, false, false }, { "f2", false, true, false }, { "f3", true, false, true },
		{ "none", false, false, false },
	};
	for (auto &c : cases)
	{
		const char *name = c.value ? c.value : "unset";
		if (c.value)
			setenv("PYROWAVE_PV_OPT", c.value, 1);
		else
			unsetenv("PYROWAVE_PV_OPT");
		printf("PYROWAVE_PV_OPT %s\n", name);
		if (check_reference(dev, expect, lavapipe) != 0)
		{
			fprintf(stderr, "FAIL: PYROWAVE_PV_OPT %s: the reference decode is wrong\n", name);
			return 1;
		}
		for (int path = 0; path < 2; path++)
		{
			const auto &f = path_fixes[path];
			printf("%s path: asked f0 %d f2 %d f3 %d, active f0 %d f2 %d f3 %d, storage mode %d\n",
			       path ? "fragment" : "compute", f.requested_f0, f.requested_f2, f.requested_f3, f.active_f0,
			       f.active_f2, f.active_f3, f.payload_storage_mode);
			if (f.fragment_path != (path == 1) || f.requested_f0 != c.f0 || f.requested_f2 != c.f2 || f.requested_f3 != c.f3)
			{
				fprintf(stderr, "FAIL: PYROWAVE_PV_OPT %s asked for other fixes\n", name);
				return 1;
			}
		}
		// Asked for but not active is upstream's path again, which would test nothing new
		const auto &f = path_fixes[1];
		if ((c.f0 && !f.active_f0) || f.active_f2 != c.f2 || f.active_f3 != c.f3 || (!strcmp(name, "none") && f.active_f0))
		{
			fprintf(stderr, "FAIL: PYROWAVE_PV_OPT %s: the fragment decode used other fixes\n", name);
			return 1;
		}
	}
	return 0;
}

// Repeatable output: a frame of one short block, decoded three times with other frames in between,
// gives the same picture each time.
static int check_short_block(pyrowave_device dev)
{
	using namespace PyroReference;
	// All 16 8x8 blocks coded with the most planes there are (15 + 3) and a small quantiser.
	// Block 40 lies wholly inside the picture, so every byte of it counts.
	constexpr uint32_t kHeaderWords = 2, kControlWords = 14, kPlaneWords = 590;
	std::vector<uint32_t> block(kPlaneWords, 0xffffffffu);
	block[1] = 40u << 8 | 0xb8;
	memset(&block[10], 0x4f, 16);
	static const struct { const char *name; uint32_t words; } cuts[] = {
		{ "header", kHeaderWords }, { "control words", kControlWords }, { "planes", kPlaneWords },
	};
	const std::vector<uint32_t> full(kBitstreamWords, kBitstreamWords + kBitstreamBytes / 4);
	std::vector<uint32_t> other(full);
	other.erase(other.begin() + 2, other.begin() + 2 + (full[2] >> 16 & 0xfff));
	other[1]--; // the block count
	int failed = 0;
	for (const char *opt : { "f0", "f2" })
		for (int path = 0; path < 2; path++)
			for (auto &cut : cuts)
			{
				setenv("PYROWAVE_PV_OPT", opt, 1);
				pyrowave_decoder_create_info info = {};
				info.device = dev;
				info.width = kWidth;
				info.height = kHeight;
				info.chroma = PYROWAVE_CHROMA_SUBSAMPLING_420;
				info.fragment_path = path == 1;
				pyrowave_decoder dec = nullptr;
				if (api.pyrowave_decoder_create(&info, &dec) != PYROWAVE_SUCCESS)
				{
					fprintf(stderr, "FAIL: decoder_create failed\n");
					return 1;
				}
				pyrowave_pv_decode_fixes fixes = {};
				api.pyrowave_decoder_get_pv_decode_fixes(dec, &fixes);
				// The sequence header with one block in all, then the block in the reference's sequence
				std::vector<uint32_t> cut_frame(2 + cut.words);
				cut_frame[0] = full[0];
				cut_frame[1] = (full[1] & ~0xffffffu) | 1u;
				memcpy(&cut_frame[2], block.data(), cut.words * 4);
				cut_frame[2] = (full[2] & 0x70000000u) | cut.words << 16 | 0xffffu;
				auto run = [&](const std::vector<uint32_t> &words, Frame &out) {
					out = make_frame(kWidth, kHeight);
					auto buf = cpu_buffer(out);
					api.pyrowave_decoder_clear(dec);
					return api.pyrowave_decoder_push_packet(dec, words.data(), words.size() * 4) == PYROWAVE_SUCCESS &&
					       api.pyrowave_decoder_decode_is_ready(dec, false) &&
					       api.pyrowave_decoder_decode_cpu_buffer_synchronous(dec, &buf) == PYROWAVE_SUCCESS;
				};
				Frame unused, fresh, after_full, after_other;
				const bool ok = run(cut_frame, fresh) && run(full, unused) && run(cut_frame, after_full) &&
				                run(other, unused) && run(cut_frame, after_other);
				api.pyrowave_decoder_destroy(dec);
				if (!ok || fixes.fragment_path != (path == 1) || fixes.active_f2 != !strcmp(opt, "f2"))
				{
					fprintf(stderr, "FAIL: %s: decodes %s, fragment path %d, f2 active %d\n", opt, ok ? "good" : "failed",
					        fixes.fragment_path, fixes.active_f2);
					return 1;
				}
				size_t differ = 0, total = 0;
				for (int i = 0; i < 3; i++)
					for (size_t k = 0; k < fresh.p[i].px.size(); k++, total++)
						differ += after_full.p[i].px[k] != fresh.p[i].px[k] || after_other.p[i].px[k] != fresh.p[i].px[k];
				printf("%s path, %s, storage mode %d, block up to its %s: %zu of %zu samples differ between runs\n",
				       path ? "fragment" : "compute", opt, fixes.payload_storage_mode, cut.name, differ, total);
				failed |= differ != 0;
			}
	unsetenv("PYROWAVE_PV_OPT");
	if (failed)
		fprintf(stderr, "FAIL: the output of a short block is not repeatable (patch 0022)\n");
	return failed;
}

// The fault hook (patch 0020) loses or stalls the device at its third frame. The decode that meets
// it must say so well before the 10 s stall ends (the wait bound is 2 s, and a CI runner is slow),
// and freeing the device must not wait. The device is lent, as the TV renderer lends its own; with
// --own-device it is the library's, which must then leave the driver loaded (patch 0023), since its
// threads may still run.
static constexpr int kFaultFrame = 3, kFaultDecodes = 10, kFaultLimitMs = 5000, kFaultDestroyLimitMs = 1000;

static void arm_fault(bool stall)
{
	setenv("GRANITE_BOUNDED_WAIT_MS", "2000", 1);
	const std::string frame = std::to_string(kFaultFrame);
	if (stall)
		setenv("PYROWAVE_PV_TEST_STALL_GPU", (frame + ",10000").c_str(), 1);
	else
		setenv("PYROWAVE_PV_TEST_LOSE_DEVICE", frame.c_str(), 1);
}

static double ms_since(std::chrono::steady_clock::time_point start)
{
	return std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count();
}

static bool lavapipe_loaded()
{
	FILE *maps = fopen("/proc/self/maps", "r");
	char line[4096];
	bool found = false;
	while (maps && fgets(line, sizeof(line), maps))
		found = found || strstr(line, "libvulkan_lvp");
	if (maps)
		fclose(maps);
	return found;
}

static int check_fault(pyrowave_device dev, bool check_loaded)
{
	using namespace PyroReference;
	if (!api.pyrowave_device_is_lost)
	{
		fprintf(stderr, "FAIL: the library has no pyrowave_device_is_lost (patch 0019)\n");
		return 1;
	}
	pyrowave_decoder_create_info info = {};
	info.device = dev;
	info.width = kWidth;
	info.height = kHeight;
	info.chroma = PYROWAVE_CHROMA_SUBSAMPLING_420;
	pyrowave_decoder dec = nullptr;
	if (api.pyrowave_decoder_create(&info, &dec) != PYROWAVE_SUCCESS)
	{
		fprintf(stderr, "FAIL: decoder_create failed\n");
		return 1;
	}
	Frame out = make_frame(kWidth, kHeight);
	auto buf = cpu_buffer(out);
	pyrowave_result res = PYROWAVE_SUCCESS;
	double ms = 0;
	int n = 0;
	while (res == PYROWAVE_SUCCESS && n < kFaultDecodes)
	{
		api.pyrowave_decoder_clear(dec);
		if (api.pyrowave_decoder_push_packet(dec, kBitstreamWords, kBitstreamBytes) != PYROWAVE_SUCCESS)
		{
			fprintf(stderr, "FAIL: push_packet failed\n");
			return 1;
		}
		const auto start = std::chrono::steady_clock::now();
		res = api.pyrowave_decoder_decode_cpu_buffer_synchronous(dec, &buf);
		ms = ms_since(start);
		n++;
		printf("decode %d: %d after %.0f ms\n", n, int(res), ms);
	}
	const bool lost = api.pyrowave_device_is_lost(dev);
	if (check_loaded && !lavapipe_loaded())
	{
		fprintf(stderr, "FAIL: lavapipe's library has another name, so the test can't see it\n");
		return 1;
	}
	const auto start = std::chrono::steady_clock::now();
	api.pyrowave_decoder_destroy(dec);
	api.pyrowave_device_destroy(dev);
	const double destroy_ms = ms_since(start);
	printf("device lost: %s, decoder and device freed in %.0f ms\n", lost ? "yes" : "no", destroy_ms);
	if (res != PYROWAVE_ERROR_DEVICE_LOST || !lost || n == 1 || ms > kFaultLimitMs || destroy_ms > kFaultDestroyLimitMs)
	{
		fprintf(stderr, "FAIL: expected good decodes, then %d within %d ms, a lost device, and at most %d ms to free it\n",
		        int(PYROWAVE_ERROR_DEVICE_LOST), kFaultLimitMs, kFaultDestroyLimitMs);
		return 1;
	}
	if (check_loaded && !lavapipe_loaded())
	{
		fprintf(stderr, "FAIL: freeing the lost device unloaded the driver\n");
		return 1;
	}
	return 0;
}

struct Vk11Device
{
	void *loader = nullptr;
	PFN_vkGetInstanceProcAddr gipa = nullptr;
	VkApplicationInfo app = { VK_STRUCTURE_TYPE_APPLICATION_INFO };
	VkInstanceCreateInfo instance_info = { VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO };
	VkInstance instance = VK_NULL_HANDLE;
	float priority = 1.0f;
	VkDeviceQueueCreateInfo queue_info = { VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO };
	VkDeviceCreateInfo device_info = { VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO };
	PyroVulkanDevice::Chain chain;
	VkDevice device = VK_NULL_HANDLE;
	pyrowave_device_create_queue_info pyro_queue = {};
	std::string refused; // the last device the rules turned down, and why
};

static std::string check_chain(const PyroDeviceRules::CreatePlan &p, const VkDeviceCreateInfo &info)
{
	std::vector<VkStructureType> seen;
	bool sb16 = false, sb8 = false, fp16 = false, size_control = false, wwf = false, int16 = false;
	bool core11 = false, core12 = false, core13 = false, ext_sb16 = false, ext_sb8 = false, ext_fp16 = false,
	     ext_size = false;
	for (auto *s = static_cast<const VkBaseInStructure *>(info.pNext); s; s = s->pNext)
	{
		for (auto t : seen)
			if (t == s->sType)
				return "struct type " + std::to_string(int(t)) + " twice in pNext";
		seen.push_back(s->sType);
		switch (s->sType)
		{
		case VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2:
		{
			auto *f = reinterpret_cast<const VkPhysicalDeviceFeatures2 *>(s);
			wwf = f->features.shaderStorageImageWriteWithoutFormat;
			int16 = f->features.shaderInt16;
			break;
		}
		case VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES:
			core11 = true;
			sb16 |= reinterpret_cast<const VkPhysicalDeviceVulkan11Features *>(s)->storageBuffer16BitAccess;
			break;
		case VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES:
			core12 = true;
			sb8 |= reinterpret_cast<const VkPhysicalDeviceVulkan12Features *>(s)->storageBuffer8BitAccess;
			fp16 |= reinterpret_cast<const VkPhysicalDeviceVulkan12Features *>(s)->shaderFloat16;
			break;
		case VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES:
			core13 = true;
			size_control |= reinterpret_cast<const VkPhysicalDeviceVulkan13Features *>(s)->subgroupSizeControl;
			break;
		case VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_16BIT_STORAGE_FEATURES:
			ext_sb16 = true;
			sb16 |= reinterpret_cast<const VkPhysicalDevice16BitStorageFeatures *>(s)->storageBuffer16BitAccess;
			break;
		case VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_8BIT_STORAGE_FEATURES:
			ext_sb8 = true;
			sb8 |= reinterpret_cast<const VkPhysicalDevice8BitStorageFeatures *>(s)->storageBuffer8BitAccess;
			break;
		case VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_FLOAT16_INT8_FEATURES:
			ext_fp16 = true;
			fp16 |= reinterpret_cast<const VkPhysicalDeviceShaderFloat16Int8Features *>(s)->shaderFloat16;
			break;
		case VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_SIZE_CONTROL_FEATURES:
			ext_size = true;
			size_control |= reinterpret_cast<const VkPhysicalDeviceSubgroupSizeControlFeatures *>(s)->subgroupSizeControl;
			break;
		default:
			break;
		}
	}
	if (seen.empty() || seen[0] != VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2)
		return "VkPhysicalDeviceFeatures2 is not first in pNext";
	if (p.core13 && !(core11 && core12 && core13))
		return "core13 plan without the Vulkan 1.1, 1.2 and 1.3 feature structs";
	if (!p.core13 && (core11 || core12 || core13))
		return "1.1 plan with a Vulkan 1.x feature struct";
	if ((core11 && ext_sb16) || (core12 && (ext_sb8 || ext_fp16)) || (core13 && ext_size))
		return "an extension feature struct beside the Vulkan 1.x struct that holds the same feature";
	if (!int16 || !size_control)
		return "shaderInt16 or subgroupSizeControl off";
	if (sb16 != p.storage16 || sb8 != p.storage8 || fp16 != p.float16 || wwf != p.writeWithoutFormat)
		return "a feature set differently from the plan (storage16 " + std::to_string(sb16) + ", storage8 " +
		       std::to_string(sb8) + ", float16 " + std::to_string(fp16) + ", writeWithoutFormat " +
		       std::to_string(wwf) + ")";
	return "";
}

static PyroVulkanDevice::Functions query_functions(PFN_vkGetInstanceProcAddr gipa, VkInstance instance)
{
	PyroVulkanDevice::Functions fns;
	fns.GetPhysicalDeviceProperties = reinterpret_cast<PFN_vkGetPhysicalDeviceProperties>(
		gipa(instance, "vkGetPhysicalDeviceProperties"));
	fns.GetPhysicalDeviceProperties2 = reinterpret_cast<PFN_vkGetPhysicalDeviceProperties2>(
		gipa(instance, "vkGetPhysicalDeviceProperties2"));
	fns.GetPhysicalDeviceFeatures2 = reinterpret_cast<PFN_vkGetPhysicalDeviceFeatures2>(
		gipa(instance, "vkGetPhysicalDeviceFeatures2"));
	fns.EnumerateDeviceExtensionProperties = reinterpret_cast<PFN_vkEnumerateDeviceExtensionProperties>(
		gipa(instance, "vkEnumerateDeviceExtensionProperties"));
	return fns;
}

// The device the library decodes on, asked of the library itself. False when --lavapipe was given
// and another driver answered.
static bool check_driver(pyrowave_device dev, bool lavapipe, PyroVulkanDevice::DeviceInfo &info)
{
	void *loader = dlopen("libvulkan.so.1", RTLD_NOW | RTLD_LOCAL);
	auto gipa = loader ? reinterpret_cast<PFN_vkGetInstanceProcAddr>(dlsym(loader, "vkGetInstanceProcAddr")) : nullptr;
	VkInstance instance = VK_NULL_HANDLE;
	VkPhysicalDevice gpu = VK_NULL_HANDLE;
	api.pyrowave_device_get_vk_device_handles(dev, &instance, &gpu, nullptr);
	if (!gipa || !instance || !gpu)
	{
		fprintf(stderr, "FAIL: can't tell which Vulkan driver answered\n");
		return false;
	}
	info = PyroVulkanDevice::query(query_functions(gipa, instance), gpu, VK_API_VERSION_1_1);
	printf("driver: %s, VkDriverId %u, subgroups %u..%u\n", info.name, info.driverID, info.facts.minSubgroupSize,
	       info.facts.maxSubgroupSize);
	if (lavapipe && info.driverID != VK_DRIVER_ID_MESA_LLVMPIPE)
	{
		fprintf(stderr, "FAIL: %s is not lavapipe\n", info.name);
		return false;
	}
	return true;
}

static int create_vk11_device(Vk11Device &v, pyrowave_device *out, bool forceVk11)
{
	const char *tag = forceVk11 ? "vk11" : "vk13";
	v.loader = dlopen("libvulkan.so.1", RTLD_NOW | RTLD_LOCAL);
	if (!v.loader)
		return 77;
	v.gipa = reinterpret_cast<PFN_vkGetInstanceProcAddr>(dlsym(v.loader, "vkGetInstanceProcAddr"));
	if (!v.gipa)
		return 77;
#define GLOBAL(name) auto name = reinterpret_cast<PFN_##name>(v.gipa(VK_NULL_HANDLE, #name))
	GLOBAL(vkEnumerateInstanceVersion);
	GLOBAL(vkCreateInstance);
#undef GLOBAL
	uint32_t loader_version = 0;
	if (!vkEnumerateInstanceVersion || !vkCreateInstance || vkEnumerateInstanceVersion(&loader_version) != VK_SUCCESS ||
	    loader_version < VK_API_VERSION_1_1)
		return 77;
	v.app.pApplicationName = forceVk11 ? "Pyrovision decode test (Vulkan 1.1)" : "Pyrovision decode test (Vulkan 1.3)";
	v.app.apiVersion = PyroDeviceRules::instanceVersion(loader_version, forceVk11);
	if (!forceVk11 && v.app.apiVersion != PyroDeviceRules::kVersion13)
	{
		printf("vk13: the loader is below Vulkan 1.3\n");
		return 77;
	}
	v.instance_info.pApplicationInfo = &v.app;
	if (vkCreateInstance(&v.instance_info, nullptr, &v.instance) != VK_SUCCESS)
		return 77;
#define INST(name) auto name = reinterpret_cast<PFN_##name>(v.gipa(v.instance, #name))
	INST(vkEnumeratePhysicalDevices);
	INST(vkGetPhysicalDeviceQueueFamilyProperties);
	INST(vkCreateDevice);
	INST(vkGetDeviceProcAddr);
	const auto fns = query_functions(v.gipa, v.instance);
#undef INST
	uint32_t count = 0;
	vkEnumeratePhysicalDevices(v.instance, &count, nullptr);
	std::vector<VkPhysicalDevice> gpus(count);
	if (count)
		vkEnumeratePhysicalDevices(v.instance, &count, gpus.data());
	for (auto gpu : gpus)
	{
		auto info = PyroVulkanDevice::query(fns, gpu, v.app.apiVersion);
		if (forceVk11)
			info.facts.storage8 = false;
		else if (info.facts.vk11Branch())
		{
			printf("vk13: %s is below Vulkan 1.3 (skipped)\n", info.name);
			v.refused = std::string(info.name) + " is below Vulkan 1.3";
			continue;
		}
		const std::string why = info.unmet();
		printf("%s: %s (Vulkan %u.%u, used as %u.%u): %s\n", tag, info.name, VK_API_VERSION_MAJOR(info.facts.apiVersion),
		       VK_API_VERSION_MINOR(info.facts.apiVersion), VK_API_VERSION_MAJOR(info.facts.usedVersion),
		       VK_API_VERSION_MINOR(info.facts.usedVersion), why.empty() ? "can decode PyroWave" : why.c_str());
		if (!why.empty())
		{
			v.refused = std::string(info.name) + ": " + why;
			continue;
		}
		uint32_t families = 0;
		vkGetPhysicalDeviceQueueFamilyProperties(gpu, &families, nullptr);
		std::vector<VkQueueFamilyProperties> props(families);
		vkGetPhysicalDeviceQueueFamilyProperties(gpu, &families, props.data());
		uint32_t family = families;
		for (uint32_t i = 0; i < families && family == families; i++)
			if (props[i].queueFlags & VK_QUEUE_GRAPHICS_BIT)
				family = i;
		if (family == families)
			continue;
		const auto plan = PyroDeviceRules::plan(info.facts, false, forceVk11);
		v.queue_info.queueFamilyIndex = family;
		v.queue_info.queueCount = 1;
		v.queue_info.pQueuePriorities = &v.priority;
		v.device_info.queueCreateInfoCount = 1;
		v.device_info.pQueueCreateInfos = &v.queue_info;
		v.chain.build(plan, v.device_info);
		const std::string bad_chain = check_chain(plan, v.device_info);
		if (!bad_chain.empty())
		{
			fprintf(stderr, "%s: FAIL: the feature chain: %s\n", tag, bad_chain.c_str());
			return 1;
		}
		printf("%s: %s chain; extensions:", tag, plan.core13 ? "Vulkan 1.3" : "Vulkan 1.1");
		for (auto *e : plan.extensions)
			printf(" %s", e);
		printf("; float16 %d, 8-bit storage %d, 16-bit storage %d, subgroups %u..%u\n", plan.float16, plan.storage8,
		       plan.storage16, info.facts.minSubgroupSize, info.facts.maxSubgroupSize);
		if (vkCreateDevice(gpu, &v.device_info, nullptr, &v.device) != VK_SUCCESS)
		{
			fprintf(stderr, "%s: vkCreateDevice failed\n", tag);
			return 1;
		}
		auto getQueue = reinterpret_cast<PFN_vkGetDeviceQueue>(vkGetDeviceProcAddr(v.device, "vkGetDeviceQueue"));
		v.pyro_queue = { VK_NULL_HANDLE, family, 0 };
		getQueue(v.device, family, 0, &v.pyro_queue.queue);
		pyrowave_device_create_info ci = {};
		ci.GetInstanceProcAddr = v.gipa;
		ci.instance = v.instance;
		ci.physical_device = gpu;
		ci.device = v.device;
		ci.instance_create_info = &v.instance_info;
		ci.device_create_info = &v.device_info;
		ci.queue_info = &v.pyro_queue;
		ci.queue_info_count = 1;
		const pyrowave_result res = api.pyrowave_create_device(&ci, out);
		if (res != PYROWAVE_SUCCESS)
		{
			fprintf(stderr, "%s: pyrowave_create_device failed: %d\n", tag, int(res));
			return 1;
		}
		api.pyrowave_device_set_queue_type(*out, VK_QUEUE_GRAPHICS_BIT);
		return 0;
	}
	return 77;
}

int main(int argc, char **argv)
{
	if (argc < 2)
	{
		fprintf(stderr, "usage: decode_test LIB [--expect fixed|bug|any] [--allow-skip] [--lavapipe]\n");
		return 2;
	}
	std::string expect = "any";
	bool opt_matrix = false, short_block = false, own_device = false;
	std::string fault;
	bool allow_skip = false, lavapipe = false, check_ref = false, vk11 = false, vk13_chain = false;
	const char *score_file = nullptr, *encode_file = nullptr;
	double ref_bpp = 0;
	for (int i = 2; i < argc; i++)
	{
		if (!strcmp(argv[i], "--expect") && i + 1 < argc)
			expect = argv[++i];
		else if (!strcmp(argv[i], "--allow-skip"))
			allow_skip = true;
		else if (!strcmp(argv[i], "--lavapipe"))
			lavapipe = true;
		else if (!strcmp(argv[i], "--check-reference"))
			check_ref = true;
		else if (!strcmp(argv[i], "--opt-matrix"))
			opt_matrix = true;
		else if (!strcmp(argv[i], "--short-block"))
			short_block = true;
		else if (!strcmp(argv[i], "--own-device"))
			own_device = true;
		else if (!strcmp(argv[i], "--fault") && i + 1 < argc)
			fault = argv[++i];
		else if (!strcmp(argv[i], "--vk11"))
			vk11 = true;
		else if (!strcmp(argv[i], "--vk13-chain"))
			vk13_chain = true;
		else if (!strcmp(argv[i], "--score-reference") && i + 1 < argc)
			score_file = argv[++i];
		else if (!strcmp(argv[i], "--encode-reference") && i + 1 < argc)
			encode_file = argv[++i];
		else if (!strcmp(argv[i], "--bpp") && i + 1 < argc)
			ref_bpp = atof(argv[++i]);
		else
		{
			fprintf(stderr, "decode_test: unknown argument %s\n", argv[i]);
			return 2;
		}
	}
	if (expect != "fixed" && expect != "bug" && expect != "any")
	{
		fprintf(stderr, "decode_test: --expect takes fixed, bug or any, not %s\n", expect.c_str());
		return 2;
	}
	if (!fault.empty())
	{
		if (fault != "lose" && fault != "stall")
		{
			fprintf(stderr, "decode_test: --fault takes lose or stall, not %s\n", fault.c_str());
			return 2;
		}
		arm_fault(fault == "stall");
	}
	// Before anything opens a device: with no driver named, the loader opens this PC's GPU
	if (lavapipe)
	{
		const char *icd = getenv("VK_DRIVER_FILES"), *slash = icd ? strrchr(icd, '/') : nullptr;
		if (!icd || strchr(icd, ':') || strncmp(slash ? slash + 1 : icd, "lvp_icd", 7) || getenv("VK_ADD_DRIVER_FILES"))
		{
			fprintf(stderr, "FAIL: --lavapipe needs VK_DRIVER_FILES to name lavapipe's lvp_icd*.json alone, and no "
			                "VK_ADD_DRIVER_FILES\n");
			return 1;
		}
	}
	void *lib = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL);
	if (!lib)
	{
		fprintf(stderr, "dlopen %s: %s\n", argv[1], dlerror());
		return 1;
	}
#define LOAD(f) \
	api.f = reinterpret_cast<decltype(api.f)>(dlsym(lib, #f)); \
	if (!api.f) { fprintf(stderr, "missing %s\n", #f); return 1; }
	PW_FUNCS(LOAD)
#undef LOAD
#define LOAD(f) api.f = reinterpret_cast<decltype(api.f)>(dlsym(lib, #f));
	PV_FUNCS(LOAD)
#undef LOAD
	uint32_t ma = 0, mi = 0, pa = 0;
	api.pyrowave_get_api_version(&ma, &mi, &pa);
	printf("library %s: C API %u.%u.%u\n", argv[1], ma, mi, pa);
	if (ma != PYROWAVE_API_VERSION_MAJOR || mi != PYROWAVE_API_VERSION_MINOR)
	{
		fprintf(stderr, "API %u.%u does not match the header's %d.%d (the TV renderer would refuse it)\n", ma, mi,
		        PYROWAVE_API_VERSION_MAJOR, PYROWAVE_API_VERSION_MINOR);
		return 1;
	}
	pyrowave_device dev = nullptr;
	PyroVulkanDevice::DeviceInfo info;
	if (own_device && (fault.empty() || vk11 || vk13_chain || check_ref || opt_matrix || short_block || score_file || encode_file))
	{
		fprintf(stderr, "decode_test: --own-device goes with --fault alone\n");
		return 2;
	}
	if (vk11 || vk13_chain || (!fault.empty() && !own_device))
	{
		if (check_ref == !fault.empty() || opt_matrix || short_block || score_file || encode_file || (vk11 && (vk13_chain || !fault.empty())))
		{
			fprintf(stderr, "decode_test: --vk11 and --vk13-chain take --check-reference only (the encoder needs 8-bit storage), --fault stands alone\n");
			return 2;
		}
		static Vk11Device v;
		const int rc = create_vk11_device(v, &dev, vk11);
		if (rc == 77)
		{
			// With --lavapipe, no device at all is a broken setup, not a case it can't run
			const bool skip = allow_skip && !(lavapipe && v.refused.empty());
			printf("%s: no Vulkan %s device the renderer's rules accept%s%s\n", skip ? "SKIP" : "FAIL",
			       vk11 ? "1.1" : "1.3", v.refused.empty() ? "" : ": ", v.refused.c_str());
			return skip ? 77 : 1;
		}
		if (rc != 0 || !check_driver(dev, lavapipe, info))
			return 1;
		printf("device prefers the fragment path: %s\n",
		       api.pyrowave_decoder_device_prefers_fragment_path(dev) ? "yes" : "no");
		if (!fault.empty())
		{
			const int failed = check_fault(dev, false);
			fflush(nullptr);
			_exit(failed); // a return would unload the driver under its running threads
		}
		const int result = check_reference(dev, expect, lavapipe);
		api.pyrowave_device_destroy(dev);
		return result;
	}
	pyrowave_result res = api.pyrowave_create_default_device(&dev);
	if (res != PYROWAVE_SUCCESS)
	{
		if (allow_skip && !lavapipe)
		{
			printf("SKIP: no Vulkan device (pyrowave_create_default_device: %d)\n", int(res));
			return 77;
		}
		fprintf(stderr, "FAIL: no Vulkan device (pyrowave_create_default_device: %d); pass --allow-skip to skip\n",
		        int(res));
		return 1;
	}
	if (!check_driver(dev, lavapipe, info))
		return 1;
	printf("device prefers the fragment path: %s\n",
	       api.pyrowave_decoder_device_prefers_fragment_path(dev) ? "yes" : "no");
	if (own_device)
	{
		const int failed = check_fault(dev, lavapipe);
		fflush(nullptr);
		_exit(failed);
	}
	if (opt_matrix || check_ref || score_file || encode_file || short_block)
	{
		int rc;
		if (short_block)
			rc = check_short_block(dev);
		else if (opt_matrix)
			rc = check_opt_matrix(dev, expect, lavapipe);
		else if (encode_file)
			rc = ref_bpp > 0 ? encode_reference(dev, encode_file, ref_bpp) : (fprintf(stderr, "--encode-reference needs --bpp\n"), 2);
		else if (score_file)
			rc = score_reference_file(dev, score_file);
		else
			rc = check_reference(dev, expect, lavapipe);
		api.pyrowave_device_destroy(dev);
		return rc;
	}

	// Encoder::init needs a subgroup size of 16, 32 or 64; lavapipe has 4 or 8
	if (allow_skip && info.facts.maxSubgroupSize < 16)
	{
		printf("SKIP: the encoder needs subgroups of 16 or more, %s has %u\n", info.name, info.facts.maxSubgroupSize);
		api.pyrowave_device_destroy(dev);
		return 77;
	}

	struct { int w, h; } sizes[] = { { 1280, 720 }, { 1920, 1088 }, { 1920, 1080 } };
	const double bpp = 3.0;
	bool all_fixed = true, any_bug = false, ok = true, paths_differ = false;
	for (auto &sz : sizes)
	{
		CaseResult r = {};
		if (!run_case(dev, sz.w, sz.h, bpp, r))
		{
			ok = false;
			break;
		}
		const char *gn[2] = { "luma", "chroma" };
		for (int g = 0; g < 2; g++)
		{
			printf("    %-6s vs source: compute %.1f dB, fragment %.1f dB\n", gn[g], r.src_psnr[0][g],
			       r.src_psnr[1][g]);
			if (r.src_psnr[0][g] < 25.0 || r.src_psnr[1][g] < 25.0)
			{
				fprintf(stderr, "    a decode is far from the source: the test can't judge the edges\n");
				ok = false;
			}
			char b8[64], b64[64], bi[64];
			double ip = r.interior[g].psnr();
			for (int s = 0; s < 4; s++)
			{
				fmt_stat(r.edge[g][s][0], b8, sizeof(b8));
				fmt_stat(r.edge[g][s][1], b64, sizeof(b64));
				printf("    %-6s %-8s 8px: %s | 64px: %s\n", gn[g], strip_names[s], b8, b64);
				for (int k = 0; k < 2; k++)
				{
					if (r.edge[g][s][k].psnr() < ip - 1.0 || r.edge[g][s][k].max > 4)
						all_fixed = false;
					if (r.edge[g][s][k].max > 0)
						paths_differ = true;
				}
				if (r.edge[g][s][0].psnr() < ip - 10.0)
					any_bug = true;
			}
			if (r.interior[g].max > 0)
				paths_differ = true;
			fmt_stat(r.interior[g], bi, sizeof(bi));
			printf("    %-6s %-8s      %s\n", gn[g], strip_names[Interior], bi);
		}
	}
	api.pyrowave_device_destroy(dev);
	if (!ok)
		return 1;
	printf("edges: %s\n", all_fixed ? "fragment path matches the compute path (fixed)"
	                                : any_bug ? "fragment path wrong at the edges (issue 29)" : "mixed");
	printf("paths: %s\n", paths_differ ? "the fragment and compute decodes differ somewhere (two paths ran)"
	                                    : "the fragment and compute decodes are identical everywhere");
	if (expect == "bug" && !paths_differ)
	{
		fprintf(stderr, "the two decodes are identical: the fragment path did not run or has no edge bug\n");
		return 1;
	}
	if (expect == "fixed" && !paths_differ)
		printf("WARNING: the two decodes are bit-exact; this PC can't tell that the fragment path ran\n");
	if (expect == "fixed" && !all_fixed)
		return 1;
	if (expect == "bug" && !any_bug)
		return 1;
	return 0;
}

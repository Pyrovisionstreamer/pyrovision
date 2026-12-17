// A headless GameStream client for loopback tests of the engine: connects to a launched
// session with moonlight-common-c (the library the engine ships in third-party/), drops every
// frame and audio sample, and prints what it receives. No window, no decoder, no audio device.
// Built and driven by scripts/test-loopback.sh.
//
//   pvclient <address> <serverinfo appversion> <rtsp session url> <rikey hex> <rikeyid>
//            <supported video formats> <seconds> [ServerCodecModeSupport]
//
// Environment (measurements, scripts/test-loopback.sh bitrate):
//   PVCLIENT_TRACE=<file>     one line per received frame: CLOCK_MONOTONIC ms, frame number,
//                             frame type (1 = IDR, 2 = decoder nudge), size in bytes, host latency ms (the frame
//                             header's frameHostProcessingLatency / 10, 0 = none), receiveTimeUs,
//                             enqueueTimeUs, rtpTimestamp (90 kHz), "ASK" or "REASK" on a request of
//                             PVCLIENT_DECODE_QUEUE's, and "LOSS" (always last) on a simulated loss. The *TimeUs fields are LiGetMicroseconds() (CLOCK_MONOTONIC_RAW
//                             from the library's first call); "# clock mono_ns=<CLOCK_MONOTONIC ns>
//                             li_us=<LiGetMicroseconds()>" lines (at the start, every 10 s and at
//                             the end) convert them (tools/latency/join_traces.py)
//   PVCLIENT_DUMP=<file>      the received video elementary stream (Annex B), for ffmpeg -i <file> -f null -
//   PVCLIENT_LOG=1            moonlight-common-c's log lines on stderr ("mcc: ..."), e.g. the server's
//                             termination reason
//   PVCLIENT_RFI=1           announce reference frame invalidation (H.264, HEVC, AV1), as
//                             Moonlight does on decoders that support it
//   PVCLIENT_LOSS_EVERY=<s>   every s seconds, report the frame just received as lost, the way
//                             the depacketizer reports a real loss: an RFI request when RFI is
//                             negotiated, an IDR request otherwise
//   PVCLIENT_FRAMES=<file>    the first 300 frames with their packet map, for the TV's PyroWave
//                             parser tests (tv/tools/test-pyrowave-native.sh, PV_FRAMES): per frame
//                             "PVFR", u32 length, u32 critical packets, u32 buffers, then per buffer
//                             u32 length and u32 type (BUFFER_TYPE_*), then the frame bytes; all LE
//   PVCLIENT_BITRATE=<kbps>   the configured (wire) bitrate to connect with (default 10000)
//   PVCLIENT_PYROWAVE_LINK_MBPS=<n>
//                             announce x-ss-video[0].pyrowaveLinkMbps (needs a moonlight-common-c
//                             with PyroWave, e.g. the TV's: PYRO_MCC in test-loopback.sh)
//   PVCLIENT_LINK_MBPS=<n>    announce x-ss-video[0].pyrovisionLinkMbps for every codec (engine patch
//                             0040: the engine paces the video to 90% of it; needs the TV's
//                             moonlight-common-c, PYRO_MCC). Without PYRO_MCC, the engine's
//                             PYROVISION_PEER_LINK_MBPS (test only) does the same
//   PVCLIENT_GAMEPAD=1        a second after connecting, announce one Xbox controller (arrival,
//                             A pressed and released): the engine makes a virtual pad
//   PVCLIENT_NUDGE=1          ask for decoder nudges (x-ss-video[0].pyrovisionNudge, engine patch
//                             0022; needs the TV's moonlight-common-c, PYRO_MCC): the trace shows
//                             them as frame type 2, and the summary line counts them apart
//   PVCLIENT_DROP=<n>[:<k>]   lose k (default 1) of every n video datagrams before the library sees
//                             them, as a lossy network would: moonlight-common-c rebuilds what its
//                             FEC can and sends the engine its FEC reports (0x5502, engine patch
//                             0140), which GET /api/stats counts. Unencrypted video only (the
//                             loopback default), and only datagrams of 1000 bytes or more: with a
//                             packet size under 984 (the datagram is 16 bytes more) nothing is
//                             lost; the summary lines count the datagrams lost
//   PVCLIENT_ROUTE=<medium>,<estimate>,<radio>[,<lost at>]
//                             announce x-ss-video[0].pyrovisionRoute (engine patch 0152: a wifi or
//                             mobile route is paced adaptively from the first frame; needs the TV's
//                             moonlight-common-c, PYRO_MCC), e.g. wifi,101,866,200 or wifi,0,0;
//                             medium wired, wifi, mobile or other
//   PVCLIENT_BOTTLENECK=<mbps>[:<kbytes>]
//                             a radio's queue in front of the client: video datagrams of 1000 bytes
//                             or more join a queue of <kbytes> (default 256) drained at <mbps>, and
//                             those that don't fit are lost as with PVCLIENT_DROP (same limits; both
//                             can be set). Bursts faster than <mbps> fill it: an unpaced keyframe
//                             loses its tail, a paced one doesn't. Timed by the receive thread's
//                             clock, so a stalled receiver counts as a burst (a rough model)
//   PVCLIENT_BOTTLENECK_STEPS=<mbps>@<s>[,<mbps>@<s>...]
//                             change that queue's drain rate over time, e.g. 100@0,20@20,100@40: <mbps>
//                             from <s> seconds after the connection started (the connectionStarted
//                             callback; before it, the first step). The first step is at 0, the times
//                             rise strictly, at most 32 steps, plain decimal numbers (no signs, spaces,
//                             hex, inf or nan); anything else exits 2. The queue's size comes from
//                             PVCLIENT_BOTTLENECK (its rate is replaced) or is 256 KiB. The receive
//                             thread applies the step whose time has passed last, when a datagram
//                             comes; each change is printed once on stderr and written to the trace
//                             as "# step mono_ms=<CLOCK_MONOTONIC ms> mbps=<n> at_s=<s>"
//   PVCLIENT_DECODE_QUEUE=<n>[:<every s>]
//                             a decoder that falls behind: every <every> seconds (default 10) it asks
//                             for a keyframe (the submit callback returns DR_NEED_IDR: the library
//                             asks the host and waits for one), and when its queue reaches <n> frames
//                             after the keyframe that answered, it asks again, the re-ask a real
//                             client's decoder-queue rule makes (the host classifies a request n or
//                             more frames after the answer, within 500 ms of the previous request, as
//                             a decoder queue, not the network). The trace marks the first request
//                             " ASK" and the second " REASK" (before " LOSS"); each re-ask is printed
//                             with its distance from the ask, and the summary lines count asks= and
//                             reasks=. <n> 1-1000, <every> above 0 and at most 3600
//   pvclient --selftest       runs the parsers of PVCLIENT_BOTTLENECK_STEPS and PVCLIENT_DECODE_QUEUE
//                             on fixed inputs, prints "pvclient selftest: OK" and exits 0, or 1
//
// Built with -DPVCLIENT_NO_FEC_STATUS=ON (CMakeLists.txt; test-loopback.sh build with
// PYRO_PVCLIENT_NO_FEC_STATUS=1), the library neither announces nor sends FEC reports (0x5502), as
// a client without them; it says so at start.
//
// Keyframe requests: the library's own requests from its depacketizer (LiRequestIdrFrame) and its
// loss reports (connectionDetectedFrameLoss) go through pvclient (--wrap, CMakeLists.txt): the
// trace gets "# idr_request mono_ms=<ms>" and "# loss_report mono_ms=<ms>" lines and the summary
// lines count idr_requests= and loss_reports= (PVCLIENT_LOSS_EVERY's simulated losses are not
// counted there; the trace marks them LOSS). The video the host offered (datagrams of 1000 bytes
// or more, before PVCLIENT_DROP and the queue) is counted too: video_bytes= in the summary lines
// and "# offered mono_ms=<ms> bytes=<bytes so far>" in the trace about every second
#include <Limelight.h>
#include <math.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>

static unsigned long frames, bytes, nudges, nudge_bytes;
// PVCLIENT_DROP: moonlight-common-c receives every UDP datagram with recvfrom(), which the link
// wraps (CMakeLists.txt). A video datagram (RTP with the extension bit, the engine's 0x90, at
// least 1000 bytes) is "lost" by handing the library a 1-byte runt, which it skips. The video
// receive thread counts; the decode callback and main read the counts, hence atomics.
static unsigned long drop_every, drop_burst = 1;
static atomic_ulong video_datagrams, dropped;
// PVCLIENT_BOTTLENECK: a drop-tail queue drained at bottleneck_bps (only the video receive thread
// touches it)
static double bottleneck_bps, bottleneck_bytes = 256 * 1024, queue_bytes, queue_at;
static atomic_ulong queue_dropped;
static atomic_ulong video_bytes;  // video datagram bytes received from the host (before the drops)
static double next_offered_s;     // the receive thread's next "# offered" trace line
static FILE *trace;
static double mono_s(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return ts.tv_sec + ts.tv_nsec / 1e9;
}

// PVCLIENT_BOTTLENECK_STEPS: the drain rate over time. Parsed in main (or --selftest); applied by
// the video receive thread, which alone touches step_index. The time origin is set once by the
// connectionStarted callback (CLOCK_MONOTONIC ns, atomic: another thread); until then, step 0.
#define MAX_STEPS 32
typedef struct {
  double mbps;
  double at_s;
} step_t;
static step_t steps[MAX_STEPS];
static int step_count, step_index;
static atomic_llong steps_origin_ns;

// A plain decimal number that starts at text and ends at one of the characters in ends (or the end
// of the string): a digit first (no sign, space, inf, nan or hex), finite, and nothing else between.
// Returns the character after it, or NULL.
static const char *parse_number(const char *text, const char *ends, double *out) {
  if (!text || *text < '0' || *text > '9') {
    return NULL;
  }
  for (const char *c = text; *c && !strchr(ends, *c); c++) {
    if (!((*c >= '0' && *c <= '9') || *c == '.')) {
      return NULL;
    }
  }
  char *end = NULL;
  double v = strtod(text, &end);
  if (end == text || !isfinite(v) || (*end && !strchr(ends, *end))) {
    return NULL;
  }
  *out = v;
  return end;
}

// "<mbps>@<s>[,<mbps>@<s>...]": the step count, or -1 with a reason in err
static int parse_steps(const char *text, step_t *out, int max, const char **err) {
  int n = 0;
  const char *c = text;
  *err = "empty";
  if (!c || !*c) {
    return -1;
  }
  for (;;) {
    double mbps, at;
    const char *next = parse_number(c, "@", &mbps);
    if (!next || *next != '@') {
      *err = "each step is <mbps>@<seconds> with plain decimal numbers";
      return -1;
    }
    next = parse_number(next + 1, ",", &at);
    if (!next) {
      *err = "each step is <mbps>@<seconds> with plain decimal numbers";
      return -1;
    }
    if (!(mbps > 0) || mbps > 100000) {
      *err = "a step's rate is above 0 and at most 100000 Mbps";
      return -1;
    }
    if (at > 86400) {
      *err = "a step's time is at most 86400 s";
      return -1;
    }
    if (n == 0 && at != 0) {
      *err = "the first step is at 0 s";
      return -1;
    }
    if (n > 0 && !(at > out[n - 1].at_s)) {
      *err = "the steps' times rise strictly";
      return -1;
    }
    if (n == max) {
      *err = "too many steps (at most 32)";
      return -1;
    }
    out[n].mbps = mbps;
    out[n].at_s = at;
    n++;
    if (!*next) {
      return n;
    }
    c = next + 1;  // past the comma; an empty step after it fails above
  }
}

// The step in force at t seconds after the origin, from the one in force before (times rise)
static int step_at(const step_t *s, int n, int from, double t) {
  while (from + 1 < n && t >= s[from + 1].at_s) {
    from++;
  }
  return from;
}

// PVCLIENT_DECODE_QUEUE: "<n>[:<every s>]"; 0, or -1 with a reason in err
static int parse_decode_queue(const char *text, int *n, double *every, const char **err) {
  double frames, e = 10;
  const char *next = parse_number(text, ":", &frames);
  *err = "PVCLIENT_DECODE_QUEUE=<n frames>[:<every s>], n a whole number from 1 to 1000, every above 0 and at most 3600";
  if (!next || frames != floor(frames) || frames < 1 || frames > 1000) {
    return -1;
  }
  if (*next == ':') {
    next = parse_number(next + 1, "", &e);
    if (!next || !(e > 0) || e > 3600) {
      return -1;
    }
  }
  *n = (int) frames;
  *every = e;
  return 0;
}

static int selftest(void) {
  int failed = 0, passed = 0;
  step_t s[MAX_STEPS];
  const char *err;
  struct {
    const char *text;
    int count;  // -1: refused
  } step_cases[] = {
    {"100@0,20@20,100@40", 3}, {"50@0", 1}, {"0.5@0,1.25@0.5", 2}, {"100@0,20@20,", -1}, {"", -1},
    {"100", -1}, {"100@", -1}, {"@0", -1}, {"100@5", -1}, {"0@0", -1}, {"-1@0", -1}, {"100@0,20@20,30@20", -1},
    {"100@0,20@10,30@5", -1}, {"inf@0", -1}, {"nan@0", -1}, {"0x10@0", -1}, {" 100@0", -1}, {"100 @0", -1},
    {"100@0;20@20", -1}, {"1e2@0", -1}, {"100@0,,20@20", -1}, {"100001@0", -1}, {"100@0,20@86401", -1},
    {"1@0,1@1,1@2,1@3,1@4,1@5,1@6,1@7,1@8,1@9,1@10,1@11,1@12,1@13,1@14,1@15,1@16,1@17,1@18,1@19,1@20,1@21,1@22,1@23,1@24,1@25,1@26,1@27,1@28,1@29,1@30,1@31", 32},
    {"1@0,1@1,1@2,1@3,1@4,1@5,1@6,1@7,1@8,1@9,1@10,1@11,1@12,1@13,1@14,1@15,1@16,1@17,1@18,1@19,1@20,1@21,1@22,1@23,1@24,1@25,1@26,1@27,1@28,1@29,1@30,1@31,1@32", -1},
  };
  for (size_t i = 0; i < sizeof step_cases / sizeof step_cases[0]; i++) {
    int got = parse_steps(step_cases[i].text, s, MAX_STEPS, &err);
    if (got == step_cases[i].count) {
      passed++;
    } else {
      failed++;
      printf("FAIL steps \"%s\": %d, expected %d\n", step_cases[i].text, got, step_cases[i].count);
    }
  }
  // the values and the step in force
  if (parse_steps("100@0,20@20,100@40", s, MAX_STEPS, &err) == 3 && s[1].mbps == 20 && s[1].at_s == 20 && s[2].mbps == 100 &&
      step_at(s, 3, 0, 0) == 0 && step_at(s, 3, 0, 19.999) == 0 && step_at(s, 3, 0, 20) == 1 && step_at(s, 3, 0, 39.9) == 1 &&
      step_at(s, 3, 1, 40) == 2 && step_at(s, 3, 0, 1e6) == 2 && step_at(s, 3, 2, 0) == 2) {
    passed++;
  } else {
    failed++;
    printf("FAIL step_at\n");
  }
  struct {
    const char *text;
    int ok, n;
    double every;
  } dq_cases[] = {
    {"15", 1, 15, 10}, {"15:5", 1, 15, 5}, {"15:0.5", 1, 15, 0.5}, {"1:3600", 1, 1, 3600}, {"1000", 1, 1000, 10},
    {"0", 0, 0, 0}, {"1001", 0, 0, 0}, {"15.5", 0, 0, 0}, {"15:", 0, 0, 0}, {"15:0", 0, 0, 0}, {"15:3601", 0, 0, 0},
    {"-15", 0, 0, 0}, {"15:abc", 0, 0, 0}, {"", 0, 0, 0}, {"15x", 0, 0, 0}, {"15:5:5", 0, 0, 0}, {"15:inf", 0, 0, 0},
  };
  for (size_t i = 0; i < sizeof dq_cases / sizeof dq_cases[0]; i++) {
    int n = 0;
    double every = 0;
    int ok = parse_decode_queue(dq_cases[i].text, &n, &every, &err) == 0;
    if (ok == dq_cases[i].ok && (!ok || (n == dq_cases[i].n && every == dq_cases[i].every))) {
      passed++;
    } else {
      failed++;
      printf("FAIL decode queue \"%s\": ok=%d n=%d every=%g\n", dq_cases[i].text, ok, n, every);
    }
  }
  printf("pvclient selftest: %d passed, %d failed\n", passed, failed);
  if (failed) {
    return 1;
  }
  printf("pvclient selftest: OK\n");
  return 0;
}

ssize_t __real_recvfrom(int fd, void *buf, size_t len, int flags, struct sockaddr *addr, socklen_t *addr_len);
ssize_t __wrap_recvfrom(int fd, void *buf, size_t len, int flags, struct sockaddr *addr, socklen_t *addr_len) {
  ssize_t n = __real_recvfrom(fd, buf, len, flags, addr, addr_len);
  if (n >= 1000 && ((const unsigned char *) buf)[0] == 0x90) {
    // the video the host offered, before any loss or queue below (video_bytes=, "# offered")
    unsigned long offered = atomic_fetch_add(&video_bytes, (unsigned long) n) + (unsigned long) n;
    if (trace) {
      double t = mono_s();
      if (t >= next_offered_s) {
        next_offered_s = t + 1;
        fprintf(trace, "# offered mono_ms=%.3f bytes=%lu\n", t * 1e3, offered);
      }
    }
  }
  if ((drop_every || bottleneck_bps > 0) && n >= 1000 && ((const unsigned char *) buf)[0] == 0x90) {
    unsigned long index = atomic_fetch_add(&video_datagrams, 1);
    if (bottleneck_bps > 0) {
      double now = mono_s();
      if (queue_at > 0) {
        queue_bytes -= (now - queue_at) * bottleneck_bps / 8;
        if (queue_bytes < 0) {
          queue_bytes = 0;
        }
      }
      queue_at = now;
      // The queue drained at the old rate until now; the new one applies from here
      long long origin = atomic_load(&steps_origin_ns);
      if (step_count > 1 && origin) {
        int i = step_at(steps, step_count, step_index, now - origin / 1e9);
        if (i != step_index) {
          step_index = i;
          bottleneck_bps = steps[i].mbps * 1e6;
          fprintf(stderr, "pvclient: bottleneck step %d: %g Mbps from %g s (mono_ms=%.3f)\n", i, steps[i].mbps, steps[i].at_s, now * 1e3);
          if (trace) {
            fprintf(trace, "# step mono_ms=%.3f mbps=%g at_s=%g\n", now * 1e3, steps[i].mbps, steps[i].at_s);
          }
        }
      }
      if (queue_bytes + n > bottleneck_bytes) {
        atomic_fetch_add(&queue_dropped, 1);
        atomic_fetch_add(&dropped, 1);
        return 1;
      }
      queue_bytes += n;
    }
    if (drop_every && index % drop_every < drop_burst) {
      atomic_fetch_add(&dropped, 1);
      return 1;
    }
  }
  return n;
}
// PVCLIENT_DECODE_QUEUE (only the decode callback's thread touches these but the counters, which
// main reads at the end): 0 idle, 1 asked (waiting for the keyframe), 2 counting frames after it,
// 3 re-asked (waiting for the keyframe that answers the re-ask)
static int dq_frames, dq_phase, dq_since;
static double dq_every_ms, dq_next_ms, dq_ask_ms;
static atomic_ulong dq_asks, dq_reasks, dq_late;

// Keyframe requests and loss reports the library makes (see the header). An undercount: --wrap
// only reaches calls from other objects, so the library's own LiRequestIdrFrame calls inside
// ControlStream.c (the RFI queue overflow, LTR acknowledgement, the invalidation fallback) aren't
// counted in idr_requests; linkrate.py's loop rule counts requests and loss reports together
static atomic_ulong idr_requests, loss_reports;
static double now_ms(void);
void __real_LiRequestIdrFrame(void);
void __wrap_LiRequestIdrFrame(void) {
  atomic_fetch_add(&idr_requests, 1);
  if (trace) {
    fprintf(trace, "# idr_request mono_ms=%.3f\n", now_ms());
  }
  __real_LiRequestIdrFrame();
}
void __real_connectionDetectedFrameLoss(uint32_t startFrame, uint32_t endFrame);
void __wrap_connectionDetectedFrameLoss(uint32_t startFrame, uint32_t endFrame) {
  atomic_fetch_add(&loss_reports, 1);
  if (trace) {
    fprintf(trace, "# loss_report mono_ms=%.3f frames=%u-%u\n", now_ms(), startFrame, endFrame);
  }
  __real_connectionDetectedFrameLoss(startFrame, endFrame);
}
static time_t last_report;
static FILE *dump, *frames_out;
static int frames_written;

// The counts both summary lines end with
static void print_counts(void) {
  fprintf(stderr, " idr_requests=%lu loss_reports=%lu video_bytes=%lu", atomic_load(&idr_requests), atomic_load(&loss_reports),
          atomic_load(&video_bytes));
  if (dq_frames > 0) {
    fprintf(stderr, " asks=%lu reasks=%lu reasks_late=%lu", atomic_load(&dq_asks), atomic_load(&dq_reasks), atomic_load(&dq_late));
  }
}

static void put_u32(FILE *f, uint32_t v) {
  uint8_t b[4] = {(uint8_t) v, (uint8_t) (v >> 8), (uint8_t) (v >> 16), (uint8_t) (v >> 24)};
  fwrite(b, 1, 4, f);
}
static double loss_every_ms, next_loss_ms;

static double next_clock_ms;

// One CLOCK_MONOTONIC <-> LiGetMicroseconds() pair (the library clock is CLOCK_MONOTONIC_RAW
// with its own epoch): CLOCK_MONOTONIC is read on both sides of the library read and the
// midpoint is kept.
static void trace_clock_pair(void) {
  struct timespec a, b;
  clock_gettime(CLOCK_MONOTONIC, &a);
  uint64_t li = LiGetMicroseconds();
  clock_gettime(CLOCK_MONOTONIC, &b);
  long long ns_a = (long long) a.tv_sec * 1000000000LL + a.tv_nsec;
  long long ns_b = (long long) b.tv_sec * 1000000000LL + b.tv_nsec;
  fprintf(trace, "# clock mono_ns=%lld li_us=%llu\n", ns_a + (ns_b - ns_a) / 2, (unsigned long long) li);
}

static double now_ms(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return ts.tv_sec * 1e3 + ts.tv_nsec / 1e6;
}

static int dr_setup(int format, int width, int height, int fps, void *context, int flags) {
  fprintf(stderr, "pvclient: video setup format=0x%x %dx%d@%d\n", format, width, height, fps);
  return 0;
}

static int dr_submit(PDECODE_UNIT unit) {
  int type = unit->frameType;
#ifdef PYROVISION_FRAME_TYPE_NUDGE
  if (unit->pyrovisionNudge) {
    type = 2;
    nudges++;
    nudge_bytes += unit->fullLength;
  }
#endif
  frames++;
  bytes += unit->fullLength;
  double t = now_ms();
  bool loss = false;
  const char *ask = "";
  int status = DR_OK;
  if (dq_frames > 0) {
    if (dq_phase == 0) {
      if (dq_next_ms == 0) {
        dq_next_ms = t + dq_every_ms;
      } else if (t >= dq_next_ms) {
        dq_phase = 1;
        dq_ask_ms = t;
        status = DR_NEED_IDR;
        ask = " ASK";
        atomic_fetch_add(&dq_asks, 1);
      }
    } else if (dq_phase == 1 && unit->frameType == FRAME_TYPE_IDR) {
      dq_phase = 2;
      dq_since = 0;
    } else if (dq_phase == 2 && ++dq_since >= dq_frames) {
      // the queue reached dq_frames after the answer: ask again
      dq_phase = 3;
      status = DR_NEED_IDR;
      ask = " REASK";
      unsigned long r = atomic_fetch_add(&dq_reasks, 1) + 1;
      double after = t - dq_ask_ms;
      if (after >= 500) {
        atomic_fetch_add(&dq_late, 1);
      }
      fprintf(stderr, "pvclient: decoder queue re-ask %lu: %d frames after the keyframe, %.1f ms after the ask%s\n", r, dq_frames,
              after, after >= 500 ? " (500 ms or more: the host sees no decoder queue in it)" : "");
      dq_next_ms = t + dq_every_ms;
    } else if (dq_phase == 3 && unit->frameType == FRAME_TYPE_IDR) {
      dq_phase = 0;
    }
  }
  if (loss_every_ms > 0) {
    if (next_loss_ms == 0) {
      next_loss_ms = t + loss_every_ms;
    } else if (t >= next_loss_ms) {
      next_loss_ms = t + loss_every_ms;
      __real_connectionDetectedFrameLoss((uint32_t) unit->frameNumber, (uint32_t) unit->frameNumber);
      loss = true;
    }
  }
  if (dump) {
    for (PLENTRY e = unit->bufferList; e; e = e->next) {
      fwrite(e->data, 1, (size_t) e->length, dump);
    }
  }
  if (frames_out && frames_written < 300) {
    uint32_t count = 0;
    for (PLENTRY e = unit->bufferList; e; e = e->next) count++;
    fwrite("PVFR", 1, 4, frames_out);
    put_u32(frames_out, (uint32_t) unit->fullLength);
#ifdef VIDEO_FORMAT_MASK_PYROWAVE
    put_u32(frames_out, unit->pyrowaveCriticalPackets);
#else
    put_u32(frames_out, 0);
#endif
    put_u32(frames_out, count);
    for (PLENTRY e = unit->bufferList; e; e = e->next) {
      put_u32(frames_out, (uint32_t) e->length);
      put_u32(frames_out, (uint32_t) e->bufferType);
    }
    for (PLENTRY e = unit->bufferList; e; e = e->next) {
      fwrite(e->data, 1, (size_t) e->length, frames_out);
    }
    if (++frames_written == 300) fflush(frames_out);
  }
  if (trace) {
    if (t >= next_clock_ms) {
      next_clock_ms = t + 10000;
      trace_clock_pair();
    }
    fprintf(trace, "%.3f %d %d %d %.1f %llu %llu %u%s%s\n", t, unit->frameNumber, type, unit->fullLength,
            unit->frameHostProcessingLatency / 10.0, (unsigned long long) unit->receiveTimeUs,
            (unsigned long long) unit->enqueueTimeUs, (unsigned) unit->rtpTimestamp, ask, loss ? " LOSS" : "");
  }
  time_t now = time(NULL);
  if (now != last_report) {
    last_report = now;
    fprintf(stderr, "pvclient: frames=%lu bytes=%lu nudges=%lu nudge_bytes=%lu last=%d type=%d", frames, bytes, nudges,
            nudge_bytes, unit->frameNumber, type);
    if (drop_every || bottleneck_bps > 0) {
      fprintf(stderr, " dropped=%lu", atomic_load(&dropped));
    }
    if (bottleneck_bps > 0) {
      fprintf(stderr, " queue_dropped=%lu", atomic_load(&queue_dropped));
    }
    print_counts();
    fprintf(stderr, "\n");
  }
  return status;
}

static int ar_init(int config, const POPUS_MULTISTREAM_CONFIGURATION opus, void *context, int flags) { return 0; }
static void ar_noop(void) {}
static void ar_sample(char *data, int length) {}
static void cl_stage_starting(int stage) { fprintf(stderr, "pvclient: stage %s starting\n", LiGetStageName(stage)); }
static void cl_stage_failed(int stage, int error) { fprintf(stderr, "pvclient: stage %s FAILED %d\n", LiGetStageName(stage), error); }
static void cl_started(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  long long ns = (long long) ts.tv_sec * 1000000000LL + ts.tv_nsec;
  atomic_store(&steps_origin_ns, ns);
  fprintf(stderr, "pvclient: connection started (mono_ms=%.3f)\n", ns / 1e6);
}
static void cl_terminated(int error) { fprintf(stderr, "pvclient: connection terminated %d (mono_ms=%.3f)\n", error, now_ms()); }
static int log_library = 0;  // PVCLIENT_LOG=1: moonlight-common-c's own log lines on stderr
static void cl_log(const char *format, ...) {
  if (!log_library) {
    return;
  }
  va_list args;
  va_start(args, format);
  fputs("mcc: ", stderr);
  vfprintf(stderr, format, args);
  va_end(args);
}

static int hex_digit(char c) { return c >= 'a' ? c - 'a' + 10 : c >= 'A' ? c - 'A' + 10 : c - '0'; }

// SIGTERM/SIGINT end the stream cleanly (LiStopConnection), as Moonlight's Quit stops its stream
// before it sends /cancel; the handler only interrupts the sleep below
static void on_stop_signal(int sig) {
  (void) sig;
}

int main(int argc, char **argv) {
  if (argc == 2 && strcmp(argv[1], "--selftest") == 0) {
    return selftest();
  }
  if (argc < 8) {
    fprintf(stderr, "usage: pvclient <address> <appversion> <rtsp url> <rikey hex> <rikeyid> <video formats> <seconds> [codec modes]\n");
    return 2;
  }

  SERVER_INFORMATION server;
  LiInitializeServerInformation(&server);
  server.address = argv[1];
  server.serverInfoAppVersion = argv[2];
  server.rtspSessionUrl = argv[3];
  server.serverCodecModeSupport = argc > 8 ? (int) strtol(argv[8], NULL, 0) : SCM_H264;

  STREAM_CONFIGURATION config;
  LiInitializeStreamConfiguration(&config);
  config.width = getenv("PVCLIENT_WIDTH") ? atoi(getenv("PVCLIENT_WIDTH")) : 1280;
  config.height = getenv("PVCLIENT_HEIGHT") ? atoi(getenv("PVCLIENT_HEIGHT")) : 720;
  config.fps = getenv("PVCLIENT_FPS") ? atoi(getenv("PVCLIENT_FPS")) : 60;
  config.bitrate = getenv("PVCLIENT_BITRATE") ? atoi(getenv("PVCLIENT_BITRATE")) : 10000;
#ifdef VIDEO_FORMAT_MASK_PYROWAVE
  if (getenv("PVCLIENT_PYROWAVE_LINK_MBPS")) {
    config.pyrowaveLinkMbps = atoi(getenv("PVCLIENT_PYROWAVE_LINK_MBPS"));
  }
#endif
  if (getenv("PVCLIENT_LINK_MBPS")) {
#ifdef PYROVISION_LINK_ANNOUNCEMENT
    config.pyrovisionLinkMbps = atoi(getenv("PVCLIENT_LINK_MBPS"));
#else
    fprintf(stderr, "pvclient: PVCLIENT_LINK_MBPS needs a moonlight-common-c with the link announcement (PYRO_MCC)\n");
    return 2;
#endif
  }
  if (getenv("PVCLIENT_ROUTE")) {
#ifdef PYROVISION_ROUTE_ANNOUNCEMENT
    static const char *const media[] = {"wired", "wifi", "mobile", "other"};
    char medium[16] = "";
    int estimate = 0, radio = 0, lost_at = 0;
    if (sscanf(getenv("PVCLIENT_ROUTE"), "%15[a-z],%d,%d,%d", medium, &estimate, &radio, &lost_at) < 3) {
      fprintf(stderr, "pvclient: PVCLIENT_ROUTE=<medium>,<estimate Mbps>,<radio Mbps>[,<lost at Mbps>], e.g. wifi,101,866,200\n");
      return 2;
    }
    for (int i = 0; i < 4; i++) {
      if (strcmp(medium, media[i]) == 0) {
        config.pyrovisionRouteMedium = i + 1;  // PYROVISION_ROUTE_WIRED ...
      }
    }
    if (!config.pyrovisionRouteMedium) {
      fprintf(stderr, "pvclient: PVCLIENT_ROUTE's medium is wired, wifi, mobile or other\n");
      return 2;
    }
    config.pyrovisionRouteEstimateMbps = estimate;
    config.pyrovisionRouteRadioMbps = radio;
    config.pyrovisionRouteLostAtMbps = lost_at;
    fprintf(stderr, "pvclient: announcing the route %s,%d,%d,%d\n", medium, estimate, radio, lost_at);
#else
    fprintf(stderr, "pvclient: PVCLIENT_ROUTE needs a moonlight-common-c with the route announcement (PYRO_MCC)\n");
    return 2;
#endif
  }
  if (getenv("PVCLIENT_NUDGE") && atoi(getenv("PVCLIENT_NUDGE"))) {
#ifdef PYROVISION_FRAME_TYPE_NUDGE
    config.pyrovisionNudge = 1;
#else
    fprintf(stderr, "pvclient: PVCLIENT_NUDGE needs a moonlight-common-c with decoder nudges (PYRO_MCC)\n");
    return 2;
#endif
  }
  config.packetSize = 1392;
  config.streamingRemotely = STREAM_CFG_LOCAL;
  config.audioConfiguration = AUDIO_CONFIGURATION_STEREO;
  config.supportedVideoFormats = (int) strtol(argv[6], NULL, 0);
  config.clientRefreshRateX100 = config.fps * 100;
  config.encryptionFlags = ENCFLG_NONE;
  for (int i = 0; i < 16; i++) {
    config.remoteInputAesKey[i] = (char) (hex_digit(argv[4][2 * i]) << 4 | hex_digit(argv[4][2 * i + 1]));
  }
  int key_id = atoi(argv[5]);
  memset(config.remoteInputAesIv, 0, sizeof config.remoteInputAesIv);
  config.remoteInputAesIv[0] = (char) (key_id >> 24);
  config.remoteInputAesIv[1] = (char) (key_id >> 16);
  config.remoteInputAesIv[2] = (char) (key_id >> 8);
  config.remoteInputAesIv[3] = (char) key_id;

  CONNECTION_LISTENER_CALLBACKS listener;
  LiInitializeConnectionCallbacks(&listener);
  listener.stageStarting = cl_stage_starting;
  listener.stageFailed = cl_stage_failed;
  listener.connectionStarted = cl_started;
  listener.connectionTerminated = cl_terminated;
  listener.logMessage = cl_log;
  log_library = getenv("PVCLIENT_LOG") && atoi(getenv("PVCLIENT_LOG"));

  DECODER_RENDERER_CALLBACKS video;
  LiInitializeVideoCallbacks(&video);
  video.setup = dr_setup;
  video.submitDecodeUnit = dr_submit;
  video.capabilities = 0;
  if (getenv("PVCLIENT_RFI") && atoi(getenv("PVCLIENT_RFI"))) {
    video.capabilities |= CAPABILITY_REFERENCE_FRAME_INVALIDATION_AVC | CAPABILITY_REFERENCE_FRAME_INVALIDATION_HEVC |
                          CAPABILITY_REFERENCE_FRAME_INVALIDATION_AV1;
  }
  if (getenv("PVCLIENT_LOSS_EVERY")) {
    loss_every_ms = atof(getenv("PVCLIENT_LOSS_EVERY")) * 1e3;
  }
  if (getenv("PVCLIENT_DROP")) {
    char *end = NULL;
    drop_every = strtoul(getenv("PVCLIENT_DROP"), &end, 10);
    if (end && *end == ':') {
      drop_burst = strtoul(end + 1, NULL, 10);
    }
    if (drop_every < 2 || drop_burst < 1 || drop_burst >= drop_every) {
      fprintf(stderr, "pvclient: PVCLIENT_DROP=<n>[:<k>] needs 1 <= k < n\n");
      return 2;
    }
    fprintf(stderr, "pvclient: losing %lu of every %lu video datagrams\n", drop_burst, drop_every);
  }
  if (getenv("PVCLIENT_BOTTLENECK")) {
    char *end = NULL;
    double mbps = strtod(getenv("PVCLIENT_BOTTLENECK"), &end);
    if (end && *end == ':') {
      bottleneck_bytes = strtod(end + 1, NULL) * 1024;
    }
    if (!(mbps > 0) || !(bottleneck_bytes >= 2048)) {
      fprintf(stderr, "pvclient: PVCLIENT_BOTTLENECK=<mbps>[:<kbytes>] needs mbps > 0 and at least 2 KiB\n");
      return 2;
    }
    bottleneck_bps = mbps * 1e6;
    fprintf(stderr, "pvclient: a %.0f KiB queue drained at %.0f Mbps in front of the video\n", bottleneck_bytes / 1024, mbps);
  }
  if (getenv("PVCLIENT_BOTTLENECK_STEPS")) {
    const char *err;
    step_count = parse_steps(getenv("PVCLIENT_BOTTLENECK_STEPS"), steps, MAX_STEPS, &err);
    if (step_count < 0) {
      fprintf(stderr, "pvclient: PVCLIENT_BOTTLENECK_STEPS=<mbps>@<s>[,<mbps>@<s>...], e.g. 100@0,20@20,100@40: %s\n", err);
      return 2;
    }
    if (bottleneck_bps > 0) {
      fprintf(stderr, "pvclient: PVCLIENT_BOTTLENECK_STEPS replaces PVCLIENT_BOTTLENECK's rate (its queue size stays)\n");
    }
    step_index = 0;
    bottleneck_bps = steps[0].mbps * 1e6;
    fprintf(stderr, "pvclient: a %.0f KiB queue in front of the video, drained at", bottleneck_bytes / 1024);
    for (int i = 0; i < step_count; i++) {
      fprintf(stderr, "%s %g Mbps from %g s", i ? "," : "", steps[i].mbps, steps[i].at_s);
    }
    fprintf(stderr, " after the connection started\n");
  }
  if (getenv("PVCLIENT_DECODE_QUEUE")) {
    const char *err;
    double every;
    if (parse_decode_queue(getenv("PVCLIENT_DECODE_QUEUE"), &dq_frames, &every, &err) != 0) {
      fprintf(stderr, "pvclient: %s\n", err);
      return 2;
    }
    dq_every_ms = every * 1e3;
    fprintf(stderr, "pvclient: a decoder that falls behind: every %g s it asks for a keyframe, then again %d frames after the answer\n",
            every, dq_frames);
  }
#ifdef PVCLIENT_NO_FEC_STATUS
  fprintf(stderr, "pvclient: this build sends no FEC reports and doesn't announce them\n");
#endif
  if (getenv("PVCLIENT_FRAMES")) {
    frames_out = fopen(getenv("PVCLIENT_FRAMES"), "wb");
    if (!frames_out) {
      perror("pvclient: PVCLIENT_FRAMES");
      return 1;
    }
  }
  if (getenv("PVCLIENT_TRACE")) {
    trace = fopen(getenv("PVCLIENT_TRACE"), "w");
    if (!trace) {
      perror("pvclient: PVCLIENT_TRACE");
      return 2;
    }
    setvbuf(trace, NULL, _IOLBF, 0);
    fprintf(trace, "# pvclient trace: mono_ms frame type bytes host_ms receive_us enqueue_us rtp [ASK|REASK] [LOSS]\n");
    trace_clock_pair();
  }
  if (getenv("PVCLIENT_DUMP")) {
    dump = fopen(getenv("PVCLIENT_DUMP"), "wb");
    if (!dump) {
      perror("pvclient: PVCLIENT_DUMP");
      return 2;
    }
  }

  AUDIO_RENDERER_CALLBACKS audio;
  LiInitializeAudioCallbacks(&audio);
  audio.init = ar_init;
  audio.start = ar_noop;
  audio.stop = ar_noop;
  audio.cleanup = ar_noop;
  audio.decodeAndPlaySample = ar_sample;

  int result = LiStartConnection(&server, &config, &listener, &video, &audio, NULL, 0, NULL, 0);
  fprintf(stderr, "pvclient: LiStartConnection=%d\n", result);
  if (result != 0) {
    return 1;
  }
  if (getenv("PVCLIENT_GAMEPAD") && atoi(getenv("PVCLIENT_GAMEPAD"))) {
    // one Xbox controller (engine patch 0044's reconnect grace keeps its virtual device)
    sleep(1);
    int r = LiSendControllerArrivalEvent(0, 0x1, LI_CTYPE_XBOX, 0xFFFF, LI_CCAP_RUMBLE);
    LiSendMultiControllerEvent(0, 0x1, A_FLAG, 0, 0, 0, 0, 0, 0);
    LiSendMultiControllerEvent(0, 0x1, 0, 0, 0, 0, 0, 0, 0);
    fprintf(stderr, "pvclient: gamepad arrival sent (%d)\n", r);
  }
  struct sigaction stop = {0};
  stop.sa_handler = on_stop_signal;
  sigemptyset(&stop.sa_mask);
  sigaction(SIGTERM, &stop, NULL);
  sigaction(SIGINT, &stop, NULL);
  sleep((unsigned) atoi(argv[7]));
  LiStopConnection();
  fprintf(stderr, "pvclient: stopped, frames=%lu nudges=%lu", frames, nudges);
  if (drop_every || bottleneck_bps > 0) {
    fprintf(stderr, " video_datagrams=%lu dropped=%lu", atomic_load(&video_datagrams), atomic_load(&dropped));
  }
  if (bottleneck_bps > 0) {
    fprintf(stderr, " queue_dropped=%lu", atomic_load(&queue_dropped));
  }
  print_counts();
  fprintf(stderr, "\n");
  if (trace) {
    trace_clock_pair();
    fclose(trace);
  }
  if (dump) {
    fclose(dump);
  }
  return 0;
}

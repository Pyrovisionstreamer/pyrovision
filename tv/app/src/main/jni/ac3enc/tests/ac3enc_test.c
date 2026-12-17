/*
 * Host test of ac3enc_core.c (tv/tools/test-ac3enc-native.sh): every frame starts with the AC-3
 * sync word and has the fixed size; writes a channel-check stream (a tone in one channel at a
 * time, SEGMENT frames each, in the order FL FR C LFE BL BR) for the script to decode; and times
 * the encode of one frame (this PC; the TV's ARM cores are slower).
 *   ac3enc_test OUT.ac3
 */
#include "../ac3enc_core.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

#define RATE 48000
#define BITRATE 640000
#define SEGMENT 20
#define TIMED 3000

static double now_us(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1e6 + t.tv_nsec / 1e3;
}

static int cmp_double(const void *a, const void *b)
{
    double x = *(const double *)a, y = *(const double *)b;
    return x < y ? -1 : x > y;
}

int main(int argc, char **argv)
{
    if (argc != 2) {
        fprintf(stderr, "usage: ac3enc_test OUT.ac3\n");
        return 2;
    }
    int err = 0;
    if (pv_ac3enc_open(RATE, 1234, &err) != NULL) {
        fprintf(stderr, "FAIL: a bit rate outside the AC-3 table opened\n");
        return 1;
    }
    pv_ac3enc *e = pv_ac3enc_open(RATE, BITRATE, &err);
    if (!e) {
        fprintf(stderr, "FAIL: open: %d\n", err);
        return 1;
    }
    const int expect = BITRATE * PV_AC3_FRAME_SAMPLES / RATE / 8;
    if (pv_ac3enc_frame_bytes(e) != expect) {
        fprintf(stderr, "FAIL: frame_bytes %d, expected %d\n", pv_ac3enc_frame_bytes(e), expect);
        return 1;
    }
    static int16_t pcm[PV_AC3_FRAME_SAMPLES * PV_AC3_CHANNELS];
    static uint8_t out[4096];
    if (pv_ac3enc_encode(e, pcm, out, 100) >= 0) {
        fprintf(stderr, "FAIL: a too-small output buffer was accepted\n");
        return 1;
    }
    pv_ac3enc_close(e);
    e = pv_ac3enc_open(RATE, BITRATE, &err);

    FILE *f = fopen(argv[1], "wb");
    if (!f)
        return 1;
    long sample = 0;
    int frames = 0, empty = 0;
    /* one extra segment of silence flushes the encoder's 256-sample delay */
    for (int seg = 0; seg <= PV_AC3_CHANNELS; seg++) {
        for (int k = 0; k < SEGMENT; k++, frames++) {
            for (int i = 0; i < PV_AC3_FRAME_SAMPLES; i++, sample++) {
                for (int c = 0; c < PV_AC3_CHANNELS; c++) {
                    /* LFE gets 60 Hz (AC-3 low-passes it at 120 Hz), the others 1 kHz */
                    double hz = c == 3 ? 60.0 : 1000.0;
                    pcm[i * PV_AC3_CHANNELS + c] = c == seg ? (int16_t)(12000 * sin(2 * M_PI * hz * sample / RATE)) : 0;
                }
            }
            int n = pv_ac3enc_encode(e, pcm, out, sizeof(out));
            if (n == 0) {
                empty++;
                continue;
            }
            if (n != expect || out[0] != 0x0B || out[1] != 0x77) {
                fprintf(stderr, "FAIL: frame %d: %d bytes, starts %02x%02x\n", frames, n, out[0], out[1]);
                return 1;
            }
            fwrite(out, 1, (size_t)n, f);
        }
    }
    fclose(f);
    if (empty > 0) {
        fprintf(stderr, "FAIL: %d frames gave no packet (the encoder holds frames back)\n", empty);
        return 1;
    }

    static double t[TIMED];
    for (int i = 0; i < TIMED; i++) {
        for (int j = 0; j < PV_AC3_FRAME_SAMPLES * PV_AC3_CHANNELS; j++)
            pcm[j] = (int16_t)(rand() % 20000 - 10000);
        double t0 = now_us();
        int n = pv_ac3enc_encode(e, pcm, out, sizeof(out));
        t[i] = now_us() - t0;
        if (n != expect) {
            fprintf(stderr, "FAIL: timed frame %d: %d bytes\n", i, n);
            return 1;
        }
    }
    qsort(t, TIMED, sizeof(t[0]), cmp_double);
    double sum = 0;
    for (int i = 0; i < TIMED; i++)
        sum += t[i];
    printf("encode per 1536-sample frame (32 ms of audio), %d frames, this PC: mean %.0f us, median %.0f us, p99 %.0f us\n",
           TIMED, sum / TIMED, t[TIMED / 2], t[TIMED * 99 / 100]);
    pv_ac3enc_close(e);
    printf("PASS: %d frames, each %d bytes starting 0B77\n", frames, expect);
    return 0;
}

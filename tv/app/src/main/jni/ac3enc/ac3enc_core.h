/*
 * 5.1 PCM to AC-3 with FFmpeg's ac3_fixed encoder (docs/design/tv-ac3-output.md). Plain C over
 * libavcodec so tv/tools/test-ac3enc-native.sh can test it on the PC; ac3enc_jni.c is the JNI.
 */
#ifndef PYRO_AC3ENC_CORE_H
#define PYRO_AC3ENC_CORE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* AC-3 frames hold 1536 samples per channel; the encoder takes 5.1 only. */
#define PV_AC3_FRAME_SAMPLES 1536
#define PV_AC3_CHANNELS 6

typedef struct pv_ac3enc pv_ac3enc;

/*
 * Opens an encoder for 6 channels at sample_rate (48000, 44100 or 32000) and bit_rate
 * (bits per second, exactly one of the AC-3 table's, e.g. 640000; any other is refused).
 * Returns NULL on failure; *err (if not NULL) gets the libavcodec error or -1.
 */
pv_ac3enc *pv_ac3enc_open(int sample_rate, int bit_rate, int *err);

/*
 * Encodes one frame: pcm holds PV_AC3_FRAME_SAMPLES interleaved S16 samples per channel in the
 * stream's order FL FR C LFE BL BR. Writes the AC-3 frame to out. Returns its size in bytes,
 * 0 when the encoder gave no packet for this frame, or a negative error (also when out_cap is too
 * small for the packet).
 */
int pv_ac3enc_encode(pv_ac3enc *e, const int16_t *pcm, uint8_t *out, int out_cap);

/* The encoder's fixed frame size in bytes (bit_rate * 1536 / sample_rate / 8), 0 if unknown. */
int pv_ac3enc_frame_bytes(const pv_ac3enc *e);

void pv_ac3enc_close(pv_ac3enc *e);

#ifdef __cplusplus
}
#endif

#endif

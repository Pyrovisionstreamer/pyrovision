#include "ac3enc_core.h"

#include <stdlib.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavutil/channel_layout.h>
#include <libavutil/frame.h>

struct pv_ac3enc {
    AVCodecContext *ctx;
    AVFrame *frame;
    AVPacket *pkt;
    int frame_bytes;
};

void pv_ac3enc_close(pv_ac3enc *e)
{
    if (!e)
        return;
    av_packet_free(&e->pkt);
    av_frame_free(&e->frame);
    avcodec_free_context(&e->ctx);
    free(e);
}

pv_ac3enc *pv_ac3enc_open(int sample_rate, int bit_rate, int *err)
{
    int ret = -1;
    const AVCodec *codec = avcodec_find_encoder_by_name("ac3_fixed");
    pv_ac3enc *e = calloc(1, sizeof(*e));
    if (!codec || !e)
        goto fail;
    e->ctx = avcodec_alloc_context3(codec);
    e->frame = av_frame_alloc();
    e->pkt = av_packet_alloc();
    if (!e->ctx || !e->frame || !e->pkt)
        goto fail;

    /* The stream's 5.1 order FL FR C LFE BL BR is FFmpeg's 5.1(back); the encoder maps it to
     * AC-3's own channel order itself. */
    AVChannelLayout layout = AV_CHANNEL_LAYOUT_5POINT1_BACK;
    e->ctx->sample_rate = sample_rate;
    e->ctx->bit_rate = bit_rate;
    e->ctx->sample_fmt = AV_SAMPLE_FMT_S32P; /* the only format ac3_fixed takes */
    if ((ret = av_channel_layout_copy(&e->ctx->ch_layout, &layout)) < 0)
        goto fail;
    if ((ret = avcodec_open2(e->ctx, codec, NULL)) < 0)
        goto fail;
    /* The encoder snaps a bit rate outside the AC-3 table to the nearest one; refuse that, so
     * the frame size the caller sized its buffers for is the real one. */
    if (e->ctx->frame_size != PV_AC3_FRAME_SAMPLES || e->ctx->bit_rate != bit_rate) {
        ret = -1;
        goto fail;
    }

    e->frame->nb_samples = PV_AC3_FRAME_SAMPLES;
    e->frame->format = AV_SAMPLE_FMT_S32P;
    e->frame->sample_rate = sample_rate;
    if ((ret = av_channel_layout_copy(&e->frame->ch_layout, &layout)) < 0)
        goto fail;
    if ((ret = av_frame_get_buffer(e->frame, 0)) < 0)
        goto fail;
    e->frame_bytes = (int)((int64_t)bit_rate * PV_AC3_FRAME_SAMPLES / sample_rate / 8);
    return e;

fail:
    if (err)
        *err = ret;
    pv_ac3enc_close(e);
    return NULL;
}

int pv_ac3enc_frame_bytes(const pv_ac3enc *e)
{
    return e ? e->frame_bytes : 0;
}

int pv_ac3enc_encode(pv_ac3enc *e, const int16_t *pcm, uint8_t *out, int out_cap)
{
    int ret;
    if (!e || !pcm || !out)
        return -1;
    if ((ret = av_frame_make_writable(e->frame)) < 0)
        return ret;
    /* De-interleave; S16 to S32 by a 16-bit shift (full scale stays full scale). */
    for (int c = 0; c < PV_AC3_CHANNELS; c++) {
        int32_t *dst = (int32_t *)e->frame->extended_data[c];
        for (int i = 0; i < PV_AC3_FRAME_SAMPLES; i++)
            dst[i] = (int32_t)((uint32_t)(int32_t)pcm[i * PV_AC3_CHANNELS + c] << 16);
    }
    if ((ret = avcodec_send_frame(e->ctx, e->frame)) < 0)
        return ret;
    ret = avcodec_receive_packet(e->ctx, e->pkt);
    if (ret == AVERROR(EAGAIN))
        return 0;
    if (ret < 0)
        return ret;
    int size = e->pkt->size;
    if (size > out_cap) {
        av_packet_unref(e->pkt);
        return -1;
    }
    memcpy(out, e->pkt->data, (size_t)size);
    av_packet_unref(e->pkt);
    return size;
}

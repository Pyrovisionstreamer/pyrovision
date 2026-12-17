/* JNI for ca.pyrovision.tv.stream.Ac3Encoder (ac3enc_core.c does the work). */
#include <jni.h>
#include <stdint.h>
#include <stdlib.h>

#include "ac3enc_core.h"

JNIEXPORT jlong JNICALL
Java_ca_pyrovision_tv_stream_Ac3Encoder_nativeOpen(JNIEnv *env, jclass clazz, jint sampleRate, jint bitRate)
{
    (void)env; (void)clazz;
    return (jlong)(intptr_t)pv_ac3enc_open(sampleRate, bitRate, NULL);
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_stream_Ac3Encoder_nativeFrameBytes(JNIEnv *env, jclass clazz, jlong handle)
{
    (void)env; (void)clazz;
    return pv_ac3enc_frame_bytes((const pv_ac3enc *)(intptr_t)handle);
}

/* pcm[offset .. offset + 1536 * 6) to out; the frame's size, 0 for none, or a negative error. */
JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_stream_Ac3Encoder_nativeEncode(JNIEnv *env, jclass clazz, jlong handle,
                                                     jshortArray pcm, jint offset, jbyteArray out)
{
    (void)clazz;
    pv_ac3enc *e = (pv_ac3enc *)(intptr_t)handle;
    const jint need = PV_AC3_FRAME_SAMPLES * PV_AC3_CHANNELS;
    if (!e || !pcm || !out || offset < 0 || (*env)->GetArrayLength(env, pcm) - offset < need)
        return -1;
    int16_t in[PV_AC3_FRAME_SAMPLES * PV_AC3_CHANNELS];
    (*env)->GetShortArrayRegion(env, pcm, offset, need, (jshort *)in);
    /* Encoded into a stack buffer and copied with SetByteArrayRegion: no JNI allocation that
     * could fail and leave an OutOfMemoryError pending (it would end the audio thread instead
     * of returning an error that falls back to PCM). 3840 bytes is the largest AC-3 frame. */
    uint8_t frame[3840];
    jint cap = (*env)->GetArrayLength(env, out);
    if (cap > (jint)sizeof(frame))
        cap = (jint)sizeof(frame);
    int n = pv_ac3enc_encode(e, in, frame, cap);
    if (n > 0) {
        (*env)->SetByteArrayRegion(env, out, 0, n, (const jbyte *)frame);
        if ((*env)->ExceptionCheck(env)) {
            (*env)->ExceptionClear(env);
            return -1;
        }
    }
    return n;
}

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_stream_Ac3Encoder_nativeClose(JNIEnv *env, jclass clazz, jlong handle)
{
    (void)env; (void)clazz;
    pv_ac3enc_close((pv_ac3enc *)(intptr_t)handle);
}

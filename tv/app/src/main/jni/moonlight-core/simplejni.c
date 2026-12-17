#include <Limelight.h>

#include <jni.h>
#include <android/log.h>

#include <arpa/inet.h>
#include <limits.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "minisdl.h"
#include "controller_type.h"
#include "controller_list.h"
#include "utf8_text.h"

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendMouseMove(JNIEnv *env, jclass clazz, jshort deltaX, jshort deltaY) {
    LiSendMouseMoveEvent(deltaX, deltaY);
}

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendMousePosition(JNIEnv *env, jclass clazz,
        jshort x, jshort y, jshort referenceWidth, jshort referenceHeight) {
    LiSendMousePositionEvent(x, y, referenceWidth, referenceHeight);
}

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendMouseMoveAsMousePosition(JNIEnv *env, jclass clazz,
        jshort deltaX, jshort deltaY, jshort referenceWidth, jshort referenceHeight) {
    LiSendMouseMoveAsMousePositionEvent(deltaX, deltaY, referenceWidth, referenceHeight);
}

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendMouseButton(JNIEnv *env, jclass clazz, jbyte buttonEvent, jbyte mouseButton) {
    LiSendMouseButtonEvent(buttonEvent, mouseButton);
}

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendMultiControllerInput(JNIEnv *env, jclass clazz, jshort controllerNumber,
                                                           jshort activeGamepadMask, jint buttonFlags,
                                                           jbyte leftTrigger, jbyte rightTrigger,
                                                           jshort leftStickX, jshort leftStickY,
                                                           jshort rightStickX, jshort rightStickY) {
    LiSendMultiControllerEvent(controllerNumber, activeGamepadMask, buttonFlags,
        leftTrigger, rightTrigger, leftStickX, leftStickY, rightStickX, rightStickY);
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendTouchEvent(JNIEnv *env, jclass clazz,
                                                          jbyte eventType, jint pointerId,
                                                          jfloat x, jfloat y, jfloat pressureOrDistance,
                                                          jfloat contactAreaMajor, jfloat contactAreaMinor,
                                                          jshort rotation) {
    return LiSendTouchEvent(eventType, pointerId, x, y, pressureOrDistance,
                            contactAreaMajor, contactAreaMinor, rotation);
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendPenEvent(JNIEnv *env, jclass clazz, jbyte eventType,
                                                        jbyte toolType, jbyte penButtons,
                                                        jfloat x, jfloat y, jfloat pressureOrDistance,
                                                        jfloat contactAreaMajor, jfloat contactAreaMinor,
                                                        jshort rotation, jbyte tilt) {
    return LiSendPenEvent(eventType, toolType, penButtons, x, y, pressureOrDistance,
                          contactAreaMajor, contactAreaMinor, rotation, tilt);
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendControllerArrivalEvent(JNIEnv *env, jclass clazz,
                                                                      jbyte controllerNumber,
                                                                      jshort activeGamepadMask,
                                                                      jbyte type,
                                                                      jint supportedButtonFlags,
                                                                      jshort capabilities) {
    return LiSendControllerArrivalEvent(controllerNumber, activeGamepadMask, type, supportedButtonFlags, capabilities);
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendControllerTouchEvent(JNIEnv *env, jclass clazz,
                                                                    jbyte controllerNumber,
                                                                    jbyte eventType,
                                                                    jint pointerId, jfloat x,
                                                                    jfloat y, jfloat pressure) {
    return LiSendControllerTouchEvent(controllerNumber, eventType, pointerId, x, y, pressure);
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendControllerMotionEvent(JNIEnv *env, jclass clazz,
                                                                     jbyte controllerNumber,
                                                                     jbyte motionType, jfloat x,
                                                                     jfloat y, jfloat z) {
    return LiSendControllerMotionEvent(controllerNumber, motionType, x, y, z);
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendControllerBatteryEvent(JNIEnv *env, jclass clazz,
                                                                      jbyte controllerNumber,
                                                                      jbyte batteryState,
                                                                      jbyte batteryPercentage) {
    return LiSendControllerBatteryEvent(controllerNumber, batteryState, batteryPercentage);
}

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendKeyboardInput(JNIEnv *env, jclass clazz, jshort keyCode, jbyte keyAction, jbyte modifiers, jbyte flags) {
    LiSendKeyboardEvent2(keyCode, keyAction, modifiers, flags);
}

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendMouseHighResScroll(JNIEnv *env, jclass clazz, jshort scrollAmount) {
    LiSendHighResScrollEvent(scrollAmount);
}

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendMouseHighResHScroll(JNIEnv *env, jclass clazz, jshort scrollAmount) {
    LiSendHighResHScrollEvent(scrollAmount);
}

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_sendUtf8Text(JNIEnv *env, jclass clazz, jstring text) {
    // Pyrovision: standard UTF-8, not GetStringUTFChars' modified UTF-8 (utf8_text.h).
    jsize units = text != NULL ? (*env)->GetStringLength(env, text) : 0;
    // Also keep the UTF-8 length within allocatePacketHolder's int (InputStream.c)
    if (units <= 0 || (size_t)units > (SIZE_MAX - 1) / 3 || units > (INT_MAX - 64) / 3) {
        return; // nothing to type (an empty string never sent a packet either)
    }

    jchar* utf16 = malloc((size_t)units * sizeof(jchar));
    char* utf8 = malloc(PYRO_UTF8_CAPACITY(units));
    if (utf16 != NULL && utf8 != NULL) {
        (*env)->GetStringRegion(env, text, 0, units, utf16);
        size_t length = pyroUtf16ToUtf8(utf16, (size_t)units, utf8);
        LiSendUtf8TextEvent(utf8, (unsigned int)length);
    }
    free(utf16);
    free(utf8);
}

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_stopConnection(JNIEnv *env, jclass clazz) {
    LiStopConnection();
}

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_interruptConnection(JNIEnv *env, jclass clazz) {
    LiInterruptConnection();
}

JNIEXPORT jstring JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_getStageName(JNIEnv *env, jclass clazz, jint stage) {
    return (*env)->NewStringUTF(env, LiGetStageName(stage));
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_getPendingAudioDuration(JNIEnv *env, jclass clazz) {
    return LiGetPendingAudioDuration();
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_getPendingVideoFrames(JNIEnv *env, jclass clazz) {
    return LiGetPendingVideoFrames();
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_getPortFlagsFromStage(JNIEnv *env, jclass clazz, jint stage) {
    return LiGetPortFlagsFromStage(stage);
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_getPortFlagsFromTerminationErrorCode(JNIEnv *env, jclass clazz, jint errorCode) {
    return LiGetPortFlagsFromTerminationErrorCode(errorCode);
}

JNIEXPORT jstring JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_stringifyPortFlags(JNIEnv *env, jclass clazz, jint portFlags, jstring separator) {
    const char* separatorStr = (*env)->GetStringUTFChars(env, separator, NULL);
    char outputBuffer[512];

    LiStringifyPortFlags(portFlags, separatorStr, outputBuffer, sizeof(outputBuffer));

    (*env)->ReleaseStringUTFChars(env, separator, separatorStr);
    return (*env)->NewStringUTF(env, outputBuffer);
}

// Pyrovision: the library's clock (receiveTimeUs/enqueueTimeUs), for the frame trace's clock pairs
JNIEXPORT jlong JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_getMicroseconds(JNIEnv *env, jclass clazz) {
    return (jlong)LiGetMicroseconds();
}

// Pyrovision: the video network counters (RTP_VIDEO_STATS) into out[0..8]: received, lost,
// recovered by FEC, data packets unrecovered, frames unseen, blocks failed, video data packets
// announced, parity packets announced, frames dropped. Unsigned 32-bit values that wrap; zeros
// before a stream. The receive thread writes them as it goes (relaxed atomics, RtpVideoQueue.c),
// so each value is whole but they are not one snapshot: a reading can fall between two counters'
// updates for the same FEC block, which skews one window by at most a block and evens out in
// the next.
JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_getVideoPacketStats(JNIEnv *env, jclass clazz, jlongArray out) {
    jlong v[9];
    memset(v, 0, sizeof(v));
    const RTP_VIDEO_STATS* s = LiGetRTPVideoStats();
    if (s != NULL) {
        v[0] = __atomic_load_n(&s->pvPacketCountReceived, __ATOMIC_RELAXED);
        v[1] = __atomic_load_n(&s->pvPacketCountLost, __ATOMIC_RELAXED);
        v[2] = __atomic_load_n(&s->packetCountFecRecovered, __ATOMIC_RELAXED);
        v[3] = __atomic_load_n(&s->pvPacketCountDataUnrecovered, __ATOMIC_RELAXED);
        v[4] = __atomic_load_n(&s->pvFrameCountUnseen, __ATOMIC_RELAXED);
        v[5] = __atomic_load_n(&s->packetCountFecFailed, __ATOMIC_RELAXED);
        v[6] = __atomic_load_n(&s->packetCountVideo, __ATOMIC_RELAXED);
        v[7] = __atomic_load_n(&s->packetCountFec, __ATOMIC_RELAXED);
        v[8] = __atomic_load_n(&s->pvFrameCountDropped, __ATOMIC_RELAXED);
    }
    jsize n = (*env)->GetArrayLength(env, out);
    (*env)->SetLongArrayRegion(env, out, 0, n < 9 ? n : 9, v);
}

JNIEXPORT jlong JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_getEstimatedRttInfo(JNIEnv *env, jclass clazz) {
    uint32_t rtt, variance;

    if (!LiGetEstimatedRttInfo(&rtt, &variance)) {
        return -1;
    }

    return ((uint64_t)rtt << 32U) | variance;
}

// Pyrovision: the PyroWave bitstream id from the host's RTSP DESCRIBE ("" if none), valid once
// the RTSP handshake is done. The bytes come from the network and NewStringUTF needs modified
// UTF-8, so anything but printable ASCII is "" (the id is 8 hex digits).
JNIEXPORT jstring JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_getHostPyroWaveBitstreamId(JNIEnv *env, jclass clazz) {
    const char* id = LiGetHostPyroWaveBitstreamId();
    for (const unsigned char* c = (const unsigned char*)id; *c != 0; c++) {
        if (*c < 0x20 || *c > 0x7e) {
            return (*env)->NewStringUTF(env, "");
        }
    }
    return (*env)->NewStringUTF(env, id);
}

JNIEXPORT jstring JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_getLaunchUrlQueryParameters(JNIEnv *env, jclass clazz) {
    return (*env)->NewStringUTF(env, LiGetLaunchUrlQueryParameters());
}

JNIEXPORT jbyte JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_guessControllerType(JNIEnv *env, jclass clazz, jint vendorId, jint productId) {
    unsigned int unDeviceID = MAKE_CONTROLLER_ID(vendorId, productId);
    for (int i = 0; i < sizeof(arrControllers) / sizeof(arrControllers[0]); i++) {
        if (unDeviceID == arrControllers[i].m_unDeviceID) {
            switch (arrControllers[i].m_eControllerType) {
                case k_eControllerType_XBox360Controller:
                case k_eControllerType_XBoxOneController:
                case k_eControllerType_XBoxEliteController:
                    return LI_CTYPE_XBOX;

                case k_eControllerType_PS3Controller:
                case k_eControllerType_PS4Controller:
                case k_eControllerType_PS5Controller:
                case k_eControllerType_PS5EdgeController:
                    return LI_CTYPE_PS;

                case k_eControllerType_WiiController:
                case k_eControllerType_SwitchProController:
                case k_eControllerType_SwitchJoyConLeft:
                case k_eControllerType_SwitchJoyConRight:
                case k_eControllerType_SwitchJoyConPair:
                case k_eControllerType_SwitchInputOnlyController:
                case k_eControllerType_Switch2ProController:
                case k_eControllerType_Switch2InputOnlyController:
                    return LI_CTYPE_NINTENDO;

                case k_eControllerType_SteamController:
                case k_eControllerType_SteamControllerV2:
                case k_eControllerType_SteamControllerNeptune:
                case k_eControllerType_SteamControllerTriton:
                case k_eControllerType_HoriSteamController:
                case k_eControllerType_UnknownSteamController:
                    return LI_CTYPE_STEAM;

                default:
                    return LI_CTYPE_UNKNOWN;
            }
        }
    }
    return LI_CTYPE_UNKNOWN;
}

JNIEXPORT jboolean JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_guessControllerHasPaddles(JNIEnv *env, jclass clazz, jint vendorId, jint productId) {
    // Xbox Elite and DualSense Edge controllers have paddles
    return SDL_IsJoystickXboxOneElite(vendorId, productId) || SDL_IsJoystickDualSenseEdge(vendorId, productId);
}

JNIEXPORT jboolean JNICALL
Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_guessControllerHasShareButton(JNIEnv *env, jclass clazz, jint vendorId, jint productId) {
    // Xbox Series X controllers have a share button
    return SDL_IsJoystickXboxSeriesX(vendorId, productId);
}
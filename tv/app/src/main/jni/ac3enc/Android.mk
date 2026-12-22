# Android.mk for the AC-3 encoder (5.1 over HDMI ARC, docs/design/tv-ac3-output.md): FFmpeg's
# ac3_fixed encoder (prebuilt/, LGPL-2.1-or-later, shared so it stays replaceable) and our JNI
# wrapper libpyroac3.so. NOT IN RELEASE builds until counsel clears the AC-3 patents:
# tv/app/build.gradle leaves these three libraries out of release APKs.
LOCAL_PATH := $(call my-dir)

# set by tv/app/build.gradle when prebuilt/ has no library (the public source)
ifndef PYRO_NO_AC3

include $(CLEAR_VARS)
LOCAL_MODULE := pyro-avutil
LOCAL_SRC_FILES := prebuilt/$(TARGET_ARCH_ABI)/libavutil.so
LOCAL_EXPORT_C_INCLUDES := $(LOCAL_PATH)/prebuilt/include
include $(PREBUILT_SHARED_LIBRARY)

include $(CLEAR_VARS)
LOCAL_MODULE := pyro-avcodec
LOCAL_SRC_FILES := prebuilt/$(TARGET_ARCH_ABI)/libavcodec.so
LOCAL_EXPORT_C_INCLUDES := $(LOCAL_PATH)/prebuilt/include
LOCAL_SHARED_LIBRARIES := pyro-avutil
include $(PREBUILT_SHARED_LIBRARY)

include $(CLEAR_VARS)
LOCAL_MODULE := pyroac3
LOCAL_SRC_FILES := ac3enc_core.c ac3enc_jni.c
LOCAL_CFLAGS := -O2 -Wall -Wextra
LOCAL_SHARED_LIBRARIES := pyro-avcodec pyro-avutil
LOCAL_LDLIBS := -llog
LOCAL_LDFLAGS += -Wl,-z,max-page-size=16384
include $(BUILD_SHARED_LIBRARY)

endif

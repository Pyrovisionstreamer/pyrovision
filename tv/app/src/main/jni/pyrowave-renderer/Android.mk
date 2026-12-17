LOCAL_PATH := $(call my-dir)

ifneq ($(filter arm64-v8a x86_64,$(TARGET_ARCH_ABI)),)

include $(CLEAR_VARS)
LOCAL_MODULE := pyrowave-shared
LOCAL_SRC_FILES := prebuilt/$(TARGET_ARCH_ABI)/libpyrowave-shared.so
LOCAL_EXPORT_C_INCLUDES := $(LOCAL_PATH)/prebuilt/include
include $(PREBUILT_SHARED_LIBRARY)

include $(CLEAR_VARS)
LOCAL_MODULE := pyrowave-renderer
LOCAL_SRC_FILES := pyrowave_renderer.cpp pyrowave_framing.cpp
LOCAL_CPPFLAGS := -std=c++17 -Wall -Wextra -Wno-missing-field-initializers -fno-exceptions -fno-rtti
LOCAL_CFLAGS := -O2
LOCAL_SHARED_LIBRARIES := pyrowave-shared
LOCAL_LDLIBS := -llog -landroid -ldl
LOCAL_LDFLAGS += -Wl,-z,max-page-size=16384
include $(BUILD_SHARED_LIBRARY)

endif

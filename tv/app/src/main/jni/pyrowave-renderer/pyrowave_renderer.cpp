// PyroWave video renderer for Pyrovision TV.
//
// Based on the Artemis PyroWave renderer by joemossjr16 (GPL-3.0,
// https://github.com/joemossjr16/artemis-android-pyrowave, branch pyrowave, commit 387d3a5,
// app/src/main/jni/pyrowave-renderer/pyrowave_renderer.cpp). Pyrovision changes:
//  - frames arrive natively from moonlight-core (pyrowave_sink.h) with their packet map, and
//    are parsed by pyrowave_framing.cpp (record framing, partial frames) instead of the PYRW /
//    length-prefixed parser; the decoder is cleared before every frame;
//  - partial frames decode only when their coarsest wavelet level is intact;
//  - device selection follows the decoder's real requirements (subgroup operations and size
//    range, 8- and 16-bit storage or large texel buffers), and 8-bit storage is enabled only
//    when present together with 16-bit storage;
//  - Vulkan 1.1 devices (the Shield TV) get a device created with extension structs instead of
//    the 1.3 ones, which a 1.3 device can be forced into (pyrowave_device_rules.h);
//  - a headless mode for the capability self-test (PyroWaveNative.nativeSelfTest and
//    nativeCheckReference: a known frame decoded on each path and scored, pyrowave_reference.h;
//    its timed decodes are submitted with the conversion pass into an offscreen target and paced
//    like a stream, pyrowave_timing.h) and a feature dump for the level-2 check in Java
//    (PyroCapability);
//  - the decode path is the one the self-test chose (PathChoice.choose), not only upstream's hint;
//  - JNI names for ca.pyrovision.tv.pyrowave.PyroWaveNative.

#define VK_NO_PROTOTYPES
#define VK_USE_PLATFORM_ANDROID_KHR
#include <vulkan/vulkan.h>

#include <pyrowave/pyrowave.h>

#include <android/log.h>
#include <android/native_window_jni.h>
#include <sys/system_properties.h>
#include <dlfcn.h>
#include <time.h>
#include <jni.h>

#include <algorithm>
#include <atomic>
#include <cerrno>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <iterator>
#include <memory>
#include <mutex>
#include <string>
#include <vector>

#include "pyrowave_device_rules.h"
#include "pyrowave_framing.h"
#include "pyrowave_reference.h"
#include "pyrowave_reference_data.h"
#include "pyrowave_teardown.h"
#include "pyrowave_timing.h"
#include "pyrowave_vulkan_device.h"
#include "../moonlight-core/pyrowave_sink.h"
#include "shaders_spv.h"

#define LOG_TAG "PyroWave"
#define LOGI(...) __android_log_print(ANDROID_LOG_INFO, LOG_TAG, __VA_ARGS__)
#define LOGW(...) __android_log_print(ANDROID_LOG_WARN, LOG_TAG, __VA_ARGS__)
#define LOGE(...) __android_log_print(ANDROID_LOG_ERROR, LOG_TAG, __VA_ARGS__)

namespace {
    constexpr uint64_t ACQUIRE_TIMEOUT_NS = 250'000'000;
    constexpr uint64_t FENCE_TIMEOUT_NS = 2'000'000'000;

    const char *const INSTANCE_EXTENSIONS[] = {
        VK_KHR_SURFACE_EXTENSION_NAME,
        VK_KHR_ANDROID_SURFACE_EXTENSION_NAME,
    };

#define VK_GLOBAL_FUNCTIONS(X) \
    X(CreateInstance) \
    X(EnumerateInstanceVersion)

#define VK_INSTANCE_FUNCTIONS(X) \
    X(DestroyInstance) \
    X(EnumeratePhysicalDevices) \
    X(GetPhysicalDeviceProperties) \
    X(GetPhysicalDeviceProperties2) \
    X(GetPhysicalDeviceFeatures2) \
    X(GetPhysicalDeviceQueueFamilyProperties) \
    X(GetPhysicalDeviceMemoryProperties) \
    X(GetPhysicalDeviceFormatProperties) \
    X(EnumerateDeviceExtensionProperties) \
    X(CreateDevice) \
    X(GetDeviceProcAddr)

#define VK_SURFACE_FUNCTIONS(X) \
    X(CreateAndroidSurfaceKHR) \
    X(DestroySurfaceKHR) \
    X(GetPhysicalDeviceSurfaceSupportKHR) \
    X(GetPhysicalDeviceSurfaceCapabilitiesKHR) \
    X(GetPhysicalDeviceSurfaceFormatsKHR) \
    X(GetPhysicalDeviceSurfacePresentModesKHR)

#define VK_DEVICE_FUNCTIONS(X) \
    X(DestroyDevice) \
    X(GetDeviceQueue) \
    X(DeviceWaitIdle) \
    X(CreateImage) \
    X(DestroyImage) \
    X(GetImageMemoryRequirements) \
    X(AllocateMemory) \
    X(FreeMemory) \
    X(BindImageMemory) \
    X(CreateImageView) \
    X(DestroyImageView) \
    X(CreateSampler) \
    X(DestroySampler) \
    X(CreateDescriptorSetLayout) \
    X(DestroyDescriptorSetLayout) \
    X(CreatePipelineLayout) \
    X(DestroyPipelineLayout) \
    X(CreateDescriptorPool) \
    X(DestroyDescriptorPool) \
    X(AllocateDescriptorSets) \
    X(UpdateDescriptorSets) \
    X(CreateShaderModule) \
    X(DestroyShaderModule) \
    X(CreateRenderPass) \
    X(DestroyRenderPass) \
    X(CreateGraphicsPipelines) \
    X(DestroyPipeline) \
    X(CreateFramebuffer) \
    X(DestroyFramebuffer) \
    X(CreateCommandPool) \
    X(DestroyCommandPool) \
    X(AllocateCommandBuffers) \
    X(BeginCommandBuffer) \
    X(EndCommandBuffer) \
    X(ResetCommandBuffer) \
    X(CmdPipelineBarrier) \
    X(CmdBeginRenderPass) \
    X(CmdEndRenderPass) \
    X(CmdBindPipeline) \
    X(CmdBindDescriptorSets) \
    X(CmdSetViewport) \
    X(CmdSetScissor) \
    X(CmdDraw) \
    X(CreateFence) \
    X(DestroyFence) \
    X(WaitForFences) \
    X(ResetFences) \
    X(CreateSemaphore) \
    X(DestroySemaphore) \
    X(QueueSubmit) \
    X(CreateQueryPool) \
    X(DestroyQueryPool) \
    X(CmdResetQueryPool) \
    X(CmdWriteTimestamp) \
    X(GetQueryPoolResults)

#define VK_SWAPCHAIN_FUNCTIONS(X) \
    X(CreateSwapchainKHR) \
    X(DestroySwapchainKHR) \
    X(GetSwapchainImagesKHR) \
    X(AcquireNextImageKHR) \
    X(QueuePresentKHR)

    struct VulkanLoader {
        void *library = nullptr;
        PFN_vkGetInstanceProcAddr GetInstanceProcAddr = nullptr;
#define X(name) PFN_vk##name name = nullptr;
        VK_GLOBAL_FUNCTIONS(X)
        VK_INSTANCE_FUNCTIONS(X)
        VK_SURFACE_FUNCTIONS(X)
        VK_DEVICE_FUNCTIONS(X)
        VK_SWAPCHAIN_FUNCTIONS(X)
#undef X

        ~VulkanLoader() {
            if (library != nullptr) {
                dlclose(library);
            }
        }

        bool loadGlobal() {
            library = dlopen("libvulkan.so", RTLD_NOW | RTLD_LOCAL);
            if (library == nullptr) {
                LOGI("No Vulkan loader on this device");
                return false;
            }
            GetInstanceProcAddr = reinterpret_cast<PFN_vkGetInstanceProcAddr>(dlsym(library, "vkGetInstanceProcAddr"));
            if (GetInstanceProcAddr == nullptr) {
                return false;
            }
#define X(name) name = reinterpret_cast<PFN_vk##name>(GetInstanceProcAddr(VK_NULL_HANDLE, "vk" #name));
            VK_GLOBAL_FUNCTIONS(X)
#undef X
            return CreateInstance != nullptr && EnumerateInstanceVersion != nullptr;
        }

        bool loadInstance(VkInstance instance, bool surface) {
            bool ok = true;
#define X(name) \
            name = reinterpret_cast<PFN_vk##name>(GetInstanceProcAddr(instance, "vk" #name)); \
            ok = ok && name != nullptr;
            VK_INSTANCE_FUNCTIONS(X)
            if (surface) {
                VK_SURFACE_FUNCTIONS(X)
            }
#undef X
            return ok;
        }

        bool loadDevice(VkDevice device, bool swapchain) {
            bool ok = true;
#define X(name) \
            name = reinterpret_cast<PFN_vk##name>(GetDeviceProcAddr(device, "vk" #name)); \
            ok = ok && name != nullptr;
            VK_DEVICE_FUNCTIONS(X)
            if (swapchain) {
                VK_SWAPCHAIN_FUNCTIONS(X)
            }
#undef X
            return ok;
        }
    };

    constexpr int PATH_HINT = -1;
    constexpr int PATH_COMPUTE = 0;
    constexpr int PATH_FRAGMENT = 1;

    const char *pathName(bool fragment) {
        return fragment ? "fragment" : "compute";
    }

    using PyroVulkanDevice::DeviceInfo;

    PyroVulkanDevice::Functions deviceQueryFunctions(const VulkanLoader &vk) {
        PyroVulkanDevice::Functions f;
        f.GetPhysicalDeviceProperties = vk.GetPhysicalDeviceProperties;
        f.GetPhysicalDeviceProperties2 = vk.GetPhysicalDeviceProperties2;
        f.GetPhysicalDeviceFeatures2 = vk.GetPhysicalDeviceFeatures2;
        f.EnumerateDeviceExtensionProperties = vk.EnumerateDeviceExtensionProperties;
        return f;
    }

    bool forceVk11() {
        char value[PROP_VALUE_MAX] = {};
        return __system_property_get("debug.pyrowave.vk11", value) > 0 && strcmp(value, "1") == 0;
    }

    bool apiVersionSupported() {
        uint32_t major = 0, minor = 0, patch = 0;
        pyrowave_get_api_version(&major, &minor, &patch);
        if (major != PYROWAVE_API_VERSION_MAJOR || minor != PYROWAVE_API_VERSION_MINOR) {
            LOGE("PyroWave runtime %u.%u.%u does not match %u.%u", major, minor, patch,
                 PYROWAVE_API_VERSION_MAJOR, PYROWAVE_API_VERSION_MINOR);
            return false;
        }
        return true;
    }

    uint64_t nowUs() {
        timespec ts;
        clock_gettime(CLOCK_MONOTONIC, &ts);
        return uint64_t(ts.tv_sec) * 1000000u + uint64_t(ts.tv_nsec) / 1000u;
    }

    const char *presentModeName(VkPresentModeKHR mode) {
        switch (mode) {
            case VK_PRESENT_MODE_IMMEDIATE_KHR: return "IMMEDIATE";
            case VK_PRESENT_MODE_MAILBOX_KHR: return "MAILBOX";
            case VK_PRESENT_MODE_FIFO_KHR: return "FIFO";
            case VK_PRESENT_MODE_FIFO_RELAXED_KHR: return "FIFO_RELAXED";
            default: return "other";
        }
    }

    struct Plane {
        VkImage image = VK_NULL_HANDLE;
        VkDeviceMemory memory = VK_NULL_HANDLE;
        VkImageView view = VK_NULL_HANDLE;
        uint32_t width = 0;
        uint32_t height = 0;
    };

    enum class Present { Shown, NotShown, SurfaceLost, Error };

    class Renderer {
    public:
        ~Renderer() {
            destroy();
        }

        bool create(ANativeWindow *nativeWindow, int streamWidth, int streamHeight, int frameRate, bool fullChroma,
                    int path, bool debugOverride) {
            window = nativeWindow;
            requestedPath = path;
            allowPathOverride = debugOverride;
            headless = nativeWindow == nullptr;
            chroma444 = fullChroma;
            frameRateHz = frameRate > 0 ? frameRate : 60;
            width = uint32_t(streamWidth);
            height = uint32_t(streamHeight);
            geometry = {streamWidth, streamHeight, fullChroma};
            if (!(apiVersionSupported() && createInstanceAndSurface() && createDevice() && createDecoder() &&
                  createPlanes() && createFrameResources())) {
                return false;
            }
            return headless || (createSwapchain() && createPipeline());
        }

        void submit(const PV_PYRO_FRAME &frame, PV_PYRO_RESULT &result) {
            if (dead) {
                result.status = deadStatus;
                return;
            }
            const uint64_t start = nowUs();
            result.status = decodeAndPresent(frame, result);
            if (PyroTeardown::planTeardown(deviceLost, false).endStream) {
                result.status = PV_PYRO_ERROR;
            }
            result.cpuUs = uint32_t(std::min<uint64_t>(nowUs() - start, UINT32_MAX));
            result.gpuDecodeUs = lastGpuDecodeUs;
            if (result.status == PV_PYRO_ERROR || result.status == PV_PYRO_SURFACE_LOST) {
                dead = true;
                deadStatus = result.status;
                if (result.status == PV_PYRO_ERROR) {
                    LOGE("PyroWave renderer stopped at frame %d: Vulkan error", frame.frameNumber);
                } else {
                    LOGW("PyroWave renderer stopped at frame %d: the surface went away", frame.frameNumber);
                }
            }
        }

        int64_t decodeTimed(const uint8_t *data, size_t size, int64_t *submitUs = nullptr) {
            pyrowave_decoder_clear(decoder);
            if (pyrowave_decoder_push_packet(decoder, data, size) != PYROWAVE_SUCCESS) {
                return -1;
            }
            pyrowave_decoder_decode_is_ready_with_sideband(decoder, true, 0, 0.0f, nullptr, 0);
            const uint64_t start = nowUs();
            if (!recordAndSubmitDecode(true)) {
                return -1;
            }
            if (!waitFrameFence("self-test fence")) {
                return -1;
            }
            const uint64_t wall = nowUs() - start;
            readTimestamps();
            lastTimesFromGpu = queryPool != VK_NULL_HANDLE && lastGpuDecodeUs > 0;
            if (submitUs != nullptr) *submitUs = lastTimesFromGpu ? int64_t(lastGpuSubmitUs) : int64_t(wall);
            return lastTimesFromGpu ? int64_t(lastGpuDecodeUs) : int64_t(wall);
        }

        const char *decodeError(const char *otherwise) {
            noteLibraryLoss();
            return deviceLost ? "device_lost" : otherwise;
        }

        bool lastTimesWereGpu() const { return lastTimesFromGpu; }

        bool createOffscreenTarget() {
            if (!headless) return false;
            if (offscreenFramebuffer != VK_NULL_HANDLE) return true;
            swapchainFormat = VK_FORMAT_R8G8B8A8_UNORM;
            if (!createPipeline()) return false;
            VkImageCreateInfo imageInfo = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO};
            imageInfo.imageType = VK_IMAGE_TYPE_2D;
            imageInfo.format = swapchainFormat;
            imageInfo.extent = {width, height, 1};
            imageInfo.mipLevels = 1;
            imageInfo.arrayLayers = 1;
            imageInfo.samples = VK_SAMPLE_COUNT_1_BIT;
            imageInfo.tiling = VK_IMAGE_TILING_OPTIMAL;
            imageInfo.usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
            imageInfo.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
            if (!check(vk.CreateImage(device, &imageInfo, nullptr, &offscreenImage), "vkCreateImage(offscreen)")) return false;
            VkMemoryRequirements requirements;
            vk.GetImageMemoryRequirements(device, offscreenImage, &requirements);
            VkPhysicalDeviceMemoryProperties memoryProps;
            vk.GetPhysicalDeviceMemoryProperties(physicalDevice, &memoryProps);
            uint32_t typeIndex = UINT32_MAX;
            for (uint32_t i = 0; i < memoryProps.memoryTypeCount; ++i) {
                if ((requirements.memoryTypeBits & (1u << i)) &&
                    (memoryProps.memoryTypes[i].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)) {
                    typeIndex = i;
                    break;
                }
            }
            if (typeIndex == UINT32_MAX) {
                LOGE("No device-local memory for the offscreen target");
                return false;
            }
            VkMemoryAllocateInfo allocInfo = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO};
            allocInfo.allocationSize = requirements.size;
            allocInfo.memoryTypeIndex = typeIndex;
            if (!check(vk.AllocateMemory(device, &allocInfo, nullptr, &offscreenMemory), "vkAllocateMemory(offscreen)") ||
                !check(vk.BindImageMemory(device, offscreenImage, offscreenMemory, 0), "vkBindImageMemory(offscreen)")) {
                return false;
            }
            VkImageViewCreateInfo viewInfo = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
            viewInfo.image = offscreenImage;
            viewInfo.viewType = VK_IMAGE_VIEW_TYPE_2D;
            viewInfo.format = swapchainFormat;
            viewInfo.subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
            if (!check(vk.CreateImageView(device, &viewInfo, nullptr, &offscreenView), "vkCreateImageView(offscreen)")) {
                return false;
            }
            VkFramebufferCreateInfo fbInfo = {VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO};
            fbInfo.renderPass = renderPass;
            fbInfo.attachmentCount = 1;
            fbInfo.pAttachments = &offscreenView;
            fbInfo.width = width;
            fbInfo.height = height;
            fbInfo.layers = 1;
            return check(vk.CreateFramebuffer(device, &fbInfo, nullptr, &offscreenFramebuffer), "vkCreateFramebuffer(offscreen)");
        }

        pyrowave_device pyroDeviceHandle() const { return pyroDevice; }
        pyrowave_decoder decoderHandle() const { return decoder; }
        bool usesFragmentPath() const { return fragmentPath; }
        bool hintsFragmentPath() const { return hintFragment; }
        bool pathKnown() const { return pyroDevice != nullptr; }
        const char *deviceName() const { return chosenName; }
        uint32_t usedApiVersion() const { return chosenUsedVersion; }
        const std::string &pathUnmet() const { return unmetPath; }

    private:
        int32_t decodeAndPresent(const PV_PYRO_FRAME &frame, PV_PYRO_RESULT &result) {
            segments.clear();
            for (uint32_t i = 0; i < frame.segmentCount; i++) {
                const auto &s = frame.segments[i];
                segments.push_back({s.offset, s.length, s.lost != 0, s.recordStart != 0});
            }
            std::string error;
            if (!PyroWaveFraming::parse(frame.data, frame.length, segments, frame.criticalPackets, geometry, parsed, error)) {
                logDrop(frame.frameNumber, error.c_str());
                return PV_PYRO_DROPPED;
            }
            if (parsed.partial && !parsed.coarseLevelIntact) {
                logDrop(frame.frameNumber, "part of the coarsest wavelet level was lost");
                return PV_PYRO_DROPPED;
            }
            pyrowave_decoder_clear(decoder);
            for (const auto &span : parsed.spans) {
                if (pyrowave_decoder_push_packet(decoder, frame.data + span.offset, span.size) != PYROWAVE_SUCCESS) {
                    logDrop(frame.frameNumber, "decoder rejected a record run");
                    return PV_PYRO_DROPPED;
                }
            }
            const bool ready = parsed.partial ?
                pyrowave_decoder_decode_is_ready_with_sideband(decoder, true, 0, 0.0f, nullptr, 0) :
                pyrowave_decoder_decode_is_ready(decoder, false);
            if (!ready) {
                logDrop(frame.frameNumber, parsed.partial ? "no decodable blocks arrived" : "frame is incomplete");
                return PV_PYRO_DROPPED;
            }
            result.partial = parsed.partial ? 1 : 0;
            switch (present()) {
                case Present::Shown: return PV_PYRO_PRESENTED;
                case Present::NotShown: return PV_PYRO_NOT_SHOWN;
                case Present::SurfaceLost: return PV_PYRO_SURFACE_LOST;
                default: return PV_PYRO_ERROR;
            }
        }

        void logDrop(int32_t frameNumber, const char *why) {
            if (dropsLogged < 10 || dropsLogged % 300 == 0) {
                LOGW("Dropping PyroWave frame %d: %s", frameNumber, why);
            }
            dropsLogged++;
        }

        bool check(VkResult result, const char *what) {
            if (result != VK_SUCCESS) {
                LOGE("%s failed: %d", what, result);
                if (result == VK_ERROR_DEVICE_LOST) markDeviceLost(what);
                return false;
            }
            return true;
        }

        void markDeviceLost(const char *what) {
            if (!deviceLost) LOGE("pyrowave_device_lost: %s", what);
            deviceLost = true;
        }

        // The library can report another error (out of memory, say) for a decode a lost device failed
        void noteLibraryLoss() {
            if (pyroDevice != nullptr && pyrowave_device_is_lost(pyroDevice)) markDeviceLost("the decoder library");
        }

        // A GPU that takes this long is hung: some drivers never report it as lost
        bool waitFrameFence(const char *what) {
            const auto result = vk.WaitForFences(device, 1, &frameFence, VK_TRUE, FENCE_TIMEOUT_NS);
            if (result == VK_TIMEOUT) markDeviceLost(what);
            return check(result, what);
        }

        // Everything submitted so far, the decode without a fence too. vkDeviceWaitIdle has no
        // timeout, so this comes first; the fence is signalled afterwards, as present() needs.
        bool drainQueue() {
            return (!frameFenceSubmitted || waitFrameFence("queue drain fence")) && skipDraw() &&
                   waitFrameFence("queue drain fence");
        }

        bool createInstanceAndSurface() {
            if (!vk.loadGlobal()) {
                return false;
            }
            uint32_t loaderVersion = 0;
            vk.EnumerateInstanceVersion(&loaderVersion);
            if (loaderVersion < VK_API_VERSION_1_1) {
                LOGE("Vulkan loader %u.%u is older than 1.1", VK_API_VERSION_MAJOR(loaderVersion), VK_API_VERSION_MINOR(loaderVersion));
                return false;
            }
            forcedVk11 = forceVk11();
            if (forcedVk11) {
                LOGW("debug.pyrowave.vk11: creating the device the Vulkan 1.1 way");
            }

            appInfo = {VK_STRUCTURE_TYPE_APPLICATION_INFO};
            appInfo.pApplicationName = "Pyrovision";
            appInfo.apiVersion = PyroDeviceRules::instanceVersion(loaderVersion, forcedVk11);
            instanceInfo = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
            instanceInfo.pApplicationInfo = &appInfo;
            if (!headless) {
                instanceInfo.enabledExtensionCount = uint32_t(std::size(INSTANCE_EXTENSIONS));
                instanceInfo.ppEnabledExtensionNames = INSTANCE_EXTENSIONS;
            }
            if (!check(vk.CreateInstance(&instanceInfo, nullptr, &instance), "vkCreateInstance")) {
                return false;
            }
            if (!vk.loadInstance(instance, !headless)) {
                LOGE("Vulkan instance is missing required functions");
                auto destroyInstance = reinterpret_cast<PFN_vkDestroyInstance>(vk.GetInstanceProcAddr(instance, "vkDestroyInstance"));
                if (destroyInstance != nullptr) {
                    destroyInstance(instance, nullptr);
                }
                instance = VK_NULL_HANDLE;
                return false;
            }
            if (headless) {
                return true;
            }

            VkAndroidSurfaceCreateInfoKHR surfaceInfo = {VK_STRUCTURE_TYPE_ANDROID_SURFACE_CREATE_INFO_KHR};
            surfaceInfo.window = window;
            return check(vk.CreateAndroidSurfaceKHR(instance, &surfaceInfo, nullptr, &surface), "vkCreateAndroidSurfaceKHR");
        }

        bool createDevice() {
            uint32_t count = 0;
            vk.EnumeratePhysicalDevices(instance, &count, nullptr);
            std::vector<VkPhysicalDevice> devices(count);
            vk.EnumeratePhysicalDevices(instance, &count, devices.data());

            DeviceInfo chosen;
            for (auto candidate : devices) {
                auto info = PyroVulkanDevice::query(deviceQueryFunctions(vk), candidate, appInfo.apiVersion);
                auto why = info.unmet();
                if (!why.empty()) {
                    LOGI("Skipping %s: %s", info.name, why.c_str());
                    continue;
                }
                uint32_t familyCount = 0;
                vk.GetPhysicalDeviceQueueFamilyProperties(candidate, &familyCount, nullptr);
                std::vector<VkQueueFamilyProperties> families(familyCount);
                vk.GetPhysicalDeviceQueueFamilyProperties(candidate, &familyCount, families.data());
                for (uint32_t i = 0; i < familyCount; ++i) {
                    VkBool32 presentable = VK_TRUE;
                    if (!headless) {
                        vk.GetPhysicalDeviceSurfaceSupportKHR(candidate, i, surface, &presentable);
                    }
                    if ((families[i].queueFlags & VK_QUEUE_GRAPHICS_BIT) && presentable) {
                        physicalDevice = candidate;
                        queueFamily = i;
                        timestampsSupported = families[i].timestampValidBits > 0;
                        timestampMask = families[i].timestampValidBits >= 64 ? ~uint64_t(0)
                                        : (uint64_t(1) << families[i].timestampValidBits) - 1;
                        chosen = info;
                        break;
                    }
                }
                if (physicalDevice != VK_NULL_HANDLE) {
                    break;
                }
            }
            if (physicalDevice == VK_NULL_HANDLE) {
                LOGE("No Vulkan device can decode PyroWave%s", headless ? "" : " and present to this surface");
                return false;
            }
            std::memcpy(chosenName, chosen.name, sizeof(chosenName));
            chosenUsedVersion = chosen.facts.usedVersion;

            queuePriority = 1.0f;
            queueInfo = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO};
            queueInfo.queueFamilyIndex = queueFamily;
            queueInfo.queueCount = 1;
            queueInfo.pQueuePriorities = &queuePriority;

            const auto plan = PyroDeviceRules::plan(chosen.facts, !headless, forcedVk11);
            deviceInfo = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO};
            deviceInfo.queueCreateInfoCount = 1;
            deviceInfo.pQueueCreateInfos = &queueInfo;
            deviceChain.build(plan, deviceInfo);
            if (!check(vk.CreateDevice(physicalDevice, &deviceInfo, nullptr, &device), "vkCreateDevice")) {
                return false;
            }
            if (!vk.loadDevice(device, !headless)) {
                LOGE("Vulkan device is missing required functions");
                auto destroyDevice = reinterpret_cast<PFN_vkDestroyDevice>(vk.GetDeviceProcAddr(device, "vkDestroyDevice"));
                if (destroyDevice != nullptr) {
                    destroyDevice(device, nullptr);
                }
                device = VK_NULL_HANDLE;
                return false;
            }
            vk.GetDeviceQueue(device, queueFamily, 0, &queue);
            VkPhysicalDeviceProperties props;
            vk.GetPhysicalDeviceProperties(physicalDevice, &props);
            timestampPeriodNs = props.limits.timestampPeriod;

            LOGI("%s on Vulkan %u.%u, used as %u.%u (float16 %d, 8-bit storage %d, 16-bit storage %d, "
                 "storage writes without format %d, subgroups %u..%u, %zu device extensions)",
                 chosen.name, VK_API_VERSION_MAJOR(chosen.facts.apiVersion), VK_API_VERSION_MINOR(chosen.facts.apiVersion),
                 VK_API_VERSION_MAJOR(chosen.facts.usedVersion), VK_API_VERSION_MINOR(chosen.facts.usedVersion),
                 plan.float16, plan.storage8, plan.storage16, plan.writeWithoutFormat, chosen.facts.minSubgroupSize,
                 chosen.facts.maxSubgroupSize,
                 plan.extensions.size());
            return true;
        }

        bool createDecoder() {
            char precision[PROP_VALUE_MAX] = {};
            if (__system_property_get("debug.pyrowave.precision", precision) > 0) {
                fp32Wavelets = strcmp(precision, "2") == 0;
                setenv("PYROWAVE_PRECISION", precision, 1);
                LOGI("PyroWave precision override: %s", precision);
            }

            pyrowave_device_create_queue_info pyroQueue = {queue, queueFamily, 0};
            pyrowave_device_create_info info = {};
            info.GetInstanceProcAddr = vk.GetInstanceProcAddr;
            info.instance = instance;
            info.physical_device = physicalDevice;
            info.device = device;
            info.instance_create_info = &instanceInfo;
            info.device_create_info = &deviceInfo;
            info.queue_info = &pyroQueue;
            info.queue_info_count = 1;
            auto result = pyrowave_create_device(&info, &pyroDevice);
            if (result != PYROWAVE_SUCCESS) {
                LOGE("pyrowave_create_device failed: %d", result);
                return false;
            }
            hintFragment = pyrowave_decoder_device_prefers_fragment_path(pyroDevice);
            fragmentPath = requestedPath == PATH_HINT ? hintFragment : requestedPath == PATH_FRAGMENT;
            char path[PROP_VALUE_MAX] = {};
            if (allowPathOverride && __system_property_get("debug.pyrowave.path", path) > 0) {
                if (strcmp(path, "compute") == 0) {
                    fragmentPath = false;
                } else if (strcmp(path, "fragment") == 0) {
                    fragmentPath = true;
                }
                LOGI("PyroWave decode path override: %s", path);
            }
            unmetPath = pathFormatsUnmet();
            if (!unmetPath.empty()) {
                LOGW("The PyroWave %s path can't run here: %s", pathName(fragmentPath), unmetPath.c_str());
                return false;
            }
            pyrowave_device_set_queue_type(pyroDevice, fragmentPath ? VK_QUEUE_GRAPHICS_BIT : VK_QUEUE_COMPUTE_BIT);

            pyrowave_decoder_create_info decoderInfo = {};
            decoderInfo.device = pyroDevice;
            decoderInfo.width = int(width);
            decoderInfo.height = int(height);
            decoderInfo.chroma = chroma444 ? PYROWAVE_CHROMA_SUBSAMPLING_444 : PYROWAVE_CHROMA_SUBSAMPLING_420;
            decoderInfo.fragment_path = fragmentPath;
            LOGI("Using the PyroWave %s decode path (upstream's hint: %s)", pathName(fragmentPath), pathName(hintFragment));
            result = pyrowave_decoder_create(&decoderInfo, &decoder);
            if (result != PYROWAVE_SUCCESS) {
                LOGE("pyrowave_decoder_create failed: %d", result);
                return false;
            }
            return true;
        }

        std::string pathFormatsUnmet() const {
            auto has = [this](VkFormat format, VkFormatFeatureFlags features) {
                VkFormatProperties props = {};
                vk.GetPhysicalDeviceFormatProperties(physicalDevice, format, &props);
                return (props.optimalTilingFeatures & features) == features;
            };
            const VkFormatFeatureFlags storage = VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT | VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT;
            const VkFormatFeatureFlags target = VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT | VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT;
            const VkFormat wavelet = fp32Wavelets ? VK_FORMAT_R32_SFLOAT : VK_FORMAT_R16_SFLOAT;
            const VkFormat wavelet2 = fp32Wavelets ? VK_FORMAT_R32G32_SFLOAT : VK_FORMAT_R16G16_SFLOAT;
            const char *name = fp32Wavelets ? "R32_SFLOAT" : "R16_SFLOAT";
            const char *name2 = fp32Wavelets ? "R32G32_SFLOAT" : "R16G16_SFLOAT";
            char why[96];
            if (!has(wavelet, storage)) {
                snprintf(why, sizeof(why), "no %s storage images", name);
                return why;
            }
            if (!fragmentPath) {
                if (!has(VK_FORMAT_R8_UNORM, storage)) return "no R8_UNORM storage images (compute path)";
                return {};
            }
            if (!has(VK_FORMAT_R8_UNORM, target)) return "no R8_UNORM render targets (fragment path)";
            if (!has(wavelet, target) || !has(wavelet2, target)) {
                snprintf(why, sizeof(why), "no %s render targets (fragment path)", has(wavelet, target) ? name2 : name);
                return why;
            }
            return {};
        }

        bool createPlane(Plane &plane, uint32_t planeWidth, uint32_t planeHeight) {
            plane.width = planeWidth;
            plane.height = planeHeight;

            VkImageCreateInfo imageInfo = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO};
            imageInfo.imageType = VK_IMAGE_TYPE_2D;
            imageInfo.format = VK_FORMAT_R8_UNORM;
            imageInfo.extent = {planeWidth, planeHeight, 1};
            imageInfo.mipLevels = 1;
            imageInfo.arrayLayers = 1;
            imageInfo.samples = VK_SAMPLE_COUNT_1_BIT;
            imageInfo.tiling = VK_IMAGE_TILING_OPTIMAL;
            imageInfo.usage = (fragmentPath ? VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT : VK_IMAGE_USAGE_STORAGE_BIT) |
                              VK_IMAGE_USAGE_SAMPLED_BIT;
            imageInfo.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
            imageInfo.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
            if (!check(vk.CreateImage(device, &imageInfo, nullptr, &plane.image), "vkCreateImage")) {
                return false;
            }

            VkMemoryRequirements requirements;
            vk.GetImageMemoryRequirements(device, plane.image, &requirements);
            VkPhysicalDeviceMemoryProperties memoryProps;
            vk.GetPhysicalDeviceMemoryProperties(physicalDevice, &memoryProps);
            uint32_t typeIndex = UINT32_MAX;
            for (uint32_t i = 0; i < memoryProps.memoryTypeCount; ++i) {
                if ((requirements.memoryTypeBits & (1u << i)) &&
                    (memoryProps.memoryTypes[i].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)) {
                    typeIndex = i;
                    break;
                }
            }
            if (typeIndex == UINT32_MAX) {
                LOGE("No device-local memory for a plane image");
                return false;
            }
            VkMemoryAllocateInfo allocInfo = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO};
            allocInfo.allocationSize = requirements.size;
            allocInfo.memoryTypeIndex = typeIndex;
            if (!check(vk.AllocateMemory(device, &allocInfo, nullptr, &plane.memory), "vkAllocateMemory") ||
                !check(vk.BindImageMemory(device, plane.image, plane.memory, 0), "vkBindImageMemory")) {
                return false;
            }

            VkImageViewCreateInfo viewInfo = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
            viewInfo.image = plane.image;
            viewInfo.viewType = VK_IMAGE_VIEW_TYPE_2D;
            viewInfo.format = VK_FORMAT_R8_UNORM;
            viewInfo.subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
            return check(vk.CreateImageView(device, &viewInfo, nullptr, &plane.view), "vkCreateImageView");
        }

        bool createPlanes() {
            const uint32_t chromaWidth = chroma444 ? width : width / 2;
            const uint32_t chromaHeight = chroma444 ? height : height / 2;
            return createPlane(planes[0], width, height) &&
                   createPlane(planes[1], chromaWidth, chromaHeight) &&
                   createPlane(planes[2], chromaWidth, chromaHeight);
        }

        bool createSwapchain() {
            VkSurfaceCapabilitiesKHR caps;
            const auto capsResult = vk.GetPhysicalDeviceSurfaceCapabilitiesKHR(physicalDevice, surface, &caps);
            if (!check(capsResult, "surface capabilities")) {
                surfaceGone = capsResult == VK_ERROR_SURFACE_LOST_KHR;
                return false;
            }
            if (caps.currentExtent.width == 0 || caps.currentExtent.height == 0) {
                LOGW("Surface has no extent yet");
                surfaceNotReady = true;
                return false;
            }

            if (swapchainFormat == VK_FORMAT_UNDEFINED) {
                uint32_t formatCount = 0;
                vk.GetPhysicalDeviceSurfaceFormatsKHR(physicalDevice, surface, &formatCount, nullptr);
                std::vector<VkSurfaceFormatKHR> formats(formatCount);
                vk.GetPhysicalDeviceSurfaceFormatsKHR(physicalDevice, surface, &formatCount, formats.data());
                if (formats.empty()) {
                    LOGE("Surface reports no formats");
                    return false;
                }
                auto chosen = formats[0];
                for (const auto &format : formats) {
                    if (format.format == VK_FORMAT_R8G8B8A8_UNORM || format.format == VK_FORMAT_B8G8R8A8_UNORM) {
                        chosen = format;
                        break;
                    }
                }
                swapchainFormat = chosen.format;
                swapchainColorSpace = chosen.colorSpace;

                uint32_t modeCount = 0;
                vk.GetPhysicalDeviceSurfacePresentModesKHR(physicalDevice, surface, &modeCount, nullptr);
                std::vector<VkPresentModeKHR> modes(modeCount);
                vk.GetPhysicalDeviceSurfacePresentModesKHR(physicalDevice, surface, &modeCount, modes.data());
                presentMode = std::find(modes.begin(), modes.end(), VK_PRESENT_MODE_MAILBOX_KHR) != modes.end() ?
                    VK_PRESENT_MODE_MAILBOX_KHR : VK_PRESENT_MODE_FIFO_KHR;
            }

            uint32_t imageCount = caps.minImageCount + 1;
            if (caps.maxImageCount > 0) {
                imageCount = std::min(imageCount, caps.maxImageCount);
            }

            VkSwapchainCreateInfoKHR info = {VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR};
            info.surface = surface;
            info.minImageCount = imageCount;
            info.imageFormat = swapchainFormat;
            info.imageColorSpace = swapchainColorSpace;
            info.imageExtent = caps.currentExtent;
            info.imageArrayLayers = 1;
            info.imageUsage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
            info.imageSharingMode = VK_SHARING_MODE_EXCLUSIVE;
            info.preTransform = (caps.supportedTransforms & VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR) ?
                VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR : caps.currentTransform;
            info.compositeAlpha = (caps.supportedCompositeAlpha & VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR) ?
                VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR : VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR;
            info.presentMode = presentMode;
            info.clipped = VK_TRUE;
            info.oldSwapchain = swapchain;

            VkSwapchainKHR newSwapchain = VK_NULL_HANDLE;
            const auto created = vk.CreateSwapchainKHR(device, &info, nullptr, &newSwapchain);
            if (!check(created, "vkCreateSwapchainKHR")) {
                surfaceGone = created == VK_ERROR_SURFACE_LOST_KHR || created == VK_ERROR_NATIVE_WINDOW_IN_USE_KHR;
                return false;
            }
            destroySwapchainResources();
            if (swapchain != VK_NULL_HANDLE) {
                vk.DestroySwapchainKHR(device, swapchain, nullptr);
            }
            swapchain = newSwapchain;
            swapchainExtent = caps.currentExtent;

            uint32_t count = 0;
            vk.GetSwapchainImagesKHR(device, swapchain, &count, nullptr);
            swapchainImages.resize(count);
            if (!check(vk.GetSwapchainImagesKHR(device, swapchain, &count, swapchainImages.data()), "swapchain images")) {
                swapchainImages.clear();
                return false;
            }
            swapchainImages.resize(count);
            return renderPass == VK_NULL_HANDLE || createSwapchainResources();
        }

        bool createSwapchainResources() {
            for (auto image : swapchainImages) {
                if (!createImageResources(image)) {
                    destroySwapchainResources();
                    return false;
                }
            }
            return true;
        }

        bool createImageResources(VkImage image) {
            VkImageViewCreateInfo viewInfo = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
            viewInfo.image = image;
            viewInfo.viewType = VK_IMAGE_VIEW_TYPE_2D;
            viewInfo.format = swapchainFormat;
            viewInfo.subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
            VkImageView view;
            if (!check(vk.CreateImageView(device, &viewInfo, nullptr, &view), "swapchain view")) {
                return false;
            }
            swapchainViews.push_back(view);

            VkFramebufferCreateInfo fbInfo = {VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO};
            fbInfo.renderPass = renderPass;
            fbInfo.attachmentCount = 1;
            fbInfo.pAttachments = &view;
            fbInfo.width = swapchainExtent.width;
            fbInfo.height = swapchainExtent.height;
            fbInfo.layers = 1;
            VkFramebuffer framebuffer;
            if (!check(vk.CreateFramebuffer(device, &fbInfo, nullptr, &framebuffer), "vkCreateFramebuffer")) {
                return false;
            }
            framebuffers.push_back(framebuffer);

            VkSemaphoreCreateInfo semInfo = {VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
            VkSemaphore semaphore;
            if (!check(vk.CreateSemaphore(device, &semInfo, nullptr, &semaphore), "vkCreateSemaphore")) {
                return false;
            }
            renderDone.push_back(semaphore);
            return true;
        }

        void destroySwapchainResources() {
            for (auto framebuffer : framebuffers) {
                vk.DestroyFramebuffer(device, framebuffer, nullptr);
            }
            for (auto view : swapchainViews) {
                vk.DestroyImageView(device, view, nullptr);
            }
            for (auto semaphore : renderDone) {
                vk.DestroySemaphore(device, semaphore, nullptr);
            }
            framebuffers.clear();
            swapchainViews.clear();
            renderDone.clear();
        }

        bool surfaceSizeChanged(uint64_t now) {
            constexpr uint64_t SIZE_CHECK_INTERVAL_US = 250'000;
            if (now - lastSizeCheckUs < SIZE_CHECK_INTERVAL_US) {
                return false;
            }
            lastSizeCheckUs = now;
            VkSurfaceCapabilitiesKHR caps;
            if (vk.GetPhysicalDeviceSurfaceCapabilitiesKHR(physicalDevice, surface, &caps) != VK_SUCCESS) {
                return false;
            }
            return caps.currentExtent.width != swapchainExtent.width ||
                   caps.currentExtent.height != swapchainExtent.height;
        }

        bool recreateSwapchain() {
            // swapchainFailure() must not read the last attempt's reason when the drain fails
            surfaceGone = false;
            surfaceNotReady = false;
            return drainQueue() && check(vk.DeviceWaitIdle(device), "vkDeviceWaitIdle") && createSwapchain();
        }

        VkShaderModule createShader(const uint32_t *code, size_t size) {
            VkShaderModuleCreateInfo info = {VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO};
            info.codeSize = size;
            info.pCode = code;
            VkShaderModule module = VK_NULL_HANDLE;
            check(vk.CreateShaderModule(device, &info, nullptr, &module), "vkCreateShaderModule");
            return module;
        }

        bool createPipeline() {
            VkAttachmentDescription attachment = {};
            attachment.format = swapchainFormat;
            attachment.samples = VK_SAMPLE_COUNT_1_BIT;
            attachment.loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
            attachment.storeOp = VK_ATTACHMENT_STORE_OP_STORE;
            attachment.stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
            attachment.stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
            attachment.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
            attachment.finalLayout = headless ? VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL : VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
            VkAttachmentReference colorRef = {0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL};
            VkSubpassDescription subpass = {};
            subpass.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS;
            subpass.colorAttachmentCount = 1;
            subpass.pColorAttachments = &colorRef;
            VkSubpassDependency dependency = {};
            dependency.srcSubpass = VK_SUBPASS_EXTERNAL;
            dependency.dstSubpass = 0;
            dependency.srcStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
            dependency.dstStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
            dependency.dstAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT;
            VkRenderPassCreateInfo rpInfo = {VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO};
            rpInfo.attachmentCount = 1;
            rpInfo.pAttachments = &attachment;
            rpInfo.subpassCount = 1;
            rpInfo.pSubpasses = &subpass;
            rpInfo.dependencyCount = 1;
            rpInfo.pDependencies = &dependency;
            if (!check(vk.CreateRenderPass(device, &rpInfo, nullptr, &renderPass), "vkCreateRenderPass")) {
                return false;
            }

            VkSamplerCreateInfo samplerInfo = {VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO};
            samplerInfo.magFilter = VK_FILTER_LINEAR;
            samplerInfo.minFilter = VK_FILTER_LINEAR;
            samplerInfo.mipmapMode = VK_SAMPLER_MIPMAP_MODE_NEAREST;
            samplerInfo.addressModeU = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
            samplerInfo.addressModeV = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
            samplerInfo.addressModeW = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
            samplerInfo.maxLod = 0.0f;
            if (!check(vk.CreateSampler(device, &samplerInfo, nullptr, &sampler), "vkCreateSampler")) {
                return false;
            }

            VkDescriptorSetLayoutBinding bindings[3] = {};
            for (uint32_t i = 0; i < 3; ++i) {
                bindings[i].binding = i;
                bindings[i].descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER;
                bindings[i].descriptorCount = 1;
                bindings[i].stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT;
            }
            VkDescriptorSetLayoutCreateInfo layoutInfo = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO};
            layoutInfo.bindingCount = 3;
            layoutInfo.pBindings = bindings;
            if (!check(vk.CreateDescriptorSetLayout(device, &layoutInfo, nullptr, &setLayout), "vkCreateDescriptorSetLayout")) {
                return false;
            }
            VkPipelineLayoutCreateInfo plInfo = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
            plInfo.setLayoutCount = 1;
            plInfo.pSetLayouts = &setLayout;
            if (!check(vk.CreatePipelineLayout(device, &plInfo, nullptr, &pipelineLayout), "vkCreatePipelineLayout")) {
                return false;
            }

            VkDescriptorPoolSize poolSize = {VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, 3};
            VkDescriptorPoolCreateInfo poolInfo = {VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO};
            poolInfo.maxSets = 1;
            poolInfo.poolSizeCount = 1;
            poolInfo.pPoolSizes = &poolSize;
            if (!check(vk.CreateDescriptorPool(device, &poolInfo, nullptr, &descriptorPool), "vkCreateDescriptorPool")) {
                return false;
            }
            VkDescriptorSetAllocateInfo setInfo = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO};
            setInfo.descriptorPool = descriptorPool;
            setInfo.descriptorSetCount = 1;
            setInfo.pSetLayouts = &setLayout;
            if (!check(vk.AllocateDescriptorSets(device, &setInfo, &descriptorSet), "vkAllocateDescriptorSets")) {
                return false;
            }
            VkDescriptorImageInfo imageInfos[3];
            VkWriteDescriptorSet writes[3] = {};
            for (uint32_t i = 0; i < 3; ++i) {
                imageInfos[i] = {sampler, planes[i].view, VK_IMAGE_LAYOUT_GENERAL};
                writes[i].sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET;
                writes[i].dstSet = descriptorSet;
                writes[i].dstBinding = i;
                writes[i].descriptorCount = 1;
                writes[i].descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER;
                writes[i].pImageInfo = &imageInfos[i];
            }
            vk.UpdateDescriptorSets(device, 3, writes, 0, nullptr);

            VkShaderModule vert = createShader(fullscreen_vert_spv, sizeof(fullscreen_vert_spv));
            VkShaderModule frag = createShader(planar_csc_frag_spv, sizeof(planar_csc_frag_spv));
            if (vert == VK_NULL_HANDLE || frag == VK_NULL_HANDLE) {
                if (vert != VK_NULL_HANDLE) vk.DestroyShaderModule(device, vert, nullptr);
                if (frag != VK_NULL_HANDLE) vk.DestroyShaderModule(device, frag, nullptr);
                return false;
            }
            VkPipelineShaderStageCreateInfo stages[2] = {};
            stages[0].sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO;
            stages[0].stage = VK_SHADER_STAGE_VERTEX_BIT;
            stages[0].module = vert;
            stages[0].pName = "main";
            stages[1].sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO;
            stages[1].stage = VK_SHADER_STAGE_FRAGMENT_BIT;
            stages[1].module = frag;
            stages[1].pName = "main";

            VkPipelineVertexInputStateCreateInfo vertexInput = {VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
            VkPipelineInputAssemblyStateCreateInfo inputAssembly = {VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO};
            inputAssembly.topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
            VkPipelineViewportStateCreateInfo viewportState = {VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO};
            viewportState.viewportCount = 1;
            viewportState.scissorCount = 1;
            VkPipelineRasterizationStateCreateInfo raster = {VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO};
            raster.polygonMode = VK_POLYGON_MODE_FILL;
            raster.cullMode = VK_CULL_MODE_NONE;
            raster.frontFace = VK_FRONT_FACE_COUNTER_CLOCKWISE;
            raster.lineWidth = 1.0f;
            VkPipelineMultisampleStateCreateInfo multisample = {VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO};
            multisample.rasterizationSamples = VK_SAMPLE_COUNT_1_BIT;
            VkPipelineColorBlendAttachmentState blendAttachment = {};
            blendAttachment.colorWriteMask = VK_COLOR_COMPONENT_R_BIT | VK_COLOR_COMPONENT_G_BIT |
                                             VK_COLOR_COMPONENT_B_BIT | VK_COLOR_COMPONENT_A_BIT;
            VkPipelineColorBlendStateCreateInfo blend = {VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO};
            blend.attachmentCount = 1;
            blend.pAttachments = &blendAttachment;
            const VkDynamicState dynamicStates[] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR};
            VkPipelineDynamicStateCreateInfo dynamic = {VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO};
            dynamic.dynamicStateCount = 2;
            dynamic.pDynamicStates = dynamicStates;

            VkGraphicsPipelineCreateInfo pipelineInfo = {VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO};
            pipelineInfo.stageCount = 2;
            pipelineInfo.pStages = stages;
            pipelineInfo.pVertexInputState = &vertexInput;
            pipelineInfo.pInputAssemblyState = &inputAssembly;
            pipelineInfo.pViewportState = &viewportState;
            pipelineInfo.pRasterizationState = &raster;
            pipelineInfo.pMultisampleState = &multisample;
            pipelineInfo.pColorBlendState = &blend;
            pipelineInfo.pDynamicState = &dynamic;
            pipelineInfo.layout = pipelineLayout;
            pipelineInfo.renderPass = renderPass;
            const bool ok = check(vk.CreateGraphicsPipelines(device, VK_NULL_HANDLE, 1, &pipelineInfo, nullptr, &pipeline),
                                  "vkCreateGraphicsPipelines");
            vk.DestroyShaderModule(device, vert, nullptr);
            vk.DestroyShaderModule(device, frag, nullptr);
            return ok && createSwapchainResources();
        }

        bool createFrameResources() {
            VkCommandPoolCreateInfo poolInfo = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
            poolInfo.flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT;
            poolInfo.queueFamilyIndex = queueFamily;
            if (!check(vk.CreateCommandPool(device, &poolInfo, nullptr, &commandPool), "vkCreateCommandPool")) {
                return false;
            }
            VkCommandBufferAllocateInfo allocInfo = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
            allocInfo.commandPool = commandPool;
            allocInfo.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
            allocInfo.commandBufferCount = 2;
            VkCommandBuffer buffers[2];
            if (!check(vk.AllocateCommandBuffers(device, &allocInfo, buffers), "vkAllocateCommandBuffers")) {
                return false;
            }
            decodeCommandBuffer = buffers[0];
            commandBuffer = buffers[1];
            if (timestampsSupported) {
                VkQueryPoolCreateInfo queryInfo = {VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO};
                queryInfo.queryType = VK_QUERY_TYPE_TIMESTAMP;
                queryInfo.queryCount = QUERY_COUNT;
                if (vk.CreateQueryPool(device, &queryInfo, nullptr, &queryPool) != VK_SUCCESS) {
                    queryPool = VK_NULL_HANDLE;
                }
            }
            LOGI("Present mode %s, GPU timestamps %s", headless ? "none (headless)" : presentModeName(presentMode),
                 queryPool != VK_NULL_HANDLE ? "on" : "off");
            VkFenceCreateInfo fenceInfo = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
            fenceInfo.flags = VK_FENCE_CREATE_SIGNALED_BIT;
            VkSemaphoreCreateInfo semInfo = {VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
            return check(vk.CreateFence(device, &fenceInfo, nullptr, &frameFence), "vkCreateFence") &&
                   check(vk.CreateSemaphore(device, &semInfo, nullptr, &acquireSemaphore), "vkCreateSemaphore");
        }

        VkPipelineStageFlags decodeWriteStage() const {
            return fragmentPath ? VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT : VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT;
        }

        VkAccessFlags decodeWriteAccess() const {
            return fragmentPath ? VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT : VK_ACCESS_SHADER_WRITE_BIT;
        }

        void planeBarrier(VkCommandBuffer cmd, VkPipelineStageFlags srcStage, VkAccessFlags srcAccess, VkPipelineStageFlags dstStage,
                          VkAccessFlags dstAccess, VkImageLayout oldLayout) {
            VkImageMemoryBarrier barriers[3] = {};
            for (int i = 0; i < 3; ++i) {
                barriers[i].sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER;
                barriers[i].srcAccessMask = srcAccess;
                barriers[i].dstAccessMask = dstAccess;
                barriers[i].oldLayout = oldLayout;
                barriers[i].newLayout = VK_IMAGE_LAYOUT_GENERAL;
                barriers[i].srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
                barriers[i].dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
                barriers[i].image = planes[i].image;
                barriers[i].subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
            }
            vk.CmdPipelineBarrier(cmd, srcStage, dstStage, 0, 0, nullptr, 0, nullptr, 3, barriers);
        }

        bool recordAndSubmitDecode(bool withFence) {
            vk.ResetCommandBuffer(decodeCommandBuffer, 0);
            VkCommandBufferBeginInfo beginInfo = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
            beginInfo.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
            if (!check(vk.BeginCommandBuffer(decodeCommandBuffer, &beginInfo), "vkBeginCommandBuffer(decode)")) {
                return false;
            }
            if (queryPool != VK_NULL_HANDLE) {
                vk.CmdResetQueryPool(decodeCommandBuffer, queryPool, 0, QUERY_COUNT);
                vk.CmdWriteTimestamp(decodeCommandBuffer, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, queryPool, 0);
            }
            planeBarrier(decodeCommandBuffer, VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT | decodeWriteStage(), decodeWriteAccess(),
                         decodeWriteStage(), decodeWriteAccess(),
                         planesInitialized ? VK_IMAGE_LAYOUT_GENERAL : VK_IMAGE_LAYOUT_UNDEFINED);

            pyrowave_gpu_buffers buffers = {};
            for (int i = 0; i < 3; ++i) {
                auto &view = buffers.planes[i];
                view.image = planes[i].image;
                view.width = planes[i].width;
                view.height = planes[i].height;
                view.image_format = VK_FORMAT_R8_UNORM;
                view.view_format = VK_FORMAT_R8_UNORM;
                view.aspect = VK_IMAGE_ASPECT_COLOR_BIT;
                view.swizzle = VK_COMPONENT_SWIZZLE_IDENTITY;
                view.layout = VK_IMAGE_LAYOUT_GENERAL;
            }
            pyrowave_device_set_command_buffer(pyroDevice, decodeCommandBuffer);
            const auto decoded = pyrowave_decoder_decode_gpu_buffer(decoder, nullptr, nullptr, &buffers);
            pyrowave_device_set_command_buffer(pyroDevice, VK_NULL_HANDLE);
            if (decoded != PYROWAVE_SUCCESS) {
                LOGE("pyrowave_decoder_decode_gpu_buffer failed: %d", decoded);
                noteLibraryLoss();
                vk.EndCommandBuffer(decodeCommandBuffer);
                return false;
            }
            planesInitialized = true;
            if (queryPool != VK_NULL_HANDLE) {
                vk.CmdWriteTimestamp(decodeCommandBuffer, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, queryPool, 1);
            }
            if (withFence && headless && offscreenFramebuffer != VK_NULL_HANDLE) {
                recordOffscreenConversion(decodeCommandBuffer);
            }
            if (queryPool != VK_NULL_HANDLE) {
                if (withFence) {
                    vk.CmdWriteTimestamp(decodeCommandBuffer, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, queryPool, 2);
                }
            }
            if (!check(vk.EndCommandBuffer(decodeCommandBuffer), "vkEndCommandBuffer(decode)")) {
                return false;
            }
            VkSubmitInfo decodeSubmit = {VK_STRUCTURE_TYPE_SUBMIT_INFO};
            decodeSubmit.commandBufferCount = 1;
            decodeSubmit.pCommandBuffers = &decodeCommandBuffer;
            if (withFence ? !submitWithFence(1, &decodeSubmit, "vkQueueSubmit(decode)")
                          : !check(vk.QueueSubmit(queue, 1, &decodeSubmit, VK_NULL_HANDLE), "vkQueueSubmit(decode)")) {
                return false;
            }
            queriesPending = withFence && queryPool != VK_NULL_HANDLE;
            return true;
        }

        void recordOffscreenConversion(VkCommandBuffer cmd) {
            planeBarrier(cmd, decodeWriteStage(), decodeWriteAccess(), VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT,
                         VK_ACCESS_SHADER_READ_BIT, VK_IMAGE_LAYOUT_GENERAL);
            const VkExtent2D extent = {width, height};
            VkClearValue clear = {};
            clear.color = {{0.0f, 0.0f, 0.0f, 1.0f}};
            VkRenderPassBeginInfo rpBegin = {VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO};
            rpBegin.renderPass = renderPass;
            rpBegin.framebuffer = offscreenFramebuffer;
            rpBegin.renderArea = {{0, 0}, extent};
            rpBegin.clearValueCount = 1;
            rpBegin.pClearValues = &clear;
            vk.CmdBeginRenderPass(cmd, &rpBegin, VK_SUBPASS_CONTENTS_INLINE);
            VkViewport viewport = {0.0f, 0.0f, float(width), float(height), 0.0f, 1.0f};
            VkRect2D scissor = {{0, 0}, extent};
            vk.CmdSetViewport(cmd, 0, 1, &viewport);
            vk.CmdSetScissor(cmd, 0, 1, &scissor);
            vk.CmdBindPipeline(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline);
            vk.CmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipelineLayout, 0, 1, &descriptorSet, 0, nullptr);
            vk.CmdDraw(cmd, 3, 1, 0, 0);
            vk.CmdEndRenderPass(cmd);
        }

        bool skipDraw() {
            return submitWithFence(0, nullptr, "vkQueueSubmit(fence)");
        }

        // A reset fence whose submit failed never signals; waiting on it would look like a hung GPU
        bool submitWithFence(uint32_t count, const VkSubmitInfo *submit, const char *what) {
            frameFenceSubmitted = check(vk.ResetFences(device, 1, &frameFence), "vkResetFences") &&
                                  check(vk.QueueSubmit(queue, count, submit, frameFence), what);
            return frameFenceSubmitted;
        }

        Present swapchainFailure() const {
            if (surfaceNotReady) return Present::NotShown;
            return surfaceGone ? Present::SurfaceLost : Present::Error;
        }

        Present present() {
            const uint64_t frameStart = nowUs();

            if (!waitFrameFence("frame fence")) {
                return Present::Error;
            }
            const uint64_t afterFence = nowUs();
            readTimestamps();

            if (!recordAndSubmitDecode(false)) {
                return Present::Error;
            }

            uint32_t imageIndex = 0;
            const uint64_t beforeAcquire = nowUs();
            auto acquired = vk.AcquireNextImageKHR(device, swapchain, ACQUIRE_TIMEOUT_NS, acquireSemaphore,
                                                   VK_NULL_HANDLE, &imageIndex);
            const uint64_t afterAcquire = nowUs();
            if (acquired == VK_ERROR_OUT_OF_DATE_KHR) {
                return recreateSwapchain() ? Present::NotShown : swapchainFailure();
            }
            if (acquired == VK_TIMEOUT || acquired == VK_NOT_READY) {
                return skipDraw() ? Present::NotShown : Present::Error;
            }
            if (acquired == VK_ERROR_SURFACE_LOST_KHR) {
                return Present::SurfaceLost;
            }
            if (acquired != VK_SUCCESS && acquired != VK_SUBOPTIMAL_KHR) {
                check(acquired, "vkAcquireNextImageKHR");
                return Present::Error;
            }
            if (imageIndex >= framebuffers.size() || imageIndex >= renderDone.size()) {
                LOGE("Swapchain image %u has no framebuffer (%zu)", imageIndex, framebuffers.size());
                return Present::Error;
            }

            VkCommandBufferBeginInfo beginInfo = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
            beginInfo.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
            vk.ResetCommandBuffer(commandBuffer, 0);
            if (!check(vk.BeginCommandBuffer(commandBuffer, &beginInfo), "vkBeginCommandBuffer")) {
                return Present::Error;
            }
            planeBarrier(commandBuffer, decodeWriteStage(), decodeWriteAccess(),
                         VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT, VK_ACCESS_SHADER_READ_BIT, VK_IMAGE_LAYOUT_GENERAL);

            VkClearValue clear = {};
            clear.color = {{0.0f, 0.0f, 0.0f, 1.0f}};
            VkRenderPassBeginInfo rpBegin = {VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO};
            rpBegin.renderPass = renderPass;
            rpBegin.framebuffer = framebuffers[imageIndex];
            rpBegin.renderArea = {{0, 0}, swapchainExtent};
            rpBegin.clearValueCount = 1;
            rpBegin.pClearValues = &clear;
            vk.CmdBeginRenderPass(commandBuffer, &rpBegin, VK_SUBPASS_CONTENTS_INLINE);

            const float scale = std::min(float(swapchainExtent.width) / float(width),
                                         float(swapchainExtent.height) / float(height));
            VkViewport viewport = {};
            viewport.width = float(width) * scale;
            viewport.height = float(height) * scale;
            viewport.x = (float(swapchainExtent.width) - viewport.width) / 2.0f;
            viewport.y = (float(swapchainExtent.height) - viewport.height) / 2.0f;
            viewport.maxDepth = 1.0f;
            VkRect2D scissor = {{0, 0}, swapchainExtent};
            vk.CmdSetViewport(commandBuffer, 0, 1, &viewport);
            vk.CmdSetScissor(commandBuffer, 0, 1, &scissor);
            vk.CmdBindPipeline(commandBuffer, VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline);
            vk.CmdBindDescriptorSets(commandBuffer, VK_PIPELINE_BIND_POINT_GRAPHICS, pipelineLayout, 0, 1,
                                     &descriptorSet, 0, nullptr);
            vk.CmdDraw(commandBuffer, 3, 1, 0, 0);
            vk.CmdEndRenderPass(commandBuffer);
            if (queryPool != VK_NULL_HANDLE) {
                vk.CmdWriteTimestamp(commandBuffer, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, queryPool, 2);
            }
            if (!check(vk.EndCommandBuffer(commandBuffer), "vkEndCommandBuffer")) {
                return Present::Error;
            }

            const VkPipelineStageFlags waitStage = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
            VkSubmitInfo submitInfo = {VK_STRUCTURE_TYPE_SUBMIT_INFO};
            submitInfo.waitSemaphoreCount = 1;
            submitInfo.pWaitSemaphores = &acquireSemaphore;
            submitInfo.pWaitDstStageMask = &waitStage;
            submitInfo.commandBufferCount = 1;
            submitInfo.pCommandBuffers = &commandBuffer;
            submitInfo.signalSemaphoreCount = 1;
            submitInfo.pSignalSemaphores = &renderDone[imageIndex];
            if (!submitWithFence(1, &submitInfo, "vkQueueSubmit")) {
                return Present::Error;
            }
            queriesPending = queryPool != VK_NULL_HANDLE;

            VkPresentInfoKHR presentInfo = {VK_STRUCTURE_TYPE_PRESENT_INFO_KHR};
            presentInfo.waitSemaphoreCount = 1;
            presentInfo.pWaitSemaphores = &renderDone[imageIndex];
            presentInfo.swapchainCount = 1;
            presentInfo.pSwapchains = &swapchain;
            presentInfo.pImageIndices = &imageIndex;
            const auto presented = vk.QueuePresentKHR(queue, &presentInfo);
            const uint64_t frameEnd = nowUs();

            stats.frames++;
            stats.fenceWaitUs += afterFence - frameStart;
            stats.acquireWaitUs += afterAcquire - beforeAcquire;
            stats.presentUs += frameEnd - afterAcquire;
            logStatsIfDue(frameEnd);

            if (presented == VK_ERROR_OUT_OF_DATE_KHR) {
                return recreateSwapchain() ? Present::Shown : swapchainFailure();
            }
            if ((presented == VK_SUBOPTIMAL_KHR || acquired == VK_SUBOPTIMAL_KHR) && surfaceSizeChanged(frameEnd)) {
                return recreateSwapchain() ? Present::Shown : swapchainFailure();
            }
            if (presented == VK_SUBOPTIMAL_KHR || presented == VK_SUCCESS) {
                return Present::Shown;
            }
            if (presented == VK_ERROR_SURFACE_LOST_KHR) {
                return Present::SurfaceLost;
            }
            check(presented, "vkQueuePresentKHR");
            return Present::Error;
        }

        void destroy() {
            const bool lostBefore = deviceLost;
            noteLibraryLoss();
            // A queue that didn't drain may still be busy: treat it as lost. With no device
            // there is nothing to leak.
            bool lost = device != VK_NULL_HANDLE &&
                        (deviceLost || (frameFence != VK_NULL_HANDLE && !drainQueue()));
            if (device != VK_NULL_HANDLE && PyroTeardown::planTeardown(lost, false).waitIdle) {
                check(vk.DeviceWaitIdle(device), "vkDeviceWaitIdle");
                lost = deviceLost;
            }
            if (lost && !lostBefore) {
                // No stream error follows, so nothing else shows that this keeps happening
                static std::atomic<int> count{0};
                LOGE("pyrowave_device_lost at stop: %d in this process", ++count);
            }
            const auto plan = PyroTeardown::planTeardown(
                lost, pyroDevice != nullptr && pyrowave_device_is_lost(pyroDevice));
            if (decoder != nullptr && plan.destroyLibrary) {
                pyrowave_decoder_destroy(decoder);
            }
            decoder = nullptr;
            if (pyroDevice != nullptr && plan.destroyLibrary) {
                pyrowave_device_destroy(pyroDevice);
            }
            pyroDevice = nullptr;
            if (device != VK_NULL_HANDLE && plan.destroyChildren) {
                destroySwapchainResources();
            }
            if (swapchain != VK_NULL_HANDLE && plan.destroySwapchain) {
                vk.DestroySwapchainKHR(device, swapchain, nullptr);
                swapchain = VK_NULL_HANDLE;
            }
            if (device != VK_NULL_HANDLE && plan.destroyChildren) {
                if (acquireSemaphore != VK_NULL_HANDLE) vk.DestroySemaphore(device, acquireSemaphore, nullptr);
                if (frameFence != VK_NULL_HANDLE) vk.DestroyFence(device, frameFence, nullptr);
                if (queryPool != VK_NULL_HANDLE) vk.DestroyQueryPool(device, queryPool, nullptr);
                if (commandPool != VK_NULL_HANDLE) vk.DestroyCommandPool(device, commandPool, nullptr);
                if (offscreenFramebuffer != VK_NULL_HANDLE) vk.DestroyFramebuffer(device, offscreenFramebuffer, nullptr);
                if (offscreenView != VK_NULL_HANDLE) vk.DestroyImageView(device, offscreenView, nullptr);
                if (offscreenImage != VK_NULL_HANDLE) vk.DestroyImage(device, offscreenImage, nullptr);
                if (offscreenMemory != VK_NULL_HANDLE) vk.FreeMemory(device, offscreenMemory, nullptr);
                if (pipeline != VK_NULL_HANDLE) vk.DestroyPipeline(device, pipeline, nullptr);
                if (descriptorPool != VK_NULL_HANDLE) vk.DestroyDescriptorPool(device, descriptorPool, nullptr);
                if (pipelineLayout != VK_NULL_HANDLE) vk.DestroyPipelineLayout(device, pipelineLayout, nullptr);
                if (setLayout != VK_NULL_HANDLE) vk.DestroyDescriptorSetLayout(device, setLayout, nullptr);
                if (sampler != VK_NULL_HANDLE) vk.DestroySampler(device, sampler, nullptr);
                if (renderPass != VK_NULL_HANDLE) vk.DestroyRenderPass(device, renderPass, nullptr);
                for (auto &plane : planes) {
                    if (plane.view != VK_NULL_HANDLE) vk.DestroyImageView(device, plane.view, nullptr);
                    if (plane.image != VK_NULL_HANDLE) vk.DestroyImage(device, plane.image, nullptr);
                    if (plane.memory != VK_NULL_HANDLE) vk.FreeMemory(device, plane.memory, nullptr);
                }
            }
            if (device != VK_NULL_HANDLE && plan.destroyDevice) {
                vk.DestroyDevice(device, nullptr);
            }
            device = VK_NULL_HANDLE;
            if (instance != VK_NULL_HANDLE) {
                if (surface != VK_NULL_HANDLE) vk.DestroySurfaceKHR(instance, surface, nullptr);
                if (plan.destroyDevice) {
                    vk.DestroyInstance(instance, nullptr);
                } else {
                    // A leaked device needs its instance and the loader: ~VulkanLoader must not close it
                    vk.library = nullptr;
                }
                instance = VK_NULL_HANDLE;
            }
            if (window != nullptr) {
                ANativeWindow_release(window);
                window = nullptr;
            }
        }

        VulkanLoader vk;
        ANativeWindow *window = nullptr;
        bool headless = false;
        uint32_t width = 0;
        uint32_t height = 0;
        bool chroma444 = false;
        PyroWaveFraming::StreamGeometry geometry = {0, 0, false};
        std::vector<PyroWaveFraming::Segment> segments;
        PyroWaveFraming::Frame parsed;
        uint32_t dropsLogged = 0;
        char chosenName[VK_MAX_PHYSICAL_DEVICE_NAME_SIZE] = {};
        uint32_t chosenUsedVersion = 0;
        bool dead = false;
        bool deviceLost = false;
        bool frameFenceSubmitted = true;  // created signalled
        int32_t deadStatus = PV_PYRO_ERROR;
        bool surfaceGone = false;
        bool surfaceNotReady = false;

        VkApplicationInfo appInfo = {};
        VkInstanceCreateInfo instanceInfo = {};
        float queuePriority = 1.0f;
        VkDeviceQueueCreateInfo queueInfo = {};
        PyroVulkanDevice::Chain deviceChain;
        VkDeviceCreateInfo deviceInfo = {};
        bool forcedVk11 = false;

        VkInstance instance = VK_NULL_HANDLE;
        VkSurfaceKHR surface = VK_NULL_HANDLE;
        VkPhysicalDevice physicalDevice = VK_NULL_HANDLE;
        uint32_t queueFamily = 0;
        VkDevice device = VK_NULL_HANDLE;
        VkQueue queue = VK_NULL_HANDLE;

        pyrowave_device pyroDevice = nullptr;
        pyrowave_decoder decoder = nullptr;
        Plane planes[3];
        bool planesInitialized = false;
        bool fragmentPath = false;
        bool hintFragment = false;
        bool fp32Wavelets = false;
        int requestedPath = PATH_HINT;
        bool allowPathOverride = false;
        std::string unmetPath;
        uint64_t lastSizeCheckUs = 0;

        VkFormat swapchainFormat = VK_FORMAT_UNDEFINED;
        VkColorSpaceKHR swapchainColorSpace = VK_COLOR_SPACE_SRGB_NONLINEAR_KHR;
        VkPresentModeKHR presentMode = VK_PRESENT_MODE_FIFO_KHR;
        VkSwapchainKHR swapchain = VK_NULL_HANDLE;
        VkExtent2D swapchainExtent = {};
        std::vector<VkImage> swapchainImages;
        std::vector<VkImageView> swapchainViews;
        std::vector<VkFramebuffer> framebuffers;
        std::vector<VkSemaphore> renderDone;

        VkRenderPass renderPass = VK_NULL_HANDLE;
        VkSampler sampler = VK_NULL_HANDLE;
        VkDescriptorSetLayout setLayout = VK_NULL_HANDLE;
        VkPipelineLayout pipelineLayout = VK_NULL_HANDLE;
        VkDescriptorPool descriptorPool = VK_NULL_HANDLE;
        VkDescriptorSet descriptorSet = VK_NULL_HANDLE;
        VkPipeline pipeline = VK_NULL_HANDLE;
        VkImage offscreenImage = VK_NULL_HANDLE;
        VkDeviceMemory offscreenMemory = VK_NULL_HANDLE;
        VkImageView offscreenView = VK_NULL_HANDLE;
        VkFramebuffer offscreenFramebuffer = VK_NULL_HANDLE;

        VkCommandPool commandPool = VK_NULL_HANDLE;
        VkCommandBuffer commandBuffer = VK_NULL_HANDLE;
        VkFence frameFence = VK_NULL_HANDLE;
        VkSemaphore acquireSemaphore = VK_NULL_HANDLE;

        static constexpr uint32_t QUERY_COUNT = 3;
        static constexpr uint64_t STATS_INTERVAL_US = 5'000'000;
        VkCommandBuffer decodeCommandBuffer = VK_NULL_HANDLE;
        VkQueryPool queryPool = VK_NULL_HANDLE;
        bool timestampsSupported = false;
        uint64_t timestampMask = ~uint64_t(0);
        int frameRateHz = 60;

        bool queriesPending = false;
        float timestampPeriodNs = 1.0f;

        uint32_t lastGpuDecodeUs = 0;
        uint32_t lastGpuSubmitUs = 0;
        bool lastTimesFromGpu = false;

        struct {
            uint64_t startUs = 0;
            uint32_t frames = 0;
            uint64_t gpuDecodeUs = 0;
            uint64_t gpuDrawUs = 0;
            uint32_t gpuSamples = 0;
            uint64_t fenceWaitUs = 0;
            uint64_t acquireWaitUs = 0;
            uint64_t presentUs = 0;
        } stats;

        void readTimestamps() {
            if (!queriesPending) {
                return;
            }
            queriesPending = false;
            uint64_t ticks[QUERY_COUNT] = {};
            lastGpuDecodeUs = 0;
            lastGpuSubmitUs = 0;
            if (vk.GetQueryPoolResults(device, queryPool, 0, QUERY_COUNT, sizeof(ticks), ticks, sizeof(uint64_t),
                                       VK_QUERY_RESULT_64_BIT) != VK_SUCCESS) {
                return;
            }
            const auto toUs = [this](uint64_t later, uint64_t earlier) {
                return uint64_t(double((later - earlier) & timestampMask) * timestampPeriodNs / 1000.0);
            };
            lastGpuDecodeUs = uint32_t(toUs(ticks[1], ticks[0]));
            lastGpuSubmitUs = uint32_t(toUs(ticks[2], ticks[0]));
            stats.gpuDecodeUs += lastGpuDecodeUs;
            stats.gpuDrawUs += toUs(ticks[2], ticks[1]);
            stats.gpuSamples++;
        }

        void logStatsIfDue(uint64_t now) {
            if (stats.startUs == 0) {
                stats.startUs = now;
                return;
            }
            if (now - stats.startUs < STATS_INTERVAL_US || stats.frames == 0) {
                return;
            }
            const double seconds = double(now - stats.startUs) / 1e6;
            const double gpuFrames = stats.gpuSamples ? double(stats.gpuSamples) : 1.0;
            LOGI("%.1f fps: GPU decode %.2f ms, GPU draw %.2f ms, wait previous frame %.2f ms, "
                 "wait swapchain image %.2f ms, submit+present %.2f ms (%s)",
                 stats.frames / seconds, stats.gpuDecodeUs / gpuFrames / 1000.0, stats.gpuDrawUs / gpuFrames / 1000.0,
                 stats.fenceWaitUs / double(stats.frames) / 1000.0, stats.acquireWaitUs / double(stats.frames) / 1000.0,
                 stats.presentUs / double(stats.frames) / 1000.0, presentModeName(presentMode));
            stats = {};
            stats.startUs = now;

            pyrowave_device_report_performance_stats(pyroDevice, [](void *, const char *msg) {
                LOGI("PyroWave pass: %s", msg);
            }, nullptr, true);
        }
    };

    void sinkSubmit(void *ctx, const PV_PYRO_FRAME *frame, PV_PYRO_RESULT *result) {
        auto *renderer = static_cast<Renderer *>(ctx);
        if (renderer == nullptr || frame == nullptr || result == nullptr) {
            if (result != nullptr) result->status = PV_PYRO_ERROR;
            return;
        }
        renderer->submit(*frame, *result);
    }

    std::string probeDevices() {
        std::string out;
        uint32_t major = 0, minor = 0, patch = 0;
        pyrowave_get_api_version(&major, &minor, &patch);
        char line[128];
        snprintf(line, sizeof(line), "pyrowaveApi=%u.%u.%u\n", major, minor, patch);
        out += line;
        VulkanLoader vk;
        if (!vk.loadGlobal()) {
            return out + "loaderVersion=0\n";
        }
        uint32_t loaderVersion = 0;
        vk.EnumerateInstanceVersion(&loaderVersion);
        snprintf(line, sizeof(line), "loaderVersion=%u\n", loaderVersion);
        out += line;
        if (loaderVersion < VK_API_VERSION_1_1) {
            return out;
        }

        VkApplicationInfo appInfo = {VK_STRUCTURE_TYPE_APPLICATION_INFO};
        appInfo.pApplicationName = "Pyrovision probe";
        const bool forced = forceVk11();
        appInfo.apiVersion = PyroDeviceRules::instanceVersion(loaderVersion, forced);
        snprintf(line, sizeof(line), "instanceApiVersion=%u\nforcedVk11=%d\n", appInfo.apiVersion, forced ? 1 : 0);
        out += line;
        VkInstanceCreateInfo instanceInfo = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
        instanceInfo.pApplicationInfo = &appInfo;
        VkInstance instance = VK_NULL_HANDLE;
        if (vk.CreateInstance(&instanceInfo, nullptr, &instance) != VK_SUCCESS) {
            return out;
        }
        vk.loadInstance(instance, false);
        uint32_t count = 0;
        if (vk.EnumeratePhysicalDevices != nullptr) {
            vk.EnumeratePhysicalDevices(instance, &count, nullptr);
        }
        std::vector<VkPhysicalDevice> devices(count);
        if (count > 0) {
            vk.EnumeratePhysicalDevices(instance, &count, devices.data());
        }
        for (uint32_t i = 0; i < count; i++) {
            auto info = PyroVulkanDevice::query(deviceQueryFunctions(vk), devices[i], appInfo.apiVersion);
            PyroDeviceRules::appendDump(out, int(i), info);
            auto why = info.unmet();
            LOGI("%s (Vulkan %u.%u, used as %u.%u): %s", info.name, VK_API_VERSION_MAJOR(info.facts.apiVersion),
                 VK_API_VERSION_MINOR(info.facts.apiVersion), VK_API_VERSION_MAJOR(info.facts.usedVersion),
                 VK_API_VERSION_MINOR(info.facts.usedVersion), why.empty() ? "can decode PyroWave" : why.c_str());
        }
        if (vk.DestroyInstance != nullptr) {
            vk.DestroyInstance(instance, nullptr);
        }
        return out;
    }

    void fillTestImage(std::vector<uint8_t> planesOut[3], int w, int h) {
        planesOut[0].resize(size_t(w) * h);
        planesOut[1].resize(size_t(w / 2) * (h / 2));
        planesOut[2].resize(size_t(w / 2) * (h / 2));
        for (int y = 0; y < h; y++) {
            for (int x = 0; x < w; x++) {
                const int checker = ((x / 16) ^ (y / 16)) & 1 ? 40 : 0;
                planesOut[0][size_t(y) * w + x] = uint8_t(16 + (x * 180 / w + checker) % 220);
            }
        }
        for (int y = 0; y < h / 2; y++) {
            for (int x = 0; x < w / 2; x++) {
                planesOut[1][size_t(y) * (w / 2) + x] = uint8_t(64 + x * 128 / (w / 2));
                planesOut[2][size_t(y) * (w / 2) + x] = uint8_t(64 + y * 128 / (h / 2));
            }
        }
    }

    double psnr(const std::vector<uint8_t> &a, const std::vector<uint8_t> &b) {
        if (a.size() != b.size() || a.empty()) return 0.0;
        double se = 0.0;
        for (size_t i = 0; i < a.size(); i++) {
            const double d = double(a[i]) - double(b[i]);
            se += d * d;
        }
        const double mse = se / double(a.size());
        return mse <= 1e-9 ? 99.0 : 10.0 * std::log10(255.0 * 255.0 / mse);
    }

    void appendPath(std::string &out, const Renderer &r) {
        if (r.pathKnown()) {
            out += "hint=";
            out += pathName(r.hintsFragmentPath());
            out += "\npath=";
            out += pathName(r.usesFragmentPath());
            out += "\n";
        }
        if (!r.pathUnmet().empty()) {
            out += "unmet=" + r.pathUnmet() + "\n";
        }
    }

    std::string selfTest(int w, int h, int iterations, int path) {
        std::string out;
        char line[160];
        auto renderer = std::make_unique<Renderer>();
        if (!renderer->create(nullptr, w, h, 60, false, path, false)) {
            appendPath(out, *renderer);
            return out + "ok=0\nerror=renderer setup failed\n";
        }
        snprintf(line, sizeof(line), "device=%s\nfragmentPath=%d\n", renderer->deviceName(), renderer->usesFragmentPath());
        out += line;
        snprintf(line, sizeof(line), "usedApiVersion=%u\n", renderer->usedApiVersion());
        out += line;
        appendPath(out, *renderer);

        std::vector<uint8_t> source[3];
        fillTestImage(source, w, h);
        std::vector<uint8_t> bitstream;
        pyrowave_encoder encoder = nullptr;
        pyrowave_encoder_create_info encInfo = {renderer->pyroDeviceHandle(), w, h, PYROWAVE_CHROMA_SUBSAMPLING_420};
        if (pyrowave_encoder_create(&encInfo, &encoder) == PYROWAVE_SUCCESS) {
            pyrowave_cpu_buffer in = {};
            for (int i = 0; i < 3; i++) {
                in.data[i] = source[i].data();
                in.row_stride_in_bytes[i] = size_t(i == 0 ? w : w / 2);
                in.plane_size_in_bytes[i] = source[i].size();
            }
            in.width = w;
            in.height = h;
            in.format = PYROWAVE_CPU_BUFFER_FORMAT_YUV420P;
            pyrowave_rate_control rate = {size_t(w) * h * 3 / 20};
            size_t packets = 0;
            if (pyrowave_encoder_encode_cpu_synchronous(encoder, &in, &rate) == PYROWAVE_SUCCESS &&
                pyrowave_encoder_compute_num_packets(encoder, size_t(1) << 30, &packets) == PYROWAVE_SUCCESS && packets > 0) {
                std::vector<pyrowave_packet> list(packets);
                bitstream.resize(rate.maximum_bitstream_size + 4096);
                size_t written = 0;
                if (pyrowave_encoder_packetize(encoder, list.data(), size_t(1) << 30, &written, bitstream.data(),
                                               bitstream.size()) == PYROWAVE_SUCCESS && written == 1) {
                    bitstream.resize(list[0].offset + list[0].size);
                    if (list[0].offset != 0) {
                        bitstream.erase(bitstream.begin(), bitstream.begin() + long(list[0].offset));
                    }
                } else {
                    bitstream.clear();
                }
            }
            pyrowave_encoder_destroy(encoder);
        }
        const bool encoded = !bitstream.empty();
        if (bitstream.empty()) {
            uint32_t w0 = 0x80000000u | (uint32_t(h - 1) << 14) | uint32_t(w - 1);
            uint32_t w1 = 0;
            bitstream.resize(8);
            std::memcpy(bitstream.data(), &w0, 4);
            std::memcpy(bitstream.data() + 4, &w1, 4);
        }
        snprintf(line, sizeof(line), "encoder=%d\nframeBytes=%zu\n", encoded ? 1 : 0, bitstream.size());
        out += line;

        if (!renderer->createOffscreenTarget()) {
            return out + "ok=0\nerror=conversion pass setup failed\n";
        }
        for (int i = 0; i < PyroTiming::kBuildDecodes; i++) {
            if (renderer->decodeTimed(bitstream.data(), bitstream.size()) < 0) {
                return out + "ok=0\nerror=" + renderer->decodeError("decode failed") + "\n";
            }
        }
        const auto monotonicNs = [] {
            timespec ts;
            clock_gettime(CLOCK_MONOTONIC, &ts);
            return int64_t(ts.tv_sec) * 1'000'000'000 + int64_t(ts.tv_nsec);
        };
        const auto sleepUntilNs = [](int64_t atNs) {
            const timespec at = {time_t(atNs / 1'000'000'000), long(atNs % 1'000'000'000)};
            while (clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &at, nullptr) == EINTR) {}
        };
        sleepUntilNs(monotonicNs() + PyroTiming::kIdleNs);
        std::vector<int64_t> decodeUs, submitUs;
        bool allGpuTimes = true;
        const PyroTiming::PacedRun run = PyroTiming::runPaced(
            PyroTiming::kWarmUp, iterations, monotonicNs, sleepUntilNs,
            [&](bool timed) {
                int64_t submit = -1;
                const int64_t us = renderer->decodeTimed(bitstream.data(), bitstream.size(), &submit);
                if (us < 0) return false;
                if (timed) {
                    decodeUs.push_back(us);
                    submitUs.push_back(submit);
                    allGpuTimes = allGpuTimes && renderer->lastTimesWereGpu();
                }
                return true;
            });
        if (!run.ok) {
            return out + "ok=0\nerror=" + renderer->decodeError("decode failed") + "\n";
        }
        const PyroTiming::Summary decode = PyroTiming::summarize(decodeUs);
        const PyroTiming::Summary submit = PyroTiming::summarize(submitUs);
        snprintf(line, sizeof(line), "decodeMedianUs=%lld\ndecodeP95Us=%lld\nsubmitMedianUs=%lld\nsubmitP95Us=%lld\n",
                 (long long) decode.median, (long long) decode.p95, (long long) submit.median, (long long) submit.p95);
        out += line;
        snprintf(line, sizeof(line), "timedDecodes=%d\nwarmUpDecodes=%d\ncapped=%d\nskippedTicks=%lld\ngpuTimestamps=%d\n",
                 run.timed, run.warmUps, run.capped ? 1 : 0, (long long) run.skippedTicks, allGpuTimes ? 1 : 0);
        out += line;
        LOGI("PyroWave self-test %dx%d on the %s path (decode, then the conversion pass; paced 60 fps, %d warm-up, "
             "%d timed%s, %lld ticks skipped): decode median %lld p95 %lld us, whole submission median %lld p95 %lld us%s",
             w, h, pathName(renderer->usesFragmentPath()), run.warmUps, run.timed, run.capped ? " (time budget reached)" : "",
             (long long) run.skippedTicks, (long long) decode.median, (long long) decode.p95, (long long) submit.median,
             (long long) submit.p95, allGpuTimes ? "" : " (no GPU timestamps: wall times)");

        if (encoded) {
            std::vector<uint8_t> decoded[3] = {std::vector<uint8_t>(source[0].size()),
                                               std::vector<uint8_t>(source[1].size()),
                                               std::vector<uint8_t>(source[2].size())};
            pyrowave_cpu_buffer outBuf = {};
            for (int i = 0; i < 3; i++) {
                outBuf.data[i] = decoded[i].data();
                outBuf.row_stride_in_bytes[i] = size_t(i == 0 ? w : w / 2);
                outBuf.plane_size_in_bytes[i] = decoded[i].size();
            }
            outBuf.width = w;
            outBuf.height = h;
            outBuf.format = PYROWAVE_CPU_BUFFER_FORMAT_YUV420P;
            auto dec = renderer->decoderHandle();
            pyrowave_decoder_clear(dec);
            const bool pushed = pyrowave_decoder_push_packet(dec, bitstream.data(), bitstream.size()) == PYROWAVE_SUCCESS &&
                                pyrowave_decoder_decode_is_ready(dec, false);
            if (!pushed || pyrowave_decoder_decode_cpu_buffer_synchronous(dec, &outBuf) != PYROWAVE_SUCCESS) {
                return out + "ok=0\nerror=" + renderer->decodeError("round trip decode failed") + "\n";
            }
            snprintf(line, sizeof(line), "roundTripPsnrY=%.1f\n", psnr(source[0], decoded[0]));
            out += line;
        }
        return out + "ok=1\n";
    }

    struct ReferenceDecode {
        bool ok = false;
        bool badReference = false;
        std::string error;
        std::vector<uint8_t> planes[3];
    };

    ReferenceDecode decodeReference(int path, std::string &out) {
        using namespace PyroReference;
        ReferenceDecode d;
        auto renderer = std::make_unique<Renderer>();
        if (!renderer->create(nullptr, kWidth, kHeight, 60, false, path, false)) {
            appendPath(out, *renderer);
            d.error = "renderer setup failed";
            return d;
        }
        if (path == PATH_HINT) {
            out += "device=";
            out += renderer->deviceName();
            out += "\n";
        }
        appendPath(out, *renderer);
        auto dec = renderer->decoderHandle();
        pyrowave_decoder_clear(dec);
        if (pyrowave_decoder_push_packet(dec, kBitstreamWords, kBitstreamBytes) != PYROWAVE_SUCCESS ||
            !pyrowave_decoder_decode_is_ready(dec, false)) {
            d.badReference = true;
            d.error = "the decoder refused the reference bitstream";
            return d;
        }
        pyrowave_cpu_buffer buf = {};
        for (int i = 0; i < 3; i++) {
            const int pw = planeWidth(i, kWidth), ph = planeHeight(i, kHeight);
            d.planes[i].assign(size_t(pw) * size_t(ph), 0x5a);
            buf.data[i] = d.planes[i].data();
            buf.row_stride_in_bytes[i] = size_t(pw);
            buf.plane_size_in_bytes[i] = d.planes[i].size();
        }
        buf.width = kWidth;
        buf.height = kHeight;
        buf.format = PYROWAVE_CPU_BUFFER_FORMAT_YUV420P;
        if (pyrowave_decoder_decode_cpu_buffer_synchronous(dec, &buf) != PYROWAVE_SUCCESS) {
            d.error = renderer->decodeError("reference decode failed");
            return d;
        }
        d.ok = true;
        return d;
    }

    std::string checkReference(int path, int comparePath) {
        using namespace PyroReference;
        if (!kHaveReference) {
            return "reference=placeholder\nok=0\nerror=no reference frame in this build\n";
        }
        std::string out = "reference=1\n";
        std::vector<uint8_t> source[3];
        generate(source);
        ReferenceDecode a = decodeReference(path, out);
        if (!a.ok) {
            if (a.badReference) out += "reference=bad\n";
            return out + "ok=0\nerror=" + a.error + "\n";
        }
        const size_t at = out.rfind("path=");
        const std::string name = at == std::string::npos ? "unknown" : out.substr(at + 5, out.find('\n', at) - at - 5);
        const Scores s = score(a.planes, source, kWidth, kHeight);
        const Judgement j = judge(s, kSource);
        appendScores(out, (name + ".src").c_str(), s);
        appendJudgement(out, (name + ".src").c_str(), j);
        LOGI("PyroWave reference on the %s path: %s (margin %.2f dB)%s%s", name.c_str(), j.pass ? "correct" : "WRONG",
             j.marginDb, j.pass ? "" : ": ", j.fail.c_str());

        if (comparePath == PATH_COMPUTE || comparePath == PATH_FRAGMENT) {
            std::string other;
            ReferenceDecode b = decodeReference(comparePath, other);
            const size_t bt = other.rfind("path=");
            const std::string otherName = bt == std::string::npos ? "unknown" : other.substr(bt + 5, other.find('\n', bt) - bt - 5);
            if (!b.ok || otherName == name) {
                out += "agree.error=" + (b.ok ? std::string("the same path twice") : b.error) + "\n";
            } else {
                const Scores so = score(b.planes, source, kWidth, kHeight);
                const Judgement jo = judge(so, kSource);
                appendScores(out, (otherName + ".src").c_str(), so);
                appendJudgement(out, (otherName + ".src").c_str(), jo);
                const std::string near = sharedNearLevel(s, so, kSource, kNearLevelDb);
                if (!near.empty()) {
                    out += "src.nearLevel=1\nsrc.nearLevelChecks=" + near + "\n";
                    LOGW("PyroWave reference: both paths just below the same levels (%s): check the levels", near.c_str());
                }
                const Scores both = score(a.planes, b.planes, kWidth, kHeight);
                const Judgement ja = judge(both, kAgreement);
                appendScores(out, "agree", both);
                appendJudgement(out, "agree", ja);
                if (!ja.pass) {
                    const std::string &loser = j.marginDb < jo.marginDb ? name : otherName;
                    out += "agree.loser=" + loser + "\n";
                    LOGW("PyroWave paths disagree on the reference (%s); the %s path is further from the source",
                         ja.fail.c_str(), loser.c_str());
                }
            }
        }
        return out + "ok=1\n";
    }
}

extern "C" {

JNIEXPORT jstring JNICALL
Java_ca_pyrovision_tv_pyrowave_PyroWaveNative_nativeProbe(JNIEnv *env, jclass) {
    return env->NewStringUTF(probeDevices().c_str());
}

JNIEXPORT jstring JNICALL
Java_ca_pyrovision_tv_pyrowave_PyroWaveNative_nativeSelfTest(JNIEnv *env, jclass, jint width, jint height, jint iterations,
                                                           jint path) {
    if (width <= 0 || height <= 0 || (width & 1) || (height & 1) || iterations <= 0 || path < PATH_HINT ||
        path > PATH_FRAGMENT) {
        return env->NewStringUTF("ok=0\nerror=bad arguments\n");
    }
    return env->NewStringUTF(selfTest(width, height, iterations, path).c_str());
}

JNIEXPORT jstring JNICALL
Java_ca_pyrovision_tv_pyrowave_PyroWaveNative_nativeCheckReference(JNIEnv *env, jclass, jint path, jint comparePath) {
    if (path < PATH_HINT || path > PATH_FRAGMENT) {
        return env->NewStringUTF("ok=0\nerror=bad arguments\n");
    }
    return env->NewStringUTF(checkReference(path, comparePath).c_str());
}

JNIEXPORT jlong JNICALL
Java_ca_pyrovision_tv_pyrowave_PyroWaveNative_nativeCreate(JNIEnv *env, jclass, jobject surface,
                                                         jint width, jint height, jint frameRate,
                                                         jboolean chroma444, jint path) {
    if (surface == nullptr || width <= 0 || height <= 0 || (!chroma444 && ((width & 1) || (height & 1)))) {
        LOGE("PyroWave needs a surface and positive dimensions, even for 4:2:0 (%dx%d)", width, height);
        return 0;
    }
    ANativeWindow *window = ANativeWindow_fromSurface(env, surface);
    if (window == nullptr) {
        return 0;
    }
    auto renderer = std::make_unique<Renderer>();
    if (!renderer->create(window, width, height, frameRate, chroma444, path < PATH_HINT || path > PATH_FRAGMENT ? PATH_HINT : path,
                          true)) {
        return 0;
    }
    LOGI("PyroWave renderer ready for %dx%d %s", width, height, chroma444 ? "4:4:4" : "4:2:0");
    return reinterpret_cast<jlong>(renderer.release());
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_pyrowave_PyroWaveNative_nativeDecodePath(JNIEnv *, jclass, jlong handle) {
    auto *renderer = reinterpret_cast<Renderer *>(handle);
    return renderer != nullptr && renderer->usesFragmentPath() ? PATH_FRAGMENT : PATH_COMPUTE;
}

JNIEXPORT jint JNICALL
Java_ca_pyrovision_tv_pyrowave_PyroWaveNative_nativeDebugPathOverride(JNIEnv *, jclass) {
    char path[PROP_VALUE_MAX] = {};
    if (__system_property_get("debug.pyrowave.path", path) <= 0) return -1;
    if (strcmp(path, "compute") == 0) return PATH_COMPUTE;
    if (strcmp(path, "fragment") == 0) return PATH_FRAGMENT;
    return -1;
}

JNIEXPORT jlong JNICALL
Java_ca_pyrovision_tv_pyrowave_PyroWaveNative_nativeSink(JNIEnv *, jclass) {
    PvPyroSubmitFn fn = sinkSubmit;
    return reinterpret_cast<jlong>(fn);
}

JNIEXPORT void JNICALL
Java_ca_pyrovision_tv_pyrowave_PyroWaveNative_nativeDestroy(JNIEnv *, jclass, jlong handle) {
    delete reinterpret_cast<Renderer *>(handle);
}

}

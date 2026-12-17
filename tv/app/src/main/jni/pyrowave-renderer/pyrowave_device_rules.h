#pragma once

#include <cstdint>
#include <string>
#include <vector>

namespace PyroDeviceRules {

constexpr uint32_t version(uint32_t major, uint32_t minor) {
    return (major << 22) | (minor << 12);
}
constexpr uint32_t kVersion11 = version(1, 1);
constexpr uint32_t kVersion12 = version(1, 2);
constexpr uint32_t kVersion13 = version(1, 3);
constexpr uint32_t majorMinor(uint32_t v) {
    return v & ~uint32_t(0xFFF);
}

constexpr uint32_t kStageCompute = 0x20;
constexpr uint32_t kRequiredSubgroupOps = 0x3F;
constexpr uint32_t kMinTexelBufferElements = 16u * 1024u * 1024u;

constexpr const char *kExtSwapchain = "VK_KHR_swapchain";
constexpr const char *kExtSubgroupSizeControl = "VK_EXT_subgroup_size_control";
constexpr const char *kExtCreateRenderpass2 = "VK_KHR_create_renderpass2";
constexpr const char *kExt8BitStorage = "VK_KHR_8bit_storage";
constexpr const char *kExtFloat16Int8 = "VK_KHR_shader_float16_int8";
constexpr const char *kExtDriverProperties = "VK_KHR_driver_properties";

constexpr uint32_t instanceVersion(uint32_t loaderVersion, bool forceVk11) {
    return !forceVk11 && majorMinor(loaderVersion) >= kVersion13 ? kVersion13 : kVersion11;
}

constexpr uint32_t usedVersion(uint32_t instanceApiVersion, uint32_t deviceApiVersion) {
    return majorMinor(instanceApiVersion < deviceApiVersion ? instanceApiVersion : deviceApiVersion);
}

struct Facts {
    uint32_t apiVersion = 0;
    uint32_t usedVersion = 0;
    bool shaderInt16 = false;
    bool storage8 = false;
    bool float16 = false;
    bool storage16 = false;
    bool writeWithoutFormat = false;
    bool timeline = false, sync2 = false;
    bool sizeControl = false, fullSubgroups = false;
    uint32_t subgroupSize = 0, minSubgroupSize = 0, maxSubgroupSize = 0;
    uint32_t requiredSubgroupSizeStages = 0, subgroupStages = 0, subgroupOps = 0;
    uint32_t maxTexelBufferElements = 0;
    bool hasSizeControl = false, hasCreateRenderpass2 = false, has8BitStorage = false;
    bool hasFloat16Int8 = false, hasDriverProperties = false;

    bool vk11Branch() const {
        return usedVersion < kVersion13;
    }

    std::string unmet() const {
        if (majorMinor(apiVersion) < kVersion11) return "Vulkan older than 1.1";
        if (usedVersion == kVersion12) return "Vulkan 1.2 under a 1.3 instance (not supported yet)";
        if (!shaderInt16) return "no shaderInt16";
        if (vk11Branch()) {
            if (!hasCreateRenderpass2) return "no VK_KHR_create_renderpass2";
            if (!hasSizeControl) return "no VK_EXT_subgroup_size_control";
            if (!writeWithoutFormat) return "no shaderStorageImageWriteWithoutFormat";
        }
        if (!sizeControl || !fullSubgroups) return "no subgroup size control";
        if (!(subgroupStages & kStageCompute)) return "no subgroups in compute";
        if ((subgroupOps & kRequiredSubgroupOps) != kRequiredSubgroupOps) return "missing subgroup operations";
        const bool fullRange = 4 <= minSubgroupSize && 128 >= maxSubgroupSize;
        if (!fullRange) {
            if (minSubgroupSize > 128 || maxSubgroupSize < 4) return "subgroup size outside 4..128";
            if (!(requiredSubgroupSizeStages & kStageCompute)) return "subgroup size not selectable in compute";
        }
        if (!payloadStorageBuffer() && maxTexelBufferElements < kMinTexelBufferElements) {
            return "no 8- and 16-bit storage or large texel buffers";
        }
        return {};
    }

    bool payloadStorageBuffer() const {
        return storage8 && storage16;
    }
};

struct CreatePlan {
    bool core13 = false;
    bool storage8 = false;
    bool storage16 = false;
    bool writeWithoutFormat = false;
    bool float16 = false;
    bool timeline = false, sync2 = false;
    bool sizeControl = true;
    std::vector<const char *> extensions;
};

inline CreatePlan plan(const Facts &f, bool presenting, bool forceVk11) {
    CreatePlan p;
    if (presenting) p.extensions.push_back(kExtSwapchain);
    p.storage8 = f.payloadStorageBuffer();
    p.storage16 = f.storage16;
    p.writeWithoutFormat = f.writeWithoutFormat;
    p.float16 = f.float16 && !forceVk11;
    if (!f.vk11Branch()) {
        p.core13 = true;
        p.timeline = true;
        p.sync2 = true;
        return p;
    }
    p.extensions.push_back(kExtSubgroupSizeControl);
    p.extensions.push_back(kExtCreateRenderpass2);
    if (p.storage8) p.extensions.push_back(kExt8BitStorage);
    if (p.float16) p.extensions.push_back(kExtFloat16Int8);
    if (f.hasDriverProperties) p.extensions.push_back(kExtDriverProperties);
    return p;
}

}

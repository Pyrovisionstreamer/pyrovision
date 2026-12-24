#pragma once

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <optional>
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

// One device in the probe's dump. Device is PyroVulkanDevice::DeviceInfo; a template, so that the
// tests can call it without Vulkan headers.
template <typename Device>
void appendDump(std::string &out, int index, const Device &d) {
    char line[256];
    auto add = [&](const char *key, unsigned long long value) {
        snprintf(line, sizeof(line), "device.%d.%s=%llu\n", index, key, value);
        out += line;
    };
    snprintf(line, sizeof(line), "device.%d.deviceName=%s\n", index, d.name);
    out += line;
    const auto &f = d.facts;
    add("apiVersion", f.apiVersion);
    add("usedApiVersion", f.usedVersion);
    add("driverVersion", d.driverVersion);
    add("vendorID", d.vendorID);
    add("deviceID", d.deviceID);
    add("driverID", d.driverID);
    add("shaderInt16", f.shaderInt16);
    add("storageBuffer8BitAccess", f.storage8);
    add("timelineSemaphore", f.timeline);
    add("synchronization2", f.sync2);
    add("subgroupSizeControl", f.sizeControl);
    add("computeFullSubgroups", f.fullSubgroups);
    add("shaderFloat16", f.float16);
    add("storageBuffer16BitAccess", f.storage16);
    add("shaderStorageImageWriteWithoutFormat", f.writeWithoutFormat);
    add("subgroupSize", f.subgroupSize);
    add("minSubgroupSize", f.minSubgroupSize);
    add("maxSubgroupSize", f.maxSubgroupSize);
    add("requiredSubgroupSizeStages", f.requiredSubgroupSizeStages);
    add("subgroupSupportedStages", f.subgroupStages);
    add("subgroupSupportedOperations", f.subgroupOps);
    add("maxTexelBufferElements", f.maxTexelBufferElements);
    add("extCreateRenderpass2", f.hasCreateRenderpass2);
    add("extSubgroupSizeControl", f.hasSizeControl);
    add("ext8BitStorage", f.has8BitStorage);
    add("extShaderFloat16Int8", f.hasFloat16Int8);
    add("extDriverProperties", f.hasDriverProperties);
    add("extTimelineSemaphore", d.hasTimeline);
    add("extSynchronization2", d.hasSync2);
    out += "device." + std::to_string(index) + ".unmet=" + f.unmet() + "\n";
}

// The value of "device.<index>.<key>=" in a probe dump. A repeated key counts with its last value.
inline std::optional<std::string> dumpValue(const std::string &text, int index, const std::string &key) {
    const std::string start = "device." + std::to_string(index) + "." + key + "=";
    std::optional<std::string> value;
    for (size_t at = 0; at < text.size();) {
        const size_t end = std::min(text.find('\n', at), text.size());
        if (text.compare(at, start.size(), start) == 0) {
            value = text.substr(at + start.size(), end - at - start.size());
        }
        at = end + 1;
    }
    return value;
}

// The facts in a probe dump, for the tests. An older dump lacks storageBuffer16BitAccess and
// shaderStorageImageWriteWithoutFormat, which counted as present before the probe reported them.
inline std::optional<Facts> parseDump(const std::string &text, int index) {
    if (("\n" + text).find("\ndevice." + std::to_string(index) + ".") == std::string::npos) return std::nullopt;
    auto number = [&](const char *key, uint32_t absent = 0) {
        const auto v = dumpValue(text, index, key);
        return v ? uint32_t(std::strtoul(v->c_str(), nullptr, 10)) : absent;
    };
    Facts f;
    f.apiVersion = number("apiVersion");
    f.usedVersion = majorMinor(number("usedApiVersion", usedVersion(kVersion13, f.apiVersion)));
    f.shaderInt16 = number("shaderInt16");
    f.storage8 = number("storageBuffer8BitAccess");
    f.float16 = number("shaderFloat16");
    f.storage16 = number("storageBuffer16BitAccess", 1);
    f.writeWithoutFormat = number("shaderStorageImageWriteWithoutFormat", 1);
    f.timeline = number("timelineSemaphore");
    f.sync2 = number("synchronization2");
    f.sizeControl = number("subgroupSizeControl");
    f.fullSubgroups = number("computeFullSubgroups");
    f.subgroupSize = number("subgroupSize");
    f.minSubgroupSize = number("minSubgroupSize");
    f.maxSubgroupSize = number("maxSubgroupSize");
    f.requiredSubgroupSizeStages = number("requiredSubgroupSizeStages");
    f.subgroupStages = number("subgroupSupportedStages");
    f.subgroupOps = number("subgroupSupportedOperations");
    f.maxTexelBufferElements = number("maxTexelBufferElements");
    f.hasSizeControl = number("extSubgroupSizeControl");
    f.hasCreateRenderpass2 = number("extCreateRenderpass2");
    f.has8BitStorage = number("ext8BitStorage");
    f.hasFloat16Int8 = number("extShaderFloat16Int8");
    f.hasDriverProperties = number("extDriverProperties");
    return f;
}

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

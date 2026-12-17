#pragma once

#include <vulkan/vulkan.h>

#include <cstring>
#include <vector>

#include "pyrowave_device_rules.h"

namespace PyroVulkanDevice {

struct Functions {
    PFN_vkGetPhysicalDeviceProperties GetPhysicalDeviceProperties = nullptr;
    PFN_vkGetPhysicalDeviceProperties2 GetPhysicalDeviceProperties2 = nullptr;
    PFN_vkGetPhysicalDeviceFeatures2 GetPhysicalDeviceFeatures2 = nullptr;
    PFN_vkEnumerateDeviceExtensionProperties EnumerateDeviceExtensionProperties = nullptr;
};

struct DeviceInfo {
    VkPhysicalDevice device = VK_NULL_HANDLE;
    char name[VK_MAX_PHYSICAL_DEVICE_NAME_SIZE] = {};
    uint32_t driverVersion = 0, vendorID = 0, deviceID = 0, driverID = 0;
    bool hasTimeline = false, hasSync2 = false;
    PyroDeviceRules::Facts facts;

    std::string unmet() const {
        return facts.unmet();
    }
};

inline DeviceInfo query(const Functions &vk, VkPhysicalDevice device, uint32_t instanceApiVersion) {
    DeviceInfo info;
    auto &f = info.facts;
    info.device = device;
    VkPhysicalDeviceProperties props;
    vk.GetPhysicalDeviceProperties(device, &props);
    std::memcpy(info.name, props.deviceName, sizeof(info.name));
    f.apiVersion = props.apiVersion;
    f.usedVersion = PyroDeviceRules::usedVersion(instanceApiVersion, props.apiVersion);
    info.driverVersion = props.driverVersion;
    info.vendorID = props.vendorID;
    info.deviceID = props.deviceID;
    f.maxTexelBufferElements = props.limits.maxTexelBufferElements;
    if (f.usedVersion < PyroDeviceRules::kVersion11 || vk.GetPhysicalDeviceProperties2 == nullptr ||
        vk.GetPhysicalDeviceFeatures2 == nullptr) {
        return info;
    }

    if (vk.EnumerateDeviceExtensionProperties != nullptr) {
        uint32_t count = 0;
        vk.EnumerateDeviceExtensionProperties(device, nullptr, &count, nullptr);
        std::vector<VkExtensionProperties> extensions(count);
        if (count > 0) vk.EnumerateDeviceExtensionProperties(device, nullptr, &count, extensions.data());
        extensions.resize(count);
        for (const auto &e : extensions) {
            const char *n = e.extensionName;
            if (strcmp(n, PyroDeviceRules::kExtSubgroupSizeControl) == 0) f.hasSizeControl = true;
            else if (strcmp(n, PyroDeviceRules::kExtCreateRenderpass2) == 0) f.hasCreateRenderpass2 = true;
            else if (strcmp(n, PyroDeviceRules::kExt8BitStorage) == 0) f.has8BitStorage = true;
            else if (strcmp(n, PyroDeviceRules::kExtFloat16Int8) == 0) f.hasFloat16Int8 = true;
            else if (strcmp(n, PyroDeviceRules::kExtDriverProperties) == 0) f.hasDriverProperties = true;
            else if (strcmp(n, VK_KHR_TIMELINE_SEMAPHORE_EXTENSION_NAME) == 0) info.hasTimeline = true;
            else if (strcmp(n, VK_KHR_SYNCHRONIZATION_2_EXTENSION_NAME) == 0) info.hasSync2 = true;
        }
    }

    VkPhysicalDeviceProperties2 p2 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2};
    VkPhysicalDeviceFeatures2 f2 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2};
    if (!f.vk11Branch()) {
        VkPhysicalDeviceVulkan13Properties p13 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_PROPERTIES};
        VkPhysicalDeviceVulkan12Properties p12 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_PROPERTIES};
        VkPhysicalDeviceVulkan11Properties p11 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_PROPERTIES};
        p12.pNext = &p13;
        p11.pNext = &p12;
        p2.pNext = &p11;
        vk.GetPhysicalDeviceProperties2(device, &p2);
        info.driverID = p12.driverID;
        f.subgroupSize = p11.subgroupSize;
        f.subgroupStages = p11.subgroupSupportedStages;
        f.subgroupOps = p11.subgroupSupportedOperations;
        f.minSubgroupSize = p13.minSubgroupSize;
        f.maxSubgroupSize = p13.maxSubgroupSize;
        f.requiredSubgroupSizeStages = p13.requiredSubgroupSizeStages;

        VkPhysicalDeviceVulkan13Features f13 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES};
        VkPhysicalDeviceVulkan12Features f12 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES};
        VkPhysicalDeviceVulkan11Features f11 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES};
        f12.pNext = &f13;
        f11.pNext = &f12;
        f2.pNext = &f11;
        vk.GetPhysicalDeviceFeatures2(device, &f2);
        f.shaderInt16 = f2.features.shaderInt16;
        f.writeWithoutFormat = f2.features.shaderStorageImageWriteWithoutFormat;
        f.storage16 = f11.storageBuffer16BitAccess;
        f.storage8 = f12.storageBuffer8BitAccess;
        f.timeline = f12.timelineSemaphore;
        f.float16 = f12.shaderFloat16;
        f.sync2 = f13.synchronization2;
        f.sizeControl = f13.subgroupSizeControl;
        f.fullSubgroups = f13.computeFullSubgroups;
        return info;
    }
    if (f.usedVersion != PyroDeviceRules::kVersion11) {
        return info;
    }

    void **next = &p2.pNext;
    const auto link = [&next](auto &s) {
        *next = &s;
        next = &s.pNext;
    };
    VkPhysicalDeviceSubgroupProperties subgroup = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES};
    VkPhysicalDeviceSubgroupSizeControlPropertiesEXT sizeProps = {
        VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_SIZE_CONTROL_PROPERTIES_EXT};
    VkPhysicalDeviceDriverPropertiesKHR driver = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DRIVER_PROPERTIES_KHR};
    link(subgroup);
    if (f.hasSizeControl) link(sizeProps);
    if (f.hasDriverProperties) link(driver);
    vk.GetPhysicalDeviceProperties2(device, &p2);
    f.subgroupSize = subgroup.subgroupSize;
    f.subgroupStages = subgroup.supportedStages;
    f.subgroupOps = subgroup.supportedOperations;
    f.minSubgroupSize = sizeProps.minSubgroupSize;
    f.maxSubgroupSize = sizeProps.maxSubgroupSize;
    f.requiredSubgroupSizeStages = sizeProps.requiredSubgroupSizeStages;
    info.driverID = f.hasDriverProperties ? uint32_t(driver.driverID) : 0;

    next = &f2.pNext;
    VkPhysicalDeviceSubgroupSizeControlFeaturesEXT sizeFeatures = {
        VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_SIZE_CONTROL_FEATURES_EXT};
    VkPhysicalDevice8BitStorageFeaturesKHR storage8 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_8BIT_STORAGE_FEATURES_KHR};
    VkPhysicalDeviceShaderFloat16Int8FeaturesKHR float16 = {
        VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_FLOAT16_INT8_FEATURES_KHR};
    VkPhysicalDeviceTimelineSemaphoreFeaturesKHR timeline = {
        VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES_KHR};
    VkPhysicalDeviceSynchronization2FeaturesKHR sync2 = {
        VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SYNCHRONIZATION_2_FEATURES_KHR};
    VkPhysicalDevice16BitStorageFeatures storage16 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_16BIT_STORAGE_FEATURES};
    link(storage16);
    if (f.hasSizeControl) link(sizeFeatures);
    if (f.has8BitStorage) link(storage8);
    if (f.hasFloat16Int8) link(float16);
    if (info.hasTimeline) link(timeline);
    if (info.hasSync2) link(sync2);
    vk.GetPhysicalDeviceFeatures2(device, &f2);
    f.shaderInt16 = f2.features.shaderInt16;
    f.writeWithoutFormat = f2.features.shaderStorageImageWriteWithoutFormat;
    f.storage16 = storage16.storageBuffer16BitAccess;
    f.sizeControl = sizeFeatures.subgroupSizeControl;
    f.fullSubgroups = sizeFeatures.computeFullSubgroups;
    f.storage8 = storage8.storageBuffer8BitAccess;
    f.float16 = float16.shaderFloat16;
    f.timeline = timeline.timelineSemaphore;
    f.sync2 = sync2.synchronization2;
    return info;
}

struct Chain {
    VkPhysicalDeviceFeatures2 features2 = {};
    VkPhysicalDeviceVulkan11Features features11 = {};
    VkPhysicalDeviceVulkan12Features features12 = {};
    VkPhysicalDeviceVulkan13Features features13 = {};
    VkPhysicalDeviceSubgroupSizeControlFeaturesEXT sizeControl = {};
    VkPhysicalDevice16BitStorageFeatures storage16 = {};
    VkPhysicalDevice8BitStorageFeaturesKHR storage8 = {};
    VkPhysicalDeviceShaderFloat16Int8FeaturesKHR float16 = {};
    std::vector<const char *> extensions;

    Chain() = default;
    Chain(const Chain &) = delete;
    Chain &operator=(const Chain &) = delete;

    void build(const PyroDeviceRules::CreatePlan &p, VkDeviceCreateInfo &deviceInfo) {
        features2 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2};
        features2.features.shaderInt16 = VK_TRUE;
        features2.features.shaderStorageImageWriteWithoutFormat = p.writeWithoutFormat ? VK_TRUE : VK_FALSE;
        void **next = &features2.pNext;
        if (p.core13) {
            features13 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES};
            features13.synchronization2 = p.sync2 ? VK_TRUE : VK_FALSE;
            features13.subgroupSizeControl = VK_TRUE;
            features13.computeFullSubgroups = VK_TRUE;
            features12 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES};
            features12.pNext = &features13;
            features12.timelineSemaphore = p.timeline ? VK_TRUE : VK_FALSE;
            features12.storageBuffer8BitAccess = p.storage8 ? VK_TRUE : VK_FALSE;
            features12.shaderFloat16 = p.float16 ? VK_TRUE : VK_FALSE;
            features11 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES};
            features11.pNext = &features12;
            features11.storageBuffer16BitAccess = p.storage16 ? VK_TRUE : VK_FALSE;
            *next = &features11;
        } else {
            sizeControl = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_SIZE_CONTROL_FEATURES_EXT};
            sizeControl.subgroupSizeControl = VK_TRUE;
            sizeControl.computeFullSubgroups = VK_TRUE;
            *next = &sizeControl;
            next = &sizeControl.pNext;
            if (p.storage16) {
                storage16 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_16BIT_STORAGE_FEATURES};
                storage16.storageBuffer16BitAccess = VK_TRUE;
                *next = &storage16;
                next = &storage16.pNext;
            }
            if (p.storage8) {
                storage8 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_8BIT_STORAGE_FEATURES_KHR};
                storage8.storageBuffer8BitAccess = VK_TRUE;
                *next = &storage8;
                next = &storage8.pNext;
            }
            if (p.float16) {
                float16 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_FLOAT16_INT8_FEATURES_KHR};
                float16.shaderFloat16 = VK_TRUE;
                *next = &float16;
            }
        }
        extensions = p.extensions;
        deviceInfo.pNext = &features2;
        deviceInfo.enabledExtensionCount = uint32_t(extensions.size());
        deviceInfo.ppEnabledExtensionNames = extensions.empty() ? nullptr : extensions.data();
    }
};

}

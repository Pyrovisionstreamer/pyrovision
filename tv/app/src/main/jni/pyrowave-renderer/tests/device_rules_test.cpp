#include "../pyrowave_device_rules.h"

#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

using namespace PyroDeviceRules;

static int g_failures = 0;
static int g_checks = 0;
static std::string g_test;

#define CHECK(cond) do { ++g_checks; if (!(cond)) { ++g_failures; \
    std::fprintf(stderr, "FAIL %s:%d [%s] %s\n", __FILE__, __LINE__, g_test.c_str(), #cond); } } while (0)

namespace {

constexpr uint32_t kShieldApi = 4198578;
constexpr uint32_t kShieldLoader = version(1, 1);
constexpr uint32_t kAndroid14Loader = 4206720;

Facts shield() {
    Facts f;
    f.apiVersion = kShieldApi;
    f.usedVersion = usedVersion(instanceVersion(kShieldLoader, false), kShieldApi);
    f.shaderInt16 = true;
    f.storage8 = false;
    f.float16 = false;
    f.storage16 = true;
    f.writeWithoutFormat = true;
    f.timeline = false;
    f.sync2 = false;
    f.sizeControl = true;
    f.fullSubgroups = true;
    f.subgroupSize = 32;
    f.minSubgroupSize = 32;
    f.maxSubgroupSize = 32;
    f.requiredSubgroupSizeStages = 0;
    f.subgroupStages = 63;
    f.subgroupOps = 511;
    f.maxTexelBufferElements = 134217728;
    f.hasSizeControl = true;
    f.hasCreateRenderpass2 = true;
    f.has8BitStorage = false;
    f.hasFloat16Int8 = false;
    f.hasDriverProperties = true;
    return f;
}

Facts onePlus12(bool forced) {
    Facts f;
    f.apiVersion = 4206720;
    f.usedVersion = usedVersion(instanceVersion(kAndroid14Loader, forced), f.apiVersion);
    f.shaderInt16 = true;
    f.storage8 = true;
    f.float16 = true;
    f.storage16 = true;
    f.writeWithoutFormat = true;
    f.timeline = true;
    f.sync2 = true;
    f.sizeControl = true;
    f.fullSubgroups = true;
    f.subgroupSize = 64;
    f.minSubgroupSize = 64;
    f.maxSubgroupSize = 128;
    f.requiredSubgroupSizeStages = 32;
    f.subgroupStages = 255;
    f.subgroupOps = 511;
    f.maxTexelBufferElements = 134217728;
    f.hasSizeControl = true;
    f.hasCreateRenderpass2 = true;
    f.has8BitStorage = true;
    f.hasFloat16Int8 = true;
    f.hasDriverProperties = true;
    return f;
}

bool sameList(const std::vector<const char *> &got, const std::vector<const char *> &want) {
    if (got.size() != want.size()) return false;
    for (size_t i = 0; i < got.size(); i++) {
        if (std::strcmp(got[i], want[i]) != 0) return false;
    }
    return true;
}

void versions() {
    g_test = "versions";
    CHECK(instanceVersion(kShieldLoader, false) == kVersion11);
    CHECK(instanceVersion(kAndroid14Loader, false) == kVersion13);
    CHECK(instanceVersion(version(1, 4) | 300, false) == kVersion13);
    CHECK(instanceVersion(kAndroid14Loader, true) == kVersion11);
    CHECK(usedVersion(kVersion11, kShieldApi) == kVersion11);
    CHECK(usedVersion(kVersion13, kShieldApi) == kVersion11);
    CHECK(usedVersion(kVersion13, 4206720) == kVersion13);
    CHECK(usedVersion(kVersion11, 4206720) == kVersion11);
}

void shieldPasses() {
    g_test = "shield";
    const Facts f = shield();
    CHECK(f.usedVersion == kVersion11);
    CHECK(f.vk11Branch());
    CHECK(f.unmet().empty());
    const CreatePlan p = plan(f, true, false);
    CHECK(!p.core13);
    CHECK(!p.storage8);
    CHECK(!p.float16);
    CHECK(!p.timeline && !p.sync2);
    CHECK(p.sizeControl);
    CHECK(p.storage16 && p.writeWithoutFormat);
    CHECK(sameList(p.extensions, {kExtSwapchain, kExtSubgroupSizeControl, kExtCreateRenderpass2, kExtDriverProperties}));
    CHECK(sameList(plan(f, false, false).extensions, {kExtSubgroupSizeControl, kExtCreateRenderpass2, kExtDriverProperties}));
}

void shieldNegatives() {
    g_test = "shield negatives";
    Facts f = shield();
    f.hasCreateRenderpass2 = false;
    CHECK(f.unmet() == "no VK_KHR_create_renderpass2");
    f = shield();
    f.hasSizeControl = false;
    CHECK(f.unmet() == "no VK_EXT_subgroup_size_control");
    f = shield();
    f.sizeControl = false;
    CHECK(f.unmet() == "no subgroup size control");
    f = shield();
    f.fullSubgroups = false;
    CHECK(f.unmet() == "no subgroup size control");
    f = shield();
    f.shaderInt16 = false;
    CHECK(f.unmet() == "no shaderInt16");
    f = shield();
    f.maxTexelBufferElements = 65536;
    CHECK(f.unmet() == "no 8- and 16-bit storage or large texel buffers");
    f = shield();
    f.writeWithoutFormat = false;
    CHECK(f.unmet() == "no shaderStorageImageWriteWithoutFormat");
    f = shield();
    f.storage16 = false;
    CHECK(f.unmet().empty());
    CHECK(!plan(f, true, false).storage16);
    f = shield();
    f.subgroupOps = 0x1F;
    CHECK(f.unmet() == "missing subgroup operations");
    f = shield();
    f.timeline = false;
    f.sync2 = false;
    CHECK(f.unmet().empty());
}

void otherDevices() {
    g_test = "other devices";
    Facts fire;
    fire.apiVersion = 4198528;
    fire.usedVersion = usedVersion(kVersion11, fire.apiVersion);
    fire.maxTexelBufferElements = 65536;
    CHECK(fire.unmet() == "no shaderInt16");
    Facts old = shield();
    old.apiVersion = version(1, 0) | 100;
    old.usedVersion = usedVersion(kVersion11, old.apiVersion);
    CHECK(old.unmet() == "Vulkan older than 1.1");
    Facts v12 = shield();
    v12.apiVersion = version(1, 2) | 200;
    v12.usedVersion = usedVersion(kVersion13, v12.apiVersion);
    CHECK(v12.unmet() == "Vulkan 1.2 under a 1.3 instance (not supported yet)");
    v12.usedVersion = usedVersion(kVersion11, v12.apiVersion);
    CHECK(v12.unmet().empty());
}

void onePlus12() {
    g_test = "OnePlus 12";
    Facts f = onePlus12(false);
    CHECK(!f.vk11Branch());
    CHECK(f.unmet().empty());
    CreatePlan p = plan(f, true, false);
    CHECK(p.core13 && p.storage8 && p.float16 && p.timeline && p.sync2);
    CHECK(p.storage16 && p.writeWithoutFormat);
    CHECK(sameList(p.extensions, {kExtSwapchain}));
    CHECK(plan(f, false, false).extensions.empty());
    f.hasCreateRenderpass2 = false;
    f.hasSizeControl = false;
    CHECK(f.unmet().empty());
    f.writeWithoutFormat = false;
    CHECK(f.unmet().empty());
    CHECK(!plan(f, true, false).writeWithoutFormat);
    f = onePlus12(false);
    f.storage16 = false;
    CHECK(f.unmet().empty());
    p = plan(f, true, false);
    CHECK(!p.storage8 && !p.storage16);
    f.maxTexelBufferElements = 65536;
    CHECK(f.unmet() == "no 8- and 16-bit storage or large texel buffers");
    f.storage16 = true;
    CHECK(f.unmet().empty());
    f = onePlus12(true);
    CHECK(f.vk11Branch());
    CHECK(f.unmet().empty());
    p = plan(f, true, true);
    CHECK(!p.core13 && p.storage8 && !p.float16 && !p.timeline && !p.sync2);
    CHECK(p.storage16 && p.writeWithoutFormat);
    CHECK(sameList(p.extensions, {kExtSwapchain, kExtSubgroupSizeControl, kExtCreateRenderpass2, kExt8BitStorage,
                                  kExtDriverProperties}));
    f.hasCreateRenderpass2 = false;
    CHECK(f.unmet() == "no VK_KHR_create_renderpass2");
    Facts withFloat16 = shield();
    withFloat16.float16 = true;
    withFloat16.hasFloat16Int8 = true;
    p = plan(withFloat16, false, false);
    CHECK(p.float16);
    CHECK(sameList(p.extensions, {kExtSubgroupSizeControl, kExtCreateRenderpass2, kExtFloat16Int8, kExtDriverProperties}));
}

}

int main() {
    versions();
    shieldPasses();
    shieldNegatives();
    otherDevices();
    onePlus12();
    std::printf("device_rules_test: %d checks, %d failures\n", g_checks, g_failures);
    return g_failures == 0 ? 0 : 1;
}

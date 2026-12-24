#include "../pyrowave_device_rules.h"

#include <cstdio>
#include <cstring>
#include <fstream>
#include <iostream>
#include <iterator>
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

std::string readFile(const std::string &path) {
    std::ifstream in(path);
    return {std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>()};
}

std::string fixture(const std::string &name) {
    const std::string here = __FILE__;
    const std::string text = readFile(here.substr(0, here.rfind('/')) + "/../../../../test/resources/pyrowave/" + name);
    CHECK(!text.empty());
    return text;
}

// The later line wins, so a tweak is an added line.
std::string with(const std::string &text, const std::string &key, const std::string &value) {
    return text + "device.0." + key + "=" + value + "\n";
}

std::string verdict(const std::string &text) {
    const auto f = parseDump(text, 0);
    return f ? f->unmet() : "no device";
}

void fixtureVerdicts() {
    g_test = "fixture verdicts";
    const struct { const char *name, *unmet; } all[] = {
        {"oneplus12-adreno750.dump", ""},
        {"shield-tegrax1.dump", ""},
        {"firetv4kmax2-powervr.dump", "no shaderInt16"},
        {"powervr-vk13-subgroup1.dump", "subgroup size outside 4..128"},
    };
    for (const auto &f : all) {
        g_test = f.name;
        const std::string text = fixture(f.name);
        CHECK(verdict(text) == f.unmet);
        // What Java reads
        CHECK(dumpValue(text, 0, "unmet") == f.unmet);
    }
}

void dumpFacts() {
    g_test = "dump facts";
    const std::string text = fixture("shield-tegrax1.dump");
    const auto f = parseDump(text, 0);
    CHECK(f.has_value());
    if (!f) return;
    const Facts want = shield();
    CHECK(f->apiVersion == want.apiVersion && f->usedVersion == want.usedVersion);
    CHECK(f->shaderInt16 == want.shaderInt16 && f->storage8 == want.storage8 && f->float16 == want.float16);
    CHECK(f->storage16 == want.storage16 && f->writeWithoutFormat == want.writeWithoutFormat);
    CHECK(f->timeline == want.timeline && f->sync2 == want.sync2);
    CHECK(f->sizeControl == want.sizeControl && f->fullSubgroups == want.fullSubgroups);
    CHECK(f->subgroupSize == want.subgroupSize && f->minSubgroupSize == want.minSubgroupSize);
    CHECK(f->maxSubgroupSize == want.maxSubgroupSize);
    CHECK(f->requiredSubgroupSizeStages == want.requiredSubgroupSizeStages);
    CHECK(f->subgroupStages == want.subgroupStages && f->subgroupOps == want.subgroupOps);
    CHECK(f->maxTexelBufferElements == want.maxTexelBufferElements);
    CHECK(f->hasSizeControl == want.hasSizeControl && f->hasCreateRenderpass2 == want.hasCreateRenderpass2);
    CHECK(f->has8BitStorage == want.has8BitStorage && f->hasFloat16Int8 == want.hasFloat16Int8);
    CHECK(f->hasDriverProperties == want.hasDriverProperties);
    CHECK(!parseDump(text, 1));
    CHECK(!parseDump("", 0));
    CHECK(verdict("device.x.deviceName=a\ngarbage\n=1\ndevice.0.apiVersion=notanumber\n") == "Vulkan older than 1.1");
}

// The probe's own writer must give the Shield's fixture, unmet line included: without that line
// Java refuses every device.
void probeDump() {
    g_test = "probe dump";
    struct {
        const char *name = "NVIDIA Tegra X1 (nvgpu)";
        uint32_t driverVersion = 2076180480, vendorID = 4318, deviceID = 2461664215, driverID = 4;
        bool hasTimeline = false, hasSync2 = false;
        Facts facts = shield();
    } device;
    std::string text;
    appendDump(text, 0, device);
    const std::string all = fixture("shield-tegrax1.dump");
    CHECK(text == all.substr(std::min(all.find("device.0."), all.size())));

    device.facts.shaderInt16 = false;
    text.clear();
    appendDump(text, 1, device);
    CHECK(dumpValue(text, 1, "unmet") == "no shaderInt16");
}

// The shaders index up to 16 Mi texels when they can't read the payload as a storage buffer.
void texelLimit() {
    g_test = "texel limit";
    Facts f = shield();
    f.maxTexelBufferElements = 16777215;
    CHECK(f.unmet() == "no 8- and 16-bit storage or large texel buffers");
    f.maxTexelBufferElements = 16777216;
    CHECK(f.unmet().empty());
}

void shieldDumpTweaks() {
    g_test = "Shield dump tweaks";
    const std::string s = fixture("shield-tegrax1.dump");
    CHECK(verdict(with(s, "extCreateRenderpass2", "0")) == "no VK_KHR_create_renderpass2");
    CHECK(verdict(with(s, "extSubgroupSizeControl", "0")) == "no VK_EXT_subgroup_size_control");
    CHECK(verdict(with(s, "computeFullSubgroups", "0")) == "no subgroup size control");
    CHECK(verdict(with(s, "maxTexelBufferElements", "65536")) == "no 8- and 16-bit storage or large texel buffers");
    CHECK(verdict(with(s, "shaderStorageImageWriteWithoutFormat", "0")) == "no shaderStorageImageWriteWithoutFormat");
    CHECK(verdict(with(s, "storageBuffer16BitAccess", "0")).empty());
    CHECK(verdict(with(s, "usedApiVersion", "4202496")) == "Vulkan 1.2 under a 1.3 instance (not supported yet)");
}

void onePlusDumpTweaks() {
    g_test = "OnePlus 12 dump tweaks";
    // This dump is from before the extension, 16-bit and write-without-format keys.
    const std::string s = fixture("oneplus12-adreno750.dump");
    const std::string vk11 = with(s, "usedApiVersion", "4198400");
    CHECK(verdict(vk11) == "no VK_KHR_create_renderpass2");
    const std::string vk11Ext = with(with(vk11, "extCreateRenderpass2", "1"), "extSubgroupSizeControl", "1");
    CHECK(verdict(vk11Ext).empty());
    CHECK(verdict(with(vk11Ext, "shaderStorageImageWriteWithoutFormat", "0")) == "no shaderStorageImageWriteWithoutFormat");
    CHECK(verdict(with(s, "shaderStorageImageWriteWithoutFormat", "0")).empty());

    CHECK(verdict(with(s, "apiVersion", "4194404")) == "Vulkan older than 1.1");
    CHECK(verdict(with(s, "shaderInt16", "0")) == "no shaderInt16");
    CHECK(verdict(with(s, "timelineSemaphore", "0")).empty());
    CHECK(verdict(with(s, "synchronization2", "0")).empty());
    CHECK(verdict(with(s, "subgroupSizeControl", "0")) == "no subgroup size control");
    CHECK(verdict(with(s, "computeFullSubgroups", "0")) == "no subgroup size control");
    CHECK(verdict(with(s, "subgroupSupportedStages", "31")) == "no subgroups in compute");
    CHECK(verdict(with(s, "subgroupSupportedOperations", "31")) == "missing subgroup operations");
    CHECK(verdict(with(s, "subgroupSupportedOperations", "63")).empty());

    CHECK(verdict(with(s, "requiredSubgroupSizeStages", "0")).empty());
    const std::string wide = with(s, "maxSubgroupSize", "256");
    CHECK(verdict(wide).empty());
    CHECK(verdict(with(wide, "requiredSubgroupSizeStages", "16")) == "subgroup size not selectable in compute");
    CHECK(verdict(with(with(s, "minSubgroupSize", "2"), "maxSubgroupSize", "2")) == "subgroup size outside 4..128");

    const std::string small = with(s, "maxTexelBufferElements", "65536");
    CHECK(verdict(with(s, "storageBuffer8BitAccess", "0")).empty());
    CHECK(verdict(with(small, "storageBuffer8BitAccess", "0")) == "no 8- and 16-bit storage or large texel buffers");
    CHECK(verdict(small).empty());
    CHECK(verdict(with(small, "storageBuffer16BitAccess", "1")).empty());
    CHECK(verdict(with(small, "storageBuffer16BitAccess", "0")) == "no 8- and 16-bit storage or large texel buffers");
    CHECK(verdict(with(s, "storageBuffer16BitAccess", "0")).empty());
}

void subgroupSizeOne() {
    g_test = "subgroup size 1";
    const auto f = parseDump(fixture("powervr-vk13-subgroup1.dump"), 0);
    CHECK(f && f->shaderInt16 && f->storage8 && f->timeline && f->sizeControl && f->fullSubgroups && f->sync2);
}

// Prints the dump with device.N.unmet at the end of each device, in place of an earlier one.
int annotate(const char *path) {
    const std::string text = readFile(path);
    if (text.empty()) {
        std::fprintf(stderr, "device_rules_test: can't read %s\n", path);
        return 2;
    }
    int device = -1;
    auto finish = [&] {
        if (device >= 0) std::cout << "device." << device << ".unmet=" << parseDump(text, device)->unmet() << '\n';
        device = -1;
    };
    for (size_t at = 0; at < text.size();) {
        const size_t end = std::min(text.find('\n', at), text.size());
        const std::string line = text.substr(at, end - at);
        at = end + 1;
        int index = -1, key = 0;
        std::sscanf(line.c_str(), "device.%d.%n", &index, &key);
        if (index >= 0 && key > 0 && line.compare(key, 6, "unmet=") == 0) continue;
        if (index != device) finish();
        device = index;
        std::cout << line << '\n';
    }
    finish();
    return 0;
}

}

int main(int argc, char **argv) {
    if (argc == 3 && std::strcmp(argv[1], "--annotate") == 0) return annotate(argv[2]);
    versions();
    shieldPasses();
    shieldNegatives();
    otherDevices();
    onePlus12();
    fixtureVerdicts();
    dumpFacts();
    probeDump();
    texelLimit();
    shieldDumpTweaks();
    onePlusDumpTweaks();
    subgroupSizeOne();
    std::printf("device_rules_test: %d checks, %d failures\n", g_checks, g_failures);
    return g_failures == 0 ? 0 : 1;
}

#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""The app-side edits of moonlight patch 0012, applied to a fork tree (called by
make-moonlight-patch.sh): the D3D11 surfaces ask the PyroWave library, per adapter LUID, whether
the adapter's Vulkan driver takes the fragment path and shares render-target planes with D3D11
(so the planes must also be render targets; else compute), the vendor id list (with Qualcomm's
DXGI id 0x4D4F4351) only as fallback; the calibrator feeds the same cache; the +pv.12 build
string.

    moonlight-0012-edit.py TREE
"""
import sys

tree = sys.argv[1]


def edit(rel, old, new):
    path = f"{tree}/{rel}"
    s = open(path, newline="").read()
    assert s.count(old) == 1, f"{rel}: anchor not found once: {old[:60]!r}"
    open(path, "w", newline="").write(s.replace(old, new))


hdr = "app/streaming/video/ffmpeg-renderers/d3d11pyrowave.h"
src = "app/streaming/video/ffmpeg-renderers/d3d11pyrowave.cpp"
cal = "app/streaming/video/pyrowave/pyrowavecalibrator.cpp"
dec = "app/streaming/video/pyrowave/pyrowavedecoder.cpp"

edit(hdr, """#include <array>
#include <vector>

""", """#include <array>
#include <vector>

// pyrowave.h's pyrowave_device (needs the Vulkan headers, so not included here).
struct pyrowave_device_opaque;

""")

edit(hdr, """    // Whether surfaces on an adapter of this PCI vendor are also made render
    // targets: Qualcomm (and Arm Mali) Vulkan drivers take PyroWave's fragment
    // decode path, which renders into the planes. Every other vendor decodes with
    // compute into storage images and gets no new flags. `why` gets the reason.
    static bool renderTargetsFor(UINT vendorId, const char** why);
""", """    // Whether surfaces on this adapter are also made render targets: true when
    // the Vulkan driver PyroWave uses for the adapter takes its fragment decode
    // path, which renders into the planes (Qualcomm, Arm Mali). Every other
    // driver decodes with compute into storage images and gets no new flags.
    // The PyroWave library is asked once per adapter LUID per process (a device
    // made for the LUID, as the decoder makes it); only when no device can be
    // made does the vendor id decide. `why` gets the reason.
    // The driver must also accept D3D11 interop for render-target planes in every
    // format it accepts for storage ones, or the answer is compute: the decoder
    // fails the stream when the interop it asks for is rejected.
    // PV_PYROWAVE_FORCE_COMPUTE=1 answers compute without asking.
    static bool renderTargetsFor(const LUID& adapterLuid, UINT vendorId, const char** why);

    // The library's answer for an adapter, from a device the caller already
    // made for that LUID (the calibrator), so renderTargetsFor needn't make one.
    static void rememberFragmentDriver(const LUID& adapterLuid, pyrowave_device_opaque* device);
""")

edit(src, """#include <SDL.h>

#include <cstring>

using Microsoft::WRL::ComPtr;

bool D3D11PyroWaveSurfaces::renderTargetsFor(UINT vendorId, const char** why)
{
    // The PCI vendors whose Vulkan drivers PyroWave sends down its fragment path
    // (Decoder::device_prefers_fragment_path: Qualcomm proprietary, Arm Mali).
    const bool fragmentDriver = vendorId == 0x5143 /* Qualcomm */ || vendorId == 0x13B5 /* Arm */;
    if (!fragmentDriver) {
        *why = "this GPU's driver decodes with compute";
        return false;
    }
""", """#include <SDL.h>

#ifdef HAVE_PYROWAVE
#include <vulkan/vulkan.h>
#include <pyrowave.h>
#endif

#include <cstring>
#include <mutex>
#include <utility>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace {

// The library's answer per adapter LUID, for the process: whether the Vulkan
// driver it picks for that adapter prefers the fragment path.
std::mutex s_FragmentDriverLock;
std::vector<std::pair<uint64_t, bool>> s_FragmentDrivers;

uint64_t luidKey(const LUID& luid)
{
    return (static_cast<uint64_t>(static_cast<uint32_t>(luid.HighPart)) << 32) | luid.LowPart;
}

// Fallback when the library can't make a device for the adapter: the vendors
// whose Vulkan drivers PyroWave sends down its fragment path
// (Decoder::device_prefers_fragment_path: Qualcomm proprietary, Arm Mali).
// DXGI reports Snapdragon adapters with Qualcomm's ACPI id "QCOM" (0x4D4F4351,
// seen on an Adreno X1-85), not the PCI id 0x5143 that Vulkan reports.
bool fragmentVendor(UINT vendorId)
{
    return vendorId == 0x5143 /* Qualcomm, PCI */ || vendorId == 0x4D4F4351 /* Qualcomm, ACPI "QCOM" */ ||
           vendorId == 0x13B5 /* Arm */;
}

#ifdef HAVE_PYROWAVE
// Whether the decoder may take the fragment path on this device: the driver
// prefers it, and in each plane format the driver shares with D3D11 for
// storage, it also shares render targets. Otherwise compute, which the decoder
// imports with storage usage only: the decoder fails the stream when the
// interop it asks for is rejected, and has no fallback then.
bool fragmentDriverFor(pyrowave_device device)
{
    if (!pyrowave_decoder_device_prefers_fragment_path(device)) {
        return false;
    }
    const VkImageUsageFlags storage = VK_IMAGE_USAGE_STORAGE_BIT | VK_IMAGE_USAGE_SAMPLED_BIT;
    for (const VkFormat format : { VK_FORMAT_R8_UNORM, VK_FORMAT_R16_UNORM }) {
        const char* failure = nullptr;
        if (pyrowave_device_confirm_d3d11_interop_support_for_usage(device, format, storage, nullptr) &&
            !pyrowave_device_confirm_d3d11_interop_support_for_usage(
                device, format, storage | VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, &failure)) {
            SDL_LogWarn(SDL_LOG_CATEGORY_APPLICATION,
                        "PyroWave surfaces: the driver prefers the fragment path, but D3D11 interop rejects %s render targets (%s): compute",
                        format == VK_FORMAT_R8_UNORM ? "R8" : "R16", failure ? failure : "no reason");
            return false;
        }
    }
    return true;
}
#endif

#ifdef HAVE_PYROWAVE
#define PV_NO_LIBRARY_DEVICE "the PyroWave library made no device for this adapter"
#else
#define PV_NO_LIBRARY_DEVICE "built without PyroWave"
#endif

}

void D3D11PyroWaveSurfaces::rememberFragmentDriver(const LUID& adapterLuid, pyrowave_device_opaque* device)
{
#ifdef HAVE_PYROWAVE
    const bool prefersFragment = fragmentDriverFor(device);
    std::lock_guard<std::mutex> lock(s_FragmentDriverLock);
    for (auto& entry : s_FragmentDrivers) {
        if (entry.first == luidKey(adapterLuid)) {
            entry.second = prefersFragment;
            return;
        }
    }
    s_FragmentDrivers.emplace_back(luidKey(adapterLuid), prefersFragment);
#else
    (void)adapterLuid;
    (void)device;
#endif
}

bool D3D11PyroWaveSurfaces::renderTargetsFor(const LUID& adapterLuid, UINT vendorId, const char** why)
{
    // Before the library query: with compute forced, its answer can't matter.
    if (pyroWaveForceCompute()) {
        *why = "PV_PYROWAVE_FORCE_COMPUTE=1";
        return false;
    }

    bool known = false;
    bool fragmentDriver = false;
    {
        std::lock_guard<std::mutex> lock(s_FragmentDriverLock);
        for (const auto& entry : s_FragmentDrivers) {
            if (entry.first == luidKey(adapterLuid)) {
                known = true;
                fragmentDriver = entry.second;
                break;
            }
        }
#ifdef HAVE_PYROWAVE
        if (!known) {
            // The decoder makes its device the same way, so this is the driver it will get.
            static_assert(sizeof(pyrowave_luid) == sizeof(LUID), "LUID size mismatch");
            pyrowave_device device = nullptr;
            if (pyrowave_create_device_by_compat(0, 0, nullptr, nullptr,
                    reinterpret_cast<const pyrowave_luid*>(&adapterLuid), &device) == PYROWAVE_SUCCESS) {
                known = true;
                fragmentDriver = fragmentDriverFor(device);
                s_FragmentDrivers.emplace_back(luidKey(adapterLuid), fragmentDriver);
            }
            if (device) pyrowave_device_destroy(device);
        }
#endif
    }
    if (!known) {
        // Not remembered: the decoder may yet make a device for this adapter.
        fragmentDriver = fragmentVendor(vendorId);
    }
    if (!fragmentDriver) {
        *why = known ? "this GPU's driver decodes with compute (asked the PyroWave library)"
                     : "this GPU's driver decodes with compute (by vendor id: " PV_NO_LIBRARY_DEVICE ")";
        return false;
    }
""")

edit(src, """    if (pyroWaveForceCompute()) {
        *why = "PV_PYROWAVE_FORCE_COMPUTE=1";
        return false;
    }
    *why = "this GPU's driver decodes with the fragment path";
    return true;
""", """    *why = known ? "this GPU's driver decodes with the fragment path (asked the PyroWave library)"
                 : "this GPU's driver decodes with the fragment path (by vendor id: " PV_NO_LIBRARY_DEVICE ")";
    return true;
""")

edit(src, """    // The surfaces exist before the decoder picks its path, so decide here from
    // the adapter's vendor whether they must also be render targets.
""", """    // The surfaces exist before the decoder picks its path, so decide here, from
    // the driver the library picks for this adapter, whether they must also be
    // render targets.
""")

edit(src, "    m_RenderTargets = renderTargetsFor(vendorId, &why);\n",
     "    m_RenderTargets = renderTargetsFor(adapterLuid, vendorId, &why);\n")

# The calibrator already has a device for the adapter: its answer (the surfaces' test, with
# render-target interop) goes to the same cache, so calibration checks interop for exactly the
# surfaces' usage.
edit(cal, """            const char* pathWhy = nullptr;
            const bool fragment = compatible &&
                pyrowave_decoder_device_prefers_fragment_path(decodeDevice) &&
                D3D11PyroWaveSurfaces::renderTargetsFor(description.VendorId, &pathWhy);
""", """            const char* pathWhy = nullptr;
            if (compatible) {
                D3D11PyroWaveSurfaces::rememberFragmentDriver(description.AdapterLuid, decodeDevice);
            }
            const bool fragment = compatible &&
                D3D11PyroWaveSurfaces::renderTargetsFor(description.AdapterLuid, description.VendorId, &pathWhy);
""")

edit(dec, "    // made as render targets (d3d11pyrowave.cpp decides from the adapter vendor).\n",
     "    // made as render targets (d3d11pyrowave.cpp asks the library for the adapter's LUID).\n")

# The build string: this series is +pv.12.
edit("app/app.pro", "6.2.0-daily.196+pv.11", "6.2.0-daily.196+pv.12")

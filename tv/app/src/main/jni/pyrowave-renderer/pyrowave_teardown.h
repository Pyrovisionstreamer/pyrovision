#pragma once

namespace PyroTeardown {

struct TeardownPlan {
    bool waitIdle;
    bool destroyChildren;
    bool destroySwapchain;
    bool destroyDevice;
    bool destroyLibrary;
    bool endStream;
};

// On a lost device vkDeviceWaitIdle may never return, vkDestroyDevice may join a driver thread
// that never ends, and the GPU may still own the child objects: leak all of that. The swapchain
// goes, because the HEVC fallback needs its Surface. Destroying the library's objects ends in
// vkDeviceWaitIdle too, unless the library saw the loss itself.
constexpr TeardownPlan planTeardown(bool deviceLost, bool libraryLost) {
    return {!deviceLost, !deviceLost, true, !deviceLost, !deviceLost || libraryLost, deviceLost};
}

}

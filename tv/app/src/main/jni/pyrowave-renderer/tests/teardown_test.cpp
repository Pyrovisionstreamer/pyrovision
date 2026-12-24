#include "../pyrowave_teardown.h"

#include <cstdio>

using PyroTeardown::planTeardown;

static int g_failures = 0;
static int g_checks = 0;

#define CHECK(cond) do { ++g_checks; if (!(cond)) { ++g_failures; \
    std::fprintf(stderr, "FAIL %s:%d %s\n", __FILE__, __LINE__, #cond); } } while (0)

int main() {
    const auto lost = planTeardown(true, false);
    CHECK(!lost.waitIdle);
    CHECK(!lost.destroyChildren);
    CHECK(lost.destroySwapchain);
    CHECK(!lost.destroyDevice);
    CHECK(!lost.destroyLibrary);
    CHECK(lost.endStream);

    const auto libraryLost = planTeardown(true, true);
    CHECK(!libraryLost.waitIdle);
    CHECK(!libraryLost.destroyChildren);
    CHECK(libraryLost.destroySwapchain);
    CHECK(!libraryLost.destroyDevice);
    CHECK(libraryLost.destroyLibrary);
    CHECK(libraryLost.endStream);

    const auto healthy = planTeardown(false, false);
    CHECK(healthy.waitIdle);
    CHECK(healthy.destroyChildren);
    CHECK(healthy.destroySwapchain);
    CHECK(healthy.destroyDevice);
    CHECK(healthy.destroyLibrary);
    CHECK(!healthy.endStream);

    std::printf("teardown_test: %d checks, %d failures\n", g_checks, g_failures);
    return g_failures == 0 ? 0 : 1;
}

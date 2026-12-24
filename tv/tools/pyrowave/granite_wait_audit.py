#!/usr/bin/env python3
"""Finds waits with no timeout in the patched Granite: a hung TV GPU would freeze the app in one.
Fails when the waits are not exactly the ones ALLOWED lists, or when a guard of patch 0018 or 0023 is gone.

    granite_wait_audit.py PYROWAVE_TREE --log FILE

Reads the sources and headers in Granite/vulkan as text: vkQueueWaitIdle, vkDeviceWaitIdle,
VK_QUERY_RESULT_WAIT_BIT, and UINT64_MAX, ~0ull or numeric_limits<uint64_t>::max() used as a value.
It can't see:
- a wait called through a function pointer or a macro
- a timeout held in another variable, or left to a default argument (FenceHolder::wait())
- a driver that blocks in a call that should return at once: lavapipe does in vkGetQueryPoolResults
  without WAIT_BIT (QueryPool::begin, every frame)"""
import argparse
import collections
import os
import re
import sys

# (file under Granite/vulkan, function): (how many, why each is no danger to the TV app)
ALLOWED = {
    ("device.cpp", "Device::submit_batches"): (1, "only with the queue_wait_on_submission debug quirk"),
    ("device.cpp", "Device::wait_idle_nolock"): (1, "patch 0018 waits for each queue with a bound first, but only with timeline "
                                                 "semaphores: on a Vulkan 1.1 device this wait has no bound"),
    ("device.cpp", "Device::PerFrame::begin"): (1, "patch 0018: PerFrame::wait() makes it a bounded wait"),
    ("device.cpp", "Device::acquire_profiling"): (1, "performance counters; the decoder never asks for them"),
    ("context.cpp", "Context::destroy_device"): (1, "patch 0018: not on a lost device"),
    ("breadcrumbs.cpp", "BreadcrumbsTracker::notify_device_hung"): (2, "only with the post-mortem debug mode"),
    ("query_pool.cpp", "PerformanceQueryPool::report"): (1, "as acquire_profiling"),
    ("wsi.hpp", "?"): (1, "wait_for_present's default; as drain_swapchain"),
    ("wsi.cpp", "WSI::drain_swapchain"): (1, "Granite's window code; the app has its own swapchain"),
    ("wsi.cpp", "WSI::begin_frame"): (1, "as drain_swapchain"),
}
# What makes the waits above safe, compared without spaces
GUARDS = {
    ("device.cpp", "Device::PerFrame::wait"): (
        "const bool unbounded = timeout == UINT64_MAX;",
        "if (unbounded && !device.ext.supports_post_mortem) timeout = Device::bounded_wait_ns();",
        "if (device.is_lost()) return false;"),
    ("device.cpp", "Device::wait_idle_nolock"): (
        "for (int i = 0; i < QUEUE_INDEX_COUNT && !is_lost(); i++)",
        "VkResult vr = table->vkWaitSemaphores(device, &wait_info, bounded_wait_ns()); if (vr != VK_SUCCESS) mark_lost(",
        "if (!is_lost()) { auto result = table->vkDeviceWaitIdle(device);"),
    ("context.cpp", "Context::destroy_device"): (
        "if (device != VK_NULL_HANDLE && !pv_device_lost.load()) device_table.vkDeviceWaitIdle(device);",
        "if (pv_device_lost.load())"),
    ("context.cpp", "Context::destroy_instance"): (
        "if (pv_device_lost.load()) LOGE(",
        "else vkDestroyInstance(instance, nullptr);"),
}
SKIPPED = {"wsi_pacer.cpp", "wsi_pacer.hpp"}  # UINT64_MAX is "no estimate yet" there
FOREVER = r"(?:\bUINT64_MAX\b|~\s*0[uU]?[lL]{1,2}\b|~\s*(?:UINT64_C|uint64_t)\(0\)|\bnumeric_limits<\s*uint64_t\s*>::max\s*\(\s*\))"
WAIT = re.compile(r"\b(?:vkQueueWaitIdle|vkDeviceWaitIdle)\s*\(|\bVK_QUERY_RESULT_WAIT_BIT\b|" + FOREVER)
COMPARED = re.compile(rf"[=!]=\s*(?:std::)?{FOREVER}|{FOREVER}\s*[=!]=")
# Matched together, so that a // in a string and a quote in a comment start nothing
TEXT = re.compile(r"""//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])'""", re.S)
# Granite starts every function definition, and nothing else with a "(", in the first column
FUNCTION = re.compile(r"^[A-Za-z_][^\n;=(]*?([\w:~]+)\s*\(", re.M)


def blank(pattern, code):
    return pattern.sub(lambda m: re.sub(r"[^\n]", " ", m[0]), code)


def waits(text):
    """(function, line, source line) of each wait."""
    code = blank(COMPARED, blank(TEXT, text))
    starts = [(m.start(), m[1]) for m in FUNCTION.finditer(code)]
    for m in WAIT.finditer(code):
        inside = [name for start, name in starts if start <= m.start()]
        line = code.count("\n", 0, m.start())
        yield (inside[-1] if inside else "?"), line + 1, code.split("\n")[line].strip()


def lost_guards(text, function, guards):
    """The guards that the function's code doesn't hold."""
    code = blank(TEXT, text)
    starts = [(m.start(), m[1]) for m in FUNCTION.finditer(code)] + [(len(code), "")]
    body = "".join(code[start:end] for (start, name), (end, _) in zip(starts, starts[1:]) if name == function)
    return [g for g in guards if "".join(g.split()) not in "".join(body.split())]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("tree")
    ap.add_argument("--log", required=True)
    a = ap.parse_args()
    root = os.path.join(a.tree, "Granite", "vulkan")
    found, texts = collections.defaultdict(list), {}
    for folder, _, names in os.walk(root):
        for name in names:
            path = os.path.relpath(os.path.join(folder, name), root)
            if not name.endswith((".cpp", ".hpp", ".h")) or path in SKIPPED:
                continue
            with open(os.path.join(root, path), encoding="utf-8") as f:
                texts[path] = f.read()
            for function, line, source in waits(texts[path]):
                found[path, function].append(f"{path}:{line}: {source}")
    with open(a.log, "w", encoding="utf-8") as log:
        for (path, function), lines in sorted(found.items()):
            print(f"{path} {function}", *lines, sep="\n  ", file=log)
    if not texts:
        print(f"FAIL: no Granite sources in {root}")
        return 1
    bad = 0
    for path, function in sorted(ALLOWED.keys() | found.keys()):
        lines, allowed = found.get((path, function), []), ALLOWED.get((path, function), (0,))[0]
        if len(lines) != allowed:
            bad += 1
            print(f"FAIL: {path} {function}: {len(lines)} waits with no timeout, ALLOWED has {allowed}", *lines, sep="\n  ")
    for (path, function), guards in GUARDS.items():
        for guard in lost_guards(texts.get(path, ""), function, guards):
            bad += 1
            print(f"FAIL: {path} {function}: a guard is gone: {guard}")
    if not bad:
        print(f"PASS: {len(texts)} files, {sum(map(len, found.values()))} waits with no timeout, all allowed")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())

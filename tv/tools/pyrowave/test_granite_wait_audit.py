#!/usr/bin/env python3
"""granite_wait_audit.py on small made-up trees.
Run: python3 -I tv/tools/pyrowave/test_granite_wait_audit.py (tv/tools/test-pyrowave-native.sh does)."""
import collections
import importlib.util
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

AUDIT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "granite_wait_audit.py")
spec = importlib.util.spec_from_file_location("granite_wait_audit", AUDIT)
audit = importlib.util.module_from_spec(spec)
spec.loader.exec_module(audit)


def granite():
    """{file: text} with every wait and guard the audit expects, and nothing else."""
    functions = {}
    for where, (count, _) in audit.ALLOWED.items():
        functions[where] = ["wait(UINT64_MAX);"] * count
    functions["device.cpp", "Device::wait_idle_nolock"] = []  # its guards hold its wait
    functions["context.cpp", "Context::destroy_device"] = []
    for where, guards in audit.GUARDS.items():
        functions.setdefault(where, []).extend(guards)
    files = collections.defaultdict(str)
    for (path, function), lines in functions.items():
        files[path] += "void " + function + "()\n{\n\t" + "\n\t".join(lines) + "\n}\n\n"
    return dict(files)


class Audit(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="wait-audit-")
        self.addCleanup(shutil.rmtree, self.dir)

    def audit(self, files):
        root = os.path.join(self.dir, "tree", "Granite", "vulkan")
        shutil.rmtree(root, ignore_errors=True)
        os.makedirs(root)
        for name, text in files.items():
            os.makedirs(os.path.dirname(os.path.join(root, name)), exist_ok=True)
            with open(os.path.join(root, name), "w") as f:
                f.write(text)
        r = subprocess.run([sys.executable, "-I", AUDIT, os.path.join(self.dir, "tree"), "--log",
                            os.path.join(self.dir, "log")], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def fails(self, files, *named):
        code, out = self.audit(files)
        self.assertEqual(code, 1, out)
        for name in named:
            self.assertIn(name, out)
        return out

    def changed(self, path, old, new):
        files = granite()
        self.assertIn(old, files[path])
        files[path] = files[path].replace(old, new, 1)
        return files

    def test_the_expected_waits_and_guards_pass(self):
        code, out = self.audit(granite())
        self.assertEqual(code, 0, out)

    def test_an_unlisted_wait_fails_and_is_named(self):
        for wait in ("table.vkWaitForFences(d, 1, &f, VK_TRUE, UINT64_MAX);", "table->vkQueueWaitIdle(q);",
                     "vkDeviceWaitIdle(d);", "info.timeout = UINT64_MAX;", "wait(UINT64_MAX);",
                     "table.vkWaitForFences(d, 1, &f,\n\t\t\t                      VK_TRUE, UINT64_MAX);",
                     "table->vkWaitForFences(d, 1, &f, VK_TRUE, ~0ull);",
                     "table->vkWaitForFences(d, 1, &f, VK_TRUE, std::numeric_limits<uint64_t>::max());",
                     "table->vkGetQueryPoolResults(d, p, 0, 1, 8, &x, 8, VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT);",
                     'LOGE("see http://x"); table->vkDeviceWaitIdle(d);'):
            with self.subTest(wait=wait):
                out = self.fails({**granite(), "fence.cpp": "void FenceHolder::wait()\n{\n\tif (x)\n\t{\n\t\t" + wait +
                                  "\n\t}\n}\n"}, "fence.cpp FenceHolder::wait")
                self.assertNotIn("device.cpp", out)

    def test_a_wait_in_a_header(self):
        for name in ("fence.hpp", "fence.h"):
            with self.subTest(name=name):
                self.fails({**granite(), name: "inline void f(VkDevice d)\n{\n\tvkDeviceWaitIdle(d);\n}\n"}, name + " f")

    def test_the_listed_function_in_another_file(self):
        self.fails({**granite(), "managers/device.cpp": granite()["device.cpp"]},
                   "managers/device.cpp Device::wait_idle_nolock")

    def test_a_second_wait_in_a_listed_function(self):
        self.fails(self.changed("device.cpp", "void Device::wait_idle_nolock()\n{\n",
                                "void Device::wait_idle_nolock()\n{\n\ttable->vkQueueWaitIdle(q);\n"),
                   "device.cpp Device::wait_idle_nolock")

    def test_a_listed_wait_that_is_gone(self):
        self.fails(self.changed("device.cpp", "void Device::submit_batches()\n{\n\twait(UINT64_MAX);",
                                "void Device::submit_batches()\n{\n"), "device.cpp Device::submit_batches")
        self.fails({"x.cpp": "int a;\n"}, *(f"{path} {function}" for path, function in audit.ALLOWED))

    def test_a_guard_that_is_gone(self):
        self.assertEqual({function for _, function in audit.GUARDS},
                         {"Device::PerFrame::wait", "Device::wait_idle_nolock", "Context::destroy_device",
                          "Context::destroy_instance"})
        for (path, function), guards in audit.GUARDS.items():
            for guard in guards:
                with self.subTest(guard=guard):
                    # In a comment it guards nothing, and the wait it guarded is still there
                    self.fails(self.changed(path, guard, "/* " + guard + " */ " +
                                            ("vkDeviceWaitIdle(d);" if "vkDeviceWaitIdle" in guard else "")),
                               f"{path} {function}: a guard is gone")

    def test_comments_strings_and_comparisons_are_not_waits(self):
        code, out = self.audit({**granite(), "fence.cpp": """void f(uint64_t timeout)
{
\t// vkDeviceWaitIdle(d) doesn't take a timeout: "
\tLOGE("vkDeviceWaitIdle(d) \\" failed");
\tconst char quote = '"'; // vkDeviceWaitIdle(d)
\tconst bool forever = timeout == UINT64_MAX || ~0ull == timeout;
\tint64_t first = std::numeric_limits<int64_t>::max();
}
"""})
        self.assertEqual(code, 0, out)

    def test_a_tree_without_granite(self):
        self.fails({}, "no Granite sources")


if __name__ == "__main__":
    unittest.main()

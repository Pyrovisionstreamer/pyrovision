#!/usr/bin/env python3
"""Print the include/define flags of a unit test's compile command, source root swapped to this
worktree. argv: <reference build dir> <reference src root> <my src root> <test file basename>"""
import json, shlex, sys
build, ref_root, my_root, test = sys.argv[1:5]
for c in json.load(open(build + "/compile_commands.json")):
    if c["file"].endswith("/" + test):
        args = shlex.split(c["command"])
        out = []
        it = iter(args[1:])
        for a in it:
            if a in ("-isystem", "-I", "-D"):
                out += [a, next(it).replace(ref_root, my_root)]
            elif a.startswith(("-I", "-D", "-isystem")) or a.startswith("-std"):
                out.append(a.replace(ref_root, my_root))
        print(" ".join(shlex.quote(a) for a in out))
        break
else:
    sys.exit("no compile command for " + test)

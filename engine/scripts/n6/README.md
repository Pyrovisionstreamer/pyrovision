# engine/scripts/n6: N6's test helpers

These helpers are outside the patch queue. How and when to use them is in `docs/design/n6-handbook.md` §4.

| File | What |
|---|---|
| `build_unit.sh` + `flags.py` | Build and run one unit suite in seconds, plain or under ASan/UBSan, against the patched tree. It borrows a configured build's flags and gtest. Use it for mutants: change one line, build, and show a test fails |
| `fuzz_0152.cpp` | The TV differential's randomized part: it drives 0152's controller through 400 random sessions at TV values and prints a hash. Build it against the last release's tree and the new tree, and the hashes must match. `-DRD1_SANITY` plants a change, and that hash must differ |

## The fuzz check

Build and run it under the heavy lock:

```
c++ -std=gnu++23 -O2 -Wall -Wextra -I<release tree>/ engine/scripts/n6/fuzz_0152.cpp -o fuzz-base && ./fuzz-base 400
c++ -std=gnu++23 -O2 -Wall -Wextra -I<new tree>/     engine/scripts/n6/fuzz_0152.cpp -o fuzz-new  && ./fuzz-new 400
```

Here `<tree>` is a patched `engine/work/vibepollo`. The last line of each run is the hash. Release 41's hash was
`8ba87e66161f31e7`, and it held through 0176.

# PyroWave capability fixtures

Feature dumps in the format `PyroWaveNative.nativeProbe` prints (`key=value`, device
properties as `device.N.key`), for `PyroCapabilityTest` and `device_rules_test.cpp`.

`device.N.unmet` is the verdict of `Facts::unmet()` in `pyrowave_device_rules.h`, empty when the
device passes. After a change to the rule or to a dump, write it again from `tv/app/src`:

```
g++ -std=c++20 -o <build folder>/device_rules_test main/jni/pyrowave-renderer/tests/device_rules_test.cpp
<build folder>/device_rules_test --annotate <dump> > <new dump>
```

| File | Source |
|---|---|
| `oneplus12-adreno750.dump` | Real values: gpuinfo.org report 44377 (OnePlus 12, Adreno (TM) 750, Vulkan 1.3.128, driver 512.762.39), https://vulkan.gpuinfo.org/displayreport.php?id=44377, read 2026-10-22. `vendorID` is the report's 0x5143; `driverVersion` and `deviceID` are left 0 (the decision does not use them). The OnePlus 12 passed every decoder requirement in the 2026-10-21 sweeps. |
| `firetv4kmax2-powervr.dump` | **Synthetic**, from what we know of the Fire TV Stick 4K Max (2nd gen): PowerVR GPU (vendor 0x1010), subgroup size 1, Vulkan below 1.3 (`docs/research/pyrowave/README.md`). Its userspace is 32-bit, so the app never even loads the library there (level 0); this file checks level 2 as well. |
| `powervr-vk13-subgroup1.dump` | **Synthetic**: a 64-bit PowerVR-family box that reports Vulkan 1.3 with all the features Artemis checked but a subgroup size of 1 (the Google TV Streamer class in `findings.md`). Artemis's probe would pass it and the decoder would fail later; ours must refuse it. |

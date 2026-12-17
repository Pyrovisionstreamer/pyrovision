# `kscreen-doctor -j` replies

Real replies, unchanged, recorded on 2026-11-30 in desktop test VMs
(maintainer tools, not in this repository), in the logged-in Plasma Wayland session. The tests in
`src/platform/linux/kde.rs` parse them.

| File | Guest OS | Plasma (kwin, libkscreen) | Outputs |
|---|---|---|---|
| `plasma-6.3-one.json` | Debian 13 | kwin 6.3.6, libkscreen 6.3.4 | one virtio-gpu output |
| `plasma-6.3-two.json` | Debian 13 | same | two outputs side by side (a second virtio-gpu device) |
| `plasma-6.3-second-off-scaled.json` | Debian 13 | same | the second turned off, the first at scale 1.5 |
| `plasma-6.8-one.json` | Fedora 45 | kwin 6.8.1, libkscreen 6.8.1 | one output |
| `plasma-6.8-two.json` | Fedora 45 | same | two outputs; KDE lists the right one first |
| `plasma-6.8-second-off-scaled.json` | Fedora 45 | same | `Virtual-1` turned off, `Virtual-2` at scale 1.5 |

The two-output replies come from a VM started with a second `virtio-gpu-pci` device and a second
VNC display (a scratch copy of the test VM); the off and scaled states were set with
`kscreen-doctor output.<name>.disable` and `output.<name>.scale.1.5`.

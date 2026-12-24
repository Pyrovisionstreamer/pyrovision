Licences of the drivers and driver tools Pyrovision installs that come from other projects.
The two MIT LICENSE files are those projects' own texts; the MS-PL file is Microsoft's text
from Windows-driver-samples; the SudoVDA file quotes its README and the copyright notice of
its driver source.

libvirtualdisplay-LICENSE.txt
    libvirtualdisplay v1.6.4 (https://github.com/Nonary/libvirtualdisplay): the virtual
    display driver, its probe and the Vulkan HDR layer in drivers\sunshine. MIT License: the
    LICENSE in its release archive libvirtualdisplay-1.6.4-windows-x64.zip, the release this
    build pins (third-party/libvirtualdisplay-release/windows-x64.json in the source). This
    text is for that release only; a build pointed at another copy of the driver
    (SUNSHINE_LIBVIRTUALDISPLAY_PREBUILT_DIR) ships whatever that copy is.

nefcon-LICENSE.txt
    nefconc.exe 1.14.0 (https://github.com/nefarius/nefcon), the driver install tool in
    drivers\sunshine and drivers\sudovda. MIT License: the LICENSE at tag v1.14.0.

SudoVDA-licence-statement.txt
    SudoVDA (https://github.com/SudoMaker/SudoVDA), the fallback virtual display driver in
    drivers\sudovda. The repository has no licence file; this file quotes the licence
    statement of its README word for word, with where it was read.

Windows-driver-samples-LICENSE.txt
    The Microsoft Public License (MS-PL): the LICENSE file of Microsoft's Windows-driver-samples
    repository (https://github.com/microsoft/Windows-driver-samples) at commit
    d43983a97c79e5e7eafb4948fd2678f5e709838b, the commit that added its Indirect Display
    Driver sample (video/IndirectDisplay/IddSampleDriver). SudoVDA's README says "please
    consult Microsoft for their license" (quoted in full in SudoVDA-licence-statement.txt),
    and its driver source keeps Microsoft's copyright notice, which that file also quotes.

usbip-win2's licence is drivers\usbip-win2\LICENSE.txt, installed with that driver when it is
chosen; the DualSense USB/IP parts' notices are in licenses\dualsense_usbip_NOTICES.txt.

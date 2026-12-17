package ca.pyrovision.tv.pyrowave;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;

public class PyroCapabilityTest {

    static String fixture(String name) throws IOException {
        try (InputStream in = PyroCapabilityTest.class.getResourceAsStream("/pyrowave/" + name)) {
            assertNotNull(name, in);
            return new String(in.readAllBytes(), StandardCharsets.UTF_8);
        }
    }

    @Test
    public void onePlus12Passes() throws IOException {
        PyroCapability.Dump d = PyroCapability.parseDump(fixture("oneplus12-adreno750.dump"));
        assertEquals("0.6.0", d.global.get("pyrowaveApi"));
        assertEquals(1, d.devices.size());
        PyroCapability.Device dev = d.devices.get(0);
        assertEquals("Adreno (TM) 750", dev.name());
        assertNull(PyroCapability.unmet(dev));
        assertEquals(dev, PyroCapability.capableDevice(d, null));
    }

    @Test
    public void fireTvFails() throws IOException {
        assertEquals("32-bit app process (no PyroWave library)", PyroCapability.level0(false));
        PyroCapability.Dump d = PyroCapability.parseDump(fixture("firetv4kmax2-powervr.dump"));
        String[] why = new String[1];
        assertNull(PyroCapability.capableDevice(d, why));
        assertEquals("PowerVR Rogue GE9215: no shaderInt16", why[0]);
    }

    @Test
    public void shieldPassesOnTheVulkan11Branch() throws IOException {
        PyroCapability.Dump d = PyroCapability.parseDump(fixture("shield-tegrax1.dump"));
        PyroCapability.Device dev = d.devices.get(0);
        assertEquals("NVIDIA Tegra X1 (nvgpu)", dev.name());
        assertEquals(PyroCapability.VK_API_1_1, PyroCapability.usedVersion(dev));
        assertNull(PyroCapability.unmet(dev));
        assertEquals(dev, PyroCapability.capableDevice(d, null));
    }

    @Test
    public void shieldRefusals() throws IOException {
        String f = "shield-tegrax1.dump";
        assertEquals("no VK_KHR_create_renderpass2", PyroCapability.unmet(tweak(f, "extCreateRenderpass2", "0")));
        assertEquals("no VK_EXT_subgroup_size_control", PyroCapability.unmet(tweak(f, "extSubgroupSizeControl", "0")));
        assertEquals("no subgroup size control", PyroCapability.unmet(tweak(f, "computeFullSubgroups", "0")));
        assertEquals("no 8- and 16-bit storage or large texel buffers",
                PyroCapability.unmet(tweak(f, "maxTexelBufferElements", "65536")));
        assertEquals("no shaderStorageImageWriteWithoutFormat",
                PyroCapability.unmet(tweak(f, "shaderStorageImageWriteWithoutFormat", "0")));
        assertNull(PyroCapability.unmet(tweak(f, "storageBuffer16BitAccess", "0")));
        PyroCapability.Device v12 = tweak(f, "usedApiVersion", "4202496");
        assertEquals("Vulkan 1.2 under a 1.3 instance (not supported yet)", PyroCapability.unmet(v12));
    }

    @Test
    public void forcedVulkan11OnA13Device() throws IOException {
        String text = fixture("oneplus12-adreno750.dump").replace("device.0.apiVersion=4206720",
                "device.0.apiVersion=4206720\ndevice.0.usedApiVersion=4198400");
        PyroCapability.Device dev = PyroCapability.parseDump(text).devices.get(0);
        assertEquals("no VK_KHR_create_renderpass2", PyroCapability.unmet(dev));
        dev = PyroCapability.parseDump(text + "device.0.extCreateRenderpass2=1\ndevice.0.extSubgroupSizeControl=1\n")
                .devices.get(0);
        assertNull(PyroCapability.unmet(dev));
    }

    @Test
    public void subgroupSizeOneFailsWhereArtemisPassed() throws IOException {
        PyroCapability.Device dev = PyroCapability.parseDump(fixture("powervr-vk13-subgroup1.dump")).devices.get(0);
        for (String f : new String[]{"shaderInt16", "storageBuffer8BitAccess", "timelineSemaphore",
                "subgroupSizeControl", "computeFullSubgroups", "synchronization2"}) {
            assertEquals(f, 1, dev.get(f));
        }
        assertEquals("subgroup size outside 4..128", PyroCapability.unmet(dev));
    }

    private static PyroCapability.Device tweak(String fixture, String key, String value) throws IOException {
        String text = fixture(fixture).replaceAll("(?m)^device\\.0\\." + key + "=.*$", "device.0." + key + "=" + value);
        return PyroCapability.parseDump(text).devices.get(0);
    }

    @Test
    public void eachRequirementIsChecked() throws IOException {
        String f = "oneplus12-adreno750.dump";
        assertEquals("Vulkan older than 1.1", PyroCapability.unmet(tweak(f, "apiVersion", "4194404")));
        assertEquals("no shaderInt16", PyroCapability.unmet(tweak(f, "shaderInt16", "0")));
        assertNull(PyroCapability.unmet(tweak(f, "timelineSemaphore", "0")));
        assertNull(PyroCapability.unmet(tweak(f, "synchronization2", "0")));
        assertEquals("no subgroup size control", PyroCapability.unmet(tweak(f, "subgroupSizeControl", "0")));
        assertEquals("no subgroup size control", PyroCapability.unmet(tweak(f, "computeFullSubgroups", "0")));
        assertEquals("no subgroups in compute", PyroCapability.unmet(tweak(f, "subgroupSupportedStages", "31")));
        assertEquals("missing subgroup operations", PyroCapability.unmet(tweak(f, "subgroupSupportedOperations", "31")));
        assertNull(PyroCapability.unmet(tweak(f, "subgroupSupportedOperations", "63")));
    }

    @Test
    public void subgroupSizeRange() throws IOException {
        String f = "oneplus12-adreno750.dump";
        assertNull(PyroCapability.unmet(tweak(f, "requiredSubgroupSizeStages", "0")));
        PyroCapability.Device wide = tweak(f, "maxSubgroupSize", "256");
        assertNull(PyroCapability.unmet(wide));
        String text = fixture(f).replace("maxSubgroupSize=128", "maxSubgroupSize=256")
                .replace("requiredSubgroupSizeStages=32", "requiredSubgroupSizeStages=16");
        assertEquals("subgroup size not selectable in compute",
                PyroCapability.unmet(PyroCapability.parseDump(text).devices.get(0)));
        text = fixture(f).replace("minSubgroupSize=64", "minSubgroupSize=2").replace("maxSubgroupSize=128", "maxSubgroupSize=2");
        assertEquals("subgroup size outside 4..128", PyroCapability.unmet(PyroCapability.parseDump(text).devices.get(0)));
    }

    @Test
    public void texelBuffersStandInForEightBitStorage() throws IOException {
        String f = "oneplus12-adreno750.dump";
        assertNull(PyroCapability.unmet(tweak(f, "storageBuffer8BitAccess", "0")));
        String text = fixture(f).replace("storageBuffer8BitAccess=1", "storageBuffer8BitAccess=0")
                .replace("maxTexelBufferElements=134217728", "maxTexelBufferElements=65536");
        assertEquals("no 8- and 16-bit storage or large texel buffers",
                PyroCapability.unmet(PyroCapability.parseDump(text).devices.get(0)));
    }

    @Test
    public void eightBitStorageCountsOnlyWithSixteenBitStorage() throws IOException {
        String small = fixture("oneplus12-adreno750.dump").replace("maxTexelBufferElements=134217728", "maxTexelBufferElements=65536");
        assertNull(PyroCapability.unmet(PyroCapability.parseDump(small).devices.get(0)));
        assertNull(PyroCapability.unmet(PyroCapability.parseDump(small + "device.0.storageBuffer16BitAccess=1\n").devices.get(0)));
        assertEquals("no 8- and 16-bit storage or large texel buffers",
                PyroCapability.unmet(PyroCapability.parseDump(small + "device.0.storageBuffer16BitAccess=0\n").devices.get(0)));
        assertNull(PyroCapability.unmet(PyroCapability.parseDump(fixture("oneplus12-adreno750.dump")
                + "device.0.storageBuffer16BitAccess=0\n").devices.get(0)));
    }

    @Test
    public void storageWritesWithoutFormatOnlyBelowVulkan13() throws IOException {
        String f = fixture("oneplus12-adreno750.dump") + "device.0.shaderStorageImageWriteWithoutFormat=0\n";
        assertNull(PyroCapability.unmet(PyroCapability.parseDump(f).devices.get(0)));
        String vk11 = f.replace("device.0.apiVersion=4206720", "device.0.apiVersion=4206720\ndevice.0.usedApiVersion=4198400")
                + "device.0.extCreateRenderpass2=1\ndevice.0.extSubgroupSizeControl=1\n";
        assertEquals("no shaderStorageImageWriteWithoutFormat", PyroCapability.unmet(PyroCapability.parseDump(vk11).devices.get(0)));
    }

    @Test
    public void usedSummaryNamesVersionAndExtensions() throws IOException {
        PyroCapability.Device dev = PyroCapability.parseDump(fixture("shield-tegrax1.dump")).devices.get(0);
        String s = PyroCapability.usedSummary(dev);
        assertTrue(s, s.startsWith("NVIDIA Tegra X1 (nvgpu): usedApiVersion=4198400 (1.1) "));
        assertTrue(s, s.contains(" extCreateRenderpass2=1") && s.contains(" extSubgroupSizeControl=1")
                && s.contains(" ext8BitStorage=0") && s.contains(" extSynchronization2=0"));
        dev = PyroCapability.parseDump(fixture("oneplus12-adreno750.dump")).devices.get(0);
        assertTrue(PyroCapability.usedSummary(dev), PyroCapability.usedSummary(dev).contains("usedApiVersion=absent (1.3)"));
    }

    @Test
    public void sizeRefusalSaysCapped() {
        PyroCapability.SelfTest t = PyroCapability.parseSelfTest(
                "ok=1\nencoder=0\nusedApiVersion=4198400\ndecodeMedianUs=6000\ndecodeP95Us=6258\n");
        assertEquals(-1, PyroCapability.sizeResult(t));
        assertTrue(PyroCapability.sizeRefusal(t), PyroCapability.sizeRefusal(t).startsWith("capped: "));
        assertEquals("failed", PyroCapability.sizeRefusal(PyroCapability.parseSelfTest("ok=0\n")));
        t = PyroCapability.parseSelfTest("ok=1\nencoder=0\nusedApiVersion=4206720\ndecodeMedianUs=6000\ndecodeP95Us=6258\n");
        assertNull(PyroCapability.sizeRefusal(t));
        assertTrue(t.toString(), t.toString().endsWith(" usedApiVersion=4206720"));
    }

    @Test
    public void picksTheFirstCapableDevice() throws IOException {
        String text = fixture("firetv4kmax2-powervr.dump")
                + fixture("oneplus12-adreno750.dump").replace("device.0.", "device.1.").replaceAll("(?m)^(pyrowaveApi|loaderVersion)=.*$", "");
        PyroCapability.Dump d = PyroCapability.parseDump(text);
        assertEquals(2, d.devices.size());
        assertEquals("Adreno (TM) 750", PyroCapability.capableDevice(d, null).name());
    }

    @Test
    public void emptyOrBrokenDumps() {
        String[] why = new String[1];
        assertNull(PyroCapability.capableDevice(PyroCapability.parseDump(""), why));
        assertEquals("no Vulkan devices", why[0]);
        assertNull(PyroCapability.capableDevice(PyroCapability.parseDump(null), why));
        PyroCapability.Dump d = PyroCapability.parseDump("device.x.deviceName=a\ngarbage\n=1\ndevice.0.apiVersion=notanumber\n");
        assertEquals(1, d.devices.size());
        assertEquals(0, d.devices.get(0).get("apiVersion"));
        assertEquals("Vulkan older than 1.1", PyroCapability.unmet(d.devices.get(0)));
    }

    @Test
    public void levelsZeroAndOne() {
        assertNull(PyroCapability.level0(true));
        assertNotNull(PyroCapability.level0(false));
        assertNull(PyroCapability.level1(true));
        assertEquals("no Vulkan 1.1", PyroCapability.level1(false));
        assertEquals(0x401000, PyroCapability.VULKAN_1_1);
    }

    @Test
    public void selfTestReadsTheWholeSubmission() {
        PyroCapability.SelfTest t = PyroCapability.parseSelfTest(
                "device=Adreno (TM) 750\nfragmentPath=1\nhint=fragment\npath=fragment\nencoder=0\nframeBytes=8\n"
                        + "decodeMedianUs=3870\ndecodeP95Us=3950\nsubmitMedianUs=4280\nsubmitP95Us=4410\n"
                        + "timedDecodes=30\nwarmUpDecodes=8\ncapped=0\nskippedTicks=0\ngpuTimestamps=1\nok=1\n");
        assertEquals(3950, t.p95Us);
        assertEquals(4280, t.submitMedianUs);
        assertEquals(4410, t.submitP95Us);
        assertEquals(30, t.timedDecodes);
        assertFalse(t.capped);
        assertTrue(t.gpuTimestamps);
        assertNull(PyroCapability.judgeSelfTest(t));
        assertEquals(3950, PyroCapability.sizeResult(t));
        assertEquals("ok=true device=Adreno (TM) 750 path=fragment encoder=false frameBytes=8 (empty frame timed) median=3870us "
                + "p95=3950us submission median=4280us p95=4410us n=30 psnr=NaN", t.toString());

        PyroCapability.SelfTest heavyPass = PyroCapability.parseSelfTest(
                "encoder=0\ndecodeMedianUs=8000\ndecodeP95Us=8300\nsubmitMedianUs=9000\nsubmitP95Us=9400\ntimedDecodes=30\nok=1\n");
        assertNull(PyroCapability.judgeSelfTest(heavyPass));

        PyroCapability.SelfTest capped = PyroCapability.parseSelfTest(
                "encoder=0\ndecodeMedianUs=610000\ndecodeP95Us=640000\nsubmitMedianUs=610000\nsubmitP95Us=640000\n"
                        + "timedDecodes=7\ncapped=1\ngpuTimestamps=0\nok=1\n");
        assertTrue(capped.capped);
        assertFalse(capped.gpuTimestamps);
        assertEquals(7, capped.timedDecodes);
        assertTrue(PyroCapability.isTimingFailure(capped));
        assertTrue(capped.toString(), capped.toString().contains(
                "n=7 (time budget reached) (wall times: no GPU timestamps)"));

        for (String cut : new String[] {"timedDecodes=1\ncapped=1\n", "timedDecodes=7\ncapped=1\n", "timedDecodes=29\n"}) {
            PyroCapability.SelfTest fast = PyroCapability.parseSelfTest(
                    "encoder=0\ndecodeMedianUs=3900\ndecodeP95Us=4000\nsubmitMedianUs=4300\nsubmitP95Us=4400\n" + cut + "ok=1\n");
            String why = PyroCapability.judgeSelfTest(fast);
            assertTrue(cut, why != null && why.startsWith("the timing run was cut short: "));
            assertTrue(why, why.endsWith(" of 30 decodes in its time budget"));
            assertTrue(cut, PyroCapability.isTimingFailure(fast));
            assertEquals(cut, -1, PyroCapability.sizeResult(fast));
        }
        assertEquals("the timing run was cut short: 7 of 30 decodes in its time budget", PyroCapability.judgeSelfTest(
                PyroCapability.parseSelfTest("encoder=0\ndecodeP95Us=4000\ntimedDecodes=7\ncapped=1\nok=1\n")));

        PyroCapability.SelfTest older = PyroCapability.parseSelfTest("encoder=1\ndecodeMedianUs=3000\ndecodeP95Us=3500\nok=1\n");
        assertEquals(-1, older.submitP95Us);
        assertEquals(-1, older.timedDecodes);
        assertTrue(older.gpuTimestamps);
    }

    @Test
    public void selfTestJudgement() {
        PyroCapability.SelfTest ok = PyroCapability.parseSelfTest(
                "device=Adreno (TM) 750\nfragmentPath=1\nencoder=1\nframeBytes=388800\ndecodeMedianUs=4300\n"
                        + "decodeP95Us=4900\nroundTripPsnrY=41.7\nok=1\n");
        assertTrue(ok.ok);
        assertTrue(ok.encoder);
        assertEquals(4900, ok.p95Us);
        assertEquals(41.7, ok.psnr, 1e-9);
        assertNull(PyroCapability.judgeSelfTest(ok));

        PyroCapability.SelfTest slow = PyroCapability.parseSelfTest("encoder=1\ndecodeMedianUs=8000\ndecodeP95Us=9000\nroundTripPsnrY=40\nok=1\n");
        assertEquals("decode too slow: p95 9.0 ms at 1080p (limit 8.333 ms)", PyroCapability.judgeSelfTest(slow));

        assertTrue(PyroCapability.isTimingFailure(slow));
        assertFalse(PyroCapability.isTimingFailure(ok));

        PyroCapability.SelfTest garbage = PyroCapability.parseSelfTest("encoder=1\ndecodeMedianUs=3000\ndecodeP95Us=3000\nroundTripPsnrY=12.5\nok=1\n");
        assertEquals("round trip PSNR 12.5 dB", PyroCapability.judgeSelfTest(garbage));
        assertFalse(PyroCapability.isTimingFailure(garbage));
        assertNull(PyroCapability.judgeSelfTest(PyroCapability.parseSelfTest(
                "encoder=1\ndecodeMedianUs=3000\ndecodeP95Us=3000\nroundTripPsnrY=24.0\nok=1\n")));

        PyroCapability.SelfTest decodeOnly = PyroCapability.parseSelfTest("encoder=0\ndecodeMedianUs=3000\ndecodeP95Us=3500\nok=1\n");
        assertNull(PyroCapability.judgeSelfTest(decodeOnly));

        PyroCapability.SelfTest failed = PyroCapability.parseSelfTest("ok=0\nerror=renderer setup failed\n");
        assertFalse(failed.ok);
        assertEquals("self-test failed: renderer setup failed", PyroCapability.judgeSelfTest(failed));
        assertEquals("self-test reported no decode time", PyroCapability.judgeSelfTest(PyroCapability.parseSelfTest("ok=1\n")));
    }

    @Test
    public void cacheKeyChangesWithBuildVersionBitstreamAndLibrary() {
        String lib = "1a2b3c4d-1282192";
        String a = PyroCapability.cacheKey("OnePlus/CPH2581/OP5929L1:14/UKQ1/1:user/release-keys", 1, "186f0393", lib);
        assertFalse(a.equals(PyroCapability.cacheKey("OnePlus/CPH2581/OP5929L1:15/UKQ1/2:user/release-keys", 1, "186f0393", lib)));
        assertFalse(a.equals(PyroCapability.cacheKey("OnePlus/CPH2581/OP5929L1:14/UKQ1/1:user/release-keys", 2, "186f0393", lib)));
        assertFalse(a.equals(PyroCapability.cacheKey("OnePlus/CPH2581/OP5929L1:14/UKQ1/1:user/release-keys", 1, "deadbeef", lib)));
        assertFalse(a.equals(PyroCapability.cacheKey("OnePlus/CPH2581/OP5929L1:14/UKQ1/1:user/release-keys", 1, "186f0393",
                "99999999-1282192")));
        assertTrue(a.contains("|" + lib + "|"));
        assertFalse(a.equals("OnePlus/CPH2581/OP5929L1:14/UKQ1/1:user/release-keys|1|186f0393"));
        assertFalse(a.equals("OnePlus/CPH2581/OP5929L1:14/UKQ1/1:user/release-keys|1|186f0393|paths3"));
        assertFalse(a.equals("OnePlus/CPH2581/OP5929L1:14/UKQ1/1:user/release-keys|1|186f0393|" + lib + "|paths4"));
        assertEquals("paths6", PyroCapability.PROBE_SCHEMA);
        assertTrue(a.endsWith("|" + PyroCapability.PROBE_SCHEMA));
    }

    @Test
    public void theLibraryIdComesFromTheApksZipDirectory() throws Exception {
        java.io.File apk = java.io.File.createTempFile("pyrowave-lib", ".apk");
        try {
            byte[] lib = "not really a library".getBytes(java.nio.charset.StandardCharsets.UTF_8);
            byte[] renderer = "the renderer".getBytes(java.nio.charset.StandardCharsets.UTF_8);
            try (java.util.zip.ZipOutputStream z = new java.util.zip.ZipOutputStream(new java.io.FileOutputStream(apk))) {
                z.putNextEntry(new java.util.zip.ZipEntry("lib/arm64-v8a/libpyrowave-shared.so"));
                z.write(lib);
                z.closeEntry();
                z.putNextEntry(new java.util.zip.ZipEntry("lib/arm64-v8a/libpyrowave-renderer.so"));
                z.write(renderer);
                z.closeEntry();
            }
            java.util.zip.CRC32 crc = new java.util.zip.CRC32();
            crc.update(lib);
            java.util.zip.CRC32 crc2 = new java.util.zip.CRC32();
            crc2.update(renderer);
            String id = PyroProbe.libraryIdIn(java.util.List.of(apk.getPath()), new String[] {"x86_64", "arm64-v8a"});
            assertEquals(PyroProbe.libraryId(crc.getValue(), lib.length) + "+" + PyroProbe.libraryId(crc2.getValue(), renderer.length), id);
            assertEquals(String.format("%08x-%d+%08x-%d", crc.getValue(), lib.length, crc2.getValue(), renderer.length), id);
            assertEquals("none", PyroProbe.libraryIdIn(java.util.List.of(apk.getPath()), new String[] {"x86_64"}));
            assertEquals("none", PyroProbe.libraryIdIn(java.util.Arrays.asList(null, "/nonexistent.apk"), new String[] {"arm64-v8a"}));
        } finally {
            assertTrue(apk.delete());
        }
    }

    @Test
    public void largerSizesRecordTheirTimeOrAFailure() {
        assertEquals(2, PyroCapability.SIZE_TESTS.length);
        assertEquals(PyroModes.Tier.P1440, PyroCapability.SIZE_TESTS[0]);
        assertEquals(PyroModes.Tier.P2160, PyroCapability.SIZE_TESTS[1]);
        assertEquals(16_000, PyroCapability.sizeResult(PyroCapability.parseSelfTest(
                "encoder=1\ndecodeMedianUs=15000\ndecodeP95Us=16000\nroundTripPsnrY=38.0\nok=1\n")));
        assertEquals(-1, PyroCapability.sizeResult(PyroCapability.parseSelfTest("ok=0\nerror=renderer setup failed\n")));
        assertEquals(-1, PyroCapability.sizeResult(PyroCapability.parseSelfTest(
                "encoder=1\ndecodeMedianUs=15000\ndecodeP95Us=16000\nroundTripPsnrY=11.0\nok=1\n")));
        assertEquals(-1, PyroCapability.sizeResult(PyroCapability.parseSelfTest("ok=1\n")));
        assertEquals(-1, PyroCapability.sizeResult(null));
        assertEquals(9_000, PyroCapability.sizeResult(PyroCapability.parseSelfTest(
                "encoder=0\ndecodeMedianUs=8000\ndecodeP95Us=9000\nok=1\n")));
        assertEquals(9_000, PyroCapability.sizeResult(PyroCapability.parseSelfTest(
                "usedApiVersion=4206720\nencoder=0\ndecodeMedianUs=8000\ndecodeP95Us=9000\nok=1\n")));
        for (String used : new String[] {"4198578", "4198400", "4202496"}) {
            PyroCapability.SelfTest t = PyroCapability.parseSelfTest(
                    "usedApiVersion=" + used + "\nencoder=0\ndecodeMedianUs=7000\ndecodeP95Us=7900\nok=1\n");
            assertEquals(used, -1, PyroCapability.sizeResult(t));
            assertNull(used, PyroCapability.judgeSelfTest(t));
        }
        assertEquals(18_300, PyroCapability.sizeResult(PyroCapability.parseSelfTest(
                "usedApiVersion=4198578\nencoder=1\ndecodeP95Us=18300\nroundTripPsnrY=38.0\nok=1\n")));
        assertEquals(4198578, PyroCapability.parseSelfTest("usedApiVersion=4198578\n").usedApiVersion);
        assertEquals(-1, PyroCapability.parseSelfTest("ok=1\n").usedApiVersion);
    }
}

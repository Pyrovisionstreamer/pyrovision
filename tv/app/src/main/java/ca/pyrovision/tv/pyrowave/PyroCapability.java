package ca.pyrovision.tv.pyrowave;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;

public final class PyroCapability {
    public static final int VULKAN_1_1 = 0x401000;
    static final long VK_API_1_1 = (1L << 22) | (1L << 12);
    static final long VK_API_1_2 = (1L << 22) | (2L << 12);
    static final long VK_API_1_3 = (1L << 22) | (3L << 12);

    static final int VK_SHADER_STAGE_COMPUTE = 0x20;
    static final int SUBGROUP_BASIC = 0x1, SUBGROUP_VOTE = 0x2, SUBGROUP_ARITHMETIC = 0x4,
            SUBGROUP_BALLOT = 0x8, SUBGROUP_SHUFFLE = 0x10, SUBGROUP_SHUFFLE_RELATIVE = 0x20;
    static final int REQUIRED_SUBGROUP_OPS = SUBGROUP_BASIC | SUBGROUP_VOTE | SUBGROUP_ARITHMETIC
            | SUBGROUP_BALLOT | SUBGROUP_SHUFFLE | SUBGROUP_SHUFFLE_RELATIVE;
    static final long MIN_TEXEL_BUFFER_ELEMENTS = 16L * 1024 * 1024;

    public static final int SELF_TEST_WIDTH = 1920;
    public static final int SELF_TEST_HEIGHT = 1080;
    public static final int SELF_TEST_ITERATIONS = 30;
    public static final long MAX_P95_DECODE_US = 1_000_000L / 60 / 2;
    public static final double MIN_ROUND_TRIP_PSNR = 20.0;

    private PyroCapability() {}

    public static String level0(boolean is64BitProcess) {
        if (!is64BitProcess) return "32-bit app process (no PyroWave library)";
        return null;
    }

    public static String level1(boolean vulkan11Hardware) {
        return vulkan11Hardware ? null : "no Vulkan 1.1";
    }

    public static final class Device {
        public final Map<String, String> props;

        Device(Map<String, String> props) {
            this.props = props;
        }

        public String name() {
            return props.getOrDefault("deviceName", "?");
        }

        public long get(String key) {
            String v = props.get(key);
            if (v == null) return 0;
            try {
                return Long.parseLong(v.trim());
            } catch (NumberFormatException e) {
                return 0;
            }
        }

        boolean flag(String key) {
            return get(key) != 0;
        }

        boolean flag(String key, boolean absent) {
            return props.containsKey(key) ? flag(key) : absent;
        }

        public String identity() {
            return name() + " / vendor " + get("vendorID") + " / device " + get("deviceID") + " / driver " + get("driverVersion");
        }
    }

    public static final class Dump {
        public final Map<String, String> global = new LinkedHashMap<>();
        public final List<Device> devices = new ArrayList<>();
    }

    public static Dump parseDump(String text) {
        Dump dump = new Dump();
        Map<Integer, Map<String, String>> byIndex = new TreeMap<>();
        if (text == null) return dump;
        for (String line : text.split("\n")) {
            int eq = line.indexOf('=');
            if (eq <= 0) continue;
            String key = line.substring(0, eq).trim();
            String value = line.substring(eq + 1).trim();
            if (key.startsWith("device.")) {
                int dot = key.indexOf('.', 7);
                if (dot < 0) continue;
                try {
                    int index = Integer.parseInt(key.substring(7, dot));
                    byIndex.computeIfAbsent(index, k -> new LinkedHashMap<>()).put(key.substring(dot + 1), value);
                } catch (NumberFormatException ignored) {
                }
            } else {
                dump.global.put(key, value);
            }
        }
        for (Map<String, String> props : byIndex.values()) dump.devices.add(new Device(props));
        return dump;
    }

    static long usedVersion(Device d) {
        if (d.props.containsKey("usedApiVersion")) return d.get("usedApiVersion") & ~0xFFFL;
        return Math.min(d.get("apiVersion") & ~0xFFFL, VK_API_1_3);
    }

    public static String usedSummary(Device d) {
        StringBuilder sb = new StringBuilder(d.name()).append(": usedApiVersion=");
        sb.append(d.props.containsKey("usedApiVersion") ? d.props.get("usedApiVersion") : "absent");
        long used = usedVersion(d);
        sb.append(" (").append(used >> 22).append('.').append((used >> 12) & 0x3FF).append(')');
        for (Map.Entry<String, String> e : d.props.entrySet()) {
            if (e.getKey().startsWith("ext")) sb.append(' ').append(e.getKey()).append('=').append(e.getValue());
        }
        return sb.toString();
    }

    public static String sizeRefusal(SelfTest t) {
        if (sizeResult(t) > 0) return null;
        if (t == null || !t.ok || t.p95Us <= 0) return "failed";
        if (cutShort(t)) return "cut short by the time budget";
        if (t.encoder && !(t.psnr >= MIN_ROUND_TRIP_PSNR)) return "failed: round trip PSNR " + t.psnr;
        if (emptyFrameOnOldVulkan(t)) return "capped: an empty frame timed on Vulkan below 1.3 says nothing above 1080p";
        return "not used";
    }

    public static String unmet(Device d) {
        if (d.get("apiVersion") < VK_API_1_1) return "Vulkan older than 1.1";
        long used = usedVersion(d);
        if (used == VK_API_1_2) return "Vulkan 1.2 under a 1.3 instance (not supported yet)";
        if (!d.flag("shaderInt16")) return "no shaderInt16";
        if (used < VK_API_1_3) {
            if (!d.flag("extCreateRenderpass2")) return "no VK_KHR_create_renderpass2";
            if (!d.flag("extSubgroupSizeControl")) return "no VK_EXT_subgroup_size_control";
            if (!d.flag("shaderStorageImageWriteWithoutFormat", true)) return "no shaderStorageImageWriteWithoutFormat";
        }
        if (!d.flag("subgroupSizeControl") || !d.flag("computeFullSubgroups")) return "no subgroup size control";
        if ((d.get("subgroupSupportedStages") & VK_SHADER_STAGE_COMPUTE) == 0) return "no subgroups in compute";
        if ((d.get("subgroupSupportedOperations") & REQUIRED_SUBGROUP_OPS) != REQUIRED_SUBGROUP_OPS) {
            return "missing subgroup operations";
        }
        long min = d.get("minSubgroupSize"), max = d.get("maxSubgroupSize");
        boolean fullRange = 4 <= min && 128 >= max;
        if (!fullRange) {
            if (min > 128 || max < 4) return "subgroup size outside 4..128";
            if ((d.get("requiredSubgroupSizeStages") & VK_SHADER_STAGE_COMPUTE) == 0) {
                return "subgroup size not selectable in compute";
            }
        }
        boolean payloadStorageBuffer = d.flag("storageBuffer8BitAccess") && d.flag("storageBuffer16BitAccess", true);
        if (!payloadStorageBuffer && d.get("maxTexelBufferElements") < MIN_TEXEL_BUFFER_ELEMENTS) {
            return "no 8- and 16-bit storage or large texel buffers";
        }
        return null;
    }

    public static Device capableDevice(Dump dump, String[] why) {
        if (dump.devices.isEmpty()) {
            if (why != null) why[0] = "no Vulkan devices";
            return null;
        }
        String first = null;
        for (Device d : dump.devices) {
            String reason = unmet(d);
            if (reason == null) return d;
            if (first == null) first = d.name() + ": " + reason;
        }
        if (why != null) why[0] = first;
        return null;
    }

    public static final class SelfTest {
        public boolean ok;
        public String error;
        public String device;
        public boolean encoder;
        public long frameBytes = -1;
        public long usedApiVersion = -1;
        public long medianUs = -1;
        public long p95Us = -1;
        public long submitMedianUs = -1;
        public long submitP95Us = -1;
        public int timedDecodes = -1;
        public boolean capped;
        public boolean gpuTimestamps = true;
        public double psnr = Double.NaN;
        public DecodePath path;

        @Override
        public String toString() {
            return "ok=" + ok + (error != null ? " error=" + error : "") + " device=" + device
                    + (path != null ? " path=" + path.label : "") + " encoder=" + encoder + " frameBytes=" + frameBytes
                    + (encoder ? "" : " (empty frame timed)")
                    + " median=" + medianUs + "us p95=" + p95Us + "us submission median=" + submitMedianUs + "us p95="
                    + submitP95Us + "us n=" + timedDecodes + (capped ? " (time budget reached)" : "")
                    + (gpuTimestamps ? "" : " (wall times: no GPU timestamps)") + " psnr=" + psnr
                    + (usedApiVersion >= 0 ? " usedApiVersion=" + usedApiVersion : "");
        }
    }

    public static SelfTest parseSelfTest(String text) {
        SelfTest t = new SelfTest();
        Dump d = parseDump(text);
        Map<String, String> g = d.global;
        t.ok = "1".equals(g.get("ok"));
        t.error = g.get("error");
        t.device = g.get("device");
        t.encoder = "1".equals(g.get("encoder"));
        t.frameBytes = parseLong(g.get("frameBytes"), -1);
        t.usedApiVersion = parseLong(g.get("usedApiVersion"), -1);
        t.medianUs = parseLong(g.get("decodeMedianUs"), -1);
        t.p95Us = parseLong(g.get("decodeP95Us"), -1);
        t.submitMedianUs = parseLong(g.get("submitMedianUs"), -1);
        t.submitP95Us = parseLong(g.get("submitP95Us"), -1);
        t.timedDecodes = (int) parseLong(g.get("timedDecodes"), -1);
        t.capped = "1".equals(g.get("capped"));
        t.gpuTimestamps = !"0".equals(g.get("gpuTimestamps"));
        t.path = DecodePath.of(g.get("path"));
        try {
            if (g.containsKey("roundTripPsnrY")) t.psnr = Double.parseDouble(g.get("roundTripPsnrY"));
        } catch (NumberFormatException ignored) {
        }
        return t;
    }

    public static String judgeSelfTest(SelfTest t) {
        if (!t.ok) return "self-test failed" + (t.error != null ? ": " + t.error : "");
        if (t.p95Us < 0) return "self-test reported no decode time";
        if (cutShort(t)) {
            return "the timing run was cut short: " + Math.max(t.timedDecodes, 0) + " of " + SELF_TEST_ITERATIONS
                    + " decodes in its time budget";
        }
        if (t.p95Us > MAX_P95_DECODE_US) {
            return "decode too slow: p95 " + (t.p95Us / 100) / 10.0 + " ms at 1080p (limit " + MAX_P95_DECODE_US / 1000.0 + " ms)";
        }
        if (t.encoder && !(t.psnr >= MIN_ROUND_TRIP_PSNR)) return "round trip PSNR " + t.psnr + " dB";
        return null;
    }

    public static boolean isTimingFailure(SelfTest t) {
        return t != null && t.ok && (t.p95Us > MAX_P95_DECODE_US || cutShort(t));
    }

    static boolean cutShort(SelfTest t) {
        return t.capped || (t.timedDecodes >= 0 && t.timedDecodes < SELF_TEST_ITERATIONS);
    }

    public static String cacheKey(String buildFingerprint, long appVersionCode, String bitstreamId, String libraryId) {
        return buildFingerprint + "|" + appVersionCode + "|" + bitstreamId + "|" + libraryId + "|" + PROBE_SCHEMA;
    }

    static final String PROBE_SCHEMA = "paths6";

    public static final PyroModes.Tier[] SIZE_TESTS = {PyroModes.Tier.P1440, PyroModes.Tier.P2160};

    public static long sizeResult(SelfTest t) {
        if (t == null || !t.ok || t.p95Us <= 0 || cutShort(t)) return -1;
        if (t.encoder && !(t.psnr >= MIN_ROUND_TRIP_PSNR)) return -1;
        if (emptyFrameOnOldVulkan(t)) return -1;
        return t.p95Us;
    }

    static boolean emptyFrameOnOldVulkan(SelfTest t) {
        return !t.encoder && t.usedApiVersion >= 0 && (t.usedApiVersion & ~0xFFFL) < VK_API_1_3;
    }

    private static long parseLong(String s, long def) {
        if (s == null) return def;
        try {
            return Long.parseLong(s.trim());
        } catch (NumberFormatException e) {
            return def;
        }
    }
}

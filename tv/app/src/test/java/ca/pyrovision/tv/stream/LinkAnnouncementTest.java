package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import org.junit.Test;

import ca.pyrovision.tv.netcheck.NetTest;

public class LinkAnnouncementTest {
    @Test
    public void theHisenseOnFastEthernetAnnouncesAHundred() {
        assertEquals(100, LinkAnnouncement.linkMbps(true, 100, 100));
        assertEquals(100, LinkAnnouncement.linkMbps(true, 100, 0));
        assertEquals(100, LinkAnnouncement.linkMbps(true, 0, 100));
    }

    @Test
    public void theSlowerOfAdapterAndTestWins() {
        assertEquals(95, LinkAnnouncement.linkMbps(true, 1000, 95));
        assertEquals(100, LinkAnnouncement.linkMbps(true, 100, 170));
        assertEquals(1000, LinkAnnouncement.linkMbps(true, 1000, 0));
    }

    @Test
    public void nothingIsAnnouncedWithoutAWiredLinkOrAnythingKnown() {
        assertEquals(0, LinkAnnouncement.linkMbps(true, 0, 0));
        assertEquals(0, LinkAnnouncement.linkMbps(false, 0, 0));
        assertEquals(0, LinkAnnouncement.linkMbps(false, 866, 0));
        assertEquals(0, LinkAnnouncement.linkMbps(false, 0, 80));
        assertEquals(0, LinkAnnouncement.linkMbps(true, -1, -5));
    }

    @Test
    public void theEnginesBoundIsKept() {
        assertEquals(LinkAnnouncement.MAX_MBPS, LinkAnnouncement.linkMbps(true, 1000000, 0));
    }

    @Test
    public void sysfsSpeed() {
        assertEquals(100, LinkAnnouncement.parseSpeed("100\n"));
        assertEquals(1000, LinkAnnouncement.parseSpeed(" 1000 "));
        assertEquals(0, LinkAnnouncement.parseSpeed("-1"));
        assertEquals(0, LinkAnnouncement.parseSpeed("0"));
        assertEquals(0, LinkAnnouncement.parseSpeed(""));
        assertEquals(0, LinkAnnouncement.parseSpeed("fast"));
        assertEquals(0, LinkAnnouncement.parseSpeed(null));
    }

    @Test
    public void onlyAPlainInterfaceNameIsRead() {
        assertEquals(0, LinkAnnouncement.adapterMbps(null));
        assertEquals(0, LinkAnnouncement.adapterMbps(""));
        assertEquals(0, LinkAnnouncement.adapterMbps("../../etc"));
        assertEquals(0, LinkAnnouncement.adapterMbps(".."));
        assertEquals(0, LinkAnnouncement.adapterMbps("no-such-interface-pv0"));
    }

    @Test
    public void theSdpCarriesItForEveryCodecButPyroWave() throws Exception {
        File sdp = new File("src/main/jni/moonlight-core/moonlight-common-c/src/SdpGenerator.c");
        String src = new String(Files.readAllBytes(sdp.toPath()), StandardCharsets.UTF_8);
        int at = src.indexOf("\"x-ss-video[0].pyrovisionLinkMbps\"");
        assertTrue(at > 0);
        String before = src.substring(src.lastIndexOf("if (", at), at);
        assertTrue(before, before.startsWith("if (StreamConfig.pyrovisionLinkMbps > 0 && !(NegotiatedVideoFormat & VIDEO_FORMAT_MASK_PYROWAVE))"));
        assertTrue(at > src.indexOf("\"x-nv-vqos[0].bitStreamFormat\", \"0\""));
    }

    @Test
    public void theNetworkTestRunsBeforeTheFirstStreamOnAWiredLinkOfUnknownSpeed() {
        assertTrue(LinkAnnouncement.testBeforeStream(true, 0, true, false));
        assertFalse(LinkAnnouncement.testBeforeStream(true, 100, true, false));
        assertFalse(LinkAnnouncement.testBeforeStream(true, 0, false, false));
        assertFalse(LinkAnnouncement.testBeforeStream(true, 0, true, true));
        assertFalse(LinkAnnouncement.testBeforeStream(false, 0, true, false));
    }

    private static final long NOW = 1_800_000_000_000L;
    private static final long DAY = 24L * 3600 * 1000;

    private static NetTest.Result tested(NetTest.Transport t, int linkMbps, boolean atLeast, int lostAt, long ageMs) {
        List<NetTest.Step> steps = new ArrayList<>();
        steps.add(new NetTest.Step(50, NetTest.Outcome.CLEAN, 50, 0, 0, 4000, 4000));
        if (!atLeast) {
            steps.add(new NetTest.Step(lostAt, NetTest.Outcome.LIMITED, linkMbps, 40, 30, 4000, 8000));
        }
        return new NetTest.Result(t, NOW - ageMs, atLeast ? linkMbps : 50, linkMbps, atLeast, false, steps);
    }

    private static NetTest.Result tested(NetTest.Transport t, int linkMbps, boolean atLeast) {
        return tested(t, linkMbps, atLeast, 200, DAY);
    }

    private static String route(boolean wifi, boolean ethernet, boolean vpn, boolean cellular, int wiredLinkMbps,
                                NetTest.Result tested, int radioMbps) {
        return LinkAnnouncement.route(wifi, ethernet, vpn, cellular, wiredLinkMbps, tested, "5", "5", NOW, radioMbps).wire();
    }

    @Test
    public void aWiredStreamAnnouncesItsLinkAsTheRoutesEstimate() {
        assertEquals("wired,100,0,0", route(false, true, false, false, 100, tested(NetTest.Transport.ETHERNET, 100, false), 0));
        assertEquals("wired,0,0,0", route(false, true, false, false, 0, null, 0));
        assertEquals("wired,1000,0,0", route(false, true, false, false, 1000, null, 866));
    }

    @Test
    public void aWifiStreamAnnouncesTheNetworkTestAndTheRadio() {
        assertEquals("wifi,101,866,200", route(true, false, false, false, 0, tested(NetTest.Transport.WIFI, 101, false), 866));
        assertEquals("wifi,200,433,0", route(true, false, false, false, 0, tested(NetTest.Transport.WIFI, 200, true), 433));
        assertEquals("wifi,0,866,0", route(true, false, false, false, 0, null, 866));
        assertEquals("wifi,0,0,0", route(true, false, false, false, 0, null, 0));
        assertEquals("wifi,0,866,0", route(true, false, false, false, 0, tested(NetTest.Transport.ETHERNET, 100, false), 866));
        assertEquals("wifi,101,866,200", route(true, false, true, false, 0, tested(NetTest.Transport.WIFI, 101, false), 866));
        assertEquals(LinkAnnouncement.ROUTE_WIFI, LinkAnnouncement.medium(true, true, false, false));
    }

    @Test
    public void onlyARecentTestOnTheSameBandIsAnEstimate() {
        NetTest.Result fresh = tested(NetTest.Transport.WIFI, 101, false, 200, 6 * DAY);
        NetTest.Result stale = tested(NetTest.Transport.WIFI, 101, false, 200, 8 * DAY);
        NetTest.Result future = tested(NetTest.Transport.WIFI, 101, false, 200, -DAY);
        assertEquals("wifi,101,866,200", LinkAnnouncement.route(true, false, false, false, 0, fresh, "5", "5", NOW, 866).wire());
        assertEquals("wifi,0,866,0", LinkAnnouncement.route(true, false, false, false, 0, stale, "5", "5", NOW, 866).wire());
        assertEquals("wifi,0,866,0", LinkAnnouncement.route(true, false, false, false, 0, future, "5", "5", NOW, 866).wire());
        assertEquals("wifi,0,144,0", LinkAnnouncement.route(true, false, false, false, 0, fresh, "5", "2.4", NOW, 144).wire());
        assertEquals("wifi,0,866,0", LinkAnnouncement.route(true, false, false, false, 0, fresh, null, "5", NOW, 866).wire());
        assertEquals("wifi,0,866,0", LinkAnnouncement.route(true, false, false, false, 0, fresh, "5", null, NOW, 866).wire());
        NetTest.Result vpnTest = tested(NetTest.Transport.OTHER, 80, false, 100, DAY);
        assertEquals("other,80,0,100", LinkAnnouncement.route(false, false, true, false, 0, vpnTest, null, null, NOW, 0).wire());
        assertEquals("2.4", NetworkState.bandOf(2412));
        assertEquals("5", NetworkState.bandOf(5180));
        assertEquals("6", NetworkState.bandOf(5955));
        assertEquals(null, NetworkState.bandOf(0));
        assertEquals(null, NetworkState.bandOf(-1));
    }

    @Test
    public void anUnknownRouteIsStillAnnounced() {
        assertEquals("other,0,0,0", route(false, false, false, false, 0, null, 0));
        assertEquals("other,80,0,200", route(false, false, true, false, 0, tested(NetTest.Transport.OTHER, 80, false), 0));
        assertEquals("other,0,0,0", route(false, true, true, false, 100, null, 0));
        assertEquals("mobile,0,0,0", route(false, false, false, true, 0, null, 150));
        assertEquals("mobile,0,0,0", route(false, false, true, true, 0, null, 0));
    }

    @Test
    public void theRoutesNumbersStayInTheEnginesBounds() {
        assertEquals("wifi,400000,400000,400000", route(true, false, false, false, 0,
                tested(NetTest.Transport.WIFI, 1000000, false, 2000000, DAY), 1000000));
        assertEquals("wired,0,0,0", route(false, true, false, false, -5, null, -1));
        assertEquals("wifi,0,0,0", route(true, false, false, false, 0, null, -1));
    }

    @Test
    public void theSdpCarriesTheRouteForEveryCodecButPyroWave() throws Exception {
        File sdp = new File("src/main/jni/moonlight-core/moonlight-common-c/src/SdpGenerator.c");
        String src = new String(Files.readAllBytes(sdp.toPath()), StandardCharsets.UTF_8);
        int at = src.indexOf("\"x-ss-video[0].pyrovisionRoute\"");
        assertTrue(at > 0);
        String block = src.substring(src.lastIndexOf("if (", at), at);
        assertTrue(block, block.startsWith("if (StreamConfig.pyrovisionRouteMedium >= PYROVISION_ROUTE_WIRED && "
                + "StreamConfig.pyrovisionRouteMedium <= PYROVISION_ROUTE_OTHER &&"));
        assertTrue(block, block.contains("!(NegotiatedVideoFormat & VIDEO_FORMAT_MASK_PYROWAVE)"));
        assertTrue(block, block.contains("{ \"\", \"wired\", \"wifi\", \"mobile\", \"other\" }"));
        assertTrue(block, block.contains("\"%s,%d,%d,%d\""));
        assertTrue(block, block.contains("estimate > 400000 ? 400000 : estimate"));
        assertTrue(block, block.contains("radio > 400000 ? 400000 : radio"));
        assertTrue(block, block.contains("lostAt > 400000 ? 400000 : lostAt"));
        assertTrue(at > src.indexOf("\"x-ss-video[0].pyrovisionLinkMbps\""));
        String longest = "a=x-ss-video[0].pyrovisionRoute:mobile,400000,400000,400000 \r\n";
        assertEquals(35 + "mobile,400000,400000,400000".length(), longest.length());
        assertTrue(longest.length() <= 62);

        File h = new File("src/main/jni/moonlight-core/moonlight-common-c/src/Limelight.h");
        String header = new String(Files.readAllBytes(h.toPath()), StandardCharsets.UTF_8);
        assertTrue(header.contains("#define PYROVISION_ROUTE_WIRED " + LinkAnnouncement.ROUTE_WIRED + "\n"));
        assertTrue(header.contains("#define PYROVISION_ROUTE_WIFI " + LinkAnnouncement.ROUTE_WIFI + "\n"));
        assertTrue(header.contains("#define PYROVISION_ROUTE_MOBILE " + LinkAnnouncement.ROUTE_MOBILE + "\n"));
        assertTrue(header.contains("#define PYROVISION_ROUTE_OTHER " + LinkAnnouncement.ROUTE_OTHER));
        assertTrue(header.indexOf("int pyrovisionRouteMedium;") > header.indexOf("int pyrovisionLinkMbps;"));
        assertTrue(header.indexOf("int pyrovisionRouteLostAtMbps;") < header.indexOf("} STREAM_CONFIGURATION"));
    }

    private static int parameterCount(String src, int from) {
        int open = src.indexOf('(', from);
        int close = src.indexOf(')', open);
        String params = src.substring(open + 1, close).trim();
        return params.isEmpty() ? 0 : params.split(",").length;
    }

    @Test
    public void theRouteReachesTheLibraryThroughJni() throws Exception {
        String java = new String(Files.readAllBytes(new File(
                "src/main/java/ca/pyrovision/tv/core/nvstream/jni/MoonBridge.java").toPath()), StandardCharsets.UTF_8);
        String c = new String(Files.readAllBytes(new File(
                "src/main/jni/moonlight-core/callbacks.c").toPath()), StandardCharsets.UTF_8);
        int javaAt = java.indexOf("public static native int startConnection(");
        int cAt = c.indexOf("Java_ca_pyrovision_tv_core_nvstream_jni_MoonBridge_startConnection(");
        assertTrue(javaAt > 0 && cAt > 0);
        assertEquals(parameterCount(java, javaAt) + 2, parameterCount(c, cAt));
        String cParams = c.substring(cAt, c.indexOf(')', cAt)).replaceAll("\\s+", " ");
        assertTrue(cParams, cParams.endsWith("jint pyrovisionRouteMedium, jint pyrovisionRouteEstimateMbps, jint pyrovisionRouteRadioMbps, jint pyrovisionRouteLostAtMbps"));
        String javaParams = java.substring(javaAt, java.indexOf(')', javaAt)).replaceAll("\\s+", " ");
        assertTrue(javaParams, javaParams.endsWith("int pyrovisionRouteMedium, int pyrovisionRouteEstimateMbps, int pyrovisionRouteRadioMbps, int pyrovisionRouteLostAtMbps"));
        assertTrue(c.contains(".pyrovisionRouteMedium = pyrovisionRouteMedium,"));
        assertTrue(c.contains(".pyrovisionRouteEstimateMbps = pyrovisionRouteEstimateMbps,"));
        assertTrue(c.contains(".pyrovisionRouteRadioMbps = pyrovisionRouteRadioMbps,"));
        assertTrue(c.contains(".pyrovisionRouteLostAtMbps = pyrovisionRouteLostAtMbps"));

        String conn = new String(Files.readAllBytes(new File(
                "src/main/java/ca/pyrovision/tv/core/nvstream/NvConnection.java").toPath()), StandardCharsets.UTF_8);
        Matcher m = Pattern.compile("getLinkAnnouncementMbps\\(\\),\\s*context\\.streamConfig\\.getRouteMedium\\(\\),\\s*"
                + "context\\.streamConfig\\.getRouteEstimateMbps\\(\\),\\s*context\\.streamConfig\\.getRouteRadioMbps\\(\\),\\s*"
                + "context\\.streamConfig\\.getRouteLostAtMbps\\(\\)\\);").matcher(conn);
        assertTrue("NvConnection passes the route last", m.find());
        String game = new String(Files.readAllBytes(new File(
                "src/main/java/ca/pyrovision/tv/core/Game.java").toPath()), StandardCharsets.UTF_8);
        assertTrue(game.contains(".setRouteAnnouncement(pyroSession.announcedRoute)"));
        String config = new String(Files.readAllBytes(new File(
                "src/main/java/ca/pyrovision/tv/core/nvstream/StreamConfiguration.java").toPath()), StandardCharsets.UTF_8);
        int set = config.indexOf("public StreamConfiguration.Builder setRouteAnnouncement(ca.pyrovision.tv.stream.LinkAnnouncement.Route route) {");
        assertTrue(set > 0);
        String body = config.substring(set, config.indexOf("return this;", set));
        assertTrue(body, body.contains("config.pyrovisionRouteMedium = route != null ? route.medium : 0;"));
        assertTrue(body, body.contains("config.pyrovisionRouteEstimateMbps = route != null ? route.estimateMbps : 0;"));
        assertTrue(body, body.contains("config.pyrovisionRouteRadioMbps = route != null ? route.radioMbps : 0;"));
        assertTrue(body, body.contains("config.pyrovisionRouteLostAtMbps = route != null ? route.lostAtMbps : 0;"));
    }
}

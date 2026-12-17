package ca.pyrovision.tv.report;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

import ca.pyrovision.tv.R;

public class ReportHintsTest {
    private static StreamReport report(StutterAnalysis.Cause cause, String transport) {
        StreamReport r = new StreamReport();
        r.id = "x";
        r.cause = cause;
        r.transport = transport;
        return r;
    }

    @Test
    public void balancedPacingIsSuggestedOnlyWhenNotInUse() {
        StreamReport r = report(StutterAnalysis.Cause.DISPLAY, "wifi");
        assertEquals(R.string.pyro_report_display_hint, ReportDialogs.hintText(r, "latency"));
        assertEquals(R.string.pyro_report_display_paced_hint, ReportDialogs.hintText(r, "balanced"));
        assertEquals(R.string.pyro_report_display_paced_hint, ReportDialogs.hintText(r, "cap-fps"));
    }

    @Test
    public void theRouterIsMentionedOnlyOnWifi() {
        assertEquals(R.string.pyro_report_network_hint,
                ReportDialogs.hintText(report(StutterAnalysis.Cause.NETWORK, "wifi"), "latency"));
        assertEquals(R.string.pyro_report_network_eth_hint,
                ReportDialogs.hintText(report(StutterAnalysis.Cause.NETWORK, "eth"), "latency"));
        for (String t : new String[]{"vpn", "cell", "other", null}) {
            assertEquals(R.string.pyro_report_network_other_hint,
                    ReportDialogs.hintText(report(StutterAnalysis.Cause.NETWORK, t), "latency"));
        }
    }

    @Test
    public void decodeHelpFollowsTheVideoFormat() {
        assertEquals(R.string.pyro_report_decode_gpu_help, ReportDialogs.helpText(ReportRows.Item.DECODE, true));
        assertEquals(R.string.pyro_report_decode_help, ReportDialogs.helpText(ReportRows.Item.DECODE, false));
    }

    @Test
    public void aFreezeHasItsOwnWords() {
        StreamReport r = report(StutterAnalysis.Cause.FREEZE, "wifi");
        r.freezes = 3;
        assertEquals(R.string.pyro_report_cause_freeze, ReportDialogs.causeText(r));
        r.freezes = 2;
        assertEquals("more than once", R.string.pyro_report_cause_freeze, ReportDialogs.causeText(r));
        r.freezes = 1;
        assertEquals(R.string.pyro_report_cause_freeze_long, ReportDialogs.causeText(r));
        assertEquals(R.string.pyro_report_freeze_hint, ReportDialogs.hintText(r, "latency"));
    }

    @Test
    public void theFreezeHintFitsTheNetwork() {
        assertEquals(R.string.pyro_report_freeze_hint,
                ReportDialogs.hintText(report(StutterAnalysis.Cause.FREEZE, "wifi"), "latency"));
        assertEquals(R.string.pyro_report_freeze_eth_hint,
                ReportDialogs.hintText(report(StutterAnalysis.Cause.FREEZE, "eth"), "latency"));
        assertEquals(R.string.pyro_report_freeze_other_hint,
                ReportDialogs.hintText(report(StutterAnalysis.Cause.FREEZE, "vpn"), "latency"));
    }

    @Test
    public void pyroWavesGoodDecodeTimeFollowsTheFrameRate() {
        assertEquals("15", ReportRows.gpuDecodeGoodMs(60));
        assertEquals("7.5", ReportRows.gpuDecodeGoodMs(120));
        assertEquals("15", ReportRows.gpuDecodeGoodMs(0));
    }
}

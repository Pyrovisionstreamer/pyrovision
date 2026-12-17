package ca.pyrovision.tv.netcheck;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

import org.junit.Test;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.settings.SettingsLogic;

public class NetAdviceTest {
    static final SettingsLogic.Text TEXT = new SettingsLogic.Text() {
        @Override public String get(int id) {
            return "#" + id;
        }

        @Override public String format(int id, Object... args) {
            return "#" + id + Arrays.toString(args);
        }
    };

    static String s(int id, Object... args) {
        return args.length == 0 ? "#" + id : "#" + id + Arrays.toString(args);
    }

    static NetTest.Result eth(int link, boolean atLeast) {
        return new NetTest.Result(NetTest.Transport.ETHERNET, 0, atLeast ? link : 0, link, atLeast, false, new ArrayList<>());
    }

    @Test
    public void headlineRoundsForPeople() {
        assertEquals(s(R.string.pyro_net_headline, s(R.string.pyro_net_ethernet), 170), NetAdvice.headline(eth(171, false), TEXT));
        assertEquals(s(R.string.pyro_net_headline_at_least, s(R.string.pyro_net_ethernet), 800),
                NetAdvice.headline(eth(800, true), TEXT));
    }

    @Test
    public void summaryShowsTheAge() {
        NetTest.Result r = eth(300, false);
        long day = NetAdvice.DAY_MS;
        assertEquals(s(R.string.pyro_net_summary, NetAdvice.headline(r, TEXT), s(R.string.pyro_net_today)),
                NetAdvice.summary(r, 3600_000, TEXT));
        assertTrue(NetAdvice.summary(r, day + 1, TEXT).contains(s(R.string.pyro_net_yesterday)));
        assertTrue(NetAdvice.summary(r, 5 * day, TEXT).contains(s(R.string.pyro_net_days_ago, 5)));
        assertEquals(s(R.string.pyro_net_not_tested), NetAdvice.summary(null, 0, TEXT));
    }

    @Test
    public void onePlusOnTheHubInFirst() {
        assertEquals(s(R.string.pyro_net_pyro_ok, "1080p", 60), NetAdvice.meaning(eth(300, false), true, 1920, 1080, 60, TEXT));
        assertNull(NetAdvice.noticeMessage(eth(300, false), true, TEXT));
    }

    @Test
    public void onePlusOnTheHubAfterTheMonitor() {
        assertEquals(s(R.string.pyro_net_pyro_smaller, "1440p", 60, 225),
                NetAdvice.meaning(eth(170, false), true, 2560, 1440, 60, TEXT));
        assertEquals(R.string.pyro_net_hub_title, NetAdvice.noticeTitle(NetTest.Verdict.SLOW_HUB));
        assertEquals(s(R.string.pyro_net_hub_msg, 170), NetAdvice.noticeMessage(eth(171, false), true, TEXT));
    }

    @Test
    public void fastEthernet() {
        assertEquals(s(R.string.pyro_net_pyro_no, 125), NetAdvice.meaning(eth(95, false), true, 1920, 1080, 60, TEXT));
        assertEquals(s(R.string.pyro_net_100_msg, 100), NetAdvice.noticeMessage(eth(95, false), true, TEXT));
        assertEquals(s(R.string.pyro_net_hevc_limit, 95), NetAdvice.meaning(eth(95, false), false, 1920, 1080, 60, TEXT));
        assertEquals(s(R.string.pyro_net_100_hevc_msg, 100), NetAdvice.noticeMessage(eth(95, false), false, TEXT));
        assertEquals(R.string.pyro_net_100_title, NetAdvice.noticeTitle(NetTest.Verdict.SLOW_100));
    }

    @Test
    public void fastLinksNeedNoCapForHevc() {
        assertEquals(s(R.string.pyro_net_hevc_ok), NetAdvice.meaning(eth(800, true), false, 1920, 1080, 60, TEXT));
        assertEquals(s(R.string.pyro_net_hevc_ok), NetAdvice.meaning(eth(300, false), false, 1920, 1080, 60, TEXT));
        assertEquals(s(R.string.pyro_net_pyro_ok, "4K", 60), NetAdvice.meaning(eth(800, true), true, 3840, 2160, 60, TEXT));
    }

    @Test
    public void wifiAndAPcLimit() {
        NetTest.Result wifi = new NetTest.Result(NetTest.Transport.WIFI, 0, 100, 150, false, false, new ArrayList<>());
        assertEquals(s(R.string.pyro_net_hevc_ok) + " " + s(R.string.pyro_net_wifi_note),
                NetAdvice.meaning(wifi, true, 1920, 1080, 60, TEXT));
        NetTest.Result slowWifi = new NetTest.Result(NetTest.Transport.WIFI, 0, 50, 60, false, false, new ArrayList<>());
        assertEquals(0, NetTest.limitMbps(slowWifi));
        assertEquals(s(R.string.pyro_net_hevc_ok) + " " + s(R.string.pyro_net_wifi_note),
                NetAdvice.meaning(slowWifi, false, 1920, 1080, 60, TEXT));
        assertEquals(s(R.string.pyro_net_hevc_limit, 60), NetAdvice.meaning(eth(60, false), false, 1920, 1080, 60, TEXT));
        NetTest.Result pc = new NetTest.Result(NetTest.Transport.ETHERNET, 0, 400, 400, true, true, new ArrayList<>());
        assertTrue(NetAdvice.meaning(pc, true, 1920, 1080, 60, TEXT).endsWith(s(R.string.pyro_net_pc_limited)));
    }

    @Test
    public void stepsInWords() {
        List<NetTest.Step> steps = new ArrayList<>();
        steps.add(new NetTest.Step(200, NetTest.Outcome.CLEAN, 200, 0, 0, 1, 1));
        steps.add(new NetTest.Step(400, NetTest.Outcome.LIMITED, 302.4, 24.4, 3, 1, 1));
        steps.add(new NetTest.Step(800, NetTest.Outcome.HOST_LIMITED, 0, 0, 0, 0, 0));
        steps.add(new NetTest.Step(800, NetTest.Outcome.NO_DATA, 0, 100, 0, 0, 1));
        NetTest.Result r = new NetTest.Result(NetTest.Transport.ETHERNET, 0, 200, 300, false, false, steps);
        assertEquals(s(R.string.pyro_net_step_clean, 200) + "\n" + s(R.string.pyro_net_step_limited, 400, 300, "24")
                + "\n" + s(R.string.pyro_net_step_pc, 800) + "\n" + s(R.string.pyro_net_step_none, 800),
                NetAdvice.steps(r, TEXT));
        assertEquals("0.6", NetAdvice.percent(0.6));
    }
}

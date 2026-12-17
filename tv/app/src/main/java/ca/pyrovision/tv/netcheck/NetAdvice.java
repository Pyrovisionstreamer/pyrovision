package ca.pyrovision.tv.netcheck;

import java.util.Locale;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.pyrowave.PyroModes;
import ca.pyrovision.tv.settings.SettingsLogic;

public final class NetAdvice {
    private NetAdvice() {}

    static final long DAY_MS = 24L * 3600 * 1000;

    static int transportName(NetTest.Transport t) {
        switch (t) {
            case ETHERNET: return R.string.pyro_net_ethernet;
            case WIFI: return R.string.pyro_net_wifi;
            default: return R.string.pyro_net_other;
        }
    }

    public static String headline(NetTest.Result r, SettingsLogic.Text t) {
        String name = t.get(transportName(r.transport));
        return r.atLeast ? t.format(R.string.pyro_net_headline_at_least, name, r.linkMbps)
                : t.format(R.string.pyro_net_headline, name, NetTest.roundedMbps(r.linkMbps));
    }

    public static String summary(NetTest.Result r, long nowMs, SettingsLogic.Text t) {
        if (r == null) return t.get(R.string.pyro_net_not_tested);
        return t.format(R.string.pyro_net_summary, headline(r, t), age(r.testedAtMs, nowMs, t));
    }

    static String age(long atMs, long nowMs, SettingsLogic.Text t) {
        long days = Math.max(0, (nowMs - atMs) / DAY_MS);
        if (days == 0) return t.get(R.string.pyro_net_today);
        if (days == 1) return t.get(R.string.pyro_net_yesterday);
        return t.format(R.string.pyro_net_days_ago, (int) days);
    }

    public static String meaning(NetTest.Result r, boolean pyrowave, int width, int height, int fps,
                                 SettingsLogic.Text t) {
        StringBuilder sb = new StringBuilder();
        int limit = NetTest.limitMbps(r);
        int f = fps > 0 ? fps : 60;
        if (pyrowave && r.transport == NetTest.Transport.ETHERNET) {
            PyroModes.Tier tier = PyroModes.tierFor(width, height);
            if (tier == null) tier = PyroModes.Tier.P2160;
            if (PyroModes.linkFits(tier, f, limit)) {
                sb.append(t.format(R.string.pyro_net_pyro_ok, tier.label, f));
            } else if (PyroModes.linkFits(PyroModes.Tier.P1080, f, limit)) {
                sb.append(t.format(R.string.pyro_net_pyro_smaller, tier.label, f, PyroModes.linkNeededMbps(tier, f)));
            } else {
                sb.append(t.format(R.string.pyro_net_pyro_no, PyroModes.linkNeededMbps(PyroModes.Tier.P1080, f)));
            }
        } else {
            int cap = hevcCapMbps(limit, r.transport == NetTest.Transport.WIFI);
            sb.append(cap > 0 ? t.format(R.string.pyro_net_hevc_limit, cap) : t.get(R.string.pyro_net_hevc_ok));
        }
        if (r.transport == NetTest.Transport.WIFI) sb.append(' ').append(t.get(R.string.pyro_net_wifi_note));
        if (r.hostLimited) sb.append(' ').append(t.get(R.string.pyro_net_pc_limited));
        return sb.toString();
    }

    static int hevcCapMbps(int limitMbps, boolean wifi) {
        if (limitMbps <= 0) return 0;
        return limitMbps >= 150 ? 0 : limitMbps;
    }

    public static String steps(NetTest.Result r, SettingsLogic.Text t) {
        StringBuilder sb = new StringBuilder();
        for (NetTest.Step s : r.steps) {
            if (sb.length() > 0) sb.append('\n');
            switch (s.outcome) {
                case CLEAN:
                    sb.append(t.format(R.string.pyro_net_step_clean, s.offeredMbps));
                    break;
                case LIMITED:
                    sb.append(t.format(R.string.pyro_net_step_limited, s.offeredMbps,
                            NetTest.roundedMbps((int) Math.round(s.receivedMbps)), percent(s.lossPct)));
                    break;
                case HOST_LIMITED:
                    sb.append(t.format(R.string.pyro_net_step_pc, s.offeredMbps));
                    break;
                default:
                    sb.append(t.format(R.string.pyro_net_step_none, s.offeredMbps));
            }
        }
        return sb.toString();
    }

    static String percent(double pct) {
        if (pct >= 10) return String.valueOf(Math.round(pct));
        return String.format(Locale.ROOT, "%.1f", pct);
    }

    public static int noticeTitle(NetTest.Verdict v) {
        switch (v) {
            case SLOW_HUB: return R.string.pyro_net_hub_title;
            case SLOW_100: return R.string.pyro_net_100_title;
            default: return 0;
        }
    }

    public static String noticeMessage(NetTest.Result r, boolean pyrowave, SettingsLogic.Text t) {
        NetTest.Verdict v = NetTest.verdict(r);
        int about = NetTest.roundedMbps(r.linkMbps);
        switch (v) {
            case SLOW_HUB:
                return t.format(R.string.pyro_net_hub_msg, about);
            case SLOW_100:
                return pyrowave ? t.format(R.string.pyro_net_100_msg, about)
                        : t.format(R.string.pyro_net_100_hevc_msg, about);
            default:
                return null;
        }
    }
}

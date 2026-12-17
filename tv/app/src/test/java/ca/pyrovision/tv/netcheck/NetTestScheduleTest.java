package ca.pyrovision.tv.netcheck;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

import ca.pyrovision.tv.netcheck.NetTestSchedule.Decision;

public class NetTestScheduleTest {
    private static final long DAY = 24L * 3600 * 1000, MIN = 60_000;

    private static NetTestSchedule.Inputs reachable() {
        NetTestSchedule.Inputs in = new NetTestSchedule.Inputs();
        in.pcReachable = true;
        return in;
    }

    private static NetTestSchedule.Inputs tested(long ageMs, long sinceAttemptMs) {
        NetTestSchedule.Inputs in = reachable();
        in.hasResult = true;
        in.resultAgeMs = ageMs;
        in.sinceLastAttemptMs = sinceAttemptMs;
        return in;
    }

    @Test
    public void aNewConnectionIsTestedAtOnceOnAnyTransport() {
        assertEquals(Decision.RUN, NetTestSchedule.decide(reachable()));
    }

    @Test
    public void nothingWithoutThePc() {
        NetTestSchedule.Inputs in = new NetTestSchedule.Inputs();
        assertEquals(Decision.NO_PC, NetTestSchedule.decide(in));
    }

    @Test
    public void neverWhileThisDeviceStreams() {
        NetTestSchedule.Inputs in = reachable();
        in.streamingHere = true;
        assertEquals(Decision.STREAMING_HERE, NetTestSchedule.decide(in));
    }

    @Test
    public void deferredWhileAnotherDeviceStreams() {
        NetTestSchedule.Inputs in = reachable();
        in.pcStreaming = true;
        assertEquals(Decision.OTHER_DEVICE_STREAMING, NetTestSchedule.decide(in));
        NetTestSchedule.Inputs fresh = tested(DAY, DAY);
        fresh.pcStreaming = true;
        assertEquals(Decision.NOT_DUE, NetTestSchedule.decide(fresh));
    }

    @Test
    public void aFreshResultIsNotDue() {
        assertEquals(Decision.NOT_DUE, NetTestSchedule.decide(tested(6 * DAY, 6 * DAY)));
    }

    @Test
    public void anotherAdapterOrSpeedIsANewConnection() {
        NetTestSchedule.Inputs in = tested(DAY, DAY);
        in.sameLink = false;
        assertEquals(Decision.RUN, NetTestSchedule.decide(in));
        NetTestSchedule.Inputs speed = tested(DAY, DAY);
        speed.linkSpeedChanged = true;
        assertEquals(Decision.RUN, NetTestSchedule.decide(speed));
    }

    @Test
    public void aStaleResultIsTestedAgainOnceADay() {
        assertEquals(Decision.RUN, NetTestSchedule.decide(tested(8 * DAY, 8 * DAY)));
        assertEquals(Decision.TOO_SOON, NetTestSchedule.decide(tested(8 * DAY, 3 * 60 * MIN)));
        assertEquals(Decision.RUN, NetTestSchedule.decide(tested(8 * DAY, DAY)));
    }

    @Test
    public void repeatedTroubleCallsForATestOnceADay() {
        NetTestSchedule.Inputs one = tested(DAY, DAY);
        one.troubleStreams = 1;
        assertEquals(Decision.NOT_DUE, NetTestSchedule.decide(one));
        NetTestSchedule.Inputs two = tested(2 * DAY, 2 * DAY);
        two.troubleStreams = 2;
        assertEquals(Decision.RUN, NetTestSchedule.decide(two));
        NetTestSchedule.Inputs recent = tested(DAY, 2 * 60 * MIN);
        recent.troubleStreams = 3;
        assertEquals(Decision.TOO_SOON, NetTestSchedule.decide(recent));
    }

    @Test
    public void notOnAMeteredNetwork() {
        NetTestSchedule.Inputs in = reachable();
        in.metered = true;
        assertEquals(Decision.METERED, NetTestSchedule.decide(in));
    }

    @Test
    public void thisDevicesLingeringSessionIsNotAnotherDevice() {
        java.util.List<ca.pyrovision.tv.link.LinkModels.StreamSession> mine = java.util.Collections.singletonList(
                new ca.pyrovision.tv.link.LinkModels.StreamSession("TV", "hevc", 1920, 1080, 40000, 3, true));
        assertEquals(false, NetTestSchedule.othersStreaming(true, mine));
        java.util.List<ca.pyrovision.tv.link.LinkModels.StreamSession> both = java.util.Arrays.asList(mine.get(0),
                new ca.pyrovision.tv.link.LinkModels.StreamSession("Phone", "pyrowave", 1920, 1080, 100000, 2, false));
        assertEquals(true, NetTestSchedule.othersStreaming(true, both));
        assertEquals(false, NetTestSchedule.othersStreaming(false, java.util.Collections.emptyList()));
        assertEquals(true, NetTestSchedule.othersStreaming(true, null));
    }

    @Test
    public void aNewConnectionRetriesAFailedTryAfterTenMinutes() {
        NetTestSchedule.Inputs in = reachable();
        in.sinceLastAttemptMs = 5 * MIN;
        assertEquals(Decision.TOO_SOON, NetTestSchedule.decide(in));
        in.sinceLastAttemptMs = 10 * MIN;
        assertEquals(Decision.RUN, NetTestSchedule.decide(in));
    }
}

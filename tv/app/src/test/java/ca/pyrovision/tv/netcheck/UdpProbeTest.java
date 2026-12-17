package ca.pyrovision.tv.netcheck;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import java.io.IOException;

import org.junit.Test;

import okhttp3.OkHttpClient;

public class UdpProbeTest {
    static final int KBPS = 20_000;

    @Test
    public void anOlderEngineGetsNoDurationAndSendsForTwoSeconds() throws Exception {
        try (FakeProbeEngine engine = new FakeProbeEngine()) {
            UdpProbe probe = new UdpProbe(new OkHttpClient(), engine.base());
            NetTest.Measurement m = probe.probe(KBPS, NetTest.STEP_MS);
            assertEquals(1, engine.serverInfoRequests);
            assertEquals(NetTest.DURATION_MS, m.durationMs);
            assertEquals(NetTest.expectedPackets(KBPS), m.expected);
            assertEquals(m.expected, m.sent);
            assertEquals(0, m.foreign);
            NetTest.Step s = NetTest.analyze(m);
            assertEquals(s.toString(), NetTest.Outcome.CLEAN, s.outcome);
            assertEquals(m.expected, s.received);
            assertEquals(20, s.receivedMbps, 1);
            String q = engine.lastQuery;
            assertTrue(q, q.contains("kbps=20000") && q.contains("packetsize=1392") && q.contains("handshake=1"));
            assertTrue(q, q.matches(".*token=[0-9a-f]{32}.*"));
            assertFalse(q, q.contains("durationms"));
        }
    }

    @Test
    public void anEngineThatTakesADurationGetsTheShorterStep() throws Exception {
        try (FakeProbeEngine engine = new FakeProbeEngine()) {
            engine.durationVersion = 1;
            UdpProbe probe = new UdpProbe(new OkHttpClient(), engine.base());
            long t0 = System.nanoTime();
            NetTest.Measurement m = probe.probe(KBPS, NetTest.STEP_MS);
            long tookMs = (System.nanoTime() - t0) / 1_000_000;
            assertTrue(engine.lastQuery, engine.lastQuery.contains("durationms=" + NetTest.STEP_MS));
            assertEquals(NetTest.STEP_MS, m.durationMs);
            assertEquals(NetTest.expectedPackets(KBPS, NetTest.STEP_MS), m.expected);
            assertEquals(m.expected, m.sent);
            NetTest.Step s = NetTest.analyze(m);
            assertEquals(s.toString(), NetTest.Outcome.CLEAN, s.outcome);
            assertEquals(m.expected, s.received);
            assertEquals(20, s.receivedMbps, 1);
            assertTrue(s.toString(), s.growthMs < 20);
            assertTrue(tookMs + " ms", tookMs < NetTest.DURATION_MS);

            NetTest.Measurement again = probe.probe(KBPS, NetTest.STEP_MS);
            assertEquals(NetTest.STEP_MS, again.durationMs);
            assertEquals(1, engine.serverInfoRequests);
        }
    }

    @Test
    public void theStepLengthStaysInTheEnginesRange() throws Exception {
        try (FakeProbeEngine engine = new FakeProbeEngine()) {
            engine.durationVersion = 1;
            UdpProbe probe = new UdpProbe(new OkHttpClient(), engine.base());
            NetTest.Measurement m = probe.probe(KBPS, 100);
            assertTrue(engine.lastQuery, engine.lastQuery.contains("durationms=" + NetTest.MIN_DURATION_MS));
            assertEquals(NetTest.MIN_DURATION_MS, m.durationMs);
            assertEquals(NetTest.Outcome.CLEAN, NetTest.analyze(m).outcome);
            m = probe.probe(KBPS, 5000);
            assertFalse(engine.lastQuery, engine.lastQuery.contains("durationms"));
            assertEquals(NetTest.DURATION_MS, m.durationMs);
        }
    }

    @Test
    public void noServerInfoKeepsTheFixedTwoSeconds() throws Exception {
        try (FakeProbeEngine engine = new FakeProbeEngine()) {
            engine.durationVersion = 1;
            engine.noServerInfo = true;
            NetTest.Measurement m = new UdpProbe(new OkHttpClient(), engine.base()).probe(KBPS, NetTest.STEP_MS);
            assertFalse(engine.lastQuery, engine.lastQuery.contains("durationms"));
            assertEquals(NetTest.DURATION_MS, m.durationMs);
            assertEquals(NetTest.Outcome.CLEAN, NetTest.analyze(m).outcome);
        }
    }

    @Test
    public void anAnswerWithoutItsLengthIsTimedAtTheLengthAsked() throws Exception {
        try (FakeProbeEngine engine = new FakeProbeEngine()) {
            engine.durationVersion = 1;
            engine.omitDurationInAnswer = true;
            NetTest.Measurement m = new UdpProbe(new OkHttpClient(), engine.base()).probe(KBPS, NetTest.STEP_MS);
            assertTrue(engine.lastQuery, engine.lastQuery.contains("durationms=" + NetTest.STEP_MS));
            assertEquals(NetTest.STEP_MS, m.durationMs);
            NetTest.Step s = NetTest.analyze(m);
            assertEquals(s.toString(), NetTest.Outcome.CLEAN, s.outcome);
            assertEquals(20, s.receivedMbps, 1);
        }
    }

    @Test
    public void anEngineThatSendsForAnotherLengthFailsTheStep() throws Exception {
        try (FakeProbeEngine engine = new FakeProbeEngine()) {
            engine.durationVersion = 1;
            engine.ignoreDurationParam = true;
            try {
                new UdpProbe(new OkHttpClient(), engine.base()).probe(KBPS, NetTest.STEP_MS);
                fail("expected IOException");
            } catch (UdpProbe.BusyException | UdpProbe.UnsupportedException e) {
                fail("not a length mismatch: " + e);
            } catch (IOException expected) {
                assertTrue(expected.getMessage(), expected.getMessage().contains("2000 ms")
                        && expected.getMessage().contains(NetTest.STEP_MS + " ms"));
            }
        }
    }

    @Test
    public void lossIsCountedAgainstWhatWasSent() throws Exception {
        try (FakeProbeEngine engine = new FakeProbeEngine()) {
            engine.durationVersion = 1;
            engine.dropEvery = 20;
            NetTest.Step s = NetTest.analyze(new UdpProbe(new OkHttpClient(), engine.base()).probe(KBPS, NetTest.STEP_MS));
            assertEquals(NetTest.Outcome.LIMITED, s.outcome);
            assertEquals(5, s.lossPct, 0.2);
        }
    }

    @Test
    public void aStreamingPcIsBusyNotSlow() throws Exception {
        try (FakeProbeEngine engine = new FakeProbeEngine()) {
            engine.refuse = "Stop streaming before testing bandwidth";
            try {
                new UdpProbe(new OkHttpClient(), engine.base()).probe(KBPS, NetTest.STEP_MS);
                fail("expected BusyException");
            } catch (UdpProbe.BusyException expected) {
                assertEquals("Stop streaming before testing bandwidth", expected.getMessage());
            }
            engine.refuse = "Invalid UDP probe parameters";
            try {
                new UdpProbe(new OkHttpClient(), engine.base()).probe(KBPS, NetTest.STEP_MS);
                fail("expected IOException");
            } catch (UdpProbe.BusyException e) {
                fail("not busy: " + e);
            } catch (IOException expected) {
                assertTrue(expected.getMessage(), expected.getMessage().contains("400"));
            }
        }
    }

    @Test
    public void theEnginesAnswer() throws Exception {
        NetTest.Measurement m = new NetTest.Measurement(200_000);
        UdpProbe.parseAnswer("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"200\"><expected>32765</expected>"
                + "<sent>32700</sent><elapsedMs>2000.3</elapsedMs><sendRetries>12</sendRetries><lastSendError>11</lastSendError></root>", m);
        assertEquals(32765, m.expected);
        assertEquals(32700, m.sent);
        assertEquals(12, m.sendRetries);
        assertEquals(NetTest.DURATION_MS, m.durationMs);
        NetTest.Measurement asked = new NetTest.Measurement(200_000, 800);
        UdpProbe.parseAnswer("<root status_code=\"200\"><expected>13106</expected><sent>13106</sent></root>", asked);
        assertEquals(800, asked.durationMs);
        NetTest.Measurement shorter = new NetTest.Measurement(200_000, 800);
        UdpProbe.parseAnswer("<root status_code=\"200\"><expected>13106</expected><sent>13106</sent>"
                + "<durationMs>800</durationMs><elapsedMs>800.2</elapsedMs><sendRetries>0</sendRetries></root>", shorter);
        assertEquals(800, shorter.durationMs);
        assertEquals(13106, shorter.expected);
        try {
            UdpProbe.parseAnswer("<root status_code=\"500\" status_message=\"The client did not complete the UDP handshake\"/>", m);
            fail("expected IOException");
        } catch (IOException e) {
            assertTrue(e.getMessage().contains("handshake"));
        }
    }
}

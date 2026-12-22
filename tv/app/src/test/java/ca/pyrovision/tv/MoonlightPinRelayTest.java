package ca.pyrovision.tv;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;
import ca.pyrovision.tv.core.nvstream.http.HostHttpResponseException;

import org.junit.Test;

import java.io.IOException;
import java.util.ArrayList;
import java.util.List;

import ca.pyrovision.tv.link.LinkException;
import ca.pyrovision.tv.link.LinkManager;

public class MoonlightPinRelayTest {
    private static ComputerDetails pc(String uuid, String local, String manual) {
        ComputerDetails d = new ComputerDetails();
        d.uuid = uuid;
        if (local != null) d.localAddress = new ComputerDetails.AddressTuple(local, 47989);
        if (manual != null) d.manualAddress = new ComputerDetails.AddressTuple(manual, 47989);
        return d;
    }

    @Test
    public void theLinkHostIsFoundByUuidOrAddress() {
        assertTrue(MoonlightPinRelay.isLinkHost(pc("u1", "198.51.100.2", null), "u1", "192.0.2.10"));
        assertTrue(MoonlightPinRelay.isLinkHost(pc("u2", "192.0.2.10", null), null, "192.0.2.10"));
        assertTrue(MoonlightPinRelay.isLinkHost(pc("u2", null, "192.0.2.10"), "u1", "192.0.2.10"));
        assertFalse(MoonlightPinRelay.isLinkHost(pc("u3", "192.0.2.11", null), "u1", "192.0.2.10"));
        assertFalse(MoonlightPinRelay.isLinkHost(pc("u3", "192.0.2.11", null), null, null));
        assertFalse(MoonlightPinRelay.isLinkHost(null, "u1", "192.0.2.10"));
    }

    @Test
    public void anEntryIsStaleOnlyWhenTheEngineAnswersAsAnotherHost() {
        ComputerDetails offline = pc("old", "192.0.2.10", null);
        offline.state = ComputerDetails.State.OFFLINE;
        assertTrue(MoonlightPinRelay.isStaleHost(true, offline, "new"));
        assertFalse(MoonlightPinRelay.isStaleHost(true, offline, "old"));
        assertFalse(MoonlightPinRelay.isStaleHost(true, offline, null));
        assertFalse(MoonlightPinRelay.isStaleHost(false, offline, "new"));
        ComputerDetails online = pc("old", "192.0.2.10", null);
        online.state = ComputerDetails.State.ONLINE;
        assertFalse(MoonlightPinRelay.isStaleHost(true, online, "new"));
        assertFalse(MoonlightPinRelay.isStaleHost(true, null, "new"));
        assertFalse(MoonlightPinRelay.isStaleHost(true, pc(null, "192.0.2.10", null), "new"));
    }

    private static ca.pyrovision.tv.link.PinnedEngine.Answer answer(ca.pyrovision.tv.link.PinnedEngine.Result r,
                                                                  String uuid, boolean refuses) {
        return new ca.pyrovision.tv.link.PinnedEngine.Answer(r, uuid, refuses);
    }

    @Test
    public void aPinnedEntryStaysUnlessTheTlsPortSaysOtherwise() {
        ca.pyrovision.tv.link.PinnedEngine.Result proven = ca.pyrovision.tv.link.PinnedEngine.Result.PROVEN;
        assertFalse(MoonlightPinRelay.mayReplace(true, null, "OLD"));
        assertFalse(MoonlightPinRelay.mayReplace(true, answer(proven, "OLD", false), "OLD"));
        assertFalse(MoonlightPinRelay.mayReplace(true, answer(proven, null, false), "OLD"));
        assertFalse(MoonlightPinRelay.mayReplace(true,
                answer(ca.pyrovision.tv.link.PinnedEngine.Result.NO_ANSWER, null, false), "OLD"));
        assertTrue(MoonlightPinRelay.mayReplace(true,
                answer(ca.pyrovision.tv.link.PinnedEngine.Result.OTHER_CERTIFICATE, null, false), "OLD"));
        assertTrue(MoonlightPinRelay.mayReplace(false, null, "OLD"));
    }

    @Test
    public void thePinnedEngineItselfCanReleaseTheEntry() {
        ca.pyrovision.tv.link.PinnedEngine.Result proven = ca.pyrovision.tv.link.PinnedEngine.Result.PROVEN;
        assertTrue(MoonlightPinRelay.mayReplace(true, answer(proven, null, true), "OLD"));
        assertTrue(MoonlightPinRelay.mayReplace(true, answer(proven, "NEW", false), "OLD"));
        assertFalse(MoonlightPinRelay.mayReplace(true,
                answer(ca.pyrovision.tv.link.PinnedEngine.Result.NO_ANSWER, "NEW", true), "OLD"));
    }

    @Test
    public void clientStatsCarryTheBadgeNumbers() {
        ca.pyrovision.tv.stream.PerfStats s = new ca.pyrovision.tv.stream.PerfStats(
                1, 0, 2.7f, Float.NaN, 0.5f, 60, 60, 1920, 1080, null);
        ca.pyrovision.tv.link.LinkModels.ClientStats c = s.toClientStats(40000);
        assertTrue(c.networkMs == 1 && c.networkVarMs == 0 && Math.abs(c.decodeMs - 2.7) < 1e-6);
        assertTrue(Math.abs(c.framesDroppedPct - 0.5) < 1e-6 && c.bitrateKbps == 40000);
        assertTrue(Double.isNaN(s.toClientStats(0).bitrateKbps));
    }

    private static final class Fake {
        Runnable delayed;
        long delayMs;
        final List<String> sentPins = new ArrayList<>();
        LinkManager.Callback<Void> cb;
        int dialogs;

        MoonlightPinRelay start(String pin) {
            return MoonlightPinRelay.start(pin, () -> dialogs++,
                    (p, c) -> {
                        sentPins.add(p);
                        cb = c;
                    },
                    (r, ms) -> {
                        delayed = r;
                        delayMs = ms;
                    });
        }
    }

    @Test
    public void thePinGoesOutAfterAShortDelay() {
        Fake f = new Fake();
        MoonlightPinRelay relay = f.start("1234");
        assertTrue(f.sentPins.isEmpty());
        assertEquals(MoonlightPinRelay.SEND_DELAY_MS, f.delayMs);
        f.delayed.run();
        assertEquals("1234", f.sentPins.get(0));
        assertTrue(relay.sent());
        f.cb.onResult(null);
        relay.finish();
        assertEquals(0, f.dialogs);
    }

    @Test
    public void aRefusedPairingNeverSendsThePin() {
        Fake f = new Fake();
        MoonlightPinRelay relay = f.start("1234");
        relay.finish();
        f.delayed.run();
        assertTrue(f.sentPins.isEmpty());
        assertFalse(relay.sent());
        assertEquals(0, f.dialogs);
    }

    @Test
    public void aLinkFailureOpensTheDialogOnceUnlessPairingEnded() {
        Fake f = new Fake();
        MoonlightPinRelay relay = f.start("1234");
        f.delayed.run();
        f.cb.onError(new LinkException(404, "not_found", "old host"));
        f.cb.onError(new IOException("again"));
        assertEquals(1, f.dialogs);

        Fake g = new Fake();
        MoonlightPinRelay late = g.start("5678");
        g.delayed.run();
        late.finish();
        g.cb.onError(new IOException("too late"));
        assertEquals(0, g.dialogs);
    }

    @Test
    public void theHostAskingOnThePcOpensTheDialogOnce() {
        Fake f = new Fake();
        f.start("1234");
        f.delayed.run();
        f.cb.onError(new LinkException(409, "confirm_on_pc", "Type the code on the PC."));
        assertEquals(1, f.dialogs);
        assertEquals("the PC asks for the code",
                MoonlightPinRelay.reason(new LinkException(409, "confirm_on_pc", "x")));
        assertEquals("host too old for single pairing",
                MoonlightPinRelay.reason(new LinkException(404, "not_found", "x")));
        assertEquals("timeout", MoonlightPinRelay.reason(new IOException("timeout")));
    }

    @Test
    public void stalePairingIsTheEngines409() {
        assertTrue(MoonlightPinRelay.isStalePairing(
                new HostHttpResponseException(409, "A pairing session with this uniqueid already exists")));
        assertFalse(MoonlightPinRelay.isStalePairing(new HostHttpResponseException(401, "Server certificate mismatch")));
        assertFalse(MoonlightPinRelay.isStalePairing(new IOException("timeout")));
        assertFalse(MoonlightPinRelay.isStalePairing(null));
    }
}

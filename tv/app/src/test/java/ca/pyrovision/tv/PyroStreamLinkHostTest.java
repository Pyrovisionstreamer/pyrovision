package ca.pyrovision.tv;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;

import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;
import ca.pyrovision.tv.core.nvstream.http.PairingManager;

import org.junit.Test;

import java.util.Arrays;

public class PyroStreamLinkHostTest {
    private static ComputerDetails pc(String uuid, String name, String addr, boolean paired) {
        ComputerDetails d = new ComputerDetails();
        d.uuid = uuid;
        d.name = name;
        d.state = ComputerDetails.State.ONLINE;
        d.manualAddress = new ComputerDetails.AddressTuple(addr, 47989);
        d.pairState = paired ? PairingManager.PairState.PAIRED : PairingManager.PairState.NOT_PAIRED;
        return d;
    }

    @Test
    public void linkHostEntryNeverFallsBackToAnotherPairedPc() {
        ComputerDetails other = pc("u-s", "other", "192.0.2.60", true);
        assertNull(PyroStream.linkHostEntry(Arrays.asList(other), "u-pyro", "192.0.2.218"));
        ComputerDetails pyro = pc("u-pyro", "gaming-pc", "192.0.2.218", false);
        assertSame(pyro, PyroStream.linkHostEntry(Arrays.asList(other, pyro), "u-pyro", null));
        assertSame(pyro, PyroStream.linkHostEntry(Arrays.asList(other, pyro), null, "192.0.2.218"));
    }

    @Test
    public void otherEntriesLeaveOnlyTheLinkedPc() {
        ComputerDetails pyro = pc("u-pyro", "gaming-pc", "192.0.2.218", true);
        ComputerDetails other = pc("u-s", "other", "192.0.2.60", true);
        ComputerDetails reset = pc("u-new", "gaming-pc", "192.0.2.218", false);
        assertEquals(Arrays.asList(other),
                PyroStream.otherPcEntries(Arrays.asList(pyro, other, reset), "u-pyro", "192.0.2.218"));
    }

    @Test
    public void otherEntriesAreLeftAloneWhileTheLinkedPcIsntKnown() {
        ComputerDetails other = pc("u-s", "other", "192.0.2.60", true);
        ComputerDetails moved = pc("u-m", "moved", "192.0.2.70", true);
        assertTrue(PyroStream.otherPcEntries(Arrays.asList(other), null, null).isEmpty());
        assertTrue(PyroStream.otherPcEntries(Arrays.asList(other), null, "192.0.2.60").isEmpty());
        assertTrue(PyroStream.otherPcEntries(Arrays.asList(other, moved), "u-pyro", "192.0.2.218").isEmpty());
    }

    @Test
    public void afterASwitchOnlyTheNewPcIsFoundOverMdns() {
        ComputerDetails desktop = pc("u-main", "desktop", "192.0.2.218", true);
        ComputerDetails vm = pc("u-vm", "UBUNTUVM", "192.0.2.80", true);
        assertFalse(PyroStream.keepDiscovered(desktop, "u-vm", "192.0.2.80"));
        assertTrue(PyroStream.keepDiscovered(vm, "u-vm", "192.0.2.80"));
        assertTrue(PyroStream.keepDiscovered(pc("u-vm2", "UBUNTUVM", "192.0.2.80", false), "u-vm", "192.0.2.80"));
        assertTrue(PyroStream.keepDiscovered(desktop, null, "192.0.2.80"));
        assertEquals(Arrays.asList(desktop),
                PyroStream.otherPcEntries(Arrays.asList(desktop, vm), "u-vm", "192.0.2.80"));
    }

    @Test
    public void anUpgradeNeverRemovesTheLinkedPcsEntry() {
        ComputerDetails vm = pc("u-vm", "UBUNTUVM", "192.0.2.147", false);
        vm.state = ComputerDetails.State.UNKNOWN;
        ComputerDetails desktop = pc("u-main", "desktop", "192.0.2.218", true);
        desktop.state = ComputerDetails.State.UNKNOWN;
        assertEquals(Arrays.asList(desktop),
                PyroStream.otherPcEntries(Arrays.asList(vm, desktop), "u-vm", "192.0.2.147"));
        vm.state = ComputerDetails.State.OFFLINE;
        assertEquals(Arrays.asList(desktop),
                PyroStream.otherPcEntries(Arrays.asList(desktop, vm), "u-vm", "192.0.2.147"));
        assertEquals(Arrays.asList(desktop),
                PyroStream.otherPcEntries(Arrays.asList(vm, desktop), "u-vm", "192.0.2.150"));
        ComputerDetails vmReset = pc("u-vm2", "UBUNTUVM", "192.0.2.147", false);
        assertEquals(Arrays.asList(desktop),
                PyroStream.otherPcEntries(Arrays.asList(vm, vmReset, desktop), "u-vm", "192.0.2.147"));
        assertTrue(PyroStream.otherPcEntries(Arrays.asList(desktop), "u-gone", "192.0.2.147").isEmpty());
        ComputerDetails noUuid = pc(null, "?", "192.0.2.30", true);
        assertEquals(Arrays.asList(desktop),
                PyroStream.otherPcEntries(Arrays.asList(vm, noUuid, desktop), "u-vm", "192.0.2.147"));
    }

    @Test
    public void homeEndsAStreamThroughTheHostAndOnlyTheAppThisTvLeftThroughTheEngine() {
        ComputerDetails pc = pc("u-pyro", "gaming-pc", "192.0.2.218", true);
        assertEquals(PyroStream.QuitVia.NONE, PyroStream.quitVia(true, false, pc, false));
        assertEquals(PyroStream.QuitVia.LINK, PyroStream.quitVia(true, true, pc, false));
        pc.runningGameId = 881448767;
        assertEquals(PyroStream.QuitVia.ENGINE, PyroStream.quitVia(true, false, pc, true));
        assertEquals(PyroStream.QuitVia.NONE, PyroStream.quitVia(true, false, pc, false));
        assertEquals(PyroStream.QuitVia.LINK, PyroStream.quitVia(true, true, pc, true));
        assertEquals(PyroStream.QuitVia.NONE, PyroStream.quitVia(false, false, pc, true));
        pc.state = ComputerDetails.State.OFFLINE;
        assertEquals(PyroStream.QuitVia.NONE, PyroStream.quitVia(true, false, pc, true));
        ComputerDetails unpaired = pc("u-pyro", "gaming-pc", "192.0.2.218", false);
        unpaired.runningGameId = 1;
        assertEquals(PyroStream.QuitVia.NONE, PyroStream.quitVia(true, false, unpaired, true));
        assertEquals(PyroStream.QuitVia.NONE, PyroStream.quitVia(true, false, null, true));
    }

    @Test
    public void okDoesOnlyWhatTheDialogOffered() {
        PyroStream.QuitVia L = PyroStream.QuitVia.LINK, E = PyroStream.QuitVia.ENGINE, N = PyroStream.QuitVia.NONE;
        assertEquals(E, PyroStream.onConfirm(E, E));
        assertEquals(L, PyroStream.onConfirm(L, L));
        assertEquals(N, PyroStream.onConfirm(E, L));
        assertEquals(N, PyroStream.onConfirm(L, E));
        assertEquals(N, PyroStream.onConfirm(E, N));
        assertEquals(N, PyroStream.onConfirm(L, N));
    }

    @Test
    public void linkStreams() {
        assertTrue(PyroStream.isLinkStream("u-pyro", "x", "u-pyro", "192.0.2.218"));
        assertTrue(PyroStream.isLinkStream("u-other", "192.0.2.218", "u-pyro", "192.0.2.218"));
        assertFalse(PyroStream.isLinkStream("u-s", "192.0.2.60", "u-pyro", "192.0.2.218"));
        assertFalse(PyroStream.isLinkStream("u-s", "192.0.2.60", null, null));
    }
}

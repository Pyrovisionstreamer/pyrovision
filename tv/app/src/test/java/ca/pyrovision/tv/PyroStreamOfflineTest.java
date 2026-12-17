package ca.pyrovision.tv;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

import ca.pyrovision.tv.link.LinkManager;
import ca.pyrovision.tv.link.LinkModels.Status;

public class PyroStreamOfflineTest {
    private static Status status(String engineState) {
        Status s = new Status(false, Status.ENGINE_RUNNING.equals(engineState), null, null, null,
                Double.NaN, Double.NaN, "ok");
        s.engineState = engineState;
        return s;
    }

    private static ca.pyrovision.tv.core.nvstream.http.ComputerDetails entry(
            ca.pyrovision.tv.core.nvstream.http.ComputerDetails.State state) {
        ca.pyrovision.tv.core.nvstream.http.ComputerDetails d = new ca.pyrovision.tv.core.nvstream.http.ComputerDetails();
        d.uuid = "u-vm";
        d.state = state;
        return d;
    }

    @Test
    public void continueOnAPcThatIsOffSaysSoNotPairTheStream() {
        ca.pyrovision.tv.core.nvstream.http.ComputerDetails.State offline =
                ca.pyrovision.tv.core.nvstream.http.ComputerDetails.State.OFFLINE;
        assertEquals(PyroStream.NotReady.PC_OFF, PyroStream.notReady(LinkManager.State.OFFLINE, entry(offline)));
        assertEquals(PyroStream.NotReady.CONNECTING, PyroStream.notReady(LinkManager.State.CONNECTING, entry(offline)));
        assertEquals(R.string.pyro_pc_offline, PyroStream.notReadyMessage(LinkManager.State.CONNECTING, null));
        assertEquals(R.string.pyro_pc_offline_stopped, PyroStream.notReadyMessage(LinkManager.State.ONLINE,
                status(Status.ENGINE_STOPPED)));
        assertEquals(PyroStream.NotReady.PC_OFF, PyroStream.notReady(LinkManager.State.OFFLINE, null));
        assertEquals(PyroStream.NotReady.STREAM_OFFLINE, PyroStream.notReady(LinkManager.State.ONLINE, entry(offline)));
        assertEquals(PyroStream.NotReady.STREAM_OFFLINE, PyroStream.notReady(LinkManager.State.ONLINE,
                entry(ca.pyrovision.tv.core.nvstream.http.ComputerDetails.State.UNKNOWN)));
        assertEquals(PyroStream.NotReady.PAIR_STREAM, PyroStream.notReady(LinkManager.State.ONLINE,
                entry(ca.pyrovision.tv.core.nvstream.http.ComputerDetails.State.ONLINE)));
        assertEquals(PyroStream.NotReady.PAIR_STREAM, PyroStream.notReady(LinkManager.State.ONLINE, null));
    }

    @Test
    public void noPyrovisionHostMeansAsleepOrOff() {
        assertEquals(R.string.pyro_pc_offline_asleep, PyroStream.offlineMessage(LinkManager.State.OFFLINE, null));
        assertEquals(R.string.pyro_pc_offline_asleep, PyroStream.offlineMessage(LinkManager.State.CONNECTING,
                status(Status.ENGINE_RUNNING)));
        assertEquals(R.string.pyro_pc_offline_asleep, PyroStream.offlineMessage(LinkManager.State.UNPAIRED, null));
    }

    @Test
    public void aStoppedEnginePointsAtHealth() {
        assertEquals(R.string.pyro_pc_offline_stopped, PyroStream.offlineMessage(LinkManager.State.ONLINE,
                status(Status.ENGINE_STOPPED)));
        assertEquals(R.string.pyro_pc_offline_stopped, PyroStream.offlineMessage(LinkManager.State.ONLINE,
                status(Status.ENGINE_UNREACHABLE)));
    }

    @Test
    public void restartingOrNotPolledYetIsAMoment() {
        assertEquals(R.string.pyro_pc_offline, PyroStream.offlineMessage(LinkManager.State.ONLINE,
                status(Status.ENGINE_RESTARTING)));
        assertEquals(R.string.pyro_pc_offline, PyroStream.offlineMessage(LinkManager.State.ONLINE,
                status(Status.ENGINE_RUNNING)));
        assertEquals(R.string.pyro_pc_offline, PyroStream.offlineMessage(LinkManager.State.ONLINE, null));
        assertEquals(R.string.pyro_pc_offline, PyroStream.offlineMessage(LinkManager.State.ONLINE, status(null)));
    }

    @Test
    public void aStartFailureNeverShowsTheNetworkLibrarysText() {
        assertEquals("plain", PyroStream.startFailure(
                new java.net.ConnectException("Failed to connect to /127.0.0.1:47989"), "plain"));
        assertEquals("plain", PyroStream.startFailure(new java.io.IOException("timeout"), "plain"));
        assertEquals("The PC's identity changed. Pair it again. (code 401)", PyroStream.startFailure(
                new ca.pyrovision.tv.core.nvstream.http.HostHttpResponseException(401,
                        "The PC's identity changed. Pair it again."), "plain"));
    }
}

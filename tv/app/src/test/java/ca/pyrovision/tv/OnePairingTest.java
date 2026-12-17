package ca.pyrovision.tv;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;

import org.junit.Test;

import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.security.cert.CertificateException;
import java.util.Arrays;
import java.util.List;

import ca.pyrovision.tv.link.LinkModels.EngineIdentity;

public class OnePairingTest {
    private static final String HOST = "192.0.2.218";

    static String engineCertPem() {
        try (InputStream in = OnePairingTest.class.getResourceAsStream("/onepairing/engine-cert.pem")) {
            assertNotNull("test resource onepairing/engine-cert.pem", in);
            byte[] all = new byte[16384];
            int n = 0;
            for (int r; (r = in.read(all, n, all.length - n)) > 0; ) n += r;
            return new String(all, 0, n, StandardCharsets.US_ASCII);
        } catch (IOException e) {
            throw new AssertionError(e);
        }
    }

    private static EngineIdentity engine(String uuid) {
        return new EngineIdentity(uuid, engineCertPem(), 47989, 47984);
    }

    private static ComputerDetails pc(String uuid, String local, String manual) {
        ComputerDetails d = new ComputerDetails();
        d.uuid = uuid;
        if (local != null) d.localAddress = new ComputerDetails.AddressTuple(local, 47989);
        if (manual != null) d.manualAddress = new ComputerDetails.AddressTuple(manual, 47989);
        return d;
    }

    @Test
    public void theEntryCarriesUuidAddressAndPinnedCertificate() throws Exception {
        ComputerDetails d = OnePairing.entryFor(engine("E-NEW"), HOST, "gaming-pc");
        assertEquals("E-NEW", d.uuid);
        assertEquals("gaming-pc", d.name);
        assertEquals(HOST, d.manualAddress.address);
        assertEquals(47989, d.manualAddress.port);
        assertEquals(47984, d.httpsPort);
        assertNotNull(d.serverCert);
        assertTrue(d.serverCert.getSubjectX500Principal().getName().contains("Sunshine Gamestream Host"));
        assertTrue(MoonlightPinRelay.isLinkHost(d, null, HOST));
    }

    @Test
    public void anEngineOnAnotherPortKeepsItsPort() throws Exception {
        EngineIdentity e = new EngineIdentity("E", engineCertPem(), 48989, 0);
        ComputerDetails d = OnePairing.entryFor(e, HOST, null);
        assertEquals(48989, d.manualAddress.port);
        assertEquals(0, d.httpsPort);
        assertEquals("PC", d.name);
    }

    @Test
    public void olderEntriesOfTheSamePcAreStale() {
        ComputerDetails old = pc("E-OLD", HOST, null);
        ComputerDetails same = pc("E-NEW", HOST, null);
        ComputerDetails other = pc("SUNSHINE", "192.0.2.50", null);
        ComputerDetails manualOld = pc("E-OLDER", null, HOST);
        List<ComputerDetails> stale = OnePairing.staleEntries(
                Arrays.asList(old, same, other, manualOld), engine("E-NEW"), null, HOST);
        assertEquals(Arrays.asList(old, manualOld), stale);
        assertTrue(OnePairing.staleEntries(Arrays.asList(pc("e-new", HOST, null)), engine("E-NEW"), null, HOST).isEmpty());
        ComputerDetails moved = pc("E-OLD", "198.51.100.9", null);
        assertEquals(Arrays.asList(moved),
                OnePairing.staleEntries(Arrays.asList(moved, other), engine("E-NEW"), "E-OLD", HOST));
    }

    @Test
    public void anIdentityThatKeepsFailingIsDroppedForThePin() {
        assertFalse(OnePairing.giveUp(0));
        assertFalse(OnePairing.giveUp(OnePairing.MAX_FAILED_ATTEMPTS - 1));
        assertTrue(OnePairing.giveUp(OnePairing.MAX_FAILED_ATTEMPTS));
        assertTrue(OnePairing.giveUp(OnePairing.MAX_FAILED_ATTEMPTS + 5));
    }

    @Test
    public void aBadCertificateIsRefused() {
        for (String bad : new String[]{null, "", "garbage",
                "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n"}) {
            try {
                OnePairing.parseCertificate(bad);
                fail("accepted " + bad);
            } catch (CertificateException expected) {
            }
        }
    }

    @Test
    public void theClientCertificateIsSentOnlyWhenItIsPem() {
        String pem = engineCertPem();
        assertEquals(pem, OnePairing.clientCertificatePem(pem.getBytes(StandardCharsets.US_ASCII)));
        assertNull(OnePairing.clientCertificatePem(null));
        assertNull(OnePairing.clientCertificatePem(new byte[0]));
        assertNull(OnePairing.clientCertificatePem("not a cert".getBytes(StandardCharsets.US_ASCII)));
    }
}

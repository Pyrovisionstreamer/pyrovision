package ca.pyrovision.tv;

import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;

import java.io.ByteArrayInputStream;
import java.nio.charset.StandardCharsets;
import java.security.cert.CertificateException;
import java.security.cert.CertificateFactory;
import java.security.cert.X509Certificate;
import java.util.ArrayList;
import java.util.Collection;
import java.util.List;

import ca.pyrovision.tv.link.LinkModels.EngineIdentity;

public final class OnePairing {
    private OnePairing() {}

    public static final int MAX_FAILED_ATTEMPTS = 3;

    public static boolean giveUp(int failedAttempts) {
        return failedAttempts >= MAX_FAILED_ATTEMPTS;
    }

    public static List<ComputerDetails> staleEntries(Collection<ComputerDetails> computers,
                                                     EngineIdentity engine, String previousUuid,
                                                     String hostAddress) {
        List<ComputerDetails> out = new ArrayList<>();
        for (ComputerDetails d : computers) {
            if (d == null || engine.uniqueId.equalsIgnoreCase(d.uuid)) continue;
            if (MoonlightPinRelay.isLinkHost(d, previousUuid, hostAddress)) out.add(d);
        }
        return out;
    }

    public static ComputerDetails entryFor(EngineIdentity engine, String hostAddress, String hostName)
            throws CertificateException {
        ComputerDetails d = new ComputerDetails();
        d.uuid = engine.uniqueId;
        d.name = hostName != null && !hostName.isEmpty() ? hostName : "PC";
        d.manualAddress = new ComputerDetails.AddressTuple(hostAddress, engine.httpPort);
        d.httpsPort = engine.httpsPort;
        d.serverCert = parseCertificate(engine.serverCert);
        return d;
    }

    public static X509Certificate parseCertificate(String pem) throws CertificateException {
        if (pem == null || !pem.contains("-----BEGIN CERTIFICATE-----")) {
            throw new CertificateException("not a PEM certificate");
        }
        return (X509Certificate) CertificateFactory.getInstance("X.509")
                .generateCertificate(new ByteArrayInputStream(pem.getBytes(StandardCharsets.US_ASCII)));
    }

    public static String clientCertificatePem(byte[] pemBytes) {
        if (pemBytes == null || pemBytes.length == 0) return null;
        String pem = new String(pemBytes, StandardCharsets.US_ASCII);
        return pem.contains("-----BEGIN CERTIFICATE-----") ? pem : null;
    }
}

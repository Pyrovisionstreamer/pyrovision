package ca.pyrovision.tv.netcheck;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assume.assumeTrue;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.security.KeyFactory;
import java.security.KeyStore;
import java.security.PrivateKey;
import java.security.cert.CertificateFactory;
import java.security.cert.X509Certificate;
import java.security.spec.PKCS8EncodedKeySpec;
import java.util.Base64;

import javax.net.ssl.KeyManagerFactory;
import javax.net.ssl.SSLContext;
import javax.net.ssl.TrustManagerFactory;
import javax.net.ssl.X509TrustManager;

import org.junit.Test;

import okhttp3.HttpUrl;
import okhttp3.OkHttpClient;

public class UdpProbeRealEngineTest {
    static String setting(String name) {
        String v = System.getenv(name);
        return v != null && !v.isEmpty() ? v : System.getProperty(name);
    }

    static byte[] pem(String text, String type) {
        String b64 = text.replaceAll("-----BEGIN " + type + "-----|-----END " + type + "-----|\\s", "");
        return Base64.getDecoder().decode(b64);
    }

    static OkHttpClient clientFor(String dir) throws Exception {
        CertificateFactory cf = CertificateFactory.getInstance("X.509");
        X509Certificate cert = (X509Certificate) cf.generateCertificate(Files.newInputStream(Paths.get(dir, "cert.pem")));
        X509Certificate server = (X509Certificate) cf.generateCertificate(Files.newInputStream(Paths.get(dir, "server.pem")));
        String keyText = new String(Files.readAllBytes(Paths.get(dir, "key.pem")), StandardCharsets.US_ASCII);
        PrivateKey key = KeyFactory.getInstance("RSA").generatePrivate(new PKCS8EncodedKeySpec(pem(keyText, "PRIVATE KEY")));

        KeyStore ks = KeyStore.getInstance("PKCS12");
        ks.load(null, null);
        ks.setKeyEntry("client", key, new char[0], new java.security.cert.Certificate[]{cert});
        KeyManagerFactory kmf = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm());
        kmf.init(ks, new char[0]);
        KeyStore trust = KeyStore.getInstance("PKCS12");
        trust.load(null, null);
        trust.setCertificateEntry("engine", server);
        TrustManagerFactory tmf = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm());
        tmf.init(trust);
        X509TrustManager tm = (X509TrustManager) tmf.getTrustManagers()[0];
        SSLContext ctx = SSLContext.getInstance("TLS");
        ctx.init(kmf.getKeyManagers(), new javax.net.ssl.TrustManager[]{tm}, null);
        return new OkHttpClient.Builder()
                .sslSocketFactory(ctx.getSocketFactory(), tm)
                .hostnameVerifier((host, session) -> true)
                .build();
    }

    @Test
    public void theWholeTestOnLoopback() throws Exception {
        String https = setting("PYRO_PROBE_HTTPS");
        String identity = setting("PYRO_PROBE_IDENTITY");
        assumeTrue("set PYRO_PROBE_HTTPS and PYRO_PROBE_IDENTITY to run", https != null && identity != null);
        UdpProbe probe = new UdpProbe(clientFor(identity), HttpUrl.get(https));
        StringBuilder log = new StringBuilder();
        long t0 = System.nanoTime();
        NetTest.Result r = NetTest.run(NetTest.Transport.ETHERNET, (kbps, ms) -> {
            NetTest.Measurement m = probe.probe(kbps, ms);
            System.out.println("step " + kbps / 1000 + " Mbps for " + m.durationMs + " ms (asked " + ms + "): expected "
                    + m.expected + ", sent " + m.sent + ", received " + m.count + ", send retries " + m.sendRetries
                    + ", foreign " + m.foreign + ", receive buffer " + m.receiveBuffer + " B");
            return m;
        }, null, System.currentTimeMillis(), log);
        double seconds = (System.nanoTime() - t0) / 1e9;
        System.out.println("network test: " + r + " in " + String.format("%.1f", seconds) + " s: " + log);
        assertNotNull(r);
        assertEquals(3, r.steps.size());
        assertEquals(NetTest.Outcome.CLEAN, r.steps.get(0).outcome);
        assertEquals(NetTest.Outcome.CLEAN, r.steps.get(1).outcome);
        assertTrue(r.toString(), r.atLeast);
        System.out.println("link report: " + NetTest.toJson(r));
    }
}

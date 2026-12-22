package ca.pyrovision.tv.link;

import org.bouncycastle.asn1.x500.X500Name;
import org.bouncycastle.cert.jcajce.JcaX509CertificateConverter;
import org.bouncycastle.cert.jcajce.JcaX509v3CertificateBuilder;
import org.bouncycastle.operator.jcajce.JcaContentSignerBuilder;

import java.io.Closeable;
import java.io.IOException;
import java.math.BigInteger;
import java.net.InetAddress;
import java.net.Socket;
import java.security.KeyPair;
import java.security.KeyPairGenerator;
import java.security.KeyStore;
import java.security.cert.Certificate;
import java.security.cert.X509Certificate;
import java.util.Date;
import java.util.concurrent.atomic.AtomicInteger;

import javax.net.ssl.KeyManagerFactory;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLServerSocket;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.SSLSocketFactory;
import javax.net.ssl.TrustManager;
import javax.net.ssl.X509TrustManager;

final class TestTls {
    private TestTls() {}

    static final class Identity {
        final KeyPair keys;
        final X509Certificate cert;

        Identity(KeyPair keys, X509Certificate cert) {
            this.keys = keys;
            this.cert = cert;
        }
    }

    static Identity identity(String cn) throws Exception {
        KeyPairGenerator g = KeyPairGenerator.getInstance("RSA");
        g.initialize(2048);
        KeyPair kp = g.generateKeyPair();
        X500Name name = new X500Name("CN=" + cn);
        long now = System.currentTimeMillis();
        JcaX509v3CertificateBuilder b = new JcaX509v3CertificateBuilder(name, BigInteger.valueOf(now),
                new Date(now - 86_400_000L), new Date(now + 365 * 86_400_000L), name, kp.getPublic());
        X509Certificate cert = new JcaX509CertificateConverter()
                .getCertificate(b.build(new JcaContentSignerBuilder("SHA256withRSA").build(kp.getPrivate())));
        return new Identity(kp, cert);
    }

    /** Server side with any client certificate accepted, for MockWebServer.useHttps. */
    static SSLSocketFactory serverSocketFactory(Identity id) throws Exception {
        return serverContext(id).getSocketFactory();
    }

    private static SSLContext serverContext(Identity id) throws Exception {
        char[] pw = "pw".toCharArray();
        KeyStore ks = KeyStore.getInstance("PKCS12");
        ks.load(null, null);
        ks.setKeyEntry("engine", id.keys.getPrivate(), pw, new Certificate[]{id.cert});
        KeyManagerFactory kmf = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm());
        kmf.init(ks, pw);
        X509TrustManager anyClient = new X509TrustManager() {
            @Override public void checkClientTrusted(X509Certificate[] chain, String authType) {}
            @Override public void checkServerTrusted(X509Certificate[] chain, String authType) {}
            @Override public X509Certificate[] getAcceptedIssuers() { return new X509Certificate[0]; }
        };
        SSLContext ctx = SSLContext.getInstance("TLS");
        ctx.init(kmf.getKeyManagers(), new TrustManager[]{anyClient}, null);
        return ctx;
    }

    static final class Server implements Closeable {
        final SSLServerSocket socket;
        final AtomicInteger handshakes = new AtomicInteger();
        private final Thread thread;

        final java.util.concurrent.BlockingQueue<String> requests = new java.util.concurrent.LinkedBlockingQueue<>();

        Server(Identity id) throws Exception {
            this(id, null);
        }

        Server(Identity id, String reply) throws Exception {
            this(id, reply, true);
        }

        Server(Identity id, String reply, boolean readFirst) throws Exception {
            socket = (SSLServerSocket) serverContext(id).getServerSocketFactory()
                    .createServerSocket(0, 8, InetAddress.getLoopbackAddress());
            socket.setWantClientAuth(true);
            thread = new Thread(() -> {
                while (!socket.isClosed()) {
                    try (Socket s = socket.accept()) {
                        s.setSoTimeout(5000);
                        ((SSLSocket) s).startHandshake();
                        handshakes.incrementAndGet();
                        if (reply != null && !readFirst) {
                            s.getOutputStream().write(reply.getBytes(java.nio.charset.StandardCharsets.UTF_8));
                            s.getOutputStream().flush();
                        } else if (reply != null) {
                            java.io.BufferedReader in = new java.io.BufferedReader(new java.io.InputStreamReader(
                                    s.getInputStream(), java.nio.charset.StandardCharsets.US_ASCII));
                            String first = in.readLine();
                            for (String line = first; line != null && !line.isEmpty(); line = in.readLine()) { }
                            requests.add(first == null ? "" : first);
                            s.getOutputStream().write(reply.getBytes(java.nio.charset.StandardCharsets.UTF_8));
                            s.getOutputStream().flush();
                        }
                    } catch (IOException e) {
                    }
                }
            }, "test-tls");
            thread.setDaemon(true);
            thread.start();
        }

        int port() {
            return socket.getLocalPort();
        }

        @Override
        public void close() throws IOException {
            socket.close();
        }
    }
}

package ca.pyrovision.tv.link;

import java.io.IOException;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.security.GeneralSecurityException;
import java.security.Principal;
import java.security.PrivateKey;
import java.security.SecureRandom;
import java.security.cert.CertificateException;
import java.security.cert.X509Certificate;

import javax.net.ssl.KeyManager;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.TrustManager;
import javax.net.ssl.X509KeyManager;
import javax.net.ssl.X509TrustManager;

public final class PinnedEngine {
    private PinnedEngine() {}

    public static final int DEFAULT_HTTPS_PORT = 47984;
    public static final int TIMEOUT_MS = 3000;

    public enum Result {
        PROVEN,
        OTHER_CERTIFICATE,
        NO_ANSWER
    }

    public static final class Answer {
        public final Result result;
        public final String uuid;
        public final boolean refusesThisDevice;

        public Answer(Result result, String uuid, boolean refusesThisDevice) {
            this.result = result;
            this.uuid = uuid;
            this.refusesThisDevice = result == Result.PROVEN && refusesThisDevice;
        }
    }

    static final int MAX_REPLY_BYTES = 64 * 1024;

    public static Result check(String address, int port, X509Certificate pinned, KeyManager[] keys, int timeoutMs) {
        return connect(address, port, pinned, keys, timeoutMs, null).result;
    }

    public static Answer serverInfo(String address, int port, X509Certificate pinned, KeyManager[] keys,
                                    String uniqueId, int timeoutMs) {
        return connect(address, port, pinned, keys, timeoutMs, uniqueId == null ? "" : uniqueId);
    }

    private static Answer connect(String address, int port, X509Certificate pinned, KeyManager[] keys,
                                  int timeoutMs, String uniqueId) {
        if (address == null || address.isEmpty() || pinned == null || port <= 0 || port > 65535) {
            return new Answer(Result.NO_ANSWER, null, false);
        }
        final boolean[] other = {false};
        X509TrustManager onlyPinned = new X509TrustManager() {
            @Override
            public void checkClientTrusted(X509Certificate[] chain, String authType) throws CertificateException {
                throw new CertificateException("not a server");
            }

            @Override
            public void checkServerTrusted(X509Certificate[] chain, String authType) throws CertificateException {
                if (chain == null || chain.length == 0 || !pinned.equals(chain[0])) {
                    other[0] = true;
                    throw new CertificateException("not the pinned certificate");
                }
            }

            @Override
            public X509Certificate[] getAcceptedIssuers() {
                return new X509Certificate[0];
            }
        };
        SSLContext tls;
        try {
            tls = SSLContext.getInstance("TLS");
            tls.init(keys, new TrustManager[]{onlyPinned}, new SecureRandom());
        } catch (GeneralSecurityException e) {
            return new Answer(Result.NO_ANSWER, null, false);
        }
        try (Socket raw = new Socket()) {
            raw.connect(new InetSocketAddress(InetAddress.getByName(address), port), timeoutMs);
            raw.setSoTimeout(timeoutMs);
            try (SSLSocket s = (SSLSocket) tls.getSocketFactory().createSocket(raw, address, port, false)) {
                try {
                    s.startHandshake();
                } catch (IOException | RuntimeException e) {
                    return new Answer(other[0] ? Result.OTHER_CERTIFICATE : Result.NO_ANSWER, null, false);
                }
                if (uniqueId == null) return new Answer(Result.PROVEN, null, false);
                try {
                    Answer a = parseServerInfo(request(s, address, port, uniqueId));
                    if ((keys == null || keys.length == 0) && a.refusesThisDevice) return new Answer(Result.PROVEN, a.uuid, false);
                    return a;
                } catch (IOException | RuntimeException e) {
                    return new Answer(Result.PROVEN, null, false);
                }
            }
        } catch (IOException | RuntimeException e) {
            return new Answer(other[0] ? Result.OTHER_CERTIFICATE : Result.NO_ANSWER, null, false);
        }
    }

    private static String request(SSLSocket s, String address, int port, String uniqueId) throws IOException {
        String host = address.contains(":") && !address.startsWith("[") ? "[" + address + "]" : address;
        String q = "GET /serverinfo?uniqueid=" + java.net.URLEncoder.encode(uniqueId, "UTF-8")
                + "&uuid=" + java.util.UUID.randomUUID() + " HTTP/1.1\r\n"
                + "Host: " + host + ":" + port + "\r\nConnection: close\r\n\r\n";
        try {
            java.io.OutputStream out = s.getOutputStream();
            out.write(q.getBytes(java.nio.charset.StandardCharsets.US_ASCII));
            out.flush();
        } catch (IOException e) {
        }
        java.io.ByteArrayOutputStream got = new java.io.ByteArrayOutputStream();
        try {
            java.io.InputStream in = s.getInputStream();
            byte[] buf = new byte[4096];
            for (int n; got.size() < MAX_REPLY_BYTES
                    && (n = in.read(buf, 0, Math.min(buf.length, MAX_REPLY_BYTES - got.size()))) > 0; ) {
                got.write(buf, 0, n);
                if (ROOT_END.matcher(got.toString("UTF-8")).find()) break;
            }
        } catch (IOException e) {
        }
        return got.toString("UTF-8");
    }

    private static final java.util.regex.Pattern ROOT_END =
            java.util.regex.Pattern.compile("</root>|<root[^>]*/>");
    private static final java.util.regex.Pattern STATUS =
            java.util.regex.Pattern.compile("<root[^>]*\\sstatus_code=\"(\\d+)\"");
    private static final java.util.regex.Pattern UNIQUE_ID =
            java.util.regex.Pattern.compile("<uniqueid>\\s*([^<\\s]{1,128})\\s*</uniqueid>");

    static Answer parseServerInfo(String reply) {
        int body = reply == null ? -1 : reply.indexOf("\r\n\r\n");
        if (body < 0) return new Answer(Result.PROVEN, null, false);
        String xml = reply.substring(body + 4);
        java.util.regex.Matcher st = STATUS.matcher(xml);
        if (st.find() && st.group(1).equals("401")) return new Answer(Result.PROVEN, null, true);
        if (!st.find(0) || !st.group(1).equals("200")) return new Answer(Result.PROVEN, null, false);
        java.util.regex.Matcher id = UNIQUE_ID.matcher(xml);
        return new Answer(Result.PROVEN, id.find() ? id.group(1) : null, false);
    }

    public static KeyManager[] clientKey(X509Certificate cert, PrivateKey key) {
        if (cert == null || key == null) return null;
        return new KeyManager[]{new X509KeyManager() {
            @Override
            public String[] getClientAliases(String keyType, Principal[] issuers) {
                return new String[]{"client"};
            }

            @Override
            public String chooseClientAlias(String[] keyType, Principal[] issuers, Socket socket) {
                return "client";
            }

            @Override
            public String[] getServerAliases(String keyType, Principal[] issuers) {
                return null;
            }

            @Override
            public String chooseServerAlias(String keyType, Principal[] issuers, Socket socket) {
                return null;
            }

            @Override
            public X509Certificate[] getCertificateChain(String alias) {
                return new X509Certificate[]{cert};
            }

            @Override
            public PrivateKey getPrivateKey(String alias) {
                return key;
            }
        }};
    }
}

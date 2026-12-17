package ca.pyrovision.tv.netcheck;

import java.io.IOException;
import java.net.Inet4Address;
import java.net.Inet6Address;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.PortUnreachableException;
import java.net.StandardProtocolFamily;
import java.net.StandardSocketOptions;
import java.nio.ByteBuffer;
import java.nio.channels.ClosedChannelException;
import java.nio.channels.DatagramChannel;
import java.security.SecureRandom;
import java.util.UUID;
import java.util.concurrent.TimeUnit;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import okhttp3.Call;
import okhttp3.HttpUrl;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.ResponseBody;

public final class UdpProbe {
    static final long FIRST_DATA_TIMEOUT_MS = 1500;
    static final long GRACE_MS = 400;
    static final long TOKEN_EVERY_MS = 50;
    static final int RECEIVE_BUFFER_BYTES = 8 * 1024 * 1024;

    public static final class BusyException extends IOException {
        public BusyException(String message) {
            super(message);
        }
    }

    public static final class UnsupportedException extends IOException {
        public UnsupportedException(String message) {
            super(message);
        }
    }

    private final OkHttpClient http;
    private final HttpUrl base;
    private volatile DatagramChannel channel;
    private volatile Call call;
    private volatile boolean cancelled;
    private volatile int durationVersion = -1;
    private volatile long firstNs, lastNs;

    public UdpProbe(OkHttpClient http, HttpUrl base) {
        this.http = http.newBuilder()
                .readTimeout(10, TimeUnit.SECONDS)
                .callTimeout(20, TimeUnit.SECONDS)
                .build();
        this.base = base;
    }

    public void cancel() {
        cancelled = true;
        Call c = call;
        if (c != null) c.cancel();
        closeQuietly(channel);
    }

    HttpUrl url(int kbps, int port, String token, int durationMs) {
        HttpUrl.Builder b = base.newBuilder().addPathSegment("pyrowave-udp-probe")
                .addQueryParameter("kbps", Integer.toString(kbps))
                .addQueryParameter("port", Integer.toString(port))
                .addQueryParameter("packetsize", Integer.toString(NetTest.PACKET_SIZE))
                .addQueryParameter("token", token)
                .addQueryParameter("handshake", "1");
        if (durationMs > 0) b.addQueryParameter("durationms", Integer.toString(durationMs));
        return b.addQueryParameter("uniqueid", "0123456789ABCDEF")
                .addQueryParameter("uuid", UUID.randomUUID().toString())
                .build();
    }

    int durationVersion() throws InterruptedException {
        int v = durationVersion;
        if (v >= 0) return v;
        v = 0;
        HttpUrl url = base.newBuilder().addPathSegment("serverinfo")
                .addQueryParameter("uniqueid", "0123456789ABCDEF")
                .addQueryParameter("uuid", UUID.randomUUID().toString())
                .build();
        Call c = http.newCall(new Request.Builder().url(url).get().build());
        call = c;
        try {
            if (cancelled) throw new InterruptedException();
            try (Response resp = c.execute()) {
                ResponseBody b = resp.body();
                if (resp.isSuccessful() && b != null) v = intTag(b.string(), "PyroWaveUdpProbeDurationVersion", 0);
            } catch (IOException e) {
                if (cancelled) throw new InterruptedException();
            }
        } finally {
            call = null;
        }
        durationVersion = v;
        return v;
    }

    static String newToken() {
        byte[] b = new byte[16];
        new SecureRandom().nextBytes(b);
        StringBuilder sb = new StringBuilder(32);
        for (byte x : b) sb.append(String.format("%02x", x & 0xff));
        return sb.toString();
    }

    public NetTest.Measurement probe(int kbps, int durationMs) throws IOException, InterruptedException {
        if (cancelled) throw new InterruptedException();
        int asked = Math.max(NetTest.MIN_DURATION_MS, Math.min(NetTest.DURATION_MS, durationMs));
        boolean askDuration = asked != NetTest.DURATION_MS && durationVersion() >= 1;
        int sending = askDuration ? asked : NetTest.DURATION_MS;
        InetAddress host = InetAddress.getByName(base.host());
        String token = newToken();
        byte[] tokenBytes = token.getBytes("US-ASCII");
        NetTest.Measurement m = new NetTest.Measurement(kbps, sending);
        DatagramChannel ch = DatagramChannel.open(host instanceof Inet6Address
                ? StandardProtocolFamily.INET6 : StandardProtocolFamily.INET);
        channel = ch;
        Response resp = null;
        try {
            try {
                ch.setOption(StandardSocketOptions.SO_RCVBUF, RECEIVE_BUFFER_BYTES);
                m.receiveBuffer = ch.getOption(StandardSocketOptions.SO_RCVBUF);
            } catch (IOException | UnsupportedOperationException ignored) {
            }
            ch.bind(new InetSocketAddress(host instanceof Inet4Address
                    ? InetAddress.getByName("0.0.0.0") : InetAddress.getByName("::"), 0));
            int localPort = ((InetSocketAddress) ch.getLocalAddress()).getPort();

            Call c = http.newCall(new Request.Builder().url(url(kbps, localPort, token, askDuration ? sending : 0)).get().build());
            call = c;
            if (cancelled) throw new InterruptedException();
            resp = c.execute();
            if (resp.code() == 404) throw new UnsupportedException("No UDP probe on this engine");
            if (!resp.isSuccessful()) {
                ResponseBody b = resp.body();
                String text = b != null ? b.string() : "";
                if (resp.code() == 400 && text.toLowerCase(java.util.Locale.ROOT).contains("stop streaming")) {
                    throw new BusyException(text.trim());
                }
                if (resp.code() == 403) throw new IOException("This device isn't paired with the engine");
                throw new IOException("HTTP " + resp.code() + (text.isEmpty() ? "" : ": " + text.trim()));
            }
            String portHeader = resp.header("X-PyroWave-Udp-Port");
            int udpPort;
            try {
                udpPort = Integer.parseInt(portHeader == null ? "" : portHeader.trim());
            } catch (NumberFormatException e) {
                throw new UnsupportedException("The engine's UDP probe has no handshake");
            }
            ch.connect(new InetSocketAddress(host, udpPort));
            receive(ch, tokenBytes, m, sending);
            if (cancelled) throw new InterruptedException();
            ResponseBody body = resp.body();
            parseAnswer(body != null ? body.string() : "", m);
            if (m.durationMs != sending) {
                throw new IOException("The engine sent for " + m.durationMs + " ms, not the " + sending + " ms the test listened for");
            }
            return m;
        } catch (IOException e) {
            if (cancelled) throw new InterruptedException();
            throw e;
        } finally {
            closeQuietly(ch);
            channel = null;
            call = null;
            if (resp != null) resp.close();
        }
    }

    private void receive(DatagramChannel ch, byte[] token, NetTest.Measurement m, int durationMs) throws IOException {
        final long start = System.nanoTime();
        firstNs = 0;
        lastNs = 0;
        final ByteBuffer tokenBuf = ByteBuffer.wrap(token);
        Thread watchdog = new Thread(() -> {
            long nextToken = 0;
            while (ch.isOpen()) {
                long now = System.nanoTime();
                long first = firstNs, last = lastNs;
                if (first == 0) {
                    if (now - start > ms(FIRST_DATA_TIMEOUT_MS)) break;
                    if (now >= nextToken) {
                        try {
                            tokenBuf.rewind();
                            ch.write(tokenBuf);
                        } catch (IOException ignored) {
                        }
                        nextToken = now + ms(TOKEN_EVERY_MS);
                    }
                } else {
                    if (now > first + ms(durationMs + GRACE_MS)) break;
                    if (now - last > ms(GRACE_MS) && now > first + ms(durationMs)) break;
                }
                try {
                    Thread.sleep(5);
                } catch (InterruptedException e) {
                    break;
                }
            }
            closeQuietly(ch);
        }, "pyro-nettest-watchdog");
        watchdog.setDaemon(true);
        watchdog.start();

        ByteBuffer buf = ByteBuffer.allocateDirect(2048);
        long first = 0;
        long end = Long.MAX_VALUE;
        try {
            while (true) {
                buf.clear();
                int n;
                try {
                    n = ch.read(buf);
                } catch (PortUnreachableException e) {
                    continue;
                }
                long t = System.nanoTime();
                if (n == token.length) continue;
                if (n != NetTest.DATAGRAM_BYTES || !startsWith(buf, token)) {
                    m.foreign++;
                    continue;
                }
                int seq = buf.getInt(token.length);
                if (first == 0) {
                    first = t;
                    end = t + ms(durationMs + GRACE_MS);
                    firstNs = t;
                }
                m.add(seq, t);
                lastNs = t;
                if (t > end) break;
            }
        } catch (ClosedChannelException e) {
        } finally {
            closeQuietly(ch);
            try {
                watchdog.join(1000);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
        }
    }

    private static boolean startsWith(ByteBuffer buf, byte[] token) {
        for (int i = 0; i < token.length; i++) {
            if (buf.get(i) != token[i]) return false;
        }
        return true;
    }

    private static long ms(long v) {
        return v * 1_000_000L;
    }

    private static final Pattern STATUS = Pattern.compile("status_code\\s*=\\s*\"(-?\\d+)\"");
    private static final Pattern MESSAGE = Pattern.compile("status_message\\s*=\\s*\"([^\"]*)\"");

    static void parseAnswer(String xml, NetTest.Measurement m) throws IOException {
        Matcher s = STATUS.matcher(xml);
        int status = s.find() ? Integer.parseInt(s.group(1)) : -1;
        if (status != 200) {
            Matcher msg = MESSAGE.matcher(xml);
            throw new IOException("The engine's probe failed" + (msg.find() ? ": " + msg.group(1) : ""));
        }
        m.expected = intTag(xml, "expected", 0);
        m.sent = intTag(xml, "sent", -1);
        m.sendRetries = intTag(xml, "sendRetries", 0);
        m.durationMs = intTag(xml, "durationMs", m.durationMs);
    }

    private static int intTag(String xml, String tag, int def) {
        Matcher t = Pattern.compile("<" + tag + ">\\s*(\\d+)\\s*</" + tag + ">").matcher(xml);
        return t.find() ? Integer.parseInt(t.group(1)) : def;
    }

    private static void closeQuietly(DatagramChannel ch) {
        if (ch == null) return;
        try {
            ch.close();
        } catch (IOException ignored) {
        }
    }
}

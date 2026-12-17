package ca.pyrovision.tv.netcheck;

import java.io.BufferedReader;
import java.io.Closeable;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.SocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;

import okhttp3.HttpUrl;

final class FakeProbeEngine implements Closeable {
    private final ServerSocket server;
    volatile String refuse;
    volatile int dropEvery;
    volatile int durationVersion;
    volatile boolean noServerInfo;
    volatile boolean omitDurationInAnswer;
    volatile boolean ignoreDurationParam;
    volatile String lastQuery;
    volatile int serverInfoRequests;

    FakeProbeEngine() throws IOException {
        server = new ServerSocket(0, 5, InetAddress.getLoopbackAddress());
        Thread t = new Thread(this::serve, "fake-probe-engine");
        t.setDaemon(true);
        t.start();
    }

    HttpUrl base() {
        return HttpUrl.get("http://127.0.0.1:" + server.getLocalPort() + "/");
    }

    private void serve() {
        while (!server.isClosed()) {
            try (Socket s = server.accept()) {
                handle(s);
            } catch (IOException | RuntimeException e) {
            }
        }
    }

    private void handle(Socket s) throws IOException {
        BufferedReader in = new BufferedReader(new InputStreamReader(s.getInputStream(), StandardCharsets.US_ASCII));
        String request = in.readLine();
        for (String line = in.readLine(); line != null && !line.isEmpty(); line = in.readLine()) {
        }
        OutputStream out = s.getOutputStream();
        HttpUrl url = HttpUrl.get("http://engine" + request.split(" ")[1]);
        if (url.encodedPath().equals("/serverinfo")) {
            serverInfoRequests++;
            if (noServerInfo) {
                out.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".getBytes(StandardCharsets.US_ASCII));
            } else {
                byte[] body = ("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"200\"><hostname>fake</hostname>"
                        + "<PairStatus>1</PairStatus><PyroWaveUdpProbeVersion>1</PyroWaveUdpProbeVersion>"
                        + "<PyroWaveUdpProbeBurstVersion>1</PyroWaveUdpProbeBurstVersion>"
                        + (durationVersion > 0 ? "<PyroWaveUdpProbeDurationVersion>" + durationVersion
                        + "</PyroWaveUdpProbeDurationVersion>" : "")
                        + "</root>").getBytes(StandardCharsets.US_ASCII);
                out.write(("HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: " + body.length
                        + "\r\nConnection: close\r\n\r\n").getBytes(StandardCharsets.US_ASCII));
                out.write(body);
            }
            out.flush();
            return;
        }
        lastQuery = url.query();
        if (refuse != null) {
            byte[] body = refuse.getBytes(StandardCharsets.US_ASCII);
            out.write(("HTTP/1.1 400 Bad Request\r\nContent-Length: " + body.length + "\r\n\r\n").getBytes(StandardCharsets.US_ASCII));
            out.write(body);
            out.flush();
            return;
        }
        int durationMs = 2000;
        String asked = url.queryParameter("durationms");
        boolean takesDuration = durationVersion > 0;
        if (takesDuration && asked != null && !ignoreDurationParam) {
            durationMs = asked.matches("\\d{1,7}") ? Integer.parseInt(asked) : -1;
            if (durationMs < 500 || durationMs > 2000) {
                byte[] body = "Invalid UDP probe parameters".getBytes(StandardCharsets.US_ASCII);
                out.write(("HTTP/1.1 400 Bad Request\r\nContent-Length: " + body.length + "\r\n\r\n").getBytes(StandardCharsets.US_ASCII));
                out.write(body);
                out.flush();
                return;
            }
        }
        int kbps = Integer.parseInt(url.queryParameter("kbps"));
        int port = Integer.parseInt(url.queryParameter("port"));
        int packetSize = Integer.parseInt(url.queryParameter("packetsize"));
        byte[] token = url.queryParameter("token").getBytes(StandardCharsets.US_ASCII);
        try (DatagramSocket udp = new DatagramSocket(0, InetAddress.getLoopbackAddress())) {
            InetAddress peer = s.getInetAddress();
            udp.send(new DatagramPacket(token, token.length, peer, port));
            out.write(("HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nConnection: close\r\n"
                    + "X-PyroWave-Udp-Port: " + udp.getLocalPort() + "\r\n\r\n").getBytes(StandardCharsets.US_ASCII));
            out.flush();
            udp.setSoTimeout(1500);
            byte[] hello = new byte[64];
            DatagramPacket p = new DatagramPacket(hello, hello.length);
            SocketAddress dest;
            while (true) {
                udp.receive(p);
                if (p.getLength() == token.length && Arrays.equals(Arrays.copyOf(hello, token.length), token)
                        && p.getAddress().equals(peer)) {
                    dest = p.getSocketAddress();
                    break;
                }
            }
            int expected = (int) ((long) kbps * durationMs / (8L * (packetSize + 134)));
            byte[] pkt = new byte[packetSize + 48];
            Arrays.fill(pkt, (byte) 0x5a);
            System.arraycopy(token, 0, pkt, 0, token.length);
            long start = System.nanoTime();
            int seq = 0, sent = 0;
            for (int tick = 0; tick < durationMs; tick++) {
                long due = start + tick * 1_000_000L;
                while (System.nanoTime() < due) java.util.concurrent.locks.LockSupport.parkNanos(100_000);
                int end = (int) ((long) expected * (tick + 1) / durationMs);
                for (; seq < end; seq++) {
                    pkt[32] = (byte) (seq >>> 24);
                    pkt[33] = (byte) (seq >>> 16);
                    pkt[34] = (byte) (seq >>> 8);
                    pkt[35] = (byte) seq;
                    sent++;
                    int drop = dropEvery;
                    if (drop > 0 && seq % drop == drop - 1) continue;
                    udp.send(new DatagramPacket(pkt, pkt.length, dest));
                }
            }
            String xml = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"200\"><expected>" + expected
                    + "</expected><sent>" + sent + "</sent>"
                    + (takesDuration && !omitDurationInAnswer ? "<durationMs>" + durationMs + "</durationMs>" : "")
                    + "<elapsedMs>" + durationMs + ".1</elapsedMs><sendRetries>0</sendRetries>"
                    + "<lastSendError>0</lastSendError></root>";
            out.write(xml.getBytes(StandardCharsets.US_ASCII));
            out.flush();
        }
    }

    @Override
    public void close() throws IOException {
        server.close();
    }
}

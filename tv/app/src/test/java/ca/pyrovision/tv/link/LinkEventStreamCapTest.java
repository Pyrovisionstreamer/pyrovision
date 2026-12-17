package ca.pyrovision.tv.link;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ProtocolException;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.Base64;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.Executors;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.zip.Deflater;

import okhttp3.Response;
import okhttp3.WebSocket;
import okhttp3.WebSocketListener;
import okhttp3.mockwebserver.MockResponse;
import okhttp3.mockwebserver.MockWebServer;
import okhttp3.mockwebserver.RecordedRequest;
import okio.Buffer;

public class LinkEventStreamCapTest {
    private MockWebServer server;
    private ScheduledExecutorService scheduler;
    private LinkClient client;

    @Before
    public void setUp() throws Exception {
        server = new MockWebServer();
        server.start();
        scheduler = Executors.newSingleThreadScheduledExecutor();
        client = new LinkClient(LinkClient.defaultHttpClient(), server.url("/").toString(), LinkJsonTest.hex64());
    }

    @After
    public void tearDown() throws Exception {
        scheduler.shutdownNow();
        server.shutdown();
    }

    private static MockResponse socket(String... frames) {
        return new MockResponse().withWebSocketUpgrade(new WebSocketListener() {
            @Override
            public void onOpen(WebSocket webSocket, Response response) {
                for (String f : frames) webSocket.send(f);
            }

            @Override
            public void onClosing(WebSocket webSocket, int code, String reason) {
                webSocket.close(1000, null);
            }
        });
    }

    private static String eventOf(int bytes) {
        char[] pad = new char[bytes];
        Arrays.fill(pad, 'x');
        return "{\"type\": \"sources\", \"pad\": \"" + new String(pad) + "\"}";
    }

    @Test
    public void theUpgradeOffersNoCompression() throws Exception {
        server.enqueue(socket("{\"type\": \"sources\"}"));
        LinkEventStreamUnpairedTest.CheckingListener l = new LinkEventStreamUnpairedTest.CheckingListener();
        LinkEventStream s = client.openEvents(l, scheduler);
        assertEquals("connected", l.next());
        assertEquals("event:sources", l.next());
        RecordedRequest r = server.takeRequest(5, TimeUnit.SECONDS);
        assertEquals("websocket", r.getHeader("Upgrade"));
        assertNull(r.getHeader(EventSocketCap.EXTENSIONS));
        s.close();
    }

    @Test
    public void aMessageJustUnderTheLimitArrives() throws Exception {
        server.enqueue(socket(eventOf((int) EventSocketCap.MAX_MESSAGE_BYTES - 64)));
        LinkEventStreamUnpairedTest.CheckingListener l = new LinkEventStreamUnpairedTest.CheckingListener();
        LinkEventStream s = client.openEvents(l, scheduler);
        assertEquals("connected", l.next());
        assertEquals("event:sources", l.next());
        s.close();
    }

    @Test
    public void anOversizedMessageIsADisconnect() throws Exception {
        server.enqueue(socket(eventOf((int) EventSocketCap.MAX_MESSAGE_BYTES + 1), "{\"type\": \"status\"}"));
        server.enqueue(socket("{\"type\": \"sources\"}"));
        LinkEventStreamUnpairedTest.CheckingListener l = new LinkEventStreamUnpairedTest.CheckingListener();
        LinkEventStream s = client.openEvents(l, scheduler);
        assertEquals("connected", l.next());
        assertEquals("disconnected", l.next());
        assertEquals("connected", l.next());
        assertEquals("event:sources", l.next());
        assertNull(l.log.poll(1500, TimeUnit.MILLISECONDS));
        assertTrue(!s.isClosed());
        s.close();
    }

    @Test
    public void theCapReadsTheSocketItself() throws Exception {
        server.enqueue(socket(eventOf(2000), "{\"type\": \"status\"}"));
        server.enqueue(socket("{\"type\": \"sources\"}"));
        LinkEventStreamUnpairedTest.CheckingListener l = new LinkEventStreamUnpairedTest.CheckingListener();
        LinkEventStream s = new LinkEventStream(LinkClient.defaultHttpClient().newBuilder()
                .addInterceptor(new EventSocketCap(1000)).build(), client.eventsRequest(), l, scheduler);
        s.start();
        assertEquals("connected", l.next());
        assertEquals("disconnected", l.next());
        assertEquals("connected", l.next());
        assertEquals("event:sources", l.next());
        assertNull(l.log.poll(1500, TimeUnit.MILLISECONDS));
        s.close();
    }

    private static final class OversizedListener extends LinkEventStreamUnpairedTest.CheckingListener {
        @Override
        public void onOversizedMessage(int times) {
            log.add("oversized:" + times);
        }
    }

    private void oversizedDropsBackOff(okhttp3.OkHttpClient http, String tooLong) throws Exception {
        server.enqueue(socket(tooLong));
        server.enqueue(socket(tooLong));
        server.enqueue(socket("{\"type\": \"sources\"}"));
        OversizedListener l = new OversizedListener();
        LinkEventStream s = new LinkEventStream(http, client.eventsRequest(), l, scheduler);
        s.start();
        assertEquals("connected", l.next());
        assertEquals("oversized:1", l.next());
        assertEquals("disconnected", l.next());
        assertEquals(1, s.attempt());
        assertEquals("connected", l.next());
        assertEquals(1, s.attempt());
        assertEquals("oversized:2", l.next());
        assertEquals("disconnected", l.next());
        assertEquals(2, s.attempt());
        assertEquals("connected", l.next());
        assertEquals("event:sources", l.next());
        assertEquals(0, s.attempt());
        s.close();
    }

    @Test
    public void oversizedDropsInARowBackOffAndAreSaid() throws Exception {
        oversizedDropsBackOff(LinkClient.defaultHttpClient().newBuilder()
                .addInterceptor(new EventSocketCap(1000)).build(), eventOf(2000));
    }

    @Test
    public void oversizedDropsWithoutTheCapBackOffToo() throws Exception {
        oversizedDropsBackOff(LinkClient.defaultHttpClient(), eventOf((int) EventSocketCap.MAX_MESSAGE_BYTES + 1));
    }

    private static final class RecordingScheduler extends java.util.concurrent.ScheduledThreadPoolExecutor {
        final BlockingQueue<Long> waits = new LinkedBlockingQueue<>();

        RecordingScheduler() {
            super(1);
        }

        @Override
        public java.util.concurrent.ScheduledFuture<?> schedule(Runnable command, long delay, TimeUnit unit) {
            waits.add(unit.toMillis(delay));
            return super.schedule(command, 0, unit);
        }

        long nextWait() throws InterruptedException {
            Long w = waits.poll(10, TimeUnit.SECONDS);
            assertTrue("timed out waiting for a reconnect", w != null);
            return w;
        }
    }

    private static MockResponse closedOnOpen() {
        return new MockResponse().withWebSocketUpgrade(new WebSocketListener() {
            @Override
            public void onOpen(WebSocket webSocket, Response response) {
                webSocket.close(1001, "restart");
            }
        });
    }

    @Test
    public void aDropAfterAnOversizedStreakReconnectsPromptly() throws Exception {
        RecordingScheduler fake = new RecordingScheduler();
        try {
            server.enqueue(socket(eventOf(2000)));
            server.enqueue(socket(eventOf(2000)));
            server.enqueue(closedOnOpen());
            server.enqueue(socket("{\"type\": \"sources\"}"));
            OversizedListener l = new OversizedListener();
            LinkEventStream s = new LinkEventStream(LinkClient.defaultHttpClient().newBuilder()
                    .addInterceptor(new EventSocketCap(1000)).build(), client.eventsRequest(), l, fake);
            s.start();
            assertEquals(1000L, fake.nextWait());
            assertEquals(2000L, fake.nextWait());
            assertEquals(1000L, fake.nextWait());
            assertEquals("connected", l.next());
            assertEquals("oversized:1", l.next());
            assertEquals("disconnected", l.next());
            assertEquals("connected", l.next());
            assertEquals("oversized:2", l.next());
            assertEquals("disconnected", l.next());
            assertEquals("connected", l.next());
            assertEquals("disconnected", l.next());
            assertEquals("connected", l.next());
            assertEquals("event:sources", l.next());
            assertEquals(0, s.attempt());
            s.close();
        } finally {
            fake.shutdownNow();
        }
    }

    @Test
    public void failedConnectsKeepBackingOff() throws Exception {
        RecordingScheduler fake = new RecordingScheduler();
        try {
            server.enqueue(new MockResponse().setResponseCode(503));
            server.enqueue(new MockResponse().setResponseCode(503));
            server.enqueue(new MockResponse().setResponseCode(503));
            server.enqueue(socket("{\"type\": \"sources\"}"));
            LinkEventStreamUnpairedTest.CheckingListener l = new LinkEventStreamUnpairedTest.CheckingListener();
            LinkEventStream s = client.openEvents(l, fake);
            assertEquals(1000L, fake.nextWait());
            assertEquals(2000L, fake.nextWait());
            assertEquals(4000L, fake.nextWait());
            assertEquals("disconnected", l.next());
            assertEquals("disconnected", l.next());
            assertEquals("disconnected", l.next());
            assertEquals("connected", l.next());
            assertEquals("event:sources", l.next());
            assertEquals(0, s.attempt());
            s.close();
        } finally {
            fake.shutdownNow();
        }
    }

    @Test
    public void theLimitCountsUtf8Bytes() {
        assertTrue(!LinkEventStream.utf8Over("abcd", 4));
        assertTrue(LinkEventStream.utf8Over("abcde", 4));
        assertTrue(!LinkEventStream.utf8Over("\u00e9\u00e9", 4));
        assertTrue(LinkEventStream.utf8Over("\u00e9\u00e9a", 4));
        assertTrue(!LinkEventStream.utf8Over("\u20ac", 3));
        assertTrue(LinkEventStream.utf8Over("\u20aca", 3));
        assertTrue(!LinkEventStream.utf8Over("\ud83c\udfae", 4));
        assertTrue(LinkEventStream.utf8Over("\ud83c\udfaea", 4));
        assertTrue(LinkEventStream.utf8Over("\ud83c", 2));
        char[] e = new char[(int) EventSocketCap.MAX_MESSAGE_BYTES / 2];
        Arrays.fill(e, '\u00e9');
        String atLimit = new String(e);
        assertEquals(EventSocketCap.MAX_MESSAGE_BYTES, atLimit.getBytes(StandardCharsets.UTF_8).length);
        assertTrue(!LinkEventStream.utf8Over(atLimit, EventSocketCap.MAX_MESSAGE_BYTES));
        assertTrue(LinkEventStream.utf8Over(atLimit + "x", EventSocketCap.MAX_MESSAGE_BYTES));
    }

    @Test
    public void aMultibyteMessageOverTheLimitIsADisconnect() throws Exception {
        char[] pad = new char[(int) EventSocketCap.MAX_MESSAGE_BYTES / 2];
        Arrays.fill(pad, '\u00e9');
        String wide = "{\"type\": \"sources\", \"pad\": \"" + new String(pad) + "\"}";
        assertTrue(wide.length() < EventSocketCap.MAX_MESSAGE_BYTES);
        server.enqueue(socket(wide));
        server.enqueue(socket("{\"type\": \"sources\"}"));
        OversizedListener l = new OversizedListener();
        LinkEventStream s = new LinkEventStream(LinkClient.defaultHttpClient(), client.eventsRequest(), l, scheduler);
        s.start();
        assertEquals("connected", l.next());
        assertEquals("oversized:1", l.next());
        assertEquals("disconnected", l.next());
        assertEquals("connected", l.next());
        assertEquals("event:sources", l.next());
        s.close();
    }

    @Test
    public void otherDropsAreNotCountedAsOversized() throws Exception {
        server.enqueue(socket(eventOf(10)).setSocketPolicy(okhttp3.mockwebserver.SocketPolicy.DISCONNECT_AFTER_REQUEST));
        server.enqueue(socket("{\"type\": \"sources\"}"));
        OversizedListener l = new OversizedListener();
        LinkEventStream s = client.openEvents(l, scheduler);
        assertEquals("disconnected", l.next());
        assertEquals("connected", l.next());
        assertEquals("event:sources", l.next());
        assertEquals(0, s.attempt());
        s.close();
    }

    @Test
    public void aCompressedReplyIsADisconnectNotAnEvent() throws Exception {
        try (ServerSocket raw = new ServerSocket(0, 1, InetAddress.getLoopbackAddress())) {
            BlockingQueue<String> offered = new LinkedBlockingQueue<>();
            Thread t = new Thread(() -> {
                try (Socket c = raw.accept()) {
                    BufferedReader in = new BufferedReader(new InputStreamReader(c.getInputStream(), StandardCharsets.ISO_8859_1));
                    String key = null;
                    String ext = "none";
                    for (String line; (line = in.readLine()) != null && !line.isEmpty(); ) {
                        String lower = line.toLowerCase(java.util.Locale.ROOT);
                        if (lower.startsWith("sec-websocket-key:")) key = line.substring(18).trim();
                        if (lower.startsWith("sec-websocket-extensions:")) ext = line.substring(25).trim();
                    }
                    offered.add(ext);
                    String accept = Base64.getEncoder().encodeToString(MessageDigest.getInstance("SHA-1")
                            .digest((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").getBytes(StandardCharsets.ISO_8859_1)));
                    OutputStream out = c.getOutputStream();
                    out.write(("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                            + "Sec-WebSocket-Accept: " + accept + "\r\n"
                            + "Sec-WebSocket-Extensions: permessage-deflate\r\n\r\n").getBytes(StandardCharsets.ISO_8859_1));
                    byte[] payload = deflate("{\"type\": \"sources\"}");
                    out.write(0xC1);
                    out.write(payload.length);
                    out.write(payload);
                    out.flush();
                    c.setSoTimeout(5000);
                    while (c.getInputStream().read() >= 0) { }
                } catch (Exception ignored) {
                }
            }, "test-ws");
            t.setDaemon(true);
            t.start();
            LinkClient c = new LinkClient(LinkClient.defaultHttpClient(),
                    "http://127.0.0.1:" + raw.getLocalPort(), LinkJsonTest.hex64());
            LinkEventStreamUnpairedTest.CheckingListener l = new LinkEventStreamUnpairedTest.CheckingListener();
            LinkEventStream s = c.openEvents(l, scheduler);
            assertEquals("none", offered.poll(10, TimeUnit.SECONDS));
            assertEquals("connected", l.next());
            assertEquals("disconnected", l.next());
            s.close();
        }
    }

    private static byte[] deflate(String text) {
        Deflater d = new Deflater(Deflater.DEFAULT_COMPRESSION, true);
        d.setInput(text.getBytes(StandardCharsets.UTF_8));
        byte[] buf = new byte[256];
        int n = d.deflate(buf, 0, buf.length, Deflater.SYNC_FLUSH);
        d.end();
        return Arrays.copyOf(buf, n - 4);
    }

    private static Buffer frame(int first, boolean masked, long length) {
        Buffer b = new Buffer();
        b.writeByte(first);
        int m = masked ? 0x80 : 0;
        if (length < 126) {
            b.writeByte(m | (int) length);
        } else if (length <= 0xffff) {
            b.writeByte(m | 126);
            b.writeShort((int) length);
        } else {
            b.writeByte(m | 127);
            b.writeLong(length);
        }
        if (masked) b.write(new byte[]{1, 2, 3, 4});
        for (long i = 0; i < length; i++) b.writeByte('a');
        return b;
    }

    private static byte[] through(Buffer in, long max) throws Exception {
        EventSocketCap.CappedFrames f = new EventSocketCap.CappedFrames(in, max);
        Buffer out = new Buffer();
        while (f.read(out, 7) > 0) { }
        return out.readByteArray();
    }

    @Test
    public void framesPassUnchangedUpToTheLimit() throws Exception {
        Buffer in = new Buffer();
        in.writeAll(frame(0x81, false, 100));
        in.writeAll(frame(0x01, false, 300));
        in.writeAll(frame(0x89, false, 4));
        in.writeAll(frame(0x80, false, 700));
        in.writeAll(frame(0x81, true, 1000));
        in.writeAll(frame(0x81, false, 0));
        byte[] want = in.snapshot().toByteArray();
        assertArrayEquals(want, through(in, 1000));
    }

    private static Buffer headerOnly(long length) {
        Buffer b = new Buffer();
        b.writeByte(0x81);
        if (length < 126) {
            b.writeByte((int) length);
        } else if (length <= 0xffff) {
            b.writeByte(126);
            b.writeShort((int) length);
        } else {
            b.writeByte(127);
            b.writeLong(length);
        }
        return b;
    }

    @Test
    public void aMessageOverTheLimitFailsFromItsHeader() throws Exception {
        for (long len : new long[]{1001, 70_000, 5L << 30}) {
            Buffer in = new Buffer();
            in.writeAll(frame(0x81, false, 10));
            in.writeAll(headerOnly(len));
            try {
                through(in, 1000);
                fail("passed a message of " + len + " bytes");
            } catch (ProtocolException expected) {
                assertTrue(expected.getMessage(), expected.getMessage().contains("1000"));
            }
        }
        Buffer in = new Buffer();
        in.writeAll(frame(0x01, false, 600));
        in.writeAll(frame(0x80, false, 600));
        try {
            through(in, 1000);
            fail("passed a fragmented message over the limit");
        } catch (ProtocolException expected) {
        }
    }

    @Test
    public void aControlFrameBetweenFragmentsDoesNotEndTheMessage() throws Exception {
        for (int control : new int[]{0x89, 0x8a}) {
            Buffer in = new Buffer();
            in.writeAll(frame(0x01, false, 600));
            in.writeAll(frame(control, false, 4));
            in.writeAll(frame(0x00, false, 300));
            in.writeAll(frame(control, true, 4));
            in.writeAll(frame(0x80, false, 200));
            try {
                through(in, 1000);
                fail("passed a fragmented message of 1100 bytes with control frames between");
            } catch (ProtocolException expected) {
                assertTrue(expected.getMessage(), expected.getMessage().contains("1000"));
            }
        }
        Buffer in = new Buffer();
        in.writeAll(frame(0x01, false, 500));
        in.writeAll(frame(0x89, false, 125));
        in.writeAll(frame(0x00, true, 250));
        in.writeAll(frame(0x8a, false, 125));
        in.writeAll(frame(0x80, false, 250));
        in.writeAll(frame(0x81, false, 1000));
        byte[] want = in.snapshot().toByteArray();
        assertArrayEquals(want, through(in, 1000));
    }

    @Test
    public void anImpossibleLengthFails() throws Exception {
        Buffer in = new Buffer();
        in.writeByte(0x81);
        in.writeByte(127);
        in.writeLong(-1L);
        try {
            through(in, Long.MAX_VALUE);
            fail("passed a negative length");
        } catch (ProtocolException expected) {
        }
    }
}

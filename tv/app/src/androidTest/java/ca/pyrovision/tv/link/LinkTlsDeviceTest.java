package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import android.content.Context;
import android.content.ContextWrapper;
import android.content.SharedPreferences;
import android.os.Bundle;

import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;

import org.junit.After;
import org.junit.Before;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TestName;
import org.junit.runner.RunWith;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.Collections;
import java.util.Set;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

import javax.net.ssl.SSLContext;
import javax.net.ssl.X509KeyManager;

import ca.pyrovision.tv.core.binding.crypto.AndroidCryptoProvider;
import okhttp3.OkHttpClient;
import okhttp3.Request;

/**
 * The link's TLS with the device's own provider (Conscrypt) and client key against a real Host.
 * tools/linktls/emulator.sh runs it: it passes the Host's address and approves each pairing after
 * comparing the reported code with the Host's.
 */
@RunWith(AndroidJUnit4.class)
public class LinkTlsDeviceTest {
    /** An `am instrument -r` status code outside the runner's own (1, 0, -1 to -4). */
    private static final int REPORT = 100;
    private static final long WAIT_MS = 90_000;

    @Rule public final TestName name = new TestName();

    private final OkHttpClient http = LinkClient.defaultHttpClient();
    private final ScheduledExecutorService scheduler = Executors.newSingleThreadScheduledExecutor();
    private String host;
    private int port;
    private AndroidCryptoProvider crypto;
    private X509KeyManager clientKey;
    private LinkStore store;

    /** One test's own files: a certificate paired over TLS can't pair over plain http again. */
    private static final class OwnStorage extends ContextWrapper {
        private final String id;

        OwnStorage(Context base, String id) {
            super(base);
            this.id = id;
        }

        @Override
        public Context getApplicationContext() {
            return this;
        }

        @Override
        public File getFilesDir() {
            return dir(super.getFilesDir());
        }

        @Override
        public File getNoBackupFilesDir() {
            return dir(super.getNoBackupFilesDir());
        }

        @Override
        public SharedPreferences getSharedPreferences(String file, int mode) {
            return super.getSharedPreferences(id + "-" + file, mode);
        }

        private File dir(File parent) {
            File d = new File(parent, id);
            assertTrue(d.isDirectory() || d.mkdirs());
            return d;
        }
    }

    @Before
    public void setUp() throws Exception {
        Bundle args = InstrumentationRegistry.getArguments();
        host = args.getString("host");
        assertNotNull("-e host is missing", host);
        port = Integer.parseInt(args.getString("port"));
        Context own = new OwnStorage(InstrumentationRegistry.getInstrumentation().getTargetContext(),
                name.getMethodName() + "-" + System.nanoTime());
        crypto = new AndroidCryptoProvider(own);
        clientKey = LinkTls.clientKey(crypto.getClientCertificate(), crypto.getClientPrivateKey());
        store = new LinkStore(own);
        assertEquals("AndroidOpenSSL", SSLContext.getInstance("TLS").getProvider().getName());
    }

    @After
    public void tearDown() {
        scheduler.shutdownNow();
    }

    @Test
    public void pairV2ReportsCode() throws Exception {
        PairingSession s = pair(PairingSession.firstContact(http, clientKey, host, port));
        assertNotNull("the pairing wasn't v2", s.hostSpki());
        store.savePairing("pc", "PC", host, port, s.token(), Collections.singleton(s.hostSpki()));
        assertPinnedLinkWorks();
    }

    @Test
    public void migrateFromV1ByProof() throws Exception {
        PairingSession s = pair(null);
        assertNull("the pairing wasn't v1", s.hostSpki());
        store.savePairing("pc", "PC", host, port, s.token());
        LinkClient plain = LinkTls.clientFor(http, store, clientKey);
        assertFalse(plain.isPinned());
        plain.sources();

        // No engine channel, so the Host's key comes from the proof.
        LinkMigration move = new LinkMigration(http, store.deviceId(), url(true));
        assertEquals(LinkMigration.Result.PINNED, move.run(plain, null, clientKey));
        assertTrue(store.pinWithToken(plain.token(), move.token(), move.pins()));
        assertPinnedLinkWorks();
        try {
            new LinkClient(http, url(false), store.token()).sources();
            fail("the Host took the new token over plain http");
        } catch (LinkException e) {
            assertEquals(403, e.httpStatus);
            assertEquals("tls_required", e.code);
        }
    }

    @Test
    public void pinnedRefusesPlain() throws Exception {
        AtomicReference<String> seen = new AtomicReference<>();
        PairingSession.firstContact(http, clientKey, host, port).open(seen).hello();
        Set<String> pins = Collections.singleton(seen.get());
        // The Host answers plain http here, so each refusal below is the TV's own.
        new LinkClient(http, url(false), null).hello();
        OkHttpClient pinned = LinkTls.pinnedClient(http, pins, clientKey);
        new LinkClient(pinned, url(true), null, true).hello();

        assertRefused(LinkTls.TLS_REQUIRED_LOCAL,
                () -> new LinkClient(http, url(false), "token", true).hello());
        assertRefused(LinkTls.TLS_REQUIRED_LOCAL,
                () -> pinned.newCall(new Request.Builder().url(url(false) + "/v1/hello").build()).execute().close());

        String other = String.join("", Collections.nCopies(32, "00"));
        assertRefused(LinkTls.PIN_MISMATCH, () -> new LinkClient(
                LinkTls.pinnedClient(http, Collections.singleton(other), clientKey), url(true), null, true).hello());
    }

    private interface Call {
        void run() throws IOException;
    }

    /** Refused by the TV itself (status 0), not answered by the Host. */
    private static void assertRefused(String code, Call call) throws IOException {
        try {
            call.run();
        } catch (LinkException e) {
            assertEquals(code, e.code);
            assertEquals(0, e.httpStatus);
            return;
        }
        fail("not refused: " + code);
    }

    private String url(boolean tls) {
        return LinkClient.baseUrlFor(host, port, tls);
    }

    /** Pairs over v2 with tls, else over v1; reports the code and returns once approved. */
    private PairingSession pair(PairingSession.FirstContact tls) throws Exception {
        CountDownLatch waiting = new CountDownLatch(1);
        CountDownLatch done = new CountDownLatch(1);
        PairingSession s = new PairingSession(new LinkClient(http, url(false), null), tls, false, store.deviceId(),
                name.getMethodName(),
                () -> new String(crypto.getPemEncodedClientCertificate(), StandardCharsets.UTF_8), scheduler,
                session -> {
                    PairingSession.State state = session.state();
                    if (state == PairingSession.State.WAITING || state.isFinal()) waiting.countDown();
                    if (state.isFinal()) done.countDown();
                });
        s.start();
        assertTrue("no answer to the pairing request", waiting.await(WAIT_MS, TimeUnit.MILLISECONDS));
        assertNotNull("no code: " + s.state() + " " + s.failure() + " " + s.error(), s.code());
        Bundle status = new Bundle();
        status.putString("code", s.code());
        InstrumentationRegistry.getInstrumentation().sendStatus(REPORT, status);
        assertTrue("the pairing didn't end", done.await(WAIT_MS, TimeUnit.MILLISECONDS));
        assertEquals(s.failure() + " " + s.error(), PairingSession.State.APPROVED, s.state());
        assertNotNull("no engine identity", s.engine());
        return s;
    }

    /** The stored link: requests and the event WebSocket over the pinned key. */
    private void assertPinnedLinkWorks() throws Exception {
        LinkClient c = LinkTls.clientFor(http, store, clientKey);
        assertTrue(c.isPinned());
        assertTrue(c.baseUrl().startsWith("https://"));
        c.sources();
        CountDownLatch event = new CountDownLatch(1);
        LinkEventStream events = c.openEvents(new LinkEventStream.Listener() {
            @Override public void onConnected() {}
            @Override public void onEvent(LinkModels.Event e) { event.countDown(); }
            @Override public void onDisconnected(boolean willRetry) {}
            @Override public void onUnpaired() {}
        }, scheduler);
        try {
            assertTrue("no event over wss", event.await(20, TimeUnit.SECONDS));
        } finally {
            events.close();
        }
    }
}

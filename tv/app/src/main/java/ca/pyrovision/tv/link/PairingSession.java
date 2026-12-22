package ca.pyrovision.tv.link;

import java.io.IOException;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.security.cert.X509Certificate;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.LongSupplier;
import java.util.function.Supplier;

import javax.net.ssl.X509KeyManager;

import ca.pyrovision.tv.link.LinkModels.EngineIdentity;
import ca.pyrovision.tv.link.LinkModels.PairNonce;
import ca.pyrovision.tv.link.LinkModels.PairPoll;
import ca.pyrovision.tv.link.LinkModels.PairTicket;
import okhttp3.OkHttpClient;

public class PairingSession {
    public enum State {
        IDLE, REQUESTING, WAITING, APPROVED, DENIED, EXPIRED, FAILED, CANCELLED,
        REPLACED;

        public boolean isFinal() {
            return this == APPROVED || this == DENIED || this == EXPIRED || this == FAILED || this == CANCELLED
                    || this == REPLACED;
        }
    }

    static final long EXPIRY_MARGIN_MS = 3000;

    public enum Failure {
        BUSY,
        REFUSED,
        UNREACHABLE,
        PC_ERROR,
        LOST,
        /** Pairing v2: the Host's nonce didn't open its commit, or its key changed mid-pairing. */
        INTERFERED,
        /** A pinned TV pairs only over v2, and this PC didn't answer over TLS. */
        ENCRYPTED_ONLY
    }

    /** The TLS side of one pairing v2 attempt (design §5). */
    public interface FirstContact {
        /** A new client that trusts the first Host key it sees and records it in seenSpki. */
        LinkClient open(AtomicReference<String> seenSpki);

        /** SHA-256 of the client certificate those clients present; null without one. */
        byte[] clientCertSha256();
    }

    public interface Listener {
        void onStateChanged(PairingSession session);
    }

    static final int MAX_CONSECUTIVE_POLL_ERRORS = 5;

    private final LinkClient client;
    private final String deviceId;
    private final String deviceName;
    private final ScheduledExecutorService scheduler;
    private final long pollIntervalMs;
    private final LongSupplier clockMs;
    private final Listener listener;
    private final Supplier<String> moonlightCert;
    private final FirstContact tls;
    private final boolean pinned;
    private final Supplier<byte[]> nonces;

    private final Object lock = new Object();
    private State state = State.IDLE;
    private String requestId;
    private String code;
    private String token;
    private EngineIdentity engine;
    private Failure failure;
    private String failureCode;
    private String error;
    private long deadlineMs;
    private int pollErrors;
    private ScheduledFuture<?> next;
    private String hostSpki;
    private LinkClient pollClient;

    public PairingSession(LinkClient client, String deviceId, String deviceName,
                          ScheduledExecutorService scheduler, long pollIntervalMs,
                          LongSupplier clockMs, Listener listener) {
        this(client, deviceId, deviceName, null, scheduler, pollIntervalMs, clockMs, listener);
    }

    public PairingSession(LinkClient client, String deviceId, String deviceName,
                          Supplier<String> moonlightCert, ScheduledExecutorService scheduler,
                          long pollIntervalMs, LongSupplier clockMs, Listener listener) {
        this(client, null, false, deviceId, deviceName, moonlightCert, scheduler, pollIntervalMs, clockMs, null,
                listener);
    }

    /**
     * Pairs over v2 when the TV is pinned or the Host's hello says tls, else over v1 on client.
     * A pinned TV never sends a v1 request: the Host would issue a token the TV can't keep.
     */
    public PairingSession(LinkClient client, FirstContact tls, boolean pinned, String deviceId, String deviceName,
                          Supplier<String> moonlightCert, ScheduledExecutorService scheduler,
                          long pollIntervalMs, LongSupplier clockMs, Supplier<byte[]> nonces, Listener listener) {
        this.tls = tls;
        this.pinned = pinned;
        this.nonces = nonces != null ? nonces : PairingSession::randomNonce;
        this.moonlightCert = moonlightCert;
        this.client = client;
        this.deviceId = deviceId;
        this.deviceName = deviceName;
        this.scheduler = scheduler;
        this.pollIntervalMs = pollIntervalMs;
        this.clockMs = clockMs;
        this.listener = listener;
    }

    public PairingSession(LinkClient client, String deviceId, String deviceName,
                          ScheduledExecutorService scheduler, Listener listener) {
        this(client, deviceId, deviceName, scheduler, 1000, android.os.SystemClock::elapsedRealtime, listener);
    }

    public PairingSession(LinkClient client, String deviceId, String deviceName,
                          Supplier<String> moonlightCert, ScheduledExecutorService scheduler,
                          Listener listener) {
        this(client, deviceId, deviceName, moonlightCert, scheduler, 1000, android.os.SystemClock::elapsedRealtime, listener);
    }

    public PairingSession(LinkClient client, FirstContact tls, boolean pinned, String deviceId, String deviceName,
                          Supplier<String> moonlightCert, ScheduledExecutorService scheduler, Listener listener) {
        this(client, tls, pinned, deviceId, deviceName, moonlightCert, scheduler, 1000,
                android.os.SystemClock::elapsedRealtime, null, listener);
    }

    private static final SecureRandom RANDOM = new SecureRandom();

    private static byte[] randomNonce() {
        byte[] b = new byte[32];
        RANDOM.nextBytes(b);
        return b;
    }

    /** The production FirstContact: LinkTls's first-contact client at address:port, with the Moonlight key. */
    public static FirstContact firstContact(OkHttpClient base, X509KeyManager clientKey, String address, int port) {
        final String url = LinkClient.baseUrlFor(address, port, true);
        return new FirstContact() {
            @Override
            public LinkClient open(AtomicReference<String> seenSpki) {
                return new LinkClient(LinkTls.firstContactClient(base, clientKey, seenSpki), url, null, true);
            }

            @Override
            public byte[] clientCertSha256() {
                // The certificate the key manager presents, so cert_c is what the Host saw in the handshake.
                if (clientKey == null) return null;
                String alias = clientKey.chooseClientAlias(new String[]{"RSA", "EC"}, null, null);
                X509Certificate[] chain = alias == null ? null : clientKey.getCertificateChain(alias);
                if (chain == null || chain.length == 0) return null;
                try {
                    return MessageDigest.getInstance("SHA-256").digest(chain[0].getEncoded());
                } catch (GeneralSecurityException e) {
                    return null;
                }
            }
        };
    }

    public State state() { synchronized (lock) { return state; } }
    public String code() { synchronized (lock) { return code; } }
    public String token() { synchronized (lock) { return token; } }
    public EngineIdentity engine() { synchronized (lock) { return engine; } }
    public Failure failure() { synchronized (lock) { return failure; } }
    public String failureCode() { synchronized (lock) { return failureCode; } }
    public String error() { synchronized (lock) { return error; } }
    /** The Host key a v2 pairing saw, to pin on approval; null for v1. */
    public String hostSpki() { synchronized (lock) { return hostSpki; } }

    public int secondsLeft() {
        synchronized (lock) {
            if (state != State.WAITING) return 0;
            return (int) Math.max(0, (deadlineMs - clockMs.getAsLong() + 999) / 1000);
        }
    }

    public void start() {
        synchronized (lock) {
            if (state != State.IDLE) throw new IllegalStateException("already started");
            state = State.REQUESTING;
            next = scheduler.schedule(this::request, 0, TimeUnit.MILLISECONDS);
        }
        notifyListener();
    }

    public void cancel() {
        synchronized (lock) {
            if (state.isFinal()) return;
            state = State.CANCELLED;
            if (next != null) next.cancel(false);
        }
        notifyListener();
    }

    private void notifyListener() {
        if (listener != null) listener.onStateChanged(this);
    }

    private void finish(State s) {
        fail(s, null, null, null);
    }

    static String codeOf(LinkException e) {
        return e.code != null && !e.code.isEmpty() ? e.code : String.valueOf(e.httpStatus);
    }

    static Failure requestFailure(LinkException e) {
        if ("conflict".equals(e.code) || e.httpStatus == 409) return Failure.BUSY;
        if (e.httpStatus >= 500 || e.httpStatus == 0 || "bad_response".equals(e.code)) return Failure.PC_ERROR;
        return Failure.REFUSED;
    }

    private void fail(State s, Failure why, String code, String detail) {
        synchronized (lock) {
            if (state.isFinal()) return;
            state = s;
            failure = why;
            failureCode = code;
            error = detail;
        }
        notifyListener();
    }

    private void request() {
        synchronized (lock) {
            if (state != State.REQUESTING) return;
        }
        String cert = null;
        if (moonlightCert != null) {
            try {
                cert = moonlightCert.get();
            } catch (RuntimeException e) {
                cert = null;
            }
        }
        boolean v2 = pinned;
        if (!v2 && tls != null) {
            try {
                v2 = client.hello().offersTls();
            } catch (LinkException e) {
                fail(State.FAILED, requestFailure(e), codeOf(e), String.valueOf(e));
                return;
            } catch (IOException e) {
                fail(State.FAILED, Failure.UNREACHABLE, null, String.valueOf(e));
                return;
            }
        }
        if (v2) {
            requestV2(cert);
            return;
        }
        PairTicket ticket;
        try {
            ticket = client.requestPairing(deviceId, deviceName, cert);
        } catch (LinkException e) {
            fail(State.FAILED, requestFailure(e), codeOf(e), String.valueOf(e));
            return;
        } catch (IOException e) {
            fail(State.FAILED, Failure.UNREACHABLE, null, String.valueOf(e));
            return;
        }
        synchronized (lock) {
            if (state != State.REQUESTING) return;
            requestId = ticket.requestId;
            code = ticket.code;
            pollClient = client;
            deadlineMs = clockMs.getAsLong() + ticket.expiresInSec * 1000L;
            state = State.WAITING;
            next = scheduler.schedule(this::poll, pollIntervalMs, TimeUnit.MILLISECONDS);
        }
        notifyListener();
    }

    /** Design §5: request, keep the commit, send nt, open the commit with nh, then show the code. */
    private void requestV2(String cert) {
        if (tls == null) {
            fail(State.FAILED, Failure.ENCRYPTED_ONLY, LinkTls.PLAIN_PAIRING_REFUSED, "no TLS client");
            return;
        }
        // A new record per attempt: firstContactClient keeps the first key it sees for good.
        AtomicReference<String> seen = new AtomicReference<>();
        LinkClient c;
        byte[] certC;
        try {
            c = tls.open(seen);
            certC = tls.clientCertSha256();
        } catch (RuntimeException e) {
            fail(State.FAILED, Failure.PC_ERROR, "no_client_cert", String.valueOf(e));
            return;
        }
        if (certC == null) {
            fail(State.FAILED, Failure.PC_ERROR, "no_client_cert", "no Moonlight client certificate");
            return;
        }
        PairTicket ticket;
        PairNonce reveal;
        byte[] nt = nonces.get();
        try {
            ticket = c.requestPairingV2(deviceId, deviceName, cert);
            synchronized (lock) {
                if (state != State.REQUESTING) return;
            }
            reveal = c.pairNonce(ticket.requestId, PairCodes.hex(nt));
        } catch (LinkException e) {
            fail(State.FAILED, v2Failure(e), codeOf(e), String.valueOf(e));
            return;
        } catch (IOException e) {
            fail(State.FAILED, Failure.UNREACHABLE, null, String.valueOf(e));
            return;
        }
        String spki = seen.get();
        byte[] nh = PairCodes.fromHex(reveal.nh);
        if (spki == null || !MessageDigest.isEqual(PairCodes.fromHex(ticket.commit),
                PairCodes.commit(PairCodes.fromHex(spki), certC, nh))) {
            fail(State.FAILED, Failure.INTERFERED, "commit_mismatch", "the Host's nonce doesn't open its commit");
            return;
        }
        String shown = PairCodes.code(PairCodes.fromHex(spki), certC, nt, nh);
        synchronized (lock) {
            if (state != State.REQUESTING) return;
            requestId = ticket.requestId;
            code = shown;
            hostSpki = spki;
            pollClient = c;
            deadlineMs = clockMs.getAsLong() + ticket.expiresInSec * 1000L;
            state = State.WAITING;
            next = scheduler.schedule(this::poll, pollIntervalMs, TimeUnit.MILLISECONDS);
        }
        notifyListener();
    }

    private Failure v2Failure(LinkException e) {
        // Status 0: the TV's own TLS check. A server sending the same code is an ordinary HTTP error.
        if (e.httpStatus == 0 && LinkTls.PIN_MISMATCH.equals(e.code)) return Failure.INTERFERED;
        // No TLS answer: for a pinned TV that ends pairing with this PC; otherwise it's a PC problem.
        if (pinned && e.httpStatus == 0 && LinkTls.TLS_UNAVAILABLE.equals(e.code)) return Failure.ENCRYPTED_ONLY;
        return requestFailure(e);
    }

    private void poll() {
        String id;
        synchronized (lock) {
            if (state != State.WAITING) return;
            if (clockMs.getAsLong() > deadlineMs) {
                id = null;
            } else {
                id = requestId;
            }
        }
        if (id == null) {
            finish(State.EXPIRED);
            return;
        }

        PairPoll result;
        LinkClient c;
        synchronized (lock) {
            c = pollClient;
        }
        try {
            result = c.pollPairing(id);
        } catch (LinkException e) {
            if (e.httpStatus == 0 && LinkTls.PIN_MISMATCH.equals(e.code)) {
                // Another key answered mid-pairing; never take its approval.
                fail(State.FAILED, Failure.INTERFERED, codeOf(e), String.valueOf(e));
            } else if (e.isNotFound()) {
                long deadline;
                synchronized (lock) {
                    deadline = deadlineMs;
                }
                finish(clockMs.getAsLong() < deadline - EXPIRY_MARGIN_MS ? State.REPLACED : State.EXPIRED);
            } else {
                pollError(Failure.PC_ERROR, codeOf(e), String.valueOf(e));
            }
            return;
        } catch (IOException e) {
            pollError(Failure.LOST, null, String.valueOf(e));
            return;
        }

        switch (result.status) {
            case PairPoll.APPROVED:
                synchronized (lock) {
                    if (state.isFinal()) return;
                    token = result.token;
                    engine = result.engine;
                    state = State.APPROVED;
                }
                notifyListener();
                return;
            case PairPoll.DENIED:
                finish(State.DENIED);
                return;
            case PairPoll.EXPIRED:
                finish(State.EXPIRED);
                return;
            default:
                synchronized (lock) {
                    if (state != State.WAITING) return;
                    pollErrors = 0;
                    next = scheduler.schedule(this::poll, pollIntervalMs, TimeUnit.MILLISECONDS);
                }
        }
    }

    private void pollError(Failure why, String code, String detail) {
        boolean giveUp;
        synchronized (lock) {
            if (state != State.WAITING) return;
            pollErrors++;
            giveUp = pollErrors >= MAX_CONSECUTIVE_POLL_ERRORS;
            if (!giveUp) {
                next = scheduler.schedule(this::poll, pollIntervalMs, TimeUnit.MILLISECONDS);
            }
        }
        if (giveUp) {
            fail(State.FAILED, why, code, detail);
        }
    }
}

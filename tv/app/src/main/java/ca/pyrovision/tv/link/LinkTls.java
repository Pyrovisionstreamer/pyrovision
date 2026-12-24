package ca.pyrovision.tv.link;

import java.io.IOException;
import java.net.Socket;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.security.Principal;
import java.security.PrivateKey;
import java.security.cert.Certificate;
import java.security.cert.CertificateException;
import java.security.cert.X509Certificate;
import java.util.Collections;
import java.util.HashMap;
import java.util.LinkedHashSet;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.IntFunction;
import java.util.function.Supplier;

import javax.net.ssl.HostnameVerifier;
import javax.net.ssl.KeyManager;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLException;
import javax.net.ssl.SSLPeerUnverifiedException;
import javax.net.ssl.SSLSession;
import javax.net.ssl.TrustManager;
import javax.net.ssl.X509KeyManager;
import javax.net.ssl.X509TrustManager;

import ca.pyrovision.tv.R;
import okhttp3.Interceptor;
import okhttp3.OkHttpClient;

/** The TV side of docs/design/link-encryption.md: the Host's key pin and the clients that use it. */
public final class LinkTls {
    private LinkTls() {}

    public static final String TLS_REQUIRED_LOCAL = "tls_required_local";
    public static final String PIN_MISMATCH = "pin_mismatch";
    public static final String TLS_UNAVAILABLE = "tls_unavailable";
    public static final String PLAIN_PAIRING_REFUSED = "plain_pairing_refused";

    /** Thrown by the pin check so a refusal can be told apart from other handshake failures. */
    static final class PinMismatch extends CertificateException {
        PinMismatch(String message) {
            super(message);
        }
    }

    /** After this many failed handshakes in a row at one address, the PC counts as plain-only. */
    static final int TLS_FAILURES_BEFORE_UPDATE = 3;

    private static volatile IntFunction<String> texts;
    private static final Map<String, Integer> tlsFailures = new HashMap<>();

    /** The app's string table; without it (unit tests) a message is its code. */
    static void useTexts(IntFunction<String> fromResource) {
        texts = fromResource;
    }

    private static LinkException failure(String code, int res) {
        IntFunction<String> t = texts;
        return new LinkException(0, code, t != null ? t.apply(res) : code);
    }

    static LinkException plainRefused() {
        return failure(TLS_REQUIRED_LOCAL, R.string.pyro_link_error_plain_refused);
    }

    static LinkException pinMismatch() {
        return failure(PIN_MISMATCH, R.string.pyro_link_error_identity_changed);
    }

    static LinkException tlsUnavailable() {
        return failure(TLS_UNAVAILABLE, R.string.pyro_link_error_update_pc);
    }

    static LinkException plainPairingRefused() {
        return failure(PLAIN_PAIRING_REFUSED, R.string.pyro_link_error_plain_pairing_refused);
    }

    /** The PC showed another key than the pinned one. False for a broken pin: no key was seen. */
    public static boolean isOtherKey(Throwable e) {
        for (Throwable t = e; t != null; t = t.getCause()) {
            if (t instanceof PinMismatch) return true;
        }
        return false;
    }

    /** The pinned-link failures that mean the PC can't be reached safely, as opposed to an HTTP error. */
    static boolean isLinkTlsFailure(LinkException e) {
        return e.httpStatus == 0 && (PIN_MISMATCH.equals(e.code) || TLS_UNAVAILABLE.equals(e.code)
                || TLS_REQUIRED_LOCAL.equals(e.code));
    }

    /** Refuses every request that isn't https or wss before it reaches the network. */
    static final Interceptor HTTPS_ONLY = chain -> {
        if (!chain.request().isHttps()) throw plainRefused();
        return chain.proceed(chain.request());
    };

    public static String spkiSha256Hex(X509Certificate cert) {
        return spkiSha256Hex(cert.getPublicKey().getEncoded());
    }

    static String spkiSha256Hex(byte[] spkiDer) {
        byte[] d;
        try {
            d = MessageDigest.getInstance("SHA-256").digest(spkiDer);
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
        StringBuilder hex = new StringBuilder(64);
        for (byte b : d) {
            hex.append(Character.forDigit((b >> 4) & 0xF, 16)).append(Character.forDigit(b & 0xF, 16));
        }
        return hex.toString();
    }

    private static String leafSpki(Certificate[] chain) {
        return chain != null && chain.length > 0 && chain[0] instanceof X509Certificate
                ? spkiSha256Hex((X509Certificate) chain[0]) : null;
    }

    /** Trusts exactly the pinned keys, under any name and any dates (design §3.1). */
    public static X509TrustManager pinTrustManager(Set<String> spkiHex) {
        if (spkiHex == null || spkiHex.isEmpty()) throw new IllegalArgumentException("no pinned key");
        final Set<String> pins = Collections.unmodifiableSet(new LinkedHashSet<>(spkiHex));
        return new X509TrustManager() {
            @Override
            public void checkClientTrusted(X509Certificate[] chain, String authType) throws CertificateException {
                throw new CertificateException("not a server");
            }

            @Override
            public void checkServerTrusted(X509Certificate[] chain, String authType) throws CertificateException {
                String seen = leafSpki(chain);
                if (seen == null || !pins.contains(seen)) throw new PinMismatch("the PC's link key isn't the pinned one");
            }

            @Override
            public X509Certificate[] getAcceptedIssuers() {
                return new X509Certificate[0];
            }
        };
    }

    public static OkHttpClient pinnedClient(OkHttpClient base, Set<String> spkiHex, X509KeyManager clientKey) {
        final X509TrustManager tm = pinTrustManager(spkiHex);
        final Set<String> pins = new LinkedHashSet<>(spkiHex);
        // The pin replaces the name check; the verifier repeats it so it never passes an unpinned session.
        return tlsClient(base, tm, clientKey, session -> pins.contains(peerSpki(session)))
                .addInterceptor(HTTPS_ONLY)
                .build();
    }

    /** The pinned client, or one that fails every call with pin_mismatch when the stored pin is broken. */
    public static OkHttpClient pinnedOrRefusing(OkHttpClient base, Set<String> spkiHex, X509KeyManager clientKey) {
        if (spkiHex != null && !spkiHex.isEmpty()) return pinnedClient(base, spkiHex, clientKey);
        // A lost or garbled pin must not fall back to plain http with the token.
        return base.newBuilder().addInterceptor(chain -> {
            throw pinMismatch();
        }).build();
    }

    /** For pairing v2 (§5): trusts the first key it sees and records it; the matching codes then vouch for it. */
    public static OkHttpClient firstContactClient(OkHttpClient base, X509KeyManager clientKey,
                                                  AtomicReference<String> seenSpki) {
        X509TrustManager tm = new X509TrustManager() {
            @Override
            public void checkClientTrusted(X509Certificate[] chain, String authType) throws CertificateException {
                throw new CertificateException("not a server");
            }

            @Override
            public void checkServerTrusted(X509Certificate[] chain, String authType) throws CertificateException {
                String seen = leafSpki(chain);
                if (seen == null) throw new CertificateException("no server certificate");
                // First key wins: a reconnect mid-pairing to another key could otherwise get that key pinned.
                if (!seenSpki.compareAndSet(null, seen) && !seen.equals(seenSpki.get())) {
                    throw new PinMismatch("the PC's link key changed during pairing");
                }
            }

            @Override
            public X509Certificate[] getAcceptedIssuers() {
                return new X509Certificate[0];
            }
        };
        return tlsClient(base, tm, clientKey, session -> {
            String peer = peerSpki(session);
            return peer != null && peer.equals(seenSpki.get());
        }).addInterceptor(HTTPS_ONLY).build();
    }

    private static OkHttpClient.Builder tlsClient(OkHttpClient base, X509TrustManager tm, X509KeyManager clientKey,
                                                  SessionCheck check) {
        SSLContext ctx;
        try {
            ctx = SSLContext.getInstance("TLS");
            ctx.init(clientKey == null ? null : new KeyManager[]{clientKey}, new TrustManager[]{tm}, null);
        } catch (GeneralSecurityException e) {
            throw new IllegalStateException("TLS is not available", e);
        }
        HostnameVerifier verifier = (hostname, session) -> check.ok(session);
        // HTTPS_ONLY is an application interceptor and doesn't see redirect follow-ups, so none are followed.
        return base.newBuilder().sslSocketFactory(ctx.getSocketFactory(), tm).hostnameVerifier(verifier)
                .followRedirects(false).followSslRedirects(false);
    }

    private interface SessionCheck {
        boolean ok(SSLSession session);
    }

    private static String peerSpki(SSLSession session) {
        try {
            return leafSpki(session.getPeerCertificates());
        } catch (SSLPeerUnverifiedException e) {
            return null;
        }
    }

    public static X509KeyManager clientKey(X509Certificate cert, PrivateKey key) {
        KeyManager[] k = PinnedEngine.clientKey(cert, key);
        return k == null ? null : (X509KeyManager) k[0];
    }

    /** Loads the Moonlight key on first use, which is a handshake on a network thread, not the UI thread. */
    static X509KeyManager lazyKey(Supplier<X509KeyManager> load) {
        return new X509KeyManager() {
            private X509KeyManager real;
            private boolean loaded;

            private synchronized X509KeyManager real() {
                if (!loaded) {
                    real = load.get();
                    loaded = real != null;
                }
                return real;
            }

            @Override
            public String[] getClientAliases(String keyType, Principal[] issuers) {
                X509KeyManager k = real();
                return k == null ? null : k.getClientAliases(keyType, issuers);
            }

            @Override
            public String chooseClientAlias(String[] keyType, Principal[] issuers, Socket socket) {
                X509KeyManager k = real();
                return k == null ? null : k.chooseClientAlias(keyType, issuers, socket);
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
                X509KeyManager k = real();
                return k == null ? null : k.getCertificateChain(alias);
            }

            @Override
            public PrivateKey getPrivateKey(String alias) {
                X509KeyManager k = real();
                return k == null ? null : k.getPrivateKey(alias);
            }
        };
    }

    /** The link client for the stored pairing: pinned TLS once the store holds a pin, plain before. */
    public static LinkClient clientFor(OkHttpClient base, LinkStore store, X509KeyManager clientKey) {
        if (!store.isPaired()) return null;
        if (!store.isPinned()) return new LinkClient(base, store.baseUrl(), store.token());
        return new LinkClient(pinnedOrRefusing(base, store.hostSpki(), clientKey), store.baseUrl(), store.token(), true);
    }

    /** A pinned TLS answer at the address, with no token sent (design §7, rediscovery). */
    public static HostMove.AddressProbe addressProbe(OkHttpClient pinned) {
        return (address, port) -> {
            try {
                new LinkClient(pinned, LinkClient.baseUrlFor(address, port, true), null, true).hello();
                return true;
            } catch (LinkException e) {
                // Any HTTP status means the handshake, and so the pin, passed.
                return e.httpStatus > 0;
            } catch (IOException | RuntimeException e) {
                return false;
            }
        };
    }

    /** Any HTTP answer at the address: its handshake passed, so the failure count starts again. */
    static void handshakeOk(String where) {
        synchronized (tlsFailures) {
            tlsFailures.remove(where);
        }
    }

    /**
     * Maps a handshake failure on a pinned link to the codes the screens act on. A reset mid-handshake
     * (Host restart, connection cap, Wi-Fi blip) looks like a plain-only PC, so the first ones stay
     * ordinary network failures.
     */
    static IOException classify(IOException e, String where) {
        if (e instanceof LinkException || !(e instanceof SSLException)) return e;
        if (isOtherKey(e)) {
            LinkException out = pinMismatch();
            out.initCause(e);
            return out;
        }
        int n;
        synchronized (tlsFailures) {
            if (tlsFailures.size() > 64) tlsFailures.clear();
            n = tlsFailures.merge(where, 1, Integer::sum);
        }
        if (n < TLS_FAILURES_BEFORE_UPDATE) return e;
        LinkException out = tlsUnavailable();
        out.initCause(e);
        return out;
    }
}

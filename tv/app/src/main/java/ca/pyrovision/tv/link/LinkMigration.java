package ca.pyrovision.tv.link;

import ca.pyrovision.tv.core.LimeLog;

import java.io.IOException;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.security.cert.X509Certificate;
import java.util.Collections;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.atomic.AtomicReference;

import javax.net.ssl.X509KeyManager;

import okhttp3.OkHttpClient;

/**
 * Design §6: moves a TV paired over plain http to the pinned link without pairing again. Step 1 learns
 * the Host key from the engine channel, or else from a proof keyed by the token's hash; step 2 trades
 * the old token for a new one over the pinned link. The caller stores {@link #token()} and
 * {@link #pins()} with {@link LinkStore#pinWithToken} after {@link Result#PINNED}.
 */
public final class LinkMigration {
    /** The engine's {@code GET /pyrovision/link-identity} over its pinned HTTPS; empty when it has none. */
    public interface EngineChannel {
        List<String> linkIdentity() throws IOException;
    }

    public enum Result {
        PINNED,
        /** Repeated handshake failures: the PC serves only plain http. */
        UPDATE_PC,
        /** The key on the link isn't the one the engine or the proof vouched for. */
        IDENTITY_CHANGED,
        /** Not now: an old Host, a lost answer or a network failure. The TV stays on plain http. */
        RETRY_LATER
    }

    private static final SecureRandom RANDOM = new SecureRandom();

    private final OkHttpClient base;
    private final String deviceId;
    private final String tlsBaseUrl;
    private String token;
    private Set<String> pins = Collections.emptySet();

    /** tlsBaseUrl: the same address and port as the plain link, over https. */
    public LinkMigration(OkHttpClient base, String deviceId, String tlsBaseUrl) {
        // One retry of a lost upgrade answer is ours to count; OkHttp would resend the POST unseen.
        this.base = base.newBuilder().retryOnConnectionFailure(false).build();
        this.deviceId = deviceId;
        this.tlsBaseUrl = tlsBaseUrl;
    }

    public String token() {
        return token;
    }

    public Set<String> pins() {
        return pins;
    }

    public Result run(LinkClient plain, EngineChannel engine, X509KeyManager clientKey) {
        try {
            if (!plain.hello().offersTls()) return Result.RETRY_LATER;
        } catch (IOException e) {
            return Result.RETRY_LATER;
        }
        Set<String> keys = engineKeys(engine);
        try {
            if (keys.isEmpty()) {
                String proven = prove(plain.token(), clientKey);
                if (proven == null) return Result.IDENTITY_CHANGED;
                keys = Collections.singleton(proven);
            }
            LinkClient pinned = new LinkClient(LinkTls.pinnedClient(base, keys, clientKey), tlsBaseUrl,
                    plain.token(), true);
            String next;
            try {
                next = pinned.upgrade();
            } catch (LinkException e) {
                throw e;
            } catch (IOException lost) {
                // A repeat with the old token gets the same new token (design §6).
                next = pinned.upgrade();
            }
            token = next;
            pins = Collections.unmodifiableSet(new LinkedHashSet<>(keys));
            return Result.PINNED;
        } catch (LinkException e) {
            return failure(e);
        } catch (IOException e) {
            return Result.RETRY_LATER;
        }
    }

    private static Result failure(LinkException e) {
        if (LinkTls.PIN_MISMATCH.equals(e.code)) return Result.IDENTITY_CHANGED;
        if (LinkTls.TLS_UNAVAILABLE.equals(e.code)) return Result.UPDATE_PC;
        if (e.httpStatus == 403 && "wrong_client".equals(e.code)) return Result.IDENTITY_CHANGED;
        LimeLog.info("Pyrovision: the move to the encrypted link waits: " + e);
        return Result.RETRY_LATER;
    }

    /** At most MAX_PINS key hashes; anything else counts as no answer, so the proof decides. */
    private static Set<String> engineKeys(EngineChannel engine) {
        if (engine == null) return Collections.emptySet();
        List<String> got;
        try {
            got = engine.linkIdentity();
        } catch (IOException e) {
            return Collections.emptySet();
        }
        if (got == null || got.isEmpty() || got.size() > LinkStore.MAX_PINS) return Collections.emptySet();
        Set<String> out = new LinkedHashSet<>();
        for (String k : got) {
            if (!LinkJson.isHex64(k)) return Collections.emptySet();
            out.add(k);
        }
        return out;
    }

    /** The key the Host showed, when its proof matches this TV's token; null when it doesn't. */
    private String prove(String oldToken, X509KeyManager clientKey) throws IOException {
        byte[] certC = clientCertSha256(clientKey);
        if (certC == null || oldToken == null) throw new IOException("no client certificate or token");
        AtomicReference<String> seen = new AtomicReference<>();
        LinkClient first = new LinkClient(LinkTls.firstContactClient(base, clientKey, seen), tlsBaseUrl, null, true);
        byte[] nonce = new byte[32];
        RANDOM.nextBytes(nonce);
        String answer = first.prove(deviceId, PairCodes.hex(nonce));
        String s = seen.get();
        if (s == null) throw new IOException("no Host key seen");
        byte[] want = PairCodes.proof(PairCodes.tokenSha256(oldToken), PairCodes.fromHex(s), certC, nonce);
        return MessageDigest.isEqual(want, PairCodes.fromHex(answer)) ? s : null;
    }

    private static byte[] clientCertSha256(X509KeyManager clientKey) {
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
}

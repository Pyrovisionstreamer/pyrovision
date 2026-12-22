package ca.pyrovision.tv.link;

import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.util.Locale;

import javax.crypto.Mac;
import javax.crypto.spec.SecretKeySpec;

/**
 * Pairing v2 and migration values (docs/design/link-encryption.md §5, §6). The Host computes the same;
 * testdata/link-encryption-vectors.json keeps the two equal.
 */
public final class PairCodes {
    private PairCodes() {}

    private static final byte[] COMMIT_LABEL = "pyrovision pair commit v1".getBytes(StandardCharsets.US_ASCII);
    private static final byte[] CODE_LABEL = "pyrovision pair code v1".getBytes(StandardCharsets.US_ASCII);
    private static final byte[] PROOF_LABEL = "pyrovision link proof v1".getBytes(StandardCharsets.US_ASCII);

    /** SHA-256(label || s || cert_c || nh): the Host's nh, fixed before it sees the TV's nt. */
    public static byte[] commit(byte[] s, byte[] certC, byte[] nh) {
        MessageDigest d = sha256();
        d.update(COMMIT_LABEL);
        d.update(check(s));
        d.update(check(certC));
        d.update(check(nh));
        return d.digest();
    }

    /** The 4 digits both screens show: BE32 of the HMAC's first 4 bytes, mod 10000, zero-padded. */
    public static String code(byte[] s, byte[] certC, byte[] nt, byte[] nh) {
        byte[] key = new byte[64];
        System.arraycopy(check(nt), 0, key, 0, 32);
        System.arraycopy(check(nh), 0, key, 32, 32);
        byte[] mac = hmac(key, CODE_LABEL, check(s), check(certC));
        long v = (mac[0] & 0xFFL) << 24 | (mac[1] & 0xFFL) << 16 | (mac[2] & 0xFFL) << 8 | mac[3] & 0xFFL;
        return String.format(Locale.ROOT, "%04d", v % 10000);
    }

    /** HMAC-SHA256(SHA-256(token), label || s || cert_c || nonce); the Host keys it by its stored token hash. */
    public static byte[] proof(byte[] tokenSha256, byte[] s, byte[] certC, byte[] nonce) {
        return hmac(check(tokenSha256), PROOF_LABEL, check(s), check(certC), check(nonce));
    }

    /** SHA-256 of the token's ASCII bytes, not of its hex decoding (what the Host stores). */
    public static byte[] tokenSha256(String token) {
        return sha256().digest(token.getBytes(StandardCharsets.US_ASCII));
    }

    /** Lowercase hex, as every 32-byte value on the wire is. */
    public static byte[] fromHex(String hex) {
        if (hex == null || hex.length() % 2 != 0 || !hex.matches("[0-9a-f]*")) {
            throw new IllegalArgumentException("not lowercase hex");
        }
        byte[] out = new byte[hex.length() / 2];
        for (int i = 0; i < out.length; i++) {
            out[i] = (byte) Integer.parseInt(hex.substring(2 * i, 2 * i + 2), 16);
        }
        return out;
    }

    public static String hex(byte[] b) {
        StringBuilder sb = new StringBuilder(b.length * 2);
        for (byte x : b) sb.append(Character.forDigit((x >> 4) & 0xF, 16)).append(Character.forDigit(x & 0xF, 16));
        return sb.toString();
    }

    private static byte[] check(byte[] v) {
        if (v == null || v.length != 32) throw new IllegalArgumentException("expected 32 bytes");
        return v;
    }

    private static MessageDigest sha256() {
        try {
            return MessageDigest.getInstance("SHA-256");
        } catch (GeneralSecurityException e) {
            throw new IllegalStateException(e);
        }
    }

    private static byte[] hmac(byte[] key, byte[]... parts) {
        try {
            Mac m = Mac.getInstance("HmacSHA256");
            m.init(new SecretKeySpec(key, "HmacSHA256"));
            for (byte[] p : parts) m.update(p);
            return m.doFinal();
        } catch (GeneralSecurityException e) {
            throw new IllegalStateException(e);
        }
    }
}

package ca.pyrovision.tv;

import java.security.PrivateKey;
import java.security.PublicKey;
import java.security.interfaces.RSAPrivateKey;
import java.security.interfaces.RSAPublicKey;

public final class IdentityPair {
    private IdentityPair() {}

    public static boolean matches(PublicKey pub, PrivateKey priv) {
        if (pub instanceof RSAPublicKey && priv instanceof RSAPrivateKey) {
            return ((RSAPublicKey) pub).getModulus().equals(((RSAPrivateKey) priv).getModulus());
        }
        return pub != null && priv != null;
    }
}

package ca.pyrovision.tv;

import org.junit.Test;

import java.security.KeyPair;
import java.security.KeyPairGenerator;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class IdentityPairTest {
    @Test
    public void rsaPairsMatchOnlyThemselves() throws Exception {
        KeyPairGenerator g = KeyPairGenerator.getInstance("RSA");
        g.initialize(1024);
        KeyPair a = g.generateKeyPair();
        KeyPair b = g.generateKeyPair();
        assertTrue(IdentityPair.matches(a.getPublic(), a.getPrivate()));
        assertFalse(IdentityPair.matches(a.getPublic(), b.getPrivate()));
        assertFalse(IdentityPair.matches(null, a.getPrivate()));
    }
}

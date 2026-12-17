package ca.pyrovision.tv;

public final class AppIntents {
    private AppIntents() {}

    static final String EXTRA_FROM_APP = "ca.pyrovision.tv.FromApp";
    private static final String NONCE = java.util.UUID.randomUUID().toString();

    public static android.content.Intent mark(android.content.Intent i) {
        return i.putExtra(EXTRA_FROM_APP, NONCE);
    }

    static boolean isOurs(String got) {
        return isOurs(got, NONCE);
    }

    static boolean isOurs(String got, String nonce) {
        return got != null && nonce != null && !nonce.isEmpty() && java.security.MessageDigest.isEqual(
                got.getBytes(java.nio.charset.StandardCharsets.UTF_8), nonce.getBytes(java.nio.charset.StandardCharsets.UTF_8));
    }

    static boolean fromThisApp(android.content.Intent i) {
        return i != null && isOurs(i.getStringExtra(EXTRA_FROM_APP));
    }
}

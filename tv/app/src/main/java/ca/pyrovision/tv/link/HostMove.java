package ca.pyrovision.tv.link;

import java.security.cert.X509Certificate;

public final class HostMove {
    public enum Proof {
        PROVEN,
        OTHER_CERTIFICATE,
        NO_ANSWER,
        NO_PIN,
        STILL_AT_OLD_ADDRESS,
        NOT_PINNED_KEY
    }

    static final int SOON_TRIES = 12;
    static final long SOON_MS = 5_000;
    static final long LATER_MS = 30_000;

    public static final class Pin {
        public final X509Certificate cert;
        public final int httpsPort;

        public Pin(X509Certificate cert, int httpsPort) {
            this.cert = cert;
            this.httpsPort = httpsPort > 0 ? httpsPort : PinnedEngine.DEFAULT_HTTPS_PORT;
        }
    }

    public interface Prover {
        PinnedEngine.Result check(String address, int port, X509Certificate pinned);
    }

    /** For a TV that pins the Host's link key; the test fakes the network through it. */
    public interface AddressProbe {
        boolean pinnedHandshakeOk(String address, int port);
    }

    /** A pinned TV moves only to an address that shows a pinned key; this replaces the engine check. */
    public static Proof provePinned(String address, int port, String oldAddress, int oldPort, AddressProbe probe) {
        if (!probe.pinnedHandshakeOk(address, port)) return Proof.NOT_PINNED_KEY;
        if (oldAddress == null || oldAddress.isEmpty() || PcChoices.sameAddress(oldAddress, address)) {
            return Proof.PROVEN;
        }
        return probe.pinnedHandshakeOk(oldAddress, oldPort) ? Proof.STILL_AT_OLD_ADDRESS : Proof.PROVEN;
    }

    public static Proof prove(String address, String oldAddress, Pin pin, Prover prover) {
        if (pin == null || pin.cert == null) return Proof.NO_PIN;
        switch (prover.check(address, pin.httpsPort, pin.cert)) {
            case PROVEN:
                break;
            case OTHER_CERTIFICATE:
                return Proof.OTHER_CERTIFICATE;
            default:
                return Proof.NO_ANSWER;
        }
        if (oldAddress == null || oldAddress.isEmpty() || PcChoices.sameAddress(oldAddress, address)) {
            return Proof.PROVEN;
        }
        return prover.check(oldAddress, pin.httpsPort, pin.cert) == PinnedEngine.Result.PROVEN
                ? Proof.STILL_AT_OLD_ADDRESS : Proof.PROVEN;
    }

    private long unprovenSince = -1;

    public boolean onProof(Proof p, long now) {
        if (p == Proof.PROVEN) {
            unprovenSince = -1;
            return true;
        }
        if (p == Proof.STILL_AT_OLD_ADDRESS) {
            unprovenSince = -1;
            return false;
        }
        if (unprovenSince < 0) unprovenSince = now;
        return false;
    }

    public static long retryMs(Proof p, int tries) {
        boolean noAnswer = p == Proof.NO_ANSWER || p == Proof.NOT_PINNED_KEY;
        return noAnswer && tries <= SOON_TRIES ? SOON_MS : LATER_MS;
    }

    public boolean suggestPairAgain(long now) {
        return unprovenSince >= 0 && now - unprovenSince >= LinkRejection.PAIR_AGAIN_MS;
    }

    public void reset() {
        unprovenSince = -1;
    }
}

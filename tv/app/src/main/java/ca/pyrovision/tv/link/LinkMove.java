package ca.pyrovision.tv.link;

import ca.pyrovision.tv.core.LimeLog;

import java.io.IOException;
import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.LongSupplier;

import javax.net.ssl.X509KeyManager;

/**
 * Design §6 on the TV: when the move to the pinned link runs, its commit, and the way back to the old
 * token while the new one is unused. The Host keeps the old token valid until the new one is first
 * used, and an unused new token lapses after 10 minutes or a Host restart; so the TV keeps the old one
 * too. Calls come on the main thread; {@code main} brings results back to it.
 */
final class LinkMove {
    static final long EVERY_MS = 5 * 60_000L;
    /** Upgrades with the old token in a row whose new token never works: a broken Host, not a lapse. */
    static final int MAX_RECOVERIES = 3;
    // Reopens after EVERY_MS: a Host that got fixed is used again without a restart.
    /** How long notNow's caller waits before it looks again. */
    static final long WAIT_MS = LinkRejection.CONFIRM_MS;

    interface Host {
        /** The link client in use now. */
        LinkClient client();

        LinkMigration newMigration();

        /** Its call runs on the background thread. */
        LinkMigration.EngineChannel engineChannel();

        /** The store has a new pin or token: rebuild the client and reconnect. */
        void moved();

        /** A 401 on the call that confirms a new token. */
        void unauthorized(LinkClient c);
    }

    private final LinkStore store;
    private final Host host;
    private final X509KeyManager clientKey;
    private final Executor background;
    private final Executor main;
    private final LongSupplier clock;
    private boolean busy;
    private long triedAt = -1;
    private long forcedAt = -1;
    private int recoveries;
    private long cappedAt = -1;
    private long waitUntil = -1;

    LinkMove(LinkStore store, Host host, X509KeyManager clientKey, Executor background, Executor main,
             LongSupplier clock) {
        this.store = store;
        this.host = host;
        this.clientKey = clientKey;
        this.background = background;
        this.main = main;
        this.clock = clock;
    }

    /** force: the Host answered 403 tls_required, so it already moved this TV; one early try per window. */
    void migrate(boolean force) {
        final LinkClient c = host.client();
        if (c == null || c.isPinned() || store.isPinned() || busy) return;
        long now = clock.getAsLong();
        if (triedAt >= 0 && now - triedAt < EVERY_MS) {
            if (!force || forcedAt >= 0 && now - forcedAt < EVERY_MS) return;
            forcedAt = now;
        }
        triedAt = now;
        final LinkMigration m = host.newMigration();
        final LinkMigration.EngineChannel engine = host.engineChannel();
        busy = true;
        try {
            background.execute(() -> {
                LinkMigration.Result[] r = {LinkMigration.Result.RETRY_LATER};
                try {
                    r[0] = m.run(c, engine, clientKey);
                } catch (RuntimeException e) {
                    LimeLog.warning("Pyrovision: the move to the encrypted link failed: " + e);
                } finally {
                    main.execute(() -> onMigrated(c, m, r[0]));
                }
            });
        } catch (RejectedExecutionException e) {
            busy = false;
        }
    }

    private void onMigrated(LinkClient c, LinkMigration m, LinkMigration.Result r) {
        busy = false;
        if (r != LinkMigration.Result.PINNED) {
            LimeLog.info("Pyrovision: the encrypted link waits: " + r);
            return;
        }
        // A pairing saved meanwhile wins; pinWithToken checks the token it replaces.
        if (c != host.client() || !store.pinWithToken(c.token(), m.token(), m.pins())) return;
        c.retire();
        host.moved();
        confirm();
    }

    /** One authenticated call at once, so the new token's first use doesn't wait for a screen to open. */
    private void confirm() {
        final LinkClient p = host.client();
        if (p == null || !p.isPinned()) return;
        try {
            background.execute(() -> {
                try {
                    p.status();
                    main.execute(() -> used(p));
                } catch (LinkException e) {
                    if (e.isUnauthorized()) main.execute(() -> host.unauthorized(p));
                } catch (IOException | RuntimeException e) {
                    LimeLog.info("Pyrovision: the first call on the encrypted link failed: " + e.getMessage());
                }
            });
        } catch (RejectedExecutionException ignored) {
        }
    }

    /** A 2xx with c's token: the Host has dropped the old token, so the TV drops it too. */
    void used(LinkClient c) {
        if (c == null || !c.isPinned()) return;
        recoveries = 0;
        store.dropPreviousToken(c.token());
    }

    /**
     * A 401 on the pinned link while the old token is kept: upgrade with the old token again instead of
     * forgetting the pairing. False when there is nothing to fall back on. deadToken runs when the Host
     * refuses the old token too; notNow when it can't answer.
     */
    boolean recover(LinkClient c, Runnable deadToken, Runnable notNow) {
        final String old = store.previousToken();
        if (c == null || !c.isPinned() || old == null || c.token() == null || !c.token().equals(store.token())) {
            return false;
        }
        if (busy) return true;
        long now = clock.getAsLong();
        // Status, events and actions each get the 401: one wait covers them all.
        if (waitUntil >= 0 && now < waitUntil) return true;
        if (recoveries >= MAX_RECOVERIES) {
            if (cappedAt < 0) cappedAt = now;
            if (now - cappedAt < EVERY_MS) {
                LimeLog.warning("Pyrovision: the Host refuses each new link token; waiting");
                waitThen(notNow);
                return true;
            }
            recoveries = 0;
            cappedAt = -1;
        }
        busy = true;
        final LinkClient back = c.withToken(old);
        try {
            background.execute(() -> {
                String[] next = {null};
                boolean[] dead = {false};
                try {
                    next[0] = back.upgrade();
                } catch (LinkException e) {
                    dead[0] = e.isUnauthorized();
                    LimeLog.info("Pyrovision: the upgrade with the old link token failed: " + e);
                } catch (IOException | RuntimeException e) {
                    LimeLog.info("Pyrovision: the upgrade with the old link token failed: " + e.getMessage());
                } finally {
                    main.execute(() -> onRecovered(c, next[0], dead[0], deadToken, notNow));
                }
            });
        } catch (RejectedExecutionException e) {
            busy = false;
            return false;
        }
        return true;
    }

    private void onRecovered(LinkClient c, String next, boolean dead, Runnable deadToken, Runnable notNow) {
        busy = false;
        if (c != host.client()) return;
        if (next != null) {
            // Only answers count toward the cap: a Host that can't answer is waited for, not given up on.
            recoveries++;
            if (store.replaceToken(c.token(), next)) {
                host.moved();
                confirm();
            } else {
                waitThen(notNow);
            }
            return;
        }
        if (dead) {
            store.dropPreviousToken(c.token());
            deadToken.run();
            return;
        }
        waitThen(notNow);
    }

    private void waitThen(Runnable notNow) {
        waitUntil = clock.getAsLong() + WAIT_MS;
        notNow.run();
    }
}

package ca.pyrovision.tv.link;

import java.io.IOException;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;
import java.util.function.LongSupplier;
import java.util.function.Supplier;

import ca.pyrovision.tv.link.LinkModels.EngineIdentity;
import ca.pyrovision.tv.link.LinkModels.PairPoll;
import ca.pyrovision.tv.link.LinkModels.PairTicket;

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
        LOST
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

    public PairingSession(LinkClient client, String deviceId, String deviceName,
                          ScheduledExecutorService scheduler, long pollIntervalMs,
                          LongSupplier clockMs, Listener listener) {
        this(client, deviceId, deviceName, null, scheduler, pollIntervalMs, clockMs, listener);
    }

    public PairingSession(LinkClient client, String deviceId, String deviceName,
                          Supplier<String> moonlightCert, ScheduledExecutorService scheduler,
                          long pollIntervalMs, LongSupplier clockMs, Listener listener) {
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

    public State state() { synchronized (lock) { return state; } }
    public String code() { synchronized (lock) { return code; } }
    public String token() { synchronized (lock) { return token; } }
    public EngineIdentity engine() { synchronized (lock) { return engine; } }
    public Failure failure() { synchronized (lock) { return failure; } }
    public String failureCode() { synchronized (lock) { return failureCode; } }
    public String error() { synchronized (lock) { return error; } }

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
            deadlineMs = clockMs.getAsLong() + ticket.expiresInSec * 1000L;
            state = State.WAITING;
            next = scheduler.schedule(this::poll, pollIntervalMs, TimeUnit.MILLISECONDS);
        }
        notifyListener();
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
        try {
            result = client.pollPairing(id);
        } catch (LinkException e) {
            if (e.isNotFound()) {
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

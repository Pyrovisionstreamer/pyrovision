package ca.pyrovision.tv.link;

import java.io.IOException;

public class LinkException extends IOException {
    public final int httpStatus;
    public final String code;
    public int retryAfterSec = -1;

    public LinkException(int httpStatus, String code, String message) {
        super(message);
        this.httpStatus = httpStatus;
        this.code = code;
    }

    public static LinkException badResponse(String message) {
        return new LinkException(0, "bad_response", message);
    }

    public boolean isUnauthorized() {
        return httpStatus == 401;
    }

    /** The Host's refusal of this device's token over plain http (it is on the encrypted link). */
    public boolean isTlsRequired() {
        return httpStatus == 403 && "tls_required".equals(code);
    }

    public boolean isNoSession() {
        return "no_session".equals(code);
    }

    public boolean isBadResponse() {
        return httpStatus == 0 && "bad_response".equals(code);
    }

    public boolean isNotFound() {
        return httpStatus == 404;
    }

    public boolean isBadRequest() {
        return httpStatus == 400;
    }

    @Override
    public String toString() {
        return "LinkException(" + code + ", HTTP " + httpStatus + "): " + getMessage();
    }
}

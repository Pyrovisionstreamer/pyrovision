//! One error type for the backend. Its `code` is the link API's machine code.
//!
//! `message` is the sentence a person reads (what happened, what to do). A raw technical detail (an OS error, a parser message, a status line) goes in
//! `detail`: it is logged with [`hlog!`](crate::hlog) (the journal on Linux, the capped log
//! file elsewhere; the report's `host.log` reads either), never sent over the link, and in
//! the window shown only on a muted reason line (Health, an app's Test), never in a toast.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    BadRequest,
    /// No `Authorization: Bearer` on a request that needs one (401).
    MissingToken,
    /// A bearer token no paired device has (401): the TV forgets its pairing.
    UnknownToken,
    /// The Host started without its settings and made a new id, and no device has paired
    /// since: it can't tell whether a token is unknown (503 with Retry-After; ask again).
    NotReady,
    Forbidden,
    NotFound,
    Conflict,
    EngineUnavailable,
    NoSession,
    /// The engine has no Moonlight pairing waiting for a PIN.
    NoPendingPairing,
    /// The engine took the PIN but Moonlight pairing didn't complete.
    PairingFailed,
    /// A relayed PIN whose pending pairing isn't the device's own Moonlight certificate: the
    /// person types the code on the PC.
    ConfirmOnPc,
    /// Windows would put its approval prompt (UAC) on the streaming device, where nobody at
    /// the PC can answer it: the stream has to end first.
    ApprovalOnStream,
    /// A device whose link is encrypted, over plain HTTP (403). Never a 401: the TV keeps
    /// its pairing.
    TlsRequired,
    /// An encrypted device's token over TLS with another client certificate than its own, or
    /// an upgrade from a certificate the Host doesn't know as the device's (403).
    WrongClient,
    Internal,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::BadRequest => "bad_request",
            Code::MissingToken => "missing_token",
            Code::UnknownToken => "unknown_token",
            Code::NotReady => "not_ready",
            Code::Forbidden => "forbidden",
            Code::NotFound => "not_found",
            Code::Conflict => "conflict",
            Code::EngineUnavailable => "engine_unavailable",
            Code::NoSession => "no_session",
            Code::NoPendingPairing => "no_pending_pairing",
            Code::PairingFailed => "pairing_failed",
            Code::ConfirmOnPc => "confirm_on_pc",
            Code::ApprovalOnStream => "approval_on_stream",
            Code::TlsRequired => "tls_required",
            Code::WrongClient => "wrong_client",
            Code::Internal => "internal",
        }
    }

    pub fn http_status(self) -> u16 {
        match self {
            Code::BadRequest => 400,
            Code::MissingToken | Code::UnknownToken => 401,
            Code::Forbidden | Code::TlsRequired | Code::WrongClient => 403,
            Code::NotFound => 404,
            Code::Conflict
            | Code::NoSession
            | Code::NoPendingPairing
            | Code::PairingFailed
            | Code::ConfirmOnPc
            | Code::ApprovalOnStream => 409,
            Code::EngineUnavailable | Code::NotReady => 503,
            Code::Internal => 500,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: Code,
    pub message: String,
    /// The raw cause, for the log and the report; never part of the sentence.
    pub detail: Option<String>,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Error {
            code,
            message: message.into(),
            detail: None,
        }
    }
    /// Keep a raw technical detail (for the log) beside the sentence.
    pub fn with_detail(mut self, detail: impl fmt::Display) -> Self {
        self.detail = Some(detail.to_string());
        self
    }
    /// The sentence and its detail, for a log line.
    pub fn full(&self) -> String {
        match &self.detail {
            Some(d) => format!("{} ({d})", self.message),
            None => self.message.clone(),
        }
    }
    /// The raw cause for a reason line: the detail, else the message (an error with no
    /// detail has nothing rawer).
    pub fn cause(&self) -> &str {
        self.detail.as_deref().unwrap_or(&self.message)
    }
    /// Log the detail, when there is one, before only the sentence goes on (to the window or
    /// over the link). `context` names the caller in the log line.
    pub fn log_detail(&self, context: &str) {
        if self.detail.is_some() {
            crate::hlog!("pyrovision: {context}: {}", self.full());
        }
    }
    pub fn bad_request(m: impl Into<String>) -> Self {
        Self::new(Code::BadRequest, m)
    }
    pub fn not_found(m: impl Into<String>) -> Self {
        Self::new(Code::NotFound, m)
    }
    pub fn conflict(m: impl Into<String>) -> Self {
        Self::new(Code::Conflict, m)
    }
    pub fn engine(m: impl Into<String>) -> Self {
        Self::new(Code::EngineUnavailable, m)
    }
    pub fn no_session() -> Self {
        Self::new(Code::NoSession, "Nothing is streaming")
    }
    pub fn internal(m: impl Into<String>) -> Self {
        Self::new(Code::Internal, m)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.full())
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::internal(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_stays_out_of_the_sentence() {
        let e = Error::bad_request("Pyrovision Host couldn't read the request. Update the app.")
            .with_detail("expected value at line 1 column 1");
        assert_eq!(
            e.message,
            "Pyrovision Host couldn't read the request. Update the app."
        );
        assert_eq!(
            e.full(),
            "Pyrovision Host couldn't read the request. Update the app. \
             (expected value at line 1 column 1)"
        );
        assert_eq!(
            e.to_string(),
            format!("bad_request: {}", e.full()),
            "the Display (log) form keeps the detail"
        );
        assert_eq!(Error::not_found("x").full(), "x");
    }
}

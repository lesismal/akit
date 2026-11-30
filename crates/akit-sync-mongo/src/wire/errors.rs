//! The client's errors (fit's `errors.go`): BSON or a message that cannot be read, a command's
//! answer with `ok: 0`, a connection's error, and the rest.

use std::fmt;

use super::bson::Raw;

/// An error of the MongoDB client.
#[derive(Debug)]
pub enum Error {
    /// BSON or an `OP_MSG` that cannot be read (fit's `ErrMalformed`).
    Malformed(String),
    /// A command's answer with `ok: 0`.
    Command(CommandError),
    /// A connection's error: dialing, TLS, reading or writing, or a reply that cannot be read.
    Net(NetError),
    /// Any other error: a value that cannot be written, a connection string, SCRAM.
    Other(String),
    /// The call's [`Ctx`](akit_sync::Ctx) is done (Go's `context.Canceled`): what was being
    /// done when it ended. A round trip it cut has closed its connection.
    Stopped(String),
    /// The call's deadline passed (Go's `context.DeadlineExceeded`): what was being done. A
    /// round trip it cut has closed its connection.
    Deadline(String),
    /// The client is closed (fit's `ErrClosed`).
    Closed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Malformed(m) => write!(f, "mongowire: malformed BSON: {m}"),
            Error::Command(e) => e.fmt(f),
            Error::Net(e) => e.fmt(f),
            Error::Other(m) => write!(f, "mongowire: {m}"),
            Error::Stopped(m) if m.is_empty() => f.write_str("mongowire: the pipeline is stopping"),
            Error::Stopped(m) => write!(f, "mongowire: the pipeline is stopping: {m}"),
            Error::Deadline(m) if m.is_empty() => {
                f.write_str("mongowire: the call's deadline passed")
            }
            Error::Deadline(m) => write!(f, "mongowire: the call's deadline passed: {m}"),
            Error::Closed => f.write_str("mongowire: the client is closed"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Net(e) => Some(&e.err),
            _ => None,
        }
    }
}

impl Error {
    /// Whether the error is [`Error::Malformed`].
    #[must_use]
    pub fn is_malformed(&self) -> bool {
        matches!(self, Error::Malformed(_))
    }

    /// Whether the error is [`Error::Stopped`]: the call's context is done.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        matches!(self, Error::Stopped(_))
    }

    /// Whether the error is [`Error::Deadline`]: the call's deadline passed.
    #[must_use]
    pub fn is_deadline(&self) -> bool {
        matches!(self, Error::Deadline(_))
    }
}

/// A [`Error::Malformed`] of `msg`.
pub(crate) fn malformed(msg: impl Into<String>) -> Error {
    Error::Malformed(msg.into())
}

/// An [`Error::Other`] of `msg`.
pub(crate) fn other(msg: impl Into<String>) -> Error {
    Error::Other(msg.into())
}

/// A command's answer with `ok: 0`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommandError {
    /// The error's code.
    pub code: i32,
    /// The code's name, as `CommandNotFound`; empty when the server gives none.
    pub code_name: String,
    /// The server's message.
    pub message: String,
    /// The error's labels, as `RetryableWriteError`.
    pub labels: Vec<String>,
    /// The whole answer.
    pub reply: Vec<u8>,
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.code_name.is_empty() {
            write!(f, "mongowire: {} ({})", self.message, self.code)
        } else {
            write!(
                f,
                "mongowire: {} ({} {})",
                self.message, self.code, self.code_name
            )
        }
    }
}

impl CommandError {
    /// Whether the server labelled the error `l`, as `RetryableWriteError` or
    /// `TransientTransactionError`.
    #[must_use]
    pub fn has_label(&self, l: &str) -> bool {
        self.labels.iter().any(|x| x == l)
    }
}

/// Reads `reply`'s error when its `ok` is not true.
///
/// # Errors
///
/// [`Error::Command`] when `ok` is missing, zero, false or null.
pub fn command_error(reply: Raw<'_>) -> Result<(), Error> {
    if reply.lookup("ok").is_some_and(|ok| ok.truthy()) {
        return Ok(());
    }
    let mut e = CommandError {
        reply: reply.0.to_vec(),
        ..CommandError::default()
    };
    if let Some(v) = reply.lookup("code") {
        let n = v.int().unwrap_or(0);
        e.code = i32::try_from(n).unwrap_or(0);
    }
    if let Some(v) = reply.lookup("codeName") {
        e.code_name = v.string_value().unwrap_or_default().into_owned();
    }
    if let Some(v) = reply.lookup("errmsg") {
        e.message = v.string_value().unwrap_or_default().into_owned();
    }
    if e.message.is_empty() {
        "command failed".clone_into(&mut e.message);
    }
    if let Some(labels) = reply.lookup("errorLabels").and_then(|v| v.array()) {
        e.labels = labels
            .iter()
            .filter_map(|l| l.string_value().map(std::borrow::Cow::into_owned))
            .collect();
    }
    Err(Error::Command(e))
}

/// The codes of errors that say the server is not, or no longer, the primary, or is shutting
/// down: the command was not run, or was cut, and another primary is to be found.
const NOT_PRIMARY_CODES: [i32; 8] = [
    10107, // NotWritablePrimary
    13435, // NotPrimaryNoSecondaryOk
    13436, // NotPrimaryOrSecondary
    189,   // PrimarySteppedDown
    91,    // ShutdownInProgress
    11600, // InterruptedAtShutdown
    11602, // InterruptedDueToReplStateChange
    10058, // LegacyNotPrimary
];

/// Whether `err` says the server is not the primary (any longer).
#[must_use]
pub fn is_not_primary(err: &Error) -> bool {
    matches!(err, Error::Command(ce) if NOT_PRIMARY_CODES.contains(&ce.code))
}

/// An error of a connection: dialing, TLS, reading or writing, or a reply that cannot be read.
/// The connection is closed.
#[derive(Debug)]
pub struct NetError {
    /// The server's address.
    pub addr: String,
    /// What went wrong.
    pub err: std::io::Error,
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "mongowire: {}: {}", self.addr, self.err)
    }
}

/// Whether `err` is a connection's error.
#[must_use]
pub fn is_net_error(err: &Error) -> bool {
    matches!(err, Error::Net(_))
}

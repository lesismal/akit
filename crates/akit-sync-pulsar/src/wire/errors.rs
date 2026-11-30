//! The client's errors (fit's `errors.go`): the broker's, by Pulsar's `ServerError` codes, and
//! the client's own.

use std::fmt;

/// What kind of error it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The broker answered with this `ServerError` code.
    Server(i32),
    /// A connection, producer or consumer closed, by the client or the broker; what was waiting
    /// on it fails with it.
    Closed,
    /// A message, or a batch of them, larger than the broker takes.
    TooLarge,
    /// A terminated topic's consumer that has read it all.
    EndOfTopic,
    /// A message the client cannot read: encrypted or chunked, or of a compression it does not
    /// know.
    Unsupported,
    /// A frame that breaks the protocol, or one larger than the bound.
    Frame,
    /// No answer in time.
    Timeout,
    /// The call's `Ctx` is done: the pipeline stops.
    Stopped,
    /// Anything else: a connection that could not be made, a bad URL.
    Other,
}

/// An error of the client: its kind and what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    kind: Kind,
    msg: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.msg)
    }
}

impl std::error::Error for Error {}

/// The broker's error codes the client and its callers tell apart.
pub mod code {
    /// `AuthenticationError`.
    pub const AUTHENTICATION: i32 = 3;
    /// `AuthorizationError`.
    pub const AUTHORIZATION: i32 = 4;
    /// `ChecksumError`.
    pub const CHECKSUM: i32 = 9;
    /// `TopicNotFound`.
    pub const TOPIC_NOT_FOUND: i32 = 11;
    /// `ProducerBusy`.
    pub const PRODUCER_BUSY: i32 = 16;
}

const SERVER_ERROR_NAMES: [&str; 26] = [
    "UnknownError",
    "MetadataError",
    "PersistenceError",
    "AuthenticationError",
    "AuthorizationError",
    "ConsumerBusy",
    "ServiceNotReady",
    "ProducerBlockedQuotaExceededError",
    "ProducerBlockedQuotaExceededException",
    "ChecksumError",
    "UnsupportedVersionError",
    "TopicNotFound",
    "SubscriptionNotFound",
    "ConsumerNotFound",
    "TooManyRequests",
    "TopicTerminatedError",
    "ProducerBusy",
    "InvalidTopicName",
    "IncompatibleSchema",
    "ConsumerAssignError",
    "TransactionCoordinatorNotFound",
    "InvalidTxnStatus",
    "NotAllowedError",
    "TransactionConflict",
    "TransactionNotFound",
    "ProducerFenced",
];

/// The name of the broker's error `code`: `TopicNotFound`, or `error 99`.
#[must_use]
pub fn server_error_name(code: i32) -> String {
    usize::try_from(code)
        .ok()
        .and_then(|i| SERVER_ERROR_NAMES.get(i))
        .map_or_else(|| format!("error {code}"), |n| (*n).to_owned())
}

impl Error {
    /// An error of `kind` saying `msg`.
    #[must_use]
    pub fn new(kind: Kind, msg: impl Into<String>) -> Error {
        Error {
            kind,
            msg: msg.into(),
        }
    }

    /// The broker's error `code` with its `message`: `pulsar: TopicNotFound: no such topic`.
    #[must_use]
    pub fn server(code: i32, message: &str) -> Error {
        let name = server_error_name(code);
        Error::new(
            Kind::Server(code),
            if message.is_empty() {
                format!("pulsar: {name}")
            } else {
                format!("pulsar: {name}: {message}")
            },
        )
    }

    /// The client's [`Kind::Closed`]: `pulsar: closed`, and why when `why` says.
    #[must_use]
    pub fn closed(why: &str) -> Error {
        if why.is_empty() {
            Error::new(Kind::Closed, "pulsar: closed")
        } else {
            Error::new(Kind::Closed, format!("pulsar: closed: {why}"))
        }
    }

    /// A [`Kind::Frame`] error saying `why`.
    #[must_use]
    pub fn frame(why: impl fmt::Display) -> Error {
        Error::new(Kind::Frame, format!("pulsar: a malformed frame: {why}"))
    }

    /// A [`Kind::Other`] error.
    #[must_use]
    pub fn other(msg: impl Into<String>) -> Error {
        Error::new(Kind::Other, msg)
    }

    /// The error with `what` in front of what it says, of the same kind.
    #[must_use]
    pub fn context(self, what: impl fmt::Display) -> Error {
        Error {
            kind: self.kind,
            msg: format!("{what}: {}", self.msg),
        }
    }

    /// The error's kind.
    #[must_use]
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The broker's error code, when it is the broker's.
    #[must_use]
    pub fn code(&self) -> Option<i32> {
        match self.kind {
            Kind::Server(c) => Some(c),
            _ => None,
        }
    }
}

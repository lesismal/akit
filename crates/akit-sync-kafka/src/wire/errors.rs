//! The error codes brokers answer with (fit's `errors.go`), and the client's errors.

use std::fmt;

/// An error code a broker answered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Code(pub i16);

/// The codes the client acts on; the others print by their names and numbers and are not
/// retried.
#[allow(missing_docs)]
impl Code {
    pub const UNKNOWN_SERVER_ERROR: Code = Code(-1);
    pub const OFFSET_OUT_OF_RANGE: Code = Code(1);
    pub const CORRUPT_MESSAGE: Code = Code(2);
    pub const UNKNOWN_TOPIC_OR_PARTITION: Code = Code(3);
    pub const LEADER_NOT_AVAILABLE: Code = Code(5);
    pub const NOT_LEADER_OR_FOLLOWER: Code = Code(6);
    pub const REQUEST_TIMED_OUT: Code = Code(7);
    pub const REPLICA_NOT_AVAILABLE: Code = Code(9);
    pub const MESSAGE_TOO_LARGE: Code = Code(10);
    pub const NETWORK_EXCEPTION: Code = Code(13);
    pub const NOT_ENOUGH_REPLICAS: Code = Code(19);
    pub const NOT_ENOUGH_REPLICAS_AFTER_APPEND: Code = Code(20);
    pub const TOPIC_AUTHORIZATION_FAILED: Code = Code(29);
    pub const CLUSTER_AUTHORIZATION_FAILED: Code = Code(31);
    pub const UNSUPPORTED_SASL_MECHANISM: Code = Code(33);
    pub const ILLEGAL_SASL_STATE: Code = Code(34);
    pub const UNSUPPORTED_VERSION: Code = Code(35);
    pub const TOPIC_ALREADY_EXISTS: Code = Code(36);
    pub const NOT_CONTROLLER: Code = Code(41);
    pub const KAFKA_STORAGE_ERROR: Code = Code(56);
    pub const SASL_AUTHENTICATION_FAILED: Code = Code(58);
    pub const FENCED_LEADER_EPOCH: Code = Code(74);
    pub const UNKNOWN_LEADER_EPOCH: Code = Code(75);
    pub const UNSUPPORTED_COMPRESSION_TYPE: Code = Code(76);
    pub const OFFSET_NOT_AVAILABLE: Code = Code(78);
    pub const THROTTLING_QUOTA_EXCEEDED: Code = Code(89);
    pub const UNKNOWN_TOPIC_ID: Code = Code(100);
    pub const INCONSISTENT_TOPIC_ID: Code = Code(103);

    /// The code's name, as Kafka's protocol guide gives it.
    #[must_use]
    pub fn name(self) -> Option<&'static str> {
        Some(match self.0 {
            -1 => "UNKNOWN_SERVER_ERROR",
            1 => "OFFSET_OUT_OF_RANGE",
            2 => "CORRUPT_MESSAGE",
            3 => "UNKNOWN_TOPIC_OR_PARTITION",
            4 => "INVALID_FETCH_SIZE",
            5 => "LEADER_NOT_AVAILABLE",
            6 => "NOT_LEADER_OR_FOLLOWER",
            7 => "REQUEST_TIMED_OUT",
            8 => "BROKER_NOT_AVAILABLE",
            9 => "REPLICA_NOT_AVAILABLE",
            10 => "MESSAGE_TOO_LARGE",
            12 => "OFFSET_METADATA_TOO_LARGE",
            13 => "NETWORK_EXCEPTION",
            17 => "INVALID_TOPIC_EXCEPTION",
            18 => "RECORD_LIST_TOO_LARGE",
            19 => "NOT_ENOUGH_REPLICAS",
            20 => "NOT_ENOUGH_REPLICAS_AFTER_APPEND",
            21 => "INVALID_REQUIRED_ACKS",
            29 => "TOPIC_AUTHORIZATION_FAILED",
            31 => "CLUSTER_AUTHORIZATION_FAILED",
            33 => "UNSUPPORTED_SASL_MECHANISM",
            34 => "ILLEGAL_SASL_STATE",
            35 => "UNSUPPORTED_VERSION",
            36 => "TOPIC_ALREADY_EXISTS",
            37 => "INVALID_PARTITIONS",
            38 => "INVALID_REPLICATION_FACTOR",
            39 => "INVALID_REPLICA_ASSIGNMENT",
            40 => "INVALID_CONFIG",
            41 => "NOT_CONTROLLER",
            42 => "INVALID_REQUEST",
            43 => "UNSUPPORTED_FOR_MESSAGE_FORMAT",
            44 => "POLICY_VIOLATION",
            45 => "OUT_OF_ORDER_SEQUENCE_NUMBER",
            46 => "DUPLICATE_SEQUENCE_NUMBER",
            47 => "INVALID_PRODUCER_EPOCH",
            56 => "KAFKA_STORAGE_ERROR",
            58 => "SASL_AUTHENTICATION_FAILED",
            74 => "FENCED_LEADER_EPOCH",
            75 => "UNKNOWN_LEADER_EPOCH",
            76 => "UNSUPPORTED_COMPRESSION_TYPE",
            78 => "OFFSET_NOT_AVAILABLE",
            87 => "INVALID_RECORD",
            89 => "THROTTLING_QUOTA_EXCEEDED",
            100 => "UNKNOWN_TOPIC_ID",
            103 => "INCONSISTENT_TOPIC_ID",
            _ => return None,
        })
    }

    /// Whether the same request may succeed later: a partition between leaders, a broker timing
    /// out or short of replicas.
    #[must_use]
    pub fn retriable(self) -> bool {
        matches!(
            self.0,
            2 | 3 | 5 | 6 | 7 | 9 | 13 | 19 | 20 | 41 | 56 | 74 | 75 | 78 | 89 | 100 | 103
        )
    }

    /// Whether the code says the client's idea of a partition's leader is out of date, so the
    /// metadata is read again before the retry.
    #[must_use]
    pub fn stale_metadata(self) -> bool {
        matches!(self.0, 3 | 5 | 6 | 9 | 13 | 56 | 74 | 75 | 100 | 103 | 41)
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some(n) => write!(f, "kafka: {n} ({})", self.0),
            None => write!(f, "kafka: error {}", self.0),
        }
    }
}

/// An error of the client's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A broker answered with a code.
    Code(Code),
    /// A broker answered with a code and a message (fit's `fmt.Errorf("%s: %w", msg, code)`).
    Msg(String, Code),
    /// Several topics' errors of an admin request, joined.
    Topics(Vec<Error>),
    /// A connection to a broker could not be made, or failed while a request was on it.
    Conn {
        /// The broker's address.
        addr: String,
        /// Why.
        err: String,
    },
    /// The pipeline stops.
    Stopped,
    /// Anything else: not retried.
    Other(String),
}

impl Error {
    /// Whether the error may go away when the call is made again: a retriable code, or a
    /// connection that failed (fit's `IsRetriable`).
    #[must_use]
    pub fn retriable(&self) -> bool {
        match self {
            Error::Code(c) | Error::Msg(_, c) => c.retriable(),
            Error::Conn { .. } => true,
            Error::Stopped | Error::Other(_) | Error::Topics(_) => false,
        }
    }

    /// The code, when a broker answered with one.
    #[must_use]
    pub fn code(&self) -> Option<Code> {
        match self {
            Error::Code(c) | Error::Msg(_, c) => Some(*c),
            _ => None,
        }
    }

    pub(crate) fn conn(addr: &str, err: impl Into<String>) -> Error {
        Error::Conn {
            addr: addr.to_owned(),
            err: err.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Code(c) => c.fmt(f),
            Error::Msg(m, c) => write!(f, "{m}: {c}"),
            Error::Topics(es) => {
                for (i, e) in es.iter().enumerate() {
                    if i > 0 {
                        f.write_str("\n")?;
                    }
                    e.fmt(f)?;
                }
                Ok(())
            }
            Error::Conn { addr, err } => write!(f, "kafka: broker {addr}: {err}"),
            Error::Stopped => f.write_str("kafka: the pipeline is stopping"),
            Error::Other(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for Error {}

/// The error of a code, `None` for 0.
pub(crate) fn code_err(code: i16) -> Option<Error> {
    (code != 0).then_some(Error::Code(Code(code)))
}

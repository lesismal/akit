//! A MongoDB client (fit's `sync/mongo/wire`, I188): BSON to and from the record's values,
//! `OP_MSG`, SCRAM-SHA-256 and connection strings.
//!
//! BSON is read in place ([`Raw`], [`RawValue`]) and written from commands ([`D`],
//! [`doc!`](crate::doc)) or from the record's values ([`marshal_value`]); decimal128; `OP_MSG`'s
//! sections, its checksum and its size; a command's error; SCRAM-SHA-256's messages, as a state
//! machine; `mongodb://` connection strings. Over them, on `akit-sync-net`: a connection
//! ([`Conn`]: `hello`, authentication, one command at a time), and the [`Client`] of a replica
//! set's primary, with its pool and its [`Cursor`]s.
//!
//! The network is used as if it were blocking, on the caller's thread: each call takes the
//! pipeline's [`Ctx`](akit_sync::Ctx), whose end interrupts any wait ([`Error::Stopped`]), and a
//! deadline ([`Error::Deadline`]); a call without one has each round trip bounded by
//! [`Options::timeout`], and a connection's dial, TLS, `hello` and authentication by
//! [`Options::connect_timeout`]. A round trip cut closes its connection. An answer's size is
//! checked against [`Options::max_message_bytes`] and the server's `maxMessageSizeBytes` from its
//! header, before the rest is read. Only SCRAM-SHA-256 authenticates, and servers before MongoDB
//! 4.2 (wire version 8) are refused.
//!
//! BSON and the record's values. Reading, a BSON value becomes the record value of its kind: a
//! double a float, an int32 or int64 an int, a decimal128 a decimal, a string a string, binary of
//! subtype 0 bytes, a datetime a time in UTC, a document a map (its fields in order), an array an
//! array, a bool a bool, null null. A type with no match is kept as a tagged value: a map of one
//! field named as MongoDB's canonical extended JSON names it, as `{"$oid": "<24 hex digits>"}`,
//! `{"$timestamp": {"t": <int>, "i": <int>}}`, `{"$binary": {"base64": "...", "subType":
//! "04"}}`, `{"$regularExpression": {"pattern": "...", "options": "..."}}`, `{"$numberDecimal":
//! "NaN"}` (a decimal128 that is not a number), `{"$minKey": 1}`, `{"$maxKey": 1}`,
//! `{"$undefined": true}`, `{"$symbol": "..."}`, `{"$code": "..."}`, `{"$code": "...",
//! "$scope": {...}}` and `{"$dbPointer": {"$ref": "...", "$id": {"$oid": "..."}}}`.
//!
//! Writing goes the other way: a tagged value is written as its type again, so a document read
//! and written back is the same document. An int is an int64; a uint an int64, or a decimal128
//! past int64's range; a decimal a decimal128 (an error when 34 digits cannot hold it exactly); a
//! time or a date a datetime, to the millisecond; bytes binary of subtype 0; a JSON value the
//! document, array or scalar it holds.

mod bson;
mod client;
mod conn;
mod decimal128;
mod encode;
mod errors;
mod json;
mod msg;
mod scram;
mod uri;
mod value;

pub use bson::{
    Binary, Elems, MAX_DEPTH, ObjectId, Raw, RawValue, Regex, TYPE_ARRAY, TYPE_BINARY, TYPE_BOOL,
    TYPE_CODE_WITH_SCOPE, TYPE_DATETIME, TYPE_DB_POINTER, TYPE_DECIMAL128, TYPE_DOCUMENT,
    TYPE_DOUBLE, TYPE_INT32, TYPE_INT64, TYPE_JAVASCRIPT, TYPE_MAX_KEY, TYPE_MIN_KEY, TYPE_NULL,
    TYPE_OBJECT_ID, TYPE_REGEX, TYPE_STRING, TYPE_SYMBOL, TYPE_TIMESTAMP, TYPE_UNDEFINED,
    Timestamp,
};
pub use client::{Client, Cursor, CursorOptions};
pub use conn::{Conn, Hello, MIN_WIRE_VERSION, tls_config};
pub use decimal128::Decimal128;
pub use encode::{A, Bson, D, E, append_document, marshal};
pub use errors::{CommandError, Error, NetError, command_error, is_net_error, is_not_primary};
pub use msg::{
    FLAG_CHECKSUM, FLAG_MORE_TO_COME, HEADER_SIZE, MAX_MESSAGE_BYTES, Msg, OP_MSG, Sequence,
    append_msg, check_size, msg_size, parse_msg, read_header,
};
pub use scram::{
    MAX_ITERATIONS, MECHANISM, MIN_ITERATIONS, SaltCache, Scram, sasl_continue, sasl_payload,
    sasl_start,
};
pub use uri::{Options, Tls, parse_uri, with_port};
pub use value::marshal_value;

/// A [`D`] of keys and values in turn, as `doc! { "insert" => "c", "ordered" => true }`: each
/// value is anything that converts into a [`Bson`].
#[macro_export]
macro_rules! doc {
    ($($k:expr => $v:expr),* $(,)?) => {
        $crate::wire::D(vec![$($crate::wire::E::new($k, $v)),*])
    };
}

#[cfg(test)]
mod fake;
#[cfg(test)]
mod net_tests;
#[cfg(test)]
mod tests;

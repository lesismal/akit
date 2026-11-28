//! JSON-RPC as the MCP server speaks it (fit's `assistant/mcp/rpc.go`): the protocol's revisions,
//! headers and error codes, and the messages.

use akit_config::value::Value;

use crate::json::{self, Obj, compact};

/// The stateless revision: every request carries its version and the client's capabilities in
/// its `_meta`, and there is no session.
pub const VERSION_MODERN: &str = "2026-07-28";
/// The latest revision that opens a session with `initialize`, named with `Mcp-Session-Id`.
pub const VERSION_LEGACY: &str = "2025-11-25";

/// The revisions served with `initialize`, newest first.
pub const LEGACY_VERSIONS: &[&str] = &[VERSION_LEGACY, "2025-06-18", "2025-03-26"];

/// Every revision served, newest first.
pub const SUPPORTED_VERSIONS: &[&str] =
    &[VERSION_MODERN, VERSION_LEGACY, "2025-06-18", "2025-03-26"];

/// The `_meta` keys of the modern revision.
pub const META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
/// See [`META_PROTOCOL_VERSION`].
pub const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

/// The headers of the Streamable HTTP transport.
pub const HEADER_VERSION: &str = "Mcp-Protocol-Version";
/// See [`HEADER_VERSION`].
pub const HEADER_METHOD: &str = "Mcp-Method";
/// See [`HEADER_VERSION`].
pub const HEADER_NAME: &str = "Mcp-Name";
/// See [`HEADER_VERSION`].
pub const HEADER_SESSION: &str = "Mcp-Session-Id";

/// JSON-RPC's error codes, and the protocol's own.
pub const CODE_PARSE: i64 = -32700;
/// See [`CODE_PARSE`].
pub const CODE_INVALID_REQUEST: i64 = -32600;
/// See [`CODE_PARSE`].
pub const CODE_METHOD_NOT_FOUND: i64 = -32601;
/// See [`CODE_PARSE`].
pub const CODE_INVALID_PARAMS: i64 = -32602;
/// See [`CODE_PARSE`].
pub const CODE_INTERNAL: i64 = -32603;
/// An error of this server's: a bound, a token refused.
pub const CODE_SERVER: i64 = -32000;
/// A resource not found before the modern revision, which uses [`CODE_INVALID_PARAMS`].
pub const CODE_LEGACY_RESOURCE_NOT_FOUND: i64 = -32002;
/// See [`CODE_PARSE`].
pub const CODE_HEADER_MISMATCH: i64 = -32020;
/// See [`CODE_PARSE`].
pub const CODE_UNSUPPORTED_VERSION: i64 = -32022;

/// A JSON-RPC message a client sent.
#[derive(Debug, Clone)]
pub struct Message {
    /// `jsonrpc`.
    pub jsonrpc: String,
    /// The ID as written, compact; empty for none.
    pub id: String,
    /// The method; empty for a response.
    pub method: String,
    /// The params; `Null` for none.
    pub params: Value,
}

impl Message {
    /// Reads `v`, the message's JSON.
    #[must_use]
    pub fn of(v: &Value) -> Message {
        Message {
            jsonrpc: json::str_of(v, "jsonrpc").to_owned(),
            id: v.get("id").map(compact).unwrap_or_default(),
            method: json::str_of(v, "method").to_owned(),
            params: v.get("params").cloned().unwrap_or(Value::Null),
        }
    }

    /// Whether it is a notification, or a response: a message without an answer.
    #[must_use]
    pub fn is_notification(&self) -> bool {
        self.id.is_empty() || self.id == "null"
    }
}

/// The protocol version `params`' `_meta` declares, and whether it declares one.
#[must_use]
pub fn version_of(params: &Value) -> Option<String> {
    let meta = params.get("_meta")?;
    let v = meta.get(META_PROTOCOL_VERSION)?;
    Some(match v {
        Value::String(s) => s.clone(),
        _ => String::new(),
    })
}

/// The response to the request `id`, `result` its result's JSON.
#[must_use]
pub fn result_of(id: &str, result: &str) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{result}}}"#)
}

/// The error answering the request `id` (`null` without one), `data` its JSON when not empty.
#[must_use]
pub fn error_of(id: &str, code: i64, msg: &str, data: &str) -> String {
    let id = if id.is_empty() { "null" } else { id };
    let mut e = Obj::new().num("code", code).str("message", msg);
    if !data.is_empty() {
        e = e.raw("data", data);
    }
    format!(r#"{{"jsonrpc":"2.0","id":{id},"error":{}}}"#, e.end())
}

/// A header the client mirrored from the body: as it is, or Base64 between `=?base64?` and `?=`;
/// `None` for a value marked so that does not decode.
#[must_use]
pub fn header_value(v: &str) -> Option<String> {
    let Some(inner) = v
        .strip_prefix("=?base64?")
        .and_then(|r| r.strip_suffix("?="))
    else {
        return Some(v.to_owned());
    };
    akio_crypto::base64::STANDARD
        .decode(inner)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
}

/// An object written with its members by name, as Go writes a map: `members` are names and
/// their JSON.
#[must_use]
pub fn sorted(mut members: Vec<(&str, String)>) -> String {
    members.sort_by(|a, b| a.0.cmp(b.0));
    let mut o = Obj::new();
    for (k, v) in members {
        o = o.raw(k, &v);
    }
    o.end()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn messages() {
        assert_eq!(
            header_value("=?base64?c3RhdHVzX2dldA==?="),
            Some("status_get".into())
        );
        assert_eq!(header_value("=?base64?!!!?="), None);
        assert_eq!(header_value("plain"), Some("plain".into()));
        assert_eq!(
            error_of("", CODE_SERVER, "no", ""),
            r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32000,"message":"no"}}"#
        );
        assert_eq!(
            sorted(vec![("b", "1".into()), ("a", "2".into())]),
            r#"{"a":2,"b":1}"#
        );
        let m =
            Message::of(&akit_config::value::parse(r#"{"jsonrpc":"2.0","method":"x"}"#).unwrap());
        assert!(m.is_notification());
    }
}

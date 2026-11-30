//! JetStream's API over the client (fit's `js.go`): streams, durable pull consumers, pulls,
//! acknowledgements, and publishes with their acknowledgements.

use std::time::{Duration, Instant};

use akit_config::value::{Value as J, parse};
use akit_sync::json::append_string;
use akit_sync::{Ctx, Time};

use super::conn::{Client, Error, Header, Msg, valid_subject};

/// Where JetStream's API is, in the account's own domain.
pub const API_PREFIX: &str = "$JS.API.";
/// JetStream's error code of a consumer not found.
pub const ERR_CONSUMER_NOT_FOUND: u32 = 10014;
/// JetStream's error code of a stream not found.
pub const ERR_STREAM_NOT_FOUND: u32 = 10059;

/// A stream's config, as much of it as akit sets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamConfig {
    /// `name`.
    pub name: String,
    /// `subjects`.
    pub subjects: Vec<String>,
    /// `storage`: `file` or `memory`; the server's when empty.
    pub storage: String,
    /// `num_replicas`; the server's when 0.
    pub replicas: u32,
    /// `duplicate_window` in nanoseconds; the server's when 0.
    pub duplicates: i64,
}

/// Where a stream is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StreamState {
    /// `messages`.
    pub msgs: u64,
    /// `bytes`.
    pub bytes: u64,
    /// `first_seq`.
    pub first_seq: u64,
    /// `last_seq`.
    pub last_seq: u64,
}

/// `STREAM.INFO`'s answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamInfo {
    /// Its config's name.
    pub name: String,
    /// Its state.
    pub state: StreamState,
}

/// A consumer's config, as much of it as akit sets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConsumerConfig {
    /// `durable_name`.
    pub durable: String,
    /// `deliver_policy`.
    pub deliver_policy: String,
    /// `opt_start_seq`.
    pub opt_start_seq: u64,
    /// `ack_policy`: `all`, `explicit` or `none`.
    pub ack_policy: String,
    /// `ack_wait` in nanoseconds.
    pub ack_wait: i64,
    /// `max_ack_pending`.
    pub max_ack_pending: i64,
    /// `filter_subject`.
    pub filter_subject: String,
    /// `filter_subjects`.
    pub filter_subjects: Vec<String>,
    /// `replay_policy`.
    pub replay_policy: String,
}

/// A consumer's and the stream's sequences of a message.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SequencePair {
    /// `consumer_seq`.
    pub consumer: u64,
    /// `stream_seq`.
    pub stream: u64,
}

/// `CONSUMER.INFO`'s answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConsumerInfo {
    /// `stream_name`.
    pub stream: String,
    /// `name`.
    pub name: String,
    /// Its config's ack policy.
    pub ack_policy: String,
    /// `delivered`.
    pub delivered: SequencePair,
    /// `ack_floor`.
    pub ack_floor: SequencePair,
    /// `num_ack_pending`.
    pub num_ack_pending: u64,
    /// `num_pending`.
    pub num_pending: u64,
}

/// JetStream's answer to a publish.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PubAck {
    /// `stream`.
    pub stream: String,
    /// `seq`.
    pub seq: u64,
    /// `duplicate`: the stream dropped it as one sent within its duplicate window.
    pub duplicate: bool,
}

/// A pull consumer's request for messages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FetchRequest {
    /// The most messages.
    pub batch: usize,
    /// How long the server waits for them; zero for its own.
    pub expires: Duration,
    /// Answer at once, a 404 when there is none.
    pub no_wait: bool,
}

/// What a JetStream message's reply subject says of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    /// The stream.
    pub stream: String,
    /// The consumer.
    pub consumer: String,
    /// How many times it was delivered.
    pub delivered: u64,
    /// The stream's sequence.
    pub stream_seq: u64,
    /// The consumer's sequence.
    pub consumer_seq: u64,
    /// When it was stored.
    pub timestamp: Time,
    /// How many messages are pending after it.
    pub pending: u64,
}

/// Reads a JetStream message's reply subject: `$JS.ACK.<stream>.<consumer>.<delivered>.<stream
/// seq>.<consumer seq>.<time>.<pending>`, or the form with a domain and an account hash before
/// the stream, and a token after.
///
/// # Errors
///
/// Another subject.
pub fn parse_meta(reply: &str) -> Result<Meta, Error> {
    let bad = || {
        Error::Other(format!(
            "nats: {reply:?} is not a JetStream message's reply"
        ))
    };
    let t: Vec<&str> = reply.split('.').collect();
    if t.len() < 9 || t.first() != Some(&"$JS") || t.get(1) != Some(&"ACK") {
        return Err(bad());
    }
    let t: &[&str] = if t.len() >= 12 {
        t.get(4..).unwrap_or_default()
    } else if t.len() == 9 {
        t.get(2..).unwrap_or_default()
    } else {
        return Err(bad());
    };
    let mut n = [0u64; 5];
    for (i, v) in n.iter_mut().enumerate() {
        *v = t
            .get(i.saturating_add(2))
            .and_then(|s| s.parse().ok())
            .ok_or_else(bad)?;
    }
    let ns = i64::try_from(n[3]).unwrap_or(i64::MAX);
    Ok(Meta {
        stream: (*t.first().unwrap_or(&"")).to_owned(),
        consumer: (*t.get(1).unwrap_or(&"")).to_owned(),
        delivered: n[0],
        stream_seq: n[1],
        consumer_seq: n[2],
        timestamp: Time::utc(
            ns.div_euclid(1_000_000_000),
            u32::try_from(ns.rem_euclid(1_000_000_000)).unwrap_or(0),
        ),
        pending: n[4],
    })
}

/// Whether `s` may name a stream or consumer.
fn valid_name(s: &str) -> bool {
    valid_subject(s) && !s.contains(['.', '*', '>'])
}

fn names_err(stream: &str, consumer: &str) -> Error {
    Error::Other(format!(
        "nats: {stream:?} or {consumer:?} is not a stream's or consumer's name"
    ))
}

/// An object's members.
type Obj = Vec<(String, J)>;

/// A JSON answer, or its error.
fn decode(data: &[u8]) -> Result<Obj, Error> {
    let s = String::from_utf8_lossy(data);
    let v = parse(&s).map_err(|e| {
        let head: String = s.chars().take(80).collect();
        Error::Other(format!("nats: jetstream: an answer {head:?}: {e}"))
    })?;
    let J::Object(m) = v else {
        return Err(Error::Other(
            "nats: jetstream: an answer not an object".to_owned(),
        ));
    };
    if let Some((_, J::Object(e))) = m.iter().find(|(k, _)| k == "error") {
        return Err(Error::Api {
            code: num(e, "code").try_into().unwrap_or(0),
            err_code: num(e, "err_code").try_into().unwrap_or(0),
            description: string(e, "description"),
        });
    }
    Ok(m)
}

fn get<'a>(o: &'a [(String, J)], k: &str) -> Option<&'a J> {
    o.iter().find(|(n, _)| n == k).map(|(_, v)| v)
}

fn num(o: &[(String, J)], k: &str) -> u64 {
    match get(o, k) {
        Some(J::Number(n)) => n.parse().unwrap_or(0),
        _ => 0,
    }
}

fn string(o: &[(String, J)], k: &str) -> String {
    match get(o, k) {
        Some(J::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn obj<'a>(o: &'a [(String, J)], k: &str) -> &'a [(String, J)] {
    match get(o, k) {
        Some(J::Object(m)) => m,
        _ => &[],
    }
}

fn pair(o: &[(String, J)]) -> SequencePair {
    SequencePair {
        consumer: num(o, "consumer_seq"),
        stream: num(o, "stream_seq"),
    }
}

/// A JSON writer of requests, members in the order written.
struct W(String);

impl W {
    fn new() -> W {
        W(String::from("{"))
    }
    fn key(&mut self, k: &str) {
        if self.0.len() > 1 {
            self.0.push(',');
        }
        append_string(&mut self.0, k);
        self.0.push(':');
    }
    fn s(mut self, k: &str, v: &str) -> W {
        if !v.is_empty() {
            self.key(k);
            append_string(&mut self.0, v);
        }
        self
    }
    fn n(mut self, k: &str, v: i64) -> W {
        if v != 0 {
            self.key(k);
            self.0.push_str(&v.to_string());
        }
        self
    }
    fn b(mut self, k: &str, v: bool) -> W {
        if v {
            self.key(k);
            self.0.push_str("true");
        }
        self
    }
    fn list(mut self, k: &str, v: &[String]) -> W {
        if !v.is_empty() {
            self.key(k);
            self.0.push('[');
            for (i, x) in v.iter().enumerate() {
                if i > 0 {
                    self.0.push(',');
                }
                append_string(&mut self.0, x);
            }
            self.0.push(']');
        }
        self
    }
    fn raw(mut self, k: &str, v: &str) -> W {
        self.key(k);
        self.0.push_str(v);
        self
    }
    fn end(mut self) -> String {
        self.0.push('}');
        self.0
    }
}

fn consumer_json(c: &ConsumerConfig) -> String {
    W::new()
        .s("durable_name", &c.durable)
        .s("deliver_policy", &c.deliver_policy)
        .n(
            "opt_start_seq",
            i64::try_from(c.opt_start_seq).unwrap_or(i64::MAX),
        )
        .s("ack_policy", &c.ack_policy)
        .n("ack_wait", c.ack_wait)
        .n("max_ack_pending", c.max_ack_pending)
        .s("filter_subject", &c.filter_subject)
        .list("filter_subjects", &c.filter_subjects)
        .s("replay_policy", &c.replay_policy)
        .end()
}

fn consumer_info(m: &Obj) -> ConsumerInfo {
    ConsumerInfo {
        stream: string(m, "stream_name"),
        name: string(m, "name"),
        ack_policy: string(obj(m, "config"), "ack_policy"),
        delivered: pair(obj(m, "delivered")),
        ack_floor: pair(obj(m, "ack_floor")),
        num_ack_pending: num(m, "num_ack_pending"),
        num_pending: num(m, "num_pending"),
    }
}

fn stream_info(m: &Obj) -> StreamInfo {
    let st = obj(m, "state");
    StreamInfo {
        name: string(obj(m, "config"), "name"),
        state: StreamState {
            msgs: num(st, "messages"),
            bytes: num(st, "bytes"),
            first_seq: num(st, "first_seq"),
            last_seq: num(st, "last_seq"),
        },
    }
}

impl Client {
    /// A request to JetStream's API, its answer decoded.
    fn api(&mut self, ctx: &Ctx, subject: &str, body: &str) -> Result<Obj, Error> {
        let t = self.timeout();
        let m = self.request(
            ctx,
            &format!("{API_PREFIX}{subject}"),
            None,
            body.as_bytes(),
            t,
        )?;
        decode(&m.data)
    }

    /// A stream's state.
    ///
    /// # Errors
    ///
    /// A bad name, the API's error, or the connection's.
    pub fn stream_info(&mut self, ctx: &Ctx, stream: &str) -> Result<StreamInfo, Error> {
        if !valid_name(stream) {
            return Err(Error::Other(format!(
                "nats: {stream:?} is not a stream's name"
            )));
        }
        let m = self.api(ctx, &format!("STREAM.INFO.{stream}"), "")?;
        Ok(stream_info(&m))
    }

    /// Creates a stream, or updates it to `cfg`.
    ///
    /// # Errors
    ///
    /// A bad name, the API's error, or the connection's.
    pub fn create_stream(&mut self, ctx: &Ctx, cfg: &StreamConfig) -> Result<StreamInfo, Error> {
        if !valid_name(&cfg.name) {
            return Err(Error::Other(format!(
                "nats: {:?} is not a stream's name",
                cfg.name
            )));
        }
        let body = W::new()
            .s("name", &cfg.name)
            .list("subjects", &cfg.subjects)
            .s("storage", &cfg.storage)
            .n("num_replicas", i64::from(cfg.replicas))
            .n("duplicate_window", cfg.duplicates)
            .end();
        let m = self.api(ctx, &format!("STREAM.CREATE.{}", cfg.name), &body)?;
        Ok(stream_info(&m))
    }

    /// A consumer's config and state.
    ///
    /// # Errors
    ///
    /// Bad names, the API's error (a consumer not found is [`ERR_CONSUMER_NOT_FOUND`]), or the
    /// connection's.
    pub fn consumer_info(
        &mut self,
        ctx: &Ctx,
        stream: &str,
        consumer: &str,
    ) -> Result<ConsumerInfo, Error> {
        if !valid_name(stream) || !valid_name(consumer) {
            return Err(names_err(stream, consumer));
        }
        let m = self.api(ctx, &format!("CONSUMER.INFO.{stream}.{consumer}"), "")?;
        Ok(consumer_info(&m))
    }

    /// Creates a durable consumer of `cfg.durable`'s name, or updates it to `cfg` (nats-server
    /// 2.9 and later).
    ///
    /// # Errors
    ///
    /// Bad names, the API's error, or the connection's.
    pub fn create_consumer(
        &mut self,
        ctx: &Ctx,
        stream: &str,
        cfg: &ConsumerConfig,
    ) -> Result<ConsumerInfo, Error> {
        if !valid_name(stream) || !valid_name(&cfg.durable) {
            return Err(names_err(stream, &cfg.durable));
        }
        let body = W::new()
            .s("stream_name", stream)
            .raw("config", &consumer_json(cfg))
            .end();
        let m = self.api(
            ctx,
            &format!("CONSUMER.CREATE.{stream}.{}", cfg.durable),
            &body,
        )?;
        Ok(consumer_info(&m))
    }

    /// Deletes a consumer.
    ///
    /// # Errors
    ///
    /// Bad names, the API's error, or the connection's.
    pub fn delete_consumer(
        &mut self,
        ctx: &Ctx,
        stream: &str,
        consumer: &str,
    ) -> Result<(), Error> {
        if !valid_name(stream) || !valid_name(consumer) {
            return Err(names_err(stream, consumer));
        }
        self.api(ctx, &format!("CONSUMER.DELETE.{stream}.{consumer}"), "")
            .map(|_| ())
    }

    /// Asks a pull consumer for up to `req.batch` messages and returns those that come before
    /// the request ends: when the batch is full, at a status 404 (no messages, with `no_wait`)
    /// or 408 (the request expired), or when `wait` passes with some. Another status, as 409
    /// when the consumer is deleted or its leader moves, is [`Error::Status`], the messages
    /// before it returned with it. A [`Waker`](super::Waker)'s wake while it waits calls
    /// `on_wake`, which may use the client (a source's acknowledgements); the pull's messages
    /// it reads meanwhile are kept for it.
    ///
    /// # Errors
    ///
    /// Bad names, a status, no responders, the bound passed with no message, or the
    /// connection's.
    pub fn fetch(
        &mut self,
        ctx: &Ctx,
        stream: &str,
        consumer: &str,
        req: FetchRequest,
        wait: Duration,
        on_wake: &mut dyn FnMut(&mut Client),
    ) -> (Vec<Msg>, Result<(), Error>) {
        if !valid_name(stream) || !valid_name(consumer) {
            return (Vec::new(), Err(names_err(stream, consumer)));
        }
        let batch = req.batch.max(1);
        let inbox = self.pull_inbox();
        let sid = match self.subscribe(ctx, &inbox, "") {
            Ok(s) => s,
            Err(e) => return (Vec::new(), Err(e)),
        };
        let body = W::new()
            .n("batch", i64::try_from(batch).unwrap_or(i64::MAX))
            .n(
                "expires",
                i64::try_from(req.expires.as_nanos()).unwrap_or(i64::MAX),
            )
            .b("no_wait", req.no_wait)
            .end();
        if let Err(e) = self.publish(
            ctx,
            &format!("{API_PREFIX}CONSUMER.MSG.NEXT.{stream}.{consumer}"),
            &inbox,
            None,
            body.as_bytes(),
        ) {
            self.unsubscribe(sid);
            return (Vec::new(), Err(e));
        }
        let deadline = Instant::now()
            .checked_add(wait)
            .unwrap_or_else(Instant::now);
        let mut raw = Vec::new();
        let mut end: Option<Result<(), Error>> = None;
        let res = self.collect(ctx, sid, deadline, &mut raw, on_wake, |got| {
            got.iter().filter(|m| m.status == 0).count() >= batch
                || got.iter().any(|m| m.status != 0 && m.status != 100)
        });
        self.unsubscribe(sid);
        let mut msgs = Vec::new();
        for m in raw {
            match m.status {
                0 => msgs.push(m),
                100 => {}
                404 | 408 => {
                    end.get_or_insert(Ok(()));
                    break;
                }
                503 => {
                    end.get_or_insert(Err(Error::NoResponders(format!(
                        "for consumer {consumer} of {stream}"
                    ))));
                    break;
                }
                s => {
                    end.get_or_insert(Err(Error::Status(s, m.description)));
                    break;
                }
            }
        }
        let res = match (end, res) {
            (Some(r), _) => r,
            (None, Ok(())) => Ok(()),
            // The wait passed with messages: those are the pull's.
            (None, Err(Error::Timeout(_))) if !msgs.is_empty() => Ok(()),
            (None, Err(e)) => Err(e),
        };
        (msgs, res)
    }

    /// Acknowledges a JetStream message by its reply subject; under the consumer's ack policy
    /// `all`, every message before it too.
    ///
    /// # Errors
    ///
    /// The connection's.
    pub fn ack(&mut self, ctx: &Ctx, reply: &str) -> Result<(), Error> {
        self.publish(ctx, reply, "", None, b"+ACK")
    }

    /// Acknowledges a message and waits for the server's answer: it has taken it, and those
    /// before it.
    ///
    /// # Errors
    ///
    /// No answer, or the connection's.
    pub fn ack_sync(&mut self, ctx: &Ctx, reply: &str) -> Result<(), Error> {
        let t = self.timeout();
        self.request(ctx, reply, None, b"+ACK", t).map(|_| ())
    }

    /// Publishes to a stream's subject with `hdr` (a `Nats-Msg-Id` for the stream's duplicate
    /// window), without waiting: [`wait_js`](Self::wait_js) waits for the stream's
    /// acknowledgement by the token returned. Several may be in flight.
    ///
    /// # Errors
    ///
    /// A bad subject, a message past `max_payload`, or the connection's.
    pub fn publish_js(
        &mut self,
        ctx: &Ctx,
        subject: &str,
        hdr: &Header,
        data: &[u8],
    ) -> Result<String, Error> {
        let (inbox, tok) = self.new_inbox();
        if let Err(e) = self.publish(ctx, subject, &inbox, Some(hdr), data) {
            self.forget(&tok);
            return Err(e);
        }
        Ok(tok)
    }

    /// Stops waiting for a JetStream publish's acknowledgement (fit's `PendingAck.Cancel`).
    pub fn cancel_js(&mut self, tok: &str) {
        self.forget(tok);
    }

    /// Waits for a publish's acknowledgement, `timeout` at most: no stream's subject is
    /// [`Error::NoResponders`].
    ///
    /// # Errors
    ///
    /// No answer, no stream, the API's error, or the connection's.
    pub fn wait_js(
        &mut self,
        ctx: &Ctx,
        tok: &str,
        subject: &str,
        timeout: Duration,
    ) -> Result<PubAck, Error> {
        let m = self.answer(ctx, tok, timeout, &format!("publish to {subject}"));
        self.forget(tok);
        let m = m?;
        if m.status == 503 {
            return Err(Error::NoResponders(format!(": no stream takes {subject}")));
        }
        let o = decode(&m.data)?;
        Ok(PubAck {
            stream: string(&o, "stream"),
            seq: num(&o, "seq"),
            duplicate: matches!(get(&o, "duplicate"), Some(J::Bool(true))),
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn meta() {
        let m = parse_meta("$JS.ACK.S.C.2.10.4.1700000000000000001.7").unwrap();
        assert_eq!(
            (
                m.stream.as_str(),
                m.consumer.as_str(),
                m.delivered,
                m.stream_seq,
                m.consumer_seq,
                m.pending
            ),
            ("S", "C", 2, 10, 4, 7)
        );
        assert_eq!(m.timestamp, Time::utc(1_700_000_000, 1));
        let m = parse_meta("$JS.ACK.dom.hash.S.C.1.2.3.4.5.tok").unwrap();
        assert_eq!((m.stream.as_str(), m.stream_seq), ("S", 2));
        for bad in [
            "x",
            "$JS.ACK.S.C.1.2.3.4",
            "$JS.ACK.S.C.a.2.3.4.5",
            "$JS.ACK.a.b.S.C.1.2.3.4.5",
        ] {
            assert!(parse_meta(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn answers() {
        let e = decode(
            br#"{"error":{"code":404,"err_code":10014,"description":"consumer not found"}}"#,
        )
        .unwrap_err();
        assert!(e.is_api(ERR_CONSUMER_NOT_FOUND), "{e}");
        assert!(decode(b"not json").is_err());
        let c = ConsumerConfig {
            durable: "d".to_owned(),
            ack_policy: "all".to_owned(),
            filter_subjects: vec!["a".to_owned(), "b".to_owned()],
            ..ConsumerConfig::default()
        };
        assert_eq!(
            consumer_json(&c),
            r#"{"durable_name":"d","ack_policy":"all","filter_subjects":["a","b"]}"#
        );
    }
}

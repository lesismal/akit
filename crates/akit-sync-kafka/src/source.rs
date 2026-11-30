//! The source `kafka` (fit's `synckafka.Source`): topics read, every partition of each, from the
//! offsets in the pipeline's checkpoint: no consumer group is joined or committed, so the
//! checkpoint is the only cursor. Each message goes through a codec (`raw` when none is named)
//! into records, whose key is the message's key unless the codec sets one, and whose namespace
//! is the topic unless the codec or `namespace` sets one. The position,
//! `{"offsets": {topic: {partition: next}}}`, is on the last record of each message, whose
//! records are a transaction. In a job it reads up to each partition's end as it was when the
//! job started.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use akit_config::sync::KafkaSource as Conf;
use akit_config::value::{Value as J, parse};
use akit_sync::json::append_string;
use akit_sync::{Codec, Ctx, Field, Op, Record, Run, Source, Tx, Value};

use crate::wire::{
    Client, Code, Error, FetchOptions, FetchPartition, FetchResult, KRecord, OFFSET_EARLIEST,
    OFFSET_LATEST,
};

/// How often the source looks for partitions added to its topics.
const PARTITIONS_EVERY: Duration = Duration::from_secs(60);

/// The source `kafka`.
pub struct KafkaSource {
    conf: Conf,
    client: Arc<Client>,
    codec: Arc<dyn Codec>,
    /// A message of one record keeps its codec's transaction, as one of its own (the `tidb`
    /// source's, which leaves out the changes committed before its snapshot by it).
    single_tx: bool,
}

impl std::fmt::Debug for KafkaSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KafkaSource")
            .field("topics", &self.conf.topics)
            .finish_non_exhaustive()
    }
}

/// Where the source is in a partition.
struct PartState {
    topic: String,
    partition: i32,
    next: i64,
    /// The offset a job stops at; -1 in a stream.
    end: i64,
    /// The high watermark the last fetch gave; -1 before one did.
    high: i64,
}

impl PartState {
    fn done(&self) -> bool {
        self.end >= 0 && self.next >= self.end
    }
}

fn err(e: &Error) -> String {
    e.to_string()
}

/// A key or a value as text when it is UTF-8, bytes otherwise.
fn text(b: &[u8]) -> Value {
    match std::str::from_utf8(b) {
        Ok(s) => Value::String(s.to_owned()),
        Err(_) => Value::Bytes(b.to_vec()),
    }
}

impl KafkaSource {
    pub(crate) fn new(conf: Conf, client: Arc<Client>, codec: Arc<dyn Codec>) -> KafkaSource {
        KafkaSource {
            conf,
            client,
            codec,
            single_tx: false,
        }
    }

    /// The source with a message of one record keeping its codec's transaction ID, a
    /// transaction of that one record (`first` and `last`), where fit's, and this source by
    /// default, leave such a record without one: for a source built on this one that reads the
    /// commit a codec gives (the `tidb` source, I192b).
    #[must_use]
    pub fn keep_single_tx(mut self) -> KafkaSource {
        self.single_tx = true;
        self
    }

    /// A record's key of a message's: what the codec decodes of it, when it decodes keys and
    /// gives one (fit's `KeyDecoder`, Debezium's key events), or its text.
    fn key(&self, k: &[u8]) -> Value {
        match self.codec.decode_key(k) {
            Some(Ok(v)) if !v.is_null() => v,
            _ => text(k),
        }
    }

    /// Connects and reads the topics' metadata, each of which must exist.
    ///
    /// # Errors
    ///
    /// No broker answering, or a topic missing.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let topics: Vec<&str> = self.conf.topics.iter().map(String::as_str).collect();
        test_topics(&self.client, ctx, &topics)
    }

    fn fetch_options(&self) -> FetchOptions {
        FetchOptions {
            max_wait: self.conf.max_wait(),
            partition_max_bytes: i32::try_from(self.conf.partition_max_bytes()).unwrap_or(1 << 30),
            read_committed: !self.conf.read_uncommitted,
            ..FetchOptions::default()
        }
    }

    fn namespace(&self, topic: &str) -> String {
        if self.conf.namespace.is_empty() {
            topic.to_owned()
        } else {
            self.conf.namespace.clone()
        }
    }

    /// The partitions of the topics not in `parts` yet: at the offsets of `from`, or at `start`
    /// when `fresh` (the pipeline has no checkpoint), or at their earliest.
    fn add_partitions(
        &self,
        ctx: &Ctx,
        parts: &mut Vec<PartState>,
        counts: &mut BTreeMap<String, i32>,
        from: &BTreeMap<String, BTreeMap<String, i64>>,
        fresh: bool,
    ) -> Result<(), String> {
        let mut added = Vec::new();
        let mut queries = Vec::new();
        for t in &self.conf.topics {
            let n = self
                .client
                .partitions(ctx, t)
                .map_err(|e| format!("kafka: the partitions of {t}: {e}"))?;
            let have = counts.get(t).copied().unwrap_or(0);
            for p in have..n {
                let mut ps = PartState {
                    topic: t.clone(),
                    partition: p,
                    next: -1,
                    end: -1,
                    high: -1,
                };
                match from.get(t).and_then(|m| m.get(&p.to_string())) {
                    Some(off) => ps.next = *off,
                    None => {
                        let ts = if fresh && self.conf.start_latest {
                            OFFSET_LATEST
                        } else {
                            OFFSET_EARLIEST
                        };
                        queries.push((t.clone(), p, ts));
                    }
                }
                added.push(ps);
            }
            counts.insert(t.clone(), have.max(n));
        }
        if !queries.is_empty() {
            let res = self
                .client
                .list_offsets(ctx, !self.conf.read_uncommitted, &queries)
                .map_err(|e| format!("kafka: the start offsets: {e}"))?;
            let mut it = res.into_iter();
            for ps in &mut added {
                if ps.next < 0 {
                    match it.next() {
                        Some(Ok((off, _))) => ps.next = off,
                        Some(Err(e)) => return Err(format!("kafka: the start offsets: {e}")),
                        None => return Err("kafka: the start offsets: no answer".to_owned()),
                    }
                }
            }
        }
        parts.extend(added);
        Ok(())
    }

    /// Each partition's end, for a job: its high watermark (its last stable offset, reading
    /// committed messages) now.
    fn ends(&self, ctx: &Ctx, parts: &mut [PartState]) -> Result<(), String> {
        let qs: Vec<(String, i32, i64)> = parts
            .iter()
            .map(|p| (p.topic.clone(), p.partition, OFFSET_LATEST))
            .collect();
        let res = self
            .client
            .list_offsets(ctx, !self.conf.read_uncommitted, &qs)
            .map_err(|e| format!("kafka: the end offsets: {e}"))?;
        for (p, r) in parts.iter_mut().zip(res) {
            p.end = r.map_err(|e| format!("kafka: the end offsets: {e}"))?.0;
        }
        Ok(())
    }

    /// A partition whose offset is out of its log, moved as `offset_reset` says.
    fn reset(&self, ctx: &Ctx, p: &mut PartState, fr: &FetchResult) -> Result<(), String> {
        let ts = match self.conf.offset_reset.as_str() {
            "earliest" => OFFSET_EARLIEST,
            "latest" => OFFSET_LATEST,
            _ => {
                return Err(format!(
                    "kafka: {}/{}: offset {} is not in the log (from {} to {}): its messages are gone; set offset_reset, or the checkpoint, to go on",
                    p.topic, p.partition, p.next, fr.log_start_offset, fr.high_watermark
                ));
            }
        };
        let r = self
            .client
            .list_offsets(
                ctx,
                !self.conf.read_uncommitted,
                &[(p.topic.clone(), p.partition, ts)],
            )
            .map_err(|e| format!("kafka: {}/{}: {e}", p.topic, p.partition))?;
        match r.into_iter().next() {
            Some(Ok((off, _))) => {
                p.next = off;
                Ok(())
            }
            Some(Err(e)) => Err(format!("kafka: {}/{}: {e}", p.topic, p.partition)),
            None => Err(format!("kafka: {}/{}: no answer", p.topic, p.partition)),
        }
    }

    /// A message's records.
    fn decode(&self, p: &PartState, m: &KRecord) -> Vec<Record> {
        let mut recs = Vec::new();
        match &m.value {
            None => {
                if self.conf.tombstones_skip || m.key.is_none() {
                    return recs;
                }
                let mut r = Record::default();
                r.op = Some(Op::Delete);
                recs.push(r);
            }
            Some(v) => {
                if let Err(e) = self.codec.decode(v, &mut |r| recs.push(r)) {
                    recs.clear();
                    let mut r = Record::default();
                    r.op = Some(Op::Message);
                    r.after = Value::Map(vec![
                        Field::new("value", Value::Bytes(v.clone())),
                        Field::new("error", Value::String(e)),
                    ]);
                    recs.push(r);
                }
            }
        }
        let n = recs.len();
        let tx_id = format!("{}/{}@{}", p.topic, p.partition, m.offset);
        for (i, r) in recs.iter_mut().enumerate() {
            // The message's own name, which a replay repeats (fit's `Origin`): the topic, the
            // partition, the offset and the record's place among the message's.
            r.origin = akit_sync::Origin {
                stream: p.topic.clone(),
                n: [
                    u64::try_from(p.partition).unwrap_or(0),
                    u64::try_from(m.offset).unwrap_or(0),
                    u64::try_from(i).unwrap_or(0),
                    0,
                ],
            };
            "kafka".clone_into(&mut r.source);
            r.position = None;
            if !self.conf.namespace.is_empty() || r.namespace.is_empty() {
                r.namespace = self.namespace(&p.topic);
            }
            if r.key.is_null() {
                if let Some(k) = &m.key {
                    r.key = self.key(k);
                }
            }
            if r.commit_time.is_none() {
                r.commit_time = m.time();
            }
            r.tx = if n > 1 {
                let id = if r.tx.id.is_empty() {
                    tx_id.clone()
                } else {
                    r.tx.id.clone()
                };
                Tx {
                    id,
                    first: i == 0,
                    last: i.saturating_add(1) == n,
                }
            } else if self.single_tx && !r.tx.id.is_empty() {
                Tx {
                    id: std::mem::take(&mut r.tx.id),
                    first: true,
                    last: true,
                }
            } else {
                Tx::default()
            };
        }
        recs
    }

    /// Every partition's next offset, as Go writes the position's maps: their keys sorted as
    /// text.
    fn position(&self, parts: &[PartState]) -> String {
        let mut by: BTreeMap<&str, BTreeMap<String, i64>> = BTreeMap::new();
        for p in parts {
            by.entry(p.topic.as_str())
                .or_default()
                .insert(p.partition.to_string(), p.next);
        }
        let mut b = String::from("{\"offsets\":{");
        for (i, (t, m)) in by.iter().enumerate() {
            if i > 0 {
                b.push(',');
            }
            append_string(&mut b, t);
            b.push_str(":{");
            for (j, (p, n)) in m.iter().enumerate() {
                if j > 0 {
                    b.push(',');
                }
                append_string(&mut b, p);
                b.push(':');
                b.push_str(&n.to_string());
            }
            b.push('}');
        }
        b.push_str("}}");
        b
    }

    /// Emits a partition's fetched messages as records, the position on the last record of
    /// each message.
    fn take(
        &self,
        ctx: &Ctx,
        parts: &mut [PartState],
        at: usize,
        fr: &FetchResult,
        run: &Run<'_>,
    ) -> Result<(), String> {
        if parts.get(at).is_none() {
            return Ok(());
        }
        if let Some(e) = &fr.err {
            let Some(p) = parts.get_mut(at) else {
                return Ok(());
            };
            if e.code() != Some(Code::OFFSET_OUT_OF_RANGE) {
                return Err(format!(
                    "kafka: fetch {}/{} at {}: {}",
                    p.topic,
                    p.partition,
                    p.next,
                    err(e)
                ));
            }
            return self.reset(ctx, p, fr);
        }
        for m in &fr.records {
            let Some(p) = parts.get_mut(at) else {
                return Ok(());
            };
            if m.offset < p.next {
                continue;
            }
            if p.end >= 0 && m.offset >= p.end {
                break;
            }
            let mut recs = self.decode(p, m);
            p.next = m.offset.saturating_add(1);
            let Some(last) = recs.last_mut() else {
                continue;
            };
            last.position = Some(self.position(parts));
            for r in recs {
                run.emit(r).map_err(|e| e.to_string())?;
            }
        }
        let Some(p) = parts.get_mut(at) else {
            return Ok(());
        };
        if fr.next_offset > p.next && (p.end < 0 || fr.next_offset <= p.end) {
            // Past control batches and aborted messages: nothing to emit, and read from there
            // again after a restart.
            p.next = fr.next_offset;
        }
        if p.end >= 0 && fr.high_watermark >= 0 && p.next >= fr.high_watermark && p.next < p.end {
            // The log is shorter than the end asked: a job's end read uncommitted, or messages
            // compacted away.
            p.end = p.next;
        }
        Ok(())
    }
}

/// Reads the metadata of `topics`, each of which must exist.
pub(crate) fn test_topics(client: &Client, ctx: &Ctx, topics: &[&str]) -> Result<(), String> {
    let md = client.metadata(ctx, topics).map_err(|e| e.to_string())?;
    for t in topics {
        match md.topic(t) {
            None => return Err(format!("kafka: no topic {t}")),
            Some(tm) => {
                if let Some(e) = &tm.err {
                    return Err(format!("kafka: topic {t}: {e}"));
                }
            }
        }
    }
    Ok(())
}

/// The checkpoint's offsets: `{"offsets": {topic: {partition: next}}}`, read as Go's
/// `json.Unmarshal` reads it (names in any case).
fn read_position(from: &str) -> Result<BTreeMap<String, BTreeMap<String, i64>>, String> {
    let bad = |e: &str| format!("kafka: the checkpoint {from}: {e}");
    let J::Object(top) = parse(from).map_err(|e| bad(&e.to_string()))? else {
        return Err(bad("not an object"));
    };
    let mut out = BTreeMap::new();
    for (k, v) in top {
        if !k.eq_ignore_ascii_case("offsets") {
            continue;
        }
        match v {
            J::Null => {}
            J::Object(ts) => {
                for (t, ps) in ts {
                    let mut m = BTreeMap::new();
                    match ps {
                        J::Null => {}
                        J::Object(ps) => {
                            for (p, n) in ps {
                                let n = match n {
                                    J::Number(n) => n
                                        .parse::<i64>()
                                        .map_err(|_| bad("an offset that is not an integer"))?,
                                    _ => return Err(bad("an offset that is not a number")),
                                };
                                m.insert(p, n);
                            }
                        }
                        _ => return Err(bad("a topic's offsets that are not an object")),
                    }
                    out.insert(t, m);
                }
            }
            _ => return Err(bad("offsets is not an object")),
        }
    }
    Ok(out)
}

impl Source for KafkaSource {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let from = match &run.from {
            Some(f) => read_position(f)?,
            None => BTreeMap::new(),
        };
        let mut parts = Vec::new();
        let mut counts = BTreeMap::new();
        self.add_partitions(ctx, &mut parts, &mut counts, &from, run.from.is_none())?;
        if run.once {
            self.ends(ctx, &mut parts)?;
        }
        let mut checked = Instant::now();
        loop {
            if !run.once && checked.elapsed() >= PARTITIONS_EVERY {
                self.add_partitions(ctx, &mut parts, &mut counts, &BTreeMap::new(), false)?;
                checked = Instant::now();
            }
            let (idx, fps): (Vec<usize>, Vec<FetchPartition>) = parts
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.done())
                .map(|(i, p)| {
                    (
                        i,
                        FetchPartition {
                            topic: p.topic.clone(),
                            partition: p.partition,
                            offset: p.next,
                        },
                    )
                })
                .unzip();
            if idx.is_empty() {
                return Ok(());
            }
            let res = self.client.fetch(ctx, self.fetch_options(), &fps);
            if ctx.is_done() {
                return Err(akit_sync::Stopped.to_string());
            }
            let res = res.map_err(|e| e.to_string())?;
            for (&i, fr) in idx.iter().zip(&res) {
                if fr.err.is_none()
                    && fr.high_watermark >= 0
                    && let Some(p) = parts.get_mut(i)
                {
                    p.high = fr.high_watermark;
                }
                self.take(ctx, &mut parts, i, fr, run)?;
            }
            // How many offsets the partitions are behind their high watermarks, as the last
            // fetches gave them (fit's `lag`).
            let lag = parts
                .iter()
                .filter(|p| p.high >= 0)
                .map(|p| p.high.saturating_sub(p.next).max(0))
                .fold(0i64, i64::saturating_add);
            run.report_lag(lag, akit_sync::LAG_OFFSETS);
        }
    }
}

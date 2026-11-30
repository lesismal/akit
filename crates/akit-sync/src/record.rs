//! The record (fit's `sync/record.go`): what a source reads, transforms change and sinks write,
//! one row, document, line or message, as one model for every connector.

use std::fmt;
use std::sync::Arc;

use crate::value::{Time, Value};

/// What a record says happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// A row, document or line added: `after` holds it.
    Insert,
    /// One changed: `before` holds it as it was, when the source has that, and `after` as it is.
    Update,
    /// One removed: `key` names it, and `before` holds it, when the source has that.
    Delete,
    /// A change to a schema, reported: `after` holds what the source says of it.
    Ddl,
    /// A record with no row behind it: a log line, a queue's message, a dead letter.
    Message,
}

const OPS: [(Op, &str); 5] = [
    (Op::Insert, "insert"),
    (Op::Update, "update"),
    (Op::Delete, "delete"),
    (Op::Ddl, "ddl"),
    (Op::Message, "message"),
];

impl Op {
    /// The operation's name: `insert`.
    #[must_use]
    pub fn name(self) -> &'static str {
        OPS.iter().find(|(o, _)| *o == self).map_or("", |(_, n)| n)
    }

    /// The operation named `s`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Op> {
        OPS.iter().find(|(_, n)| *n == s).map(|(o, _)| *o)
    }
}

impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The source transaction a record belongs to. Records of one transaction come one after the
/// other; the checkpoint never falls inside one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tx {
    /// The transaction's ID, as the source names it; empty for a record that is a transaction
    /// of its own.
    pub id: String,
    /// The record is the transaction's first.
    pub first: bool,
    /// The record is the transaction's last.
    pub last: bool,
}

impl Tx {
    fn is_empty(&self) -> bool {
        self.id.is_empty() && !self.first && !self.last
    }
}

/// A record.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Record {
    /// The name of the source module that read it.
    pub source: String,
    /// What it belongs to: `db.table`, an index, a collection, a file, a topic.
    pub namespace: String,
    /// What happened; `None` when the record does not say.
    pub op: Option<Op>,
    /// What identifies the row across records; null when there is none.
    pub key: Value,
    /// The row as it was; null when the record has none.
    pub before: Value,
    /// The row as it is; null when the record has none.
    pub after: Value,
    /// When the source committed it; `None` when unknown.
    pub commit_time: Option<Time>,
    /// The transaction it belongs to.
    pub tx: Tx,
    /// Where the source is once this record is read, as JSON, which the checkpoint keeps; `None`
    /// on records the source cannot resume after.
    pub position: Option<String>,
    /// What names the record in its source, the same each time the source reads it again, for
    /// sinks that drop a record written twice by its ID ([`record_ids`](crate::record_ids));
    /// unset when the source has no such name for it.
    pub origin: crate::Origin,
    /// The pipeline the record goes through, set before it reaches a sink.
    pub(crate) pipeline: Option<Arc<str>>,
    /// The lineage of the pipeline's checkpoint the record was read in, set with `pipeline`.
    pub(crate) lineage: Option<Arc<str>>,
    /// The record's place among those the transforms made of its source record, set by the
    /// pipeline when they made several, so that records sharing an origin have IDs of their own.
    pub(crate) sub: u32,
    /// A position-only record ([`Run::emit_position`](crate::Run::emit_position)): it carries
    /// only its position, which the checkpoint moves to once the records before it are
    /// acknowledged, and no transform or sink sees it.
    pub(crate) pos_only: bool,
}

/// What a record is reckoned to take besides its strings and values.
pub(crate) const RECORD_OVERHEAD: usize = 160;

impl Record {
    /// Whether the source can resume after it: it ends a transaction, or has none.
    #[must_use]
    pub fn boundary(&self) -> bool {
        self.tx.id.is_empty() || self.tx.last
    }

    /// The pipeline the record goes through; `None` before it reaches a sink.
    #[must_use]
    pub fn pipeline(&self) -> Option<&str> {
        self.pipeline.as_deref()
    }

    /// The lineage of the pipeline's checkpoint the record was read in (fit's
    /// `Record.Lineage`, its I191): a sink that names what it writes by the record's position
    /// adds it, so that the same records read again after a new job from the source's start
    /// are not taken for those written before. `None` before the record reaches a sink, and
    /// for a checkpoint saved before lineages.
    #[must_use]
    pub fn lineage(&self) -> Option<&str> {
        self.lineage.as_deref()
    }

    /// Sets the record's [`lineage`](Record::lineage), as the pipeline does before a sink sees
    /// it; for the tests of a sink that names what it writes by it.
    pub fn set_lineage(&mut self, lineage: Option<&str>) {
        self.lineage = lineage.map(Arc::from);
    }

    /// The record for a transform to change: `r` itself when nothing else holds it (a transform
    /// before made it), a copy otherwise, so that the source's record stays as it was read and a
    /// chain of transforms copies it once (fit's `Record.Own`).
    #[must_use]
    pub fn own(r: Arc<Record>) -> Record {
        Arc::try_unwrap(r).unwrap_or_else(|r| (*r).clone())
    }

    /// The memory the record is reckoned to take, as the queue and the batches bound it (fit's
    /// `Record.Size`).
    #[must_use]
    pub fn size(&self) -> usize {
        RECORD_OVERHEAD
            .saturating_add(self.source.len())
            .saturating_add(self.namespace.len())
            .saturating_add(self.tx.id.len())
            .saturating_add(self.position.as_ref().map_or(0, String::len))
            .saturating_add(self.origin.stream.len())
            .saturating_add(self.key.size())
            .saturating_add(self.before.size())
            .saturating_add(self.after.size())
    }

    pub(crate) fn tx_is_empty(&self) -> bool {
        self.tx.is_empty()
    }
}

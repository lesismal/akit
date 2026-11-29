//! The typed values of a record (fit's `sync/value.go`): null, bool, int, uint, float, decimal as
//! text, string, bytes, time with its offset, date, JSON, array and map, a map keeping its fields'
//! order as a row keeps its columns'. No connector's types leak into another.

use std::fmt;

/// The kind of a [`Value`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `null`.
    Null,
    /// `bool`.
    Bool,
    /// `int`, a signed 64-bit integer.
    Int,
    /// `uint`, an unsigned 64-bit integer.
    Uint,
    /// `float`, a 64-bit float.
    Float,
    /// `decimal`, an exact decimal number held as its text.
    Decimal,
    /// `string`.
    String,
    /// `bytes`.
    Bytes,
    /// `time`, an instant with the offset it was written with.
    Time,
    /// `date`, a calendar date.
    Date,
    /// `json`, a JSON document held as its text.
    Json,
    /// `array`.
    Array,
    /// `map`, its fields in order.
    Map,
}

/// The kinds' names, as the canonical JSON writes them.
pub(crate) const KIND_NAMES: [&str; 13] = [
    "null", "bool", "int", "uint", "float", "decimal", "string", "bytes", "time", "date", "json",
    "array", "map",
];

impl Kind {
    /// The kind's name: `int`, `map`.
    #[must_use]
    pub fn name(self) -> &'static str {
        KIND_NAMES.get(self as usize).copied().unwrap_or("unknown")
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// An instant, with the offset from UTC it was written with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Time {
    /// Seconds since 1970-01-01T00:00:00Z.
    pub secs: i64,
    /// Nanoseconds past them, below 1e9.
    pub nanos: u32,
    /// Seconds east of UTC.
    pub offset: i32,
}

impl Time {
    /// The instant `secs` and `nanos` after the epoch, in UTC; `nanos` past a second carries
    /// into `secs`.
    #[must_use]
    pub fn utc(secs: i64, nanos: u32) -> Time {
        Time {
            secs: secs.saturating_add(i64::from(nanos / 1_000_000_000)),
            nanos: nanos % 1_000_000_000,
            offset: 0,
        }
    }

    /// Now, in UTC.
    #[must_use]
    pub fn now() -> Time {
        let s = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        Time::utc(
            i64::try_from(s.as_secs()).unwrap_or(i64::MAX),
            s.subsec_nanos(),
        )
    }
}

/// A calendar date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Date {
    /// The year.
    pub year: i64,
    /// The month, 1 to 12.
    pub month: u32,
    /// The day, 1 to 31.
    pub day: u32,
}

impl Date {
    /// The date of `year`, `month` (1 to 12) and `day`, a day past the month's end carrying into
    /// the next months, as Go's `time.Date` normalizes it.
    #[must_use]
    pub fn new(year: i64, month: u32, day: u32) -> Date {
        let year = akit_observe::time::clamp(year);
        let first = akit_observe::time::days_from_civil(year, month.clamp(1, 12), 1);
        let (year, month, day) =
            akit_observe::time::civil(first.saturating_add(i64::from(day)).saturating_sub(1));
        Date { year, month, day }
    }
}

/// A named value of a map.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Field {
    /// The field's name.
    pub name: String,
    /// Its value.
    pub value: Value,
}

impl Field {
    /// The field `name` of `value`.
    #[must_use]
    pub fn new(name: impl Into<String>, value: Value) -> Field {
        Field {
            name: name.into(),
            value,
        }
    }
}

/// A typed value of a record: a column, a field, a key. The default is null.
#[derive(Debug, Clone, Default)]
pub enum Value {
    /// null.
    #[default]
    Null,
    /// A boolean.
    Bool(bool),
    /// A signed integer.
    Int(i64),
    /// An unsigned integer.
    Uint(u64),
    /// A float.
    Float(f64),
    /// An exact decimal number, as its text: `-12.3400`.
    Decimal(String),
    /// A string.
    String(String),
    /// Bytes.
    Bytes(Vec<u8>),
    /// An instant with its offset.
    Time(Time),
    /// A calendar date.
    Date(Date),
    /// A JSON document, as its text.
    Json(String),
    /// An array.
    Array(Vec<Value>),
    /// A map, its fields in order.
    Map(Vec<Field>),
}

impl PartialEq for Value {
    /// The same value of the same kind; floats by their bits, times as the same instant with the
    /// same offset (fit's `Value.Equal`).
    fn eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Uint(a), Value::Uint(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a.to_bits() == b.to_bits(),
            (Value::Decimal(a), Value::Decimal(b))
            | (Value::String(a), Value::String(b))
            | (Value::Json(a), Value::Json(b)) => a == b,
            (Value::Bytes(a), Value::Bytes(b)) => a == b,
            (Value::Time(a), Value::Time(b)) => a == b,
            (Value::Date(a), Value::Date(b)) => a == b,
            (Value::Array(a), Value::Array(b)) => a == b,
            (Value::Map(a), Value::Map(b)) => a == b,
            _ => false,
        }
    }
}

/// What a value is reckoned to take besides its text and its elements.
const VALUE_OVERHEAD: usize = 32;

impl Value {
    /// A map of `fields`, in their order.
    #[must_use]
    pub fn map(fields: Vec<Field>) -> Value {
        Value::Map(fields)
    }

    /// The value's kind.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Value::Null => Kind::Null,
            Value::Bool(_) => Kind::Bool,
            Value::Int(_) => Kind::Int,
            Value::Uint(_) => Kind::Uint,
            Value::Float(_) => Kind::Float,
            Value::Decimal(_) => Kind::Decimal,
            Value::String(_) => Kind::String,
            Value::Bytes(_) => Kind::Bytes,
            Value::Time(_) => Kind::Time,
            Value::Date(_) => Kind::Date,
            Value::Json(_) => Kind::Json,
            Value::Array(_) => Kind::Array,
            Value::Map(_) => Kind::Map,
        }
    }

    /// Whether the value is null.
    #[must_use]
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// A bool's value; false for another kind.
    #[must_use]
    pub fn as_bool(&self) -> bool {
        matches!(self, Value::Bool(true))
    }

    /// An int's value; 0 for another kind.
    #[must_use]
    pub fn as_int(&self) -> i64 {
        match self {
            Value::Int(i) => *i,
            _ => 0,
        }
    }

    /// A uint's value; 0 for another kind.
    #[must_use]
    pub fn as_uint(&self) -> u64 {
        match self {
            Value::Uint(u) => *u,
            _ => 0,
        }
    }

    /// A float's value; 0 for another kind.
    #[must_use]
    pub fn as_float(&self) -> f64 {
        match self {
            Value::Float(f) => *f,
            _ => 0.0,
        }
    }

    /// The text of a decimal, a string or JSON, or bytes as text where they are UTF-8; "" for
    /// another kind.
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Value::Decimal(s) | Value::String(s) | Value::Json(s) => s,
            Value::Bytes(b) => std::str::from_utf8(b).unwrap_or_default(),
            _ => "",
        }
    }

    /// An array's elements; none for another kind.
    #[must_use]
    pub fn elems(&self) -> &[Value] {
        match self {
            Value::Array(a) => a,
            _ => &[],
        }
    }

    /// A map's fields, in order; none for another kind.
    #[must_use]
    pub fn fields(&self) -> &[Field] {
        match self {
            Value::Map(f) => f,
            _ => &[],
        }
    }

    /// The map field named `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.fields()
            .iter()
            .find(|f| f.name == name)
            .map(|f| &f.value)
    }

    /// The memory the value is reckoned to take, as the queue and the batches bound it (fit's
    /// `Value.size`).
    #[must_use]
    pub fn size(&self) -> usize {
        let text = match self {
            Value::Decimal(s) | Value::String(s) | Value::Json(s) => s.len(),
            Value::Bytes(b) => b.len(),
            _ => 0,
        };
        let mut n = VALUE_OVERHEAD.saturating_add(text);
        for e in self.elems() {
            n = n.saturating_add(e.size());
        }
        for f in self.fields() {
            n = n
                .saturating_add(f.name.len())
                .saturating_add(f.value.size());
        }
        n
    }
}

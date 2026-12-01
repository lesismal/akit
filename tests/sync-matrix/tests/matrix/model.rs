//! The load (fit's `mxModel`): rows `id`, `v` (text with quotes, a backslash and non-ASCII), `n`
//! (a nullable bigint, NULL one row in five) and `ver` (the load's count of changes), changed by
//! inserts, updates, deletes and key changes, in transactions of one change or two to four.

use std::collections::{BTreeMap, HashMap};

/// A row of the matrix's table, but its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) v: String,
    pub(crate) n: Option<i64>,
    pub(crate) ver: i64,
}

/// A row as every reader renders it: `id|v|n|ver`, a null `n` as `~` (fit's `mxLine`).
pub(crate) fn line(id: i64, v: &str, n: Option<i64>, ver: i64) -> String {
    let n = n.map_or_else(|| "~".to_owned(), |n| n.to_string());
    format!("{id}|{v}|{n}|{ver}")
}

/// A table's rows by id, as lines.
pub(crate) type State = BTreeMap<i64, String>;

/// What a change does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// An insert of `id`.
    Insert,
    /// An update of `id`.
    Update,
    /// A delete of `id`; only the row's `ver` is set, the load's count when it was made.
    Delete,
    /// `id` changed to `to`, its `ver` updated.
    Rekey,
}

/// One change of the load.
#[derive(Clone, Debug)]
pub(crate) struct Op {
    pub(crate) kind: Kind,
    pub(crate) id: i64,
    pub(crate) to: i64,
    pub(crate) row: Row,
}

/// A small generator of the test's own (splitmix64), seeded and logged, so that a failing run
/// can be told by its seed.
pub(crate) struct Rnd(u64);

impl Rnd {
    pub(crate) fn new(seed: u64, stream: u64) -> Rnd {
        Rnd(seed ^ stream.wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number in `0..n`.
    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// The load's rows and the changes that made them (fit's `mxModel`).
pub(crate) struct Model {
    rnd: Rnd,
    pub(crate) rows: HashMap<i64, Row>,
    live: Vec<i64>,
    at: HashMap<i64, usize>,
    next: i64,
    ver: i64,
}

impl Model {
    pub(crate) fn new(seed: u64) -> Model {
        Model {
            rnd: Rnd::new(seed, 192),
            rows: HashMap::new(),
            live: Vec::new(),
            at: HashMap::new(),
            next: 0,
            ver: 0,
        }
    }

    fn row(&mut self) -> Row {
        self.ver += 1;
        let n = (self.ver % 5 != 0).then(|| self.ver * 7 - 300);
        Row {
            v: format!("v{} é'\"\\{}", self.ver, self.rnd.below(1000)),
            n,
            ver: self.ver,
        }
    }

    fn add(&mut self, id: i64, r: Row) {
        self.rows.insert(id, r);
        self.at.insert(id, self.live.len());
        self.live.push(id);
    }

    fn remove(&mut self, id: i64) {
        let Some(i) = self.at.remove(&id) else { return };
        let last = self.live.pop().unwrap_or(id);
        if last != id {
            self.live[i] = last;
            self.at.insert(last, i);
        }
        self.rows.remove(&id);
    }

    /// An insert of a new id.
    pub(crate) fn insert(&mut self) -> Op {
        let id = self.next;
        self.next += 1;
        let r = self.row();
        self.add(id, r.clone());
        Op {
            kind: Kind::Insert,
            id,
            to: 0,
            row: r,
        }
    }

    /// A transaction of one change, or of two to four when `multi`; key changes only when
    /// `rekey` (fit's `tx`).
    pub(crate) fn tx(&mut self, multi: bool, rekey: bool) -> Vec<Op> {
        let mut n = 1;
        if multi && self.rnd.below(4) == 0 {
            n = 2 + self.rnd.below(3);
        }
        let mut ops = Vec::new();
        for _ in 0..n {
            let k = self.rnd.below(10);
            if self.live.len() < 20 || k < 3 {
                ops.push(self.insert());
                continue;
            }
            let id = self.live[self.rnd.below(self.live.len())];
            if k < 7 || (k == 9 && !rekey) {
                let r = self.row();
                self.rows.insert(id, r.clone());
                ops.push(Op {
                    kind: Kind::Update,
                    id,
                    to: 0,
                    row: r,
                });
            } else if k < 9 {
                self.remove(id);
                self.ver += 1;
                ops.push(Op {
                    kind: Kind::Delete,
                    id,
                    to: 0,
                    row: Row {
                        v: String::new(),
                        n: None,
                        ver: self.ver,
                    },
                });
            } else {
                let mut r = self.rows.get(&id).cloned().unwrap_or(Row {
                    v: String::new(),
                    n: None,
                    ver: 0,
                });
                self.remove(id);
                let to = self.next;
                self.next += 1;
                self.ver += 1;
                r.ver = self.ver;
                self.add(to, r.clone());
                ops.push(Op {
                    kind: Kind::Rekey,
                    id,
                    to,
                    row: r,
                });
            }
        }
        ops
    }

    pub(crate) fn state(&self) -> State {
        self.rows
            .iter()
            .map(|(id, r)| (*id, line(*id, &r.v, r.n, r.ver)))
            .collect()
    }
}

/// How `got` differs from `want`, empty when it does not (fit's `mxDiff`).
pub(crate) fn diff(want: &State, got: &State) -> String {
    let (mut missing, mut extra, mut differ) = (Vec::new(), Vec::new(), Vec::new());
    for (id, w) in want {
        match got.get(id) {
            None => missing.push(w.clone()),
            Some(g) if g != w => differ.push(format!("{g} (want {w})")),
            Some(_) => {}
        }
    }
    for (id, g) in got {
        if !want.contains_key(id) {
            extra.push(g.clone());
        }
    }
    if missing.is_empty() && extra.is_empty() && differ.is_empty() {
        return String::new();
    }
    let few = |mut s: Vec<String>| {
        s.sort();
        if s.len() > 5 {
            s.truncate(5);
            s.push("...".into());
        }
        s.join(", ")
    };
    format!(
        "{} rows of {}: {} missing [{}], {} extra [{}], {} different [{}]",
        got.len(),
        want.len(),
        missing.len(),
        few(missing),
        extra.len(),
        few(extra),
        differ.len(),
        few(differ)
    )
}

/// Parses lines of `id|v|n|ver`.
pub(crate) fn lines<I: IntoIterator<Item = String>>(ls: I) -> State {
    let mut s = State::new();
    for l in ls {
        let id = l
            .split('|')
            .next()
            .and_then(|i| i.parse::<i64>().ok())
            .unwrap_or_else(|| panic!("a row {l:?}"));
        s.insert(id, l);
    }
    s
}

/// A row's line from a JSON object of `id` (or `_id`), `v`, `n` and `ver` (fit's `mxJSON`): the id
/// and the line, or -1 and what is wrong.
pub(crate) fn json_line(doc: &str) -> (i64, String) {
    let Ok(v) = akit_config::value::parse(doc) else {
        return (-1, format!("malformed: {doc}"));
    };
    let num = |k: &str| -> Option<i64> {
        match v.get(k) {
            Some(akit_config::value::Value::Number(n)) => n.parse::<i64>().ok(),
            Some(akit_config::value::Value::String(s)) => s.parse::<i64>().ok(),
            _ => None,
        }
    };
    let id = num("id").or_else(|| num("_id"));
    let ver = num("ver");
    let s = match v.get("v") {
        Some(akit_config::value::Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    let (Some(id), Some(ver), Some(s)) = (id, ver, s) else {
        return (-1, format!("malformed: {doc}"));
    };
    let n = match v.get("n") {
        None | Some(akit_config::value::Value::Null) => None,
        Some(_) => match num("n") {
            Some(n) => Some(n),
            None => return (-1, format!("malformed: {doc}")),
        },
    };
    (id, line(id, &s, n, ver))
}

#[test]
fn model_keeps_its_rows() {
    let mut m = Model::new(7);
    for _ in 0..50 {
        m.insert();
    }
    let mut kinds = [0usize; 4];
    for _ in 0..500 {
        for op in m.tx(true, true) {
            kinds[op.kind as usize] += 1;
        }
    }
    assert!(kinds.iter().all(|k| *k > 0), "{kinds:?}");
    assert_eq!(m.rows.len(), m.live.len());
    for (i, id) in m.live.iter().enumerate() {
        assert_eq!(m.at[id], i);
    }
    let want = m.state();
    assert!(diff(&want, &want).is_empty());
    let mut got = want.clone();
    got.remove(&m.live[0]);
    assert!(diff(&want, &got).contains("1 missing"));
    assert_eq!(
        json_line(r#"{"_id": 3, "v": "a|b", "n": null, "ver": "9"}"#),
        (3, "3|a|b|~|9".into())
    );
    assert_eq!(
        json_line(r#"{"id": 3, "v": "x", "n": -2, "ver": 9}"#).1,
        "3|x|-2|9"
    );
    assert_eq!(json_line(r#"{"id": 3, "ver": 9}"#).0, -1);
}

//! The dispatcher's records through the transforms, one transform at a time (fit's
//! `sync/stages.go`, its decision 1 of I165): a [`Transform`] record by record, a
//! [`BatchTransform`] with every record at once; what each source record becomes stays in the
//! source's order, and a failure is the source record's, at the first transform that failed it.

use std::sync::Arc;

use crate::connector::{BatchTransform, Transform};
use crate::record::Record;

/// What the dispatcher's records became.
#[derive(Debug, Default)]
pub(crate) struct Staged {
    /// What each source record became, in order: its index in the batch, and a record.
    pub(crate) outs: Vec<(usize, Arc<Record>)>,
    /// Each source record's failure: the transform's index and the error.
    pub(crate) errs: Vec<Option<(usize, String)>>,
}

impl Staged {
    fn fail(&mut self, src: usize, t: usize, err: String) {
        if let Some(e @ None) = self.errs.get_mut(src) {
            *e = Some((t, err));
        }
    }
}

/// Puts `batch` through `ts`, in order.
pub(crate) fn run(ts: &mut [Box<dyn Transform>], batch: Vec<Arc<Record>>) -> Staged {
    let mut st = Staged {
        errs: vec![None; batch.len()],
        outs: batch.into_iter().enumerate().collect(),
    };
    for (t, tr) in ts.iter_mut().enumerate() {
        if st.outs.is_empty() {
            break;
        }
        let outs = std::mem::take(&mut st.outs);
        st.outs = match tr.as_batch() {
            Some(bt) => apply_batch(&mut st, t, bt, outs),
            None => apply(&mut st, t, tr.as_mut(), outs),
        };
    }
    st
}

/// `outs` through `tr`, record by record; a record that fails drops what its source record
/// became at this transform.
fn apply(
    st: &mut Staged,
    t: usize,
    tr: &mut dyn Transform,
    outs: Vec<(usize, Arc<Record>)>,
) -> Vec<(usize, Arc<Record>)> {
    let mut next: Vec<(usize, Arc<Record>)> = Vec::with_capacity(outs.len());
    // The source record whose outputs are being made, where they start in `next`, and whether
    // it failed here.
    let mut cur: Option<(usize, usize, bool)> = None;
    for (src, r) in outs {
        match cur {
            Some((s, _, true)) if s == src => continue,
            Some((s, _, _)) if s == src => {}
            _ => cur = Some((src, next.len(), false)),
        }
        let mut made = Vec::new();
        let res = tr.apply(r, &mut |o| made.push(o));
        match res {
            Ok(()) => next.extend(made.into_iter().map(|o| (src, o))),
            Err(e) => {
                if let Some((_, start, failed)) = &mut cur {
                    next.truncate(*start);
                    *failed = true;
                }
                st.fail(src, t, e);
            }
        }
    }
    next
}

/// `outs` through `bt` at once.
fn apply_batch(
    st: &mut Staged,
    t: usize,
    bt: &mut dyn BatchTransform,
    outs: Vec<(usize, Arc<Record>)>,
) -> Vec<(usize, Arc<Record>)> {
    let srcs: Vec<usize> = outs.iter().map(|(s, _)| *s).collect();
    let input: Vec<Arc<Record>> = outs.into_iter().map(|(_, r)| r).collect();
    let mut next: Vec<(usize, Arc<Record>)> = Vec::with_capacity(input.len());
    let mut failed_now = vec![false; st.errs.len()];
    let mut fails: Vec<(usize, String)> = Vec::new();
    let mut last = 0usize;
    let bad = std::cell::Cell::new(false);
    let res = bt.apply_batch(
        &input,
        &mut |i, o| match srcs.get(i) {
            Some(src) if i >= last => {
                last = i;
                next.push((*src, o));
            }
            _ => bad.set(true),
        },
        &mut |i, e| match srcs.get(i) {
            Some(src) => fails.push((*src, e)),
            None => bad.set(true),
        },
    );
    drop(input);
    let res = match res {
        Ok(()) if bad.get() => Err("a batch transform emitted records out of order".to_owned()),
        r => r,
    };
    if let Err(e) = res {
        let e = format!("in a batch of {} records: {e}", srcs.len());
        for src in srcs {
            st.fail(src, t, e.clone());
        }
        return Vec::new();
    }
    for (src, e) in fails {
        if let Some(f) = failed_now.get_mut(src) {
            *f = true;
        }
        st.fail(src, t, e);
    }
    // What the records it failed made before failing is dropped.
    next.retain(|(src, _)| !failed_now.get(*src).copied().unwrap_or(false));
    next
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// Splits a record whose namespace is `split`, fails one whose namespace is `fail`.
    struct Each;

    impl Transform for Each {
        fn apply(
            &mut self,
            r: Arc<Record>,
            emit: &mut dyn FnMut(Arc<Record>),
        ) -> Result<(), String> {
            match r.namespace.as_str() {
                "fail" => Err("failed".into()),
                "split" => {
                    emit(Arc::clone(&r));
                    emit(r);
                    Ok(())
                }
                _ => {
                    emit(r);
                    Ok(())
                }
            }
        }
    }

    /// A batch transform that does what its input's namespaces say: `fail` fails the record,
    /// `back` emits out of order, `all` fails the batch.
    struct Batch;

    impl Transform for Batch {
        fn apply(&mut self, _: Arc<Record>, _: &mut dyn FnMut(Arc<Record>)) -> Result<(), String> {
            Err("not by record".into())
        }

        fn as_batch(&mut self) -> Option<&mut dyn BatchTransform> {
            Some(self)
        }
    }

    impl BatchTransform for Batch {
        fn apply_batch(
            &mut self,
            input: &[Arc<Record>],
            emit: &mut dyn FnMut(usize, Arc<Record>),
            fail: &mut dyn FnMut(usize, String),
        ) -> Result<(), String> {
            for (i, r) in input.iter().enumerate() {
                match r.namespace.as_str() {
                    "all" => return Err("the call failed".into()),
                    "back" => {
                        emit(i, Arc::clone(r));
                        emit(0, Arc::clone(r));
                    }
                    "bfail" => {
                        emit(i, Arc::clone(r));
                        fail(i, "refused".into());
                    }
                    _ => emit(i, Arc::clone(r)),
                }
            }
            Ok(())
        }
    }

    fn recs(ns: &[&str]) -> Vec<Arc<Record>> {
        ns.iter()
            .map(|n| {
                Arc::new(Record {
                    namespace: (*n).to_owned(),
                    ..Record::default()
                })
            })
            .collect()
    }

    fn shape(st: &Staged) -> (Vec<usize>, Vec<Option<usize>>) {
        (
            st.outs.iter().map(|(s, _)| *s).collect(),
            st.errs
                .iter()
                .map(|e| e.as_ref().map(|(t, _)| *t))
                .collect(),
        )
    }

    #[test]
    fn records_go_through_each_transform_in_order() {
        let mut ts: Vec<Box<dyn Transform>> = vec![Box::new(Each), Box::new(Batch)];
        let st = run(&mut ts, recs(&["a", "split", "fail", "bfail", "b"]));
        assert_eq!(
            shape(&st),
            (vec![0, 1, 1, 4], vec![None, None, Some(0), Some(1), None])
        );
        assert_eq!(st.errs[3].as_ref().unwrap().1, "refused");
        // A batch transform's error fails every record it had; one out of order too.
        let st = run(&mut ts, recs(&["a", "fail", "all"]));
        assert_eq!(shape(&st), (vec![], vec![Some(1), Some(0), Some(1)]));
        assert_eq!(
            st.errs[0].as_ref().unwrap().1,
            "in a batch of 2 records: the call failed"
        );
        let st = run(&mut ts, recs(&["a", "back"]));
        assert!(
            st.errs[1]
                .as_ref()
                .unwrap()
                .1
                .contains("emitted records out of order")
        );
        // No transforms: the records as they came.
        let st = run(&mut [], recs(&["a", "b"]));
        assert_eq!(shape(&st), (vec![0, 1], vec![None, None]));
    }
}

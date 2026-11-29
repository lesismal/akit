//! The sync modules a WASM plugin makes (fit's `plugin/wasm/syncmodules.go`): the transform, the
//! codec, the source and the sink `wasm`.

use std::sync::Arc;

use akit_config::sync as conf;

use super::host::Call;
use super::pool::{Opts, SyncPool, compile, exports, read_plugin};
use super::{
    EXPORT_DECODE, EXPORT_ENCODE, EXPORT_POLL, EXPORT_TRANSFORM, EXPORT_WRITE, MAX_FIELD,
    SYNC_CAUGHT_UP, SYNC_OK,
};
use crate::connector::{
    BatchTransform, Codec, Ctx, Run, Sink, Source, Stopped, Transform, WriteError,
};
use crate::record::{Record, Tx};

/// The transform `wasm` (fit's `SyncTransform`): runs a plugin that exports
/// `akit_sync_transform` over the records, a batch at a time, split into calls of
/// `batch_records` run on the instances at once; a call that fails fails each of its records.
#[derive(Debug)]
pub struct WasmTransform {
    pool: SyncPool,
    batch_records: usize,
}

impl WasmTransform {
    /// Loads the plugin `c` names and starts its instances: blocks while they start, off the
    /// I/O threads.
    ///
    /// # Errors
    ///
    /// The plugin cannot be read, compiled or started, or does not export
    /// `akit_sync_transform`.
    pub fn new(c: &conf::WasmTransform) -> Result<WasmTransform, String> {
        let mut o = Opts::new(&c.path, &c.config, EXPORT_TRANSFORM);
        o.instances = c.instances();
        o.timeout = c.timeout();
        o.max_memory = c.max_memory_bytes();
        o.max_output = c.max_output_bytes();
        Ok(WasmTransform {
            pool: SyncPool::start(&o)?,
            batch_records: c.batch_records().max(1),
        })
    }

    /// The form the plugin took.
    #[must_use]
    pub fn form(&self) -> u32 {
        self.pool.form
    }
}

impl Transform for WasmTransform {
    fn apply(&mut self, r: Arc<Record>, emit: &mut dyn FnMut(Arc<Record>)) -> Result<(), String> {
        let mut failed = None;
        self.apply_batch(&[r], &mut |_, o| emit(o), &mut |_, e| failed = Some(e))?;
        failed.map_or(Ok(()), Err)
    }

    fn as_batch(&mut self) -> Option<&mut dyn BatchTransform> {
        Some(self)
    }
}

impl BatchTransform for WasmTransform {
    fn apply_batch(
        &mut self,
        input: &[Arc<Record>],
        emit: &mut dyn FnMut(usize, Arc<Record>),
        fail: &mut dyn FnMut(usize, String),
    ) -> Result<(), String> {
        let size = self.batch_records;
        let parts: Vec<&[Arc<Record>]> = input.chunks(size).collect();
        // Each part's call, or why its batch cannot be written (every record of it fails).
        let mut prepared: Vec<Result<Call, String>> = parts
            .iter()
            .map(|part| {
                let mut call = Call::default();
                self.pool.set_batch(&mut call, part).map(|()| call)
            })
            .collect();
        let runnable: Vec<Call> = prepared
            .iter_mut()
            .filter_map(|p| p.as_mut().ok().map(std::mem::take))
            .collect();
        let mut outcomes = self.pool.run_many(runnable, None).into_iter();
        for (j, (part, prep)) in parts.iter().zip(prepared).enumerate() {
            let base = j.saturating_mul(size);
            let done = prep.and_then(|_| match outcomes.next() {
                None => Err("the call was lost".to_owned()),
                Some((Err(e), _)) => Err(e),
                Some((Ok(s), call)) if s != SYNC_OK => Err(call.failure(s)),
                Some((Ok(_), call)) => Ok(call),
            });
            match done {
                Err(e) => {
                    for i in 0..part.len() {
                        fail(base.saturating_add(i), e.clone());
                    }
                }
                Ok(call) => {
                    for (i, msg) in call.fails {
                        fail(base.saturating_add(i), msg);
                    }
                    for (i, rec) in call.outs {
                        emit(base.saturating_add(i), Arc::new(rec));
                    }
                }
            }
        }
        Ok(())
    }
}

/// The codec `wasm` (fit's `SyncCodec`): a plugin that exports `akit_sync_decode`, turning bytes
/// into records, `akit_sync_encode`, turning records into bytes, or both; an instance for each.
#[derive(Debug)]
pub struct WasmCodec {
    decode: Option<SyncPool>,
    encode: Option<SyncPool>,
}

impl WasmCodec {
    /// Loads the plugin `c` names and starts an instance for each of its exports.
    ///
    /// # Errors
    ///
    /// The plugin cannot be read, compiled or started, or exports neither call.
    pub fn new(c: &conf::WasmCodec) -> Result<WasmCodec, String> {
        let module = compile(&read_plugin(&c.path)?)?;
        let mut o = Opts::new(&c.path, &c.config, EXPORT_DECODE);
        o.timeout = c.timeout();
        o.max_memory = c.max_memory_bytes();
        o.max_output = c.max_output_bytes();
        let mut errs = Vec::new();
        let mut start = |export| {
            if !exports(&module, export) {
                errs.push(format!("the plugin does not export {export}"));
                return Ok(None);
            }
            o.export = export;
            SyncPool::start_module(&o, Arc::clone(&module)).map(Some)
        };
        let decode = start(EXPORT_DECODE)?;
        let encode = start(EXPORT_ENCODE)?;
        if decode.is_none() && encode.is_none() {
            return Err(errs.join("; "));
        }
        Ok(WasmCodec { decode, encode })
    }

    /// The form the plugin's decode took, if it has one.
    #[must_use]
    pub fn decode_form(&self) -> Option<u32> {
        self.decode.as_ref().map(|p| p.form)
    }

    fn run(p: &SyncPool, call: Call) -> Result<Call, String> {
        match p.call(call, None) {
            (Err(e), _) => Err(format!("wasm codec: {e}")),
            (Ok(s), call) if s != SYNC_OK => Err(format!("wasm codec: {}", call.failure(s))),
            (Ok(_), call) => Ok(call),
        }
    }
}

impl Codec for WasmCodec {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        let Some(p) = &self.decode else {
            return Err(format!(
                "wasm codec: the plugin does not export {EXPORT_DECODE}"
            ));
        };
        let call = WasmCodec::run(p, Call::new(data.to_vec(), 1))?;
        for (_, r) in call.outs {
            emit(r);
        }
        Ok(())
    }

    fn encode(&self, b: &mut Vec<u8>, recs: &[Arc<Record>]) -> Result<(), String> {
        let Some(p) = &self.encode else {
            return Err(format!(
                "wasm codec: the plugin does not export {EXPORT_ENCODE}"
            ));
        };
        let mut call = Call::default();
        p.set_batch(&mut call, recs)?;
        let call = WasmCodec::run(p, call)?;
        b.extend_from_slice(&call.output);
        Ok(())
    }
}

/// The source `wasm` (fit's `SyncSource`): polls a plugin that exports `akit_sync_poll`, given
/// its checkpoint, for records and the next checkpoint, its HTTP requests through akit's client
/// to the hosts `allow_hosts` names. A poll's records are saved as a whole: the checkpoint moves
/// past the last of them only.
#[derive(Debug)]
pub struct WasmSource {
    pool: SyncPool,
    poll_interval: std::time::Duration,
}

impl WasmSource {
    /// Loads the plugin `c` names and starts its instance, its HTTP client on `engine`.
    ///
    /// # Errors
    ///
    /// The plugin cannot be read, compiled or started, or does not export `akit_sync_poll`.
    pub fn new(
        c: &conf::WasmSource,
        engine: Option<&Arc<akio::Engine>>,
    ) -> Result<WasmSource, String> {
        let mut o = Opts::new(&c.path, &c.config, EXPORT_POLL);
        o.timeout = c.timeout();
        o.max_memory = c.max_memory_bytes();
        o.max_output = c.max_output_bytes();
        o.allow = Some(c.allow_hosts.clone());
        o.max_response = c.max_response_bytes();
        o.engine = engine.cloned();
        Ok(WasmSource {
            pool: SyncPool::start(&o)?,
            poll_interval: c.poll_interval(),
        })
    }
}

impl Source for WasmSource {
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let mut cp = run.from.clone();
        loop {
            let input = cp.clone().unwrap_or_default().into_bytes();
            let (r, call) = self.pool.call(Call::new(input, 1), Some(ctx));
            if ctx.is_done() {
                return Err(Stopped.to_string());
            }
            let status = r.map_err(|e| format!("wasm source: {e}"))?;
            if status != SYNC_OK && status != SYNC_CAUGHT_UP {
                return Err(format!("wasm source: {}", call.failure(status)));
            }
            let next = call.checkpoint.clone().or(cp);
            let last = call.outs.len().saturating_sub(1);
            let empty = call.outs.is_empty();
            for (k, (_, mut rec)) in call.outs.into_iter().enumerate() {
                rec.tx = Tx::default();
                rec.position = None;
                if rec.source.is_empty() {
                    "wasm".clone_into(&mut rec.source);
                }
                if k == last {
                    rec.position.clone_from(&next);
                }
                run.emit(rec).map_err(|e| e.to_string())?;
            }
            cp = next;
            if status == SYNC_CAUGHT_UP && run.once {
                return Ok(());
            }
            if (status == SYNC_CAUGHT_UP || empty) && !ctx.sleep(self.poll_interval) {
                return Err(Stopped.to_string());
            }
        }
    }
}

/// The sink `wasm` (fit's `SyncSink`): hands a plugin that exports `akit_sync_write` each
/// batch, its HTTP requests through akit's client to the hosts `allow_hosts` names; it may name
/// the record that failed, those before it written.
#[derive(Debug)]
pub struct WasmSink {
    pool: SyncPool,
}

impl WasmSink {
    /// Loads the plugin `c` names and starts its instance, its HTTP client on `engine`.
    ///
    /// # Errors
    ///
    /// The plugin cannot be read, compiled or started, or does not export `akit_sync_write`.
    pub fn new(c: &conf::WasmSink, engine: Option<&Arc<akio::Engine>>) -> Result<WasmSink, String> {
        let mut o = Opts::new(&c.path, &c.config, EXPORT_WRITE);
        o.timeout = c.timeout();
        o.max_memory = c.max_memory_bytes();
        o.max_output = u64::from(MAX_FIELD);
        o.allow = Some(c.allow_hosts.clone());
        o.max_response = c.max_response_bytes();
        o.engine = engine.cloned();
        Ok(WasmSink {
            pool: SyncPool::start(&o)?,
        })
    }
}

impl Sink for WasmSink {
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let mut call = Call::default();
        self.pool
            .set_batch(&mut call, batch)
            .map_err(WriteError::whole)?;
        let (r, call) = self.pool.call(call, Some(ctx));
        let status = r.map_err(|e| WriteError::whole(format!("wasm sink: {e}")))?;
        if let Some((i, msg)) = call.fails.iter().min_by_key(|(i, _)| *i) {
            return Err(WriteError::at(*i, format!("wasm sink: {msg}")));
        }
        if status != SYNC_OK {
            return Err(WriteError::whole(format!(
                "wasm sink: {}",
                call.failure(status)
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
impl WasmTransform {
    pub(crate) fn of(pool: SyncPool, batch_records: usize) -> WasmTransform {
        WasmTransform {
            pool,
            batch_records,
        }
    }
}

#[cfg(test)]
impl WasmCodec {
    pub(crate) fn of(decode: Option<SyncPool>, encode: Option<SyncPool>) -> WasmCodec {
        WasmCodec { decode, encode }
    }
}

#[cfg(test)]
impl WasmSource {
    pub(crate) fn of(pool: SyncPool, poll_interval: std::time::Duration) -> WasmSource {
        WasmSource {
            pool,
            poll_interval,
        }
    }
}

#[cfg(test)]
impl WasmSink {
    pub(crate) fn of(pool: SyncPool) -> WasmSink {
        WasmSink { pool }
    }
}

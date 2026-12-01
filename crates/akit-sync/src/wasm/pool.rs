//! A sync plugin's pool (fit's `syncPool`): its module compiled once, its instances on akio-wasm's
//! [`InstancePool`], each made, initialized and offered the binary form when the pool starts and
//! made again after a call that failed; calls submitted from the pipeline's threads, which wait
//! for them within a bound, never an I/O thread.

use std::io::Read as _;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use akio_http::client::{Client, ClientOptions, RedirectPolicy};
use akio_wasm::{
    InstancePool, JobError, JobHandle, Linker, Module, ModuleLimits, PoolConfig, Pooled, Trap,
};

use super::host::{self, Call, FORM_UNSET, Host, Shared, abi};
use super::{EXPORT_FORM, FORM_BINARY, FORM_JSON};
use crate::connector::Ctx;
use crate::json;
use crate::record::Record;

/// How long making an instance may run: instantiating it and the WASI reactor's
/// `_initialize`, which runs Go's runtime start. Generous, as the request plugins' (akit-plugin).
pub(crate) const INIT_TIMEOUT: Duration = Duration::from_secs(10);

/// How often a caller waiting with a [`Ctx`] looks whether it is done.
const WAKE: Duration = Duration::from_millis(50);

/// The form a pool offers its plugin: the binary form; the tests and the benchmark (feature
/// `bench`, I172b) offer JSON too.
#[cfg(not(any(test, feature = "bench")))]
fn offer_form() -> u32 {
    FORM_BINARY
}

#[cfg(any(test, feature = "bench"))]
thread_local! {
    /// The form the pools a test (or the benchmark) makes on this thread offer.
    pub(crate) static OFFER: std::cell::Cell<u32> = const { std::cell::Cell::new(FORM_BINARY) };
}

#[cfg(any(test, feature = "bench"))]
fn offer_form() -> u32 {
    OFFER.with(std::cell::Cell::get)
}

/// What a pool is made with.
#[derive(Debug, Clone)]
pub(crate) struct Opts {
    pub(crate) path: String,
    pub(crate) config: String,
    pub(crate) export: &'static str,
    pub(crate) instances: usize,
    pub(crate) timeout: Duration,
    pub(crate) max_memory: u64,
    pub(crate) max_output: u64,
    /// The hosts a connector may reach; `None` for a transform or a codec.
    pub(crate) allow: Option<Vec<String>>,
    pub(crate) max_response: u64,
    pub(crate) engine: Option<Arc<akio::Engine>>,
}

impl Opts {
    pub(crate) fn new(path: &str, config: &str, export: &'static str) -> Opts {
        Opts {
            path: path.to_owned(),
            config: config.to_owned(),
            export,
            instances: 1,
            timeout: Duration::from_secs(1),
            max_memory: 128 << 20,
            max_output: 16 << 20,
            allow: None,
            max_response: 4 << 20,
            engine: None,
        }
    }
}

/// Reads the plugin at `path`, at most akio-wasm's module limit.
pub(crate) fn read_plugin(path: &str) -> Result<Vec<u8>, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("open {path}: {e}"))?;
    let max = ModuleLimits::default().max_module_bytes;
    let mut code = Vec::new();
    f.take(u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1))
        .read_to_end(&mut code)
        .map_err(|e| format!("read {path}: {e}"))?;
    if code.len() > max {
        return Err(format!("{path}: larger than {max} bytes"));
    }
    Ok(code)
}

/// Compiles `code`.
pub(crate) fn compile(code: &[u8]) -> Result<Arc<Module>, String> {
    Module::new(code, &ModuleLimits::default())
        .map(Arc::new)
        .map_err(|e| format!("compiling the plugin: {e}"))
}

/// A call's outcome: what its export returned, or why it failed, and the call as the plugin
/// filled it.
pub(crate) type Outcome = (Result<u32, String>, Call);

/// A sync plugin's instances.
pub(crate) struct SyncPool {
    pool: InstancePool<Host>,
    pub(crate) shared: Arc<Shared>,
    /// The form the plugin took.
    pub(crate) form: u32,
    pub(crate) instances: usize,
    /// How long a caller waits for a call at most: its wait for an instance and its run.
    bound: Duration,
}

impl std::fmt::Debug for SyncPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncPool")
            .field("path", &self.shared.path)
            .field("export", &self.shared.export)
            .field("form", &self.form)
            .field("instances", &self.instances)
            .finish_non_exhaustive()
    }
}

/// `module`'s export `name`, if it is a function.
pub(crate) fn exports(module: &Module, name: &str) -> bool {
    module.export(name).is_some()
}

impl SyncPool {
    /// Reads, compiles and starts the plugin `o` names: blocks while its instances start, on
    /// the thread that loads the pipeline, never an I/O thread.
    pub(crate) fn start(o: &Opts) -> Result<SyncPool, String> {
        let code = read_plugin(&o.path)?;
        SyncPool::start_module(o, compile(&code)?)
    }

    /// [`start`](Self::start) with the module compiled.
    pub(crate) fn start_module(o: &Opts, module: Arc<Module>) -> Result<SyncPool, String> {
        if !exports(&module, o.export) {
            return Err(format!("the plugin does not export {}", o.export));
        }
        let client = match (&o.allow, &o.engine) {
            (Some(a), Some(e)) if !a.is_empty() => {
                let mut opts = ClientOptions::default();
                opts.max_body_bytes = usize::try_from(o.max_response).unwrap_or(usize::MAX);
                opts.max_idle_per_host = 4;
                opts.max_idle = 4;
                // No redirects: one could lead past allow_hosts.
                Some(
                    Client::new(Arc::clone(e))
                        .with_options(opts)
                        .with_redirects(RedirectPolicy::none())
                        .with_timeout(o.timeout),
                )
            }
            _ => None,
        };
        let shared = Arc::new(Shared::new(
            &o.path,
            &o.config,
            o.export,
            o.timeout,
            o.max_output,
            o.allow.clone(),
            client,
            offer_form(),
        ));
        let mut linker = Linker::new();
        linker
            .wasi_preview1(akio_wasm::WasiConfig::new())
            .map_err(|e| e.to_string())?
            .trap_unresolved(true);
        host::link(&mut linker).map_err(|e| e.to_string())?;
        let instances = o.instances.max(1);
        let mut c = PoolConfig::default();
        c.instances = instances;
        // A caller submits at most one call an instance at once.
        c.queue = instances.saturating_mul(2);
        c.instance_queue = 1;
        c.call_timeout = o.timeout;
        c.init_timeout = INIT_TIMEOUT.max(o.timeout);
        // A call waits for an instance at most while one is made again and a call runs.
        c.wait_timeout = c.init_timeout.saturating_add(o.timeout);
        c.limits.max_memory = usize::try_from(o.max_memory).unwrap_or(usize::MAX);
        "akit-sync-wasm-".clone_into(&mut c.thread_name);
        let bound = c
            .wait_timeout
            .saturating_add(o.timeout)
            .saturating_add(Duration::from_secs(1));
        let s = Arc::clone(&shared);
        let export = o.export;
        let pool = InstancePool::builder(module, linker, move |_| Host::new(Arc::clone(&s)))
            .config(c)
            .on_start(move |p| start_instance(p, export))
            .build()
            .map_err(|e| e.to_string())?;
        let form = shared.form.load(Ordering::Acquire);
        Ok(SyncPool {
            pool,
            shared,
            form: if form == FORM_UNSET { FORM_JSON } else { form },
            instances,
            bound,
        })
    }

    /// The instance pool's queues and counters.
    #[cfg(test)]
    pub(crate) fn stats(&self) -> akio_wasm::PoolStats {
        self.pool.stats()
    }

    /// Makes `call`'s input of `recs`, in the form the plugin took.
    pub(crate) fn set_batch(&self, call: &mut Call, recs: &[Arc<Record>]) -> Result<(), String> {
        call.n = recs.len();
        if self.form == FORM_BINARY {
            let mut bb = call.batch.take().unwrap_or_default();
            bb.reset(recs);
            // The input, and the batch `records_emit` compares what it reads with.
            call.input.clone_from(&bb.buf);
            call.batch = Some(bb);
            return Ok(());
        }
        let mut s = String::new();
        let refs: Vec<&Record> = recs.iter().map(AsRef::as_ref).collect();
        json::append_batch(&mut s, &refs)?;
        call.input = s.into_bytes();
        Ok(())
    }

    /// Runs `call` on an instance and waits for it: within the call's bound, and, with `ctx`,
    /// until `ctx` is done.
    pub(crate) fn call(&self, call: Call, ctx: Option<&Ctx>) -> Outcome {
        let mut out = self.run_many(vec![call], ctx);
        out.pop()
            .unwrap_or_else(|| (Err("the call was lost".into()), Call::default()))
    }

    /// Runs `calls` on the instances, as many at once as there are instances, and returns their
    /// outcomes in order.
    pub(crate) fn run_many(&self, calls: Vec<Call>, ctx: Option<&Ctx>) -> Vec<Outcome> {
        let n = calls.len();
        let mut out: Vec<Option<Outcome>> = (0..n).map(|_| None).collect();
        let (tx, rx) = mpsc::channel::<(usize, Outcome)>();
        let mut pending = calls.into_iter().enumerate();
        let mut running = 0usize;
        let mut jobs = Vec::new();
        loop {
            while running < self.instances {
                let Some((i, call)) = pending.next() else {
                    break;
                };
                match self.submit(i, call, tx.clone()) {
                    Ok(job) => {
                        jobs.push(job);
                        running = running.saturating_add(1);
                    }
                    Err(o) => {
                        if let Some(slot) = out.get_mut(i) {
                            *slot = Some((Err(o), Call::default()));
                        }
                    }
                }
            }
            if running == 0 {
                break;
            }
            match self.wait(&rx, ctx) {
                Ok((i, o)) => {
                    running = running.saturating_sub(1);
                    if let Some(slot) = out.get_mut(i) {
                        *slot = Some(o);
                    }
                }
                Err(why) => {
                    // Stopped waiting: the calls under way are interrupted (akio's A327), their
                    // instances freed at once whatever the plugin does, and every call not
                    // answered fails.
                    for job in &jobs {
                        job.interrupt();
                    }
                    for slot in &mut out {
                        if slot.is_none() {
                            *slot = Some((Err(why.clone()), Call::default()));
                        }
                    }
                    break;
                }
            }
        }
        out.into_iter()
            .map(|o| o.unwrap_or_else(|| (Err("the call was lost".into()), Call::default())))
            .collect()
    }

    /// Waits for an outcome: within the bound, and, with `ctx`, until it is done.
    fn wait(
        &self,
        rx: &mpsc::Receiver<(usize, Outcome)>,
        ctx: Option<&Ctx>,
    ) -> Result<(usize, Outcome), String> {
        let until = Instant::now().checked_add(self.bound);
        loop {
            let left = until.map_or(WAKE, |u| u.saturating_duration_since(Instant::now()));
            if left.is_zero() {
                return Err(format!(
                    "the plugin did not answer within {}",
                    akit_config::duration::format(self.bound)
                ));
            }
            let slice = if ctx.is_some() { left.min(WAKE) } else { left };
            match rx.recv_timeout(slice) {
                Ok(o) => return Ok(o),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("the plugin's pool closed".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if ctx.is_some_and(Ctx::is_done) {
                return Err(crate::connector::Stopped.to_string());
            }
        }
    }

    /// Submits `call`, its outcome to go to `tx` as `i`'s, and returns its job's handle; or why
    /// it was refused.
    fn submit(
        &self,
        i: usize,
        call: Call,
        tx: mpsc::Sender<(usize, Outcome)>,
    ) -> Result<JobHandle, String> {
        let timeout = self.shared.timeout;
        let job = move |p: &mut Pooled<Host>| run(p, call, timeout);
        let done = move |r: Result<Outcome, JobError>| {
            let o = r.unwrap_or_else(|e| (Err(e.to_string()), Call::default()));
            // The caller may have stopped waiting: then nobody reads it.
            let _ = tx.send((i, o));
        };
        // A refused job is handed back unrun, its call with it; only the reason is kept.
        self.pool
            .submit(job, done)
            .map_err(|refused| refused.reason.to_string())
    }
}

/// On a pool thread: runs the export over `call` under the job's budget (its deadline and its
/// interrupt, raised by its handle or the pool's closing), and hands the call back.
fn run(p: &mut Pooled<Host>, call: Call, timeout: Duration) -> Outcome {
    let Some(f) = p.state().export else {
        return (Err("the plugin's export is not looked up".into()), call);
    };
    let n = u32::try_from(call.input.len()).unwrap_or(u32::MAX);
    p.state_mut().call = Some(call);
    let r = p.call_typed(f, (n,));
    let call = p.state_mut().call.take().unwrap_or_default();
    let r = r.map_err(|t| describe(&t, timeout));
    (r, call)
}

/// What a trap says of the call it stopped.
pub(crate) fn describe(t: &Trap, timeout: Duration) -> String {
    match t {
        Trap::Deadline => format!(
            "the plugin ran past its timeout of {}",
            akit_config::duration::format(timeout)
        ),
        Trap::Host(m) => m.to_string(),
        t => t.to_string(),
    }
}

/// On a pool thread, as an instance is made: looks its export up and offers it the pool's
/// form, which it must take as the first instance did.
fn start_instance(p: &mut Pooled<Host>, export: &str) -> Result<(), Trap> {
    let f = p.typed_func::<(u32,), u32>(export)?;
    p.state_mut().export = Some(f);
    let shared = Arc::clone(&p.state().shared);
    let offer = shared.offer.load(Ordering::Acquire);
    let form = match p.export_func(EXPORT_FORM) {
        Some(_) if offer != FORM_JSON => {
            let ff = p.typed_func::<(u32,), u32>(EXPORT_FORM)?;
            let took = p
                .call_typed(ff, (offer,))
                .map_err(|t| abi(&format!("{EXPORT_FORM}: {}", describe(&t, shared.timeout))))?;
            if took > offer {
                return Err(abi(&format!(
                    "{EXPORT_FORM} took a form akit did not offer"
                )));
            }
            took
        }
        _ => FORM_JSON,
    };
    match shared
        .form
        .compare_exchange(FORM_UNSET, form, Ordering::AcqRel, Ordering::Acquire)
    {
        Ok(_) => Ok(()),
        Err(first) if first == form => Ok(()),
        Err(_) => Err(abi(
            "an instance of the plugin took another record form than the first",
        )),
    }
}

impl Drop for SyncPool {
    fn drop(&mut self) {
        // Closing interrupts the calls under way and waits for the instances' threads: the
        // pipeline's thread that lets the module go, never an I/O thread.
        self.pool.close();
    }
}

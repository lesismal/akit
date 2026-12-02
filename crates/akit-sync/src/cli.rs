//! `akit sync run` (I174, fit's `fit sync run`, its I167): one pipeline of the config's `sync`
//! run on its own, without serving the config's listeners or anything else, until it ends or
//! SIGINT or SIGTERM stops it, its checkpoint saved; a job (`--once`) to its source's end. The
//! log goes to stderr, the job's progress to stdout at its end. Exit codes as fit's: 0 every
//! record written, 3 records failed (their count on stderr), 1 the pipeline stopped or a job
//! interrupted, 2 used wrongly.

use std::io::Read;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use akit_config::LogLevel;
use akit_config::sync::{Mode, Sync as SyncConfig};
use akit_module::flags::{self, Spec};

use crate::{Ctx, Options, Registry, run_pipeline};

mod admin;

const USAGE: &str = "\
Usage:

	akit sync run [-c config]... [--once] <pipeline>

Runs one pipeline of the config's sync, on its own, without serving the
config's listeners or anything else, until it ends or SIGINT or SIGTERM
stops it, its checkpoint saved. --once runs it as a job (mode once) even
when the config says stream: its source is read to its end, a snapshot in
chunks where the source splits one, and the command exits. A job that
finished before starts anew; one interrupted goes on from its checkpoint.
A schedule is not waited for. The log goes to stderr, and the job's
progress to stdout at its end.

Exits 0 when every record was written; 3 when the job ended but records
failed (on_error skip or dead_letter), their count on stderr; 1 when the
pipeline stopped (on_error stop, a source failing past retry.max_attempts)
or was interrupted while a job; 2 when used wrongly.
";

/// `akit sync run`'s exit code when records failed (fit's `syncFailedExit`).
const FAILED_EXIT: u8 = 3;

const FLAGS: &[Spec] = &[
    Spec {
        name: "c",
        bool: false,
        usage: akit_module::CONFIG_USAGE,
    },
    Spec {
        name: "once",
        bool: true,
        usage: "run the pipeline as a job, to its source's end, and exit",
    },
];

/// `akit sync <command>`: `run` here, its pipeline with `registry`'s modules (akit's connectors,
/// `akit::sync_registry`), the others through the Admin API ([`admin`]).
pub fn sync(args: &[String], registry: fn() -> Registry) -> ExitCode {
    let all = admin::USAGE;
    let Some((cmd, rest)) = args.split_first() else {
        eprint!("{all}");
        return ExitCode::from(2);
    };
    match cmd.as_str() {
        "run" => run(rest, registry),
        // The pipelines of a running akit, through its Admin API (I195).
        c if admin::COMMANDS.contains(&c) => admin::run(c, rest),
        "-h" | "-help" | "--help" | "help" => {
            print!("{all}");
            ExitCode::SUCCESS
        }
        other => {
            eprint!("akit sync: unknown command {other:?}\n\n{all}");
            ExitCode::from(2)
        }
    }
}

/// Cancels `stop` on SIGINT or SIGTERM, read from akio's signal pipe by a thread of its own.
fn on_signals(stop: &Ctx) -> std::io::Result<()> {
    use akio_sys::process::{SIGINT, SIGTERM, signal_pipe};
    let mut pipe = signal_pipe(&[SIGINT, SIGTERM])?;
    let stop = stop.clone();
    std::thread::Builder::new()
        .name("akit-signals".into())
        .spawn(move || {
            let mut b = [0u8; 1];
            if pipe.read_exact(&mut b).is_ok() {
                stop.cancel();
            }
        })?;
    Ok(())
}

fn level_name(l: LogLevel) -> &'static str {
    match l {
        LogLevel::Debug => "DEBUG",
        LogLevel::Info => "INFO",
        LogLevel::Warn => "WARN",
        LogLevel::Error => "ERROR",
    }
}

/// `akit sync run`, until the pipeline ends or a signal stops it.
fn run(args: &[String], registry: fn() -> Registry) -> ExitCode {
    let (given, names) = match flags::parse_args("sync run", args, FLAGS) {
        Ok(p) => p,
        Err(u) => {
            eprintln!("{}", u.0);
            return ExitCode::from(2);
        }
    };
    if names.len() != 1 {
        eprintln!(
            "akit sync run: name one pipeline, not {}\n\n{USAGE}",
            names.len()
        );
        return ExitCode::from(2);
    }
    let name = names.first().cloned().unwrap_or_default();
    let once = given.iter().any(|(n, v)| *n == "once" && v == "true");
    let paths = akit_module::config_paths(&given);
    let file = paths.join(", ");
    let config = match akit_module::read_config(&paths) {
        Ok(config) => config,
        Err(errs) => {
            akit_module::print_errors(&file, &errs);
            return ExitCode::FAILURE;
        }
    };
    let Some(sync) = config.sync.as_ref() else {
        eprintln!("akit sync run: {file} has no sync");
        return ExitCode::FAILURE;
    };
    let mut s: SyncConfig = sync.clone();
    let mut attempts = 0;
    for p in &mut s.pipelines {
        if p.name == name {
            if once && !p.once() {
                p.mode = Mode::Once;
                p.job = None;
            }
            attempts = p.attempts();
        }
    }
    let stop = Ctx::new();
    if let Err(e) = on_signals(&stop) {
        eprintln!("akit sync run: signals: {e}");
        return ExitCode::FAILURE;
    }
    let opts = Options {
        registry: registry(),
        source_attempts: attempts,
        log: Some(Arc::new(|level, line| {
            if level != LogLevel::Debug {
                eprintln!("{} sync: {line}", level_name(level));
            }
        })),
        ..Options::default()
    };
    let started = Instant::now();
    let st = match run_pipeline(&s, &name, opts, &stop) {
        Ok(st) => st,
        Err(e) => {
            eprintln!("akit sync run: {file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let took = akit_config::duration::format(round_ms(started.elapsed()));
    match &st.job {
        Some(j) => {
            let chunks = if j.chunks.is_empty() {
                String::new()
            } else {
                format!(", {} of {} chunks", j.chunks_done, j.chunks.len())
            };
            println!(
                "pipeline {name}: {}: {} read, {} written, {} failed{chunks}, in {took}",
                st.state, j.read, j.written, j.failed
            );
        }
        None => println!("pipeline {name}: {}, in {took}", st.state),
    }
    match (&st.job, st.state) {
        (_, "stopped") => {
            eprintln!(
                "akit sync run: pipeline {name} stopped: {}",
                st.error.as_deref().unwrap_or_default()
            );
            ExitCode::FAILURE
        }
        (Some(j), "finished") if j.failed > 0 => {
            eprintln!("akit sync run: {} records failed", j.failed);
            ExitCode::from(FAILED_EXIT)
        }
        (_, "finished") | (None, _) => ExitCode::SUCCESS,
        _ => {
            eprintln!(
                "akit sync run: the job was interrupted; run it again to go on from its checkpoint"
            );
            ExitCode::FAILURE
        }
    }
}

/// `d` rounded to the millisecond, as Go's `Duration.Round(time.Millisecond)`.
fn round_ms(d: std::time::Duration) -> std::time::Duration {
    let ms = d.as_micros().saturating_add(500) / 1000;
    std::time::Duration::from_millis(u64::try_from(ms).unwrap_or(u64::MAX))
}

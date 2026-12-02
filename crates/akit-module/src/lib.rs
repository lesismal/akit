#![forbid(unsafe_code)]
//! What an optional part of akit adds to akit's command line and Admin API, from its own crate
//! (I215, fit's package `module` and its I244, decision 045): so that an akit built without it
//! links none of its code.
//!
//! Rust has no `init`: nothing registers itself. A crate exports a [`Package`], and the `main`
//! akit's binary has (or one `akit build` generates) passes the packages it is built with to
//! `akit::main`, as it passes the module crates' `MODULES`. The command line reads them when it
//! starts, the Admin API when it starts; no request of the data path goes through them.
//!
//! - [`Package::commands`]: subcommands of `akit`, listed in `akit help`.
//! - [`Package::roles`]: the roles of fit's config the package runs (`akit_roles::host`).
//! - [`Package::check`]: a check of a config that `akit validate`, `run` and every reload make.
//! - [`Package::admin`]: what the package adds to the Admin API and the console when `akit run`
//!   starts them ([`AdminSetup`]): endpoints, the bodies they stream, the console's media origins,
//!   `/config/check`'s drift checks, the assistant, a cluster's manager; and what it starts beside
//!   them ([`Running`]).
//! - [`Package::capabilities`]: what `GET /node` lists for it.
//!
//! What the commands share is here too, so that they need nothing of the `akit` crate: [`flags`],
//! Go's `flag` package's command lines, and [`adminclient`], the Admin API reached as the
//! bootstrap config's `admin` says.
//!
//! Part of [akit](https://github.com/lesismal/akit).

pub mod adminclient;
pub mod flags;

use std::any::Any;
use std::fmt;
use std::process::ExitCode;
use std::sync::Arc;

use akit_config::{Config, Errors};

/// A subcommand of `akit`.
#[derive(Clone, Copy)]
pub struct Command {
    /// Its name: `akit <name>`.
    pub name: &'static str,
    /// Its lines of `akit help`, each indented by two spaces, the summary at the eleventh column
    /// as the others' (`"  bt         see and steer ...\n"`).
    pub help: &'static str,
    /// Runs it with the arguments after its name: 0 when it worked, 1 when it did not, 2 when it
    /// was used wrongly.
    pub run: fn(&[String]) -> ExitCode,
}

impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Command").field("name", &self.name).finish()
    }
}

/// What a package adds to the Admin API when `akit run` starts it: called once, on the control
/// thread, before the API listens. An error stops `akit run` (`akit run: <error>`).
pub type AdminHook = fn(&mut AdminSetup<'_>) -> Result<Option<Box<dyn Running>>, String>;

/// A check of a config: `akit validate`, `akit run` and its reloads refuse a config it refuses.
pub type ConfigCheck = fn(&Config) -> Result<(), Errors>;

/// An optional part of akit: what it adds to the command line and the Admin API. Its crate
/// exports it; the binary's `main` lists it.
#[derive(Clone, Copy)]
pub struct Package {
    /// The crate, as `akit build -without` names it, and as messages name what a build lacks.
    pub name: &'static str,
    /// What `GET /node` lists for it: fit's capability names of the endpoints it serves.
    pub capabilities: &'static [&'static str],
    /// The roles of fit's config it runs, in the order they are applied.
    pub roles: &'static [akit_roles::host::Info],
    /// Its subcommands.
    pub commands: &'static [Command],
    /// Its check of a config.
    pub check: Option<ConfigCheck>,
    /// What it adds to the Admin API.
    pub admin: Option<AdminHook>,
}

impl Package {
    /// A package named `name` that adds nothing: its fields set with `..Package::new(name)`.
    #[must_use]
    pub const fn new(name: &'static str) -> Package {
        Package {
            name,
            capabilities: &[],
            roles: &[],
            commands: &[],
            check: None,
            admin: None,
        }
    }
}

impl fmt::Debug for Package {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Package")
            .field("name", &self.name)
            .field("capabilities", &self.capabilities)
            .field("roles", &self.roles)
            .field("commands", &self.commands)
            .finish_non_exhaustive()
    }
}

/// The encrypted store's sections, as a package keeps what it must in them (the cluster manager
/// its members, the assistant its settings and keys): written on the caller's pool.
pub trait Store: Send + Sync {
    /// The section `name`, or `None`.
    fn section(&self, name: &str) -> Option<Vec<u8>>;

    /// Writes the section `name`.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    fn set_section(&self, name: &str, data: &[u8]) -> Result<(), String>;
}

/// Each listener of the running config, by name, with the port it is bound to.
pub type Ports = Arc<dyn Fn() -> Vec<(String, u16)> + Send + Sync>;

/// What the packages hand each other while the Admin API is set up, by name: what one package
/// gives a package it does not link (the LLM proxy's address to the assistant, the cluster's
/// manager to the glue that joins it to the assistant). A value is what its name says it is.
#[derive(Default)]
pub struct Extras(Vec<(&'static str, Arc<dyn Any + Send + Sync>)>);

impl Extras {
    /// Adds `value` as `name`, after any given before.
    pub fn put(&mut self, name: &'static str, value: Arc<dyn Any + Send + Sync>) {
        self.0.push((name, value));
    }

    /// The value last given as `name`, when it is a `T`.
    #[must_use]
    pub fn get<T: Any + Send + Sync>(&self, name: &str) -> Option<Arc<T>> {
        self.0
            .iter()
            .rev()
            .find(|(n, _)| *n == name)
            .and_then(|(_, v)| Arc::clone(v).downcast::<T>().ok())
    }
}

impl fmt::Debug for Extras {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(|(n, _)| n))
            .finish()
    }
}

/// What a package's [`AdminHook`] is given: the Admin API's options to add to, and what of the
/// running akit it may keep for its endpoints.
pub struct AdminSetup<'a> {
    /// `admin`, as akit started with it.
    pub admin: &'a akit_config::Admin,
    /// The Admin API's options: endpoints, local endpoints, streamed prefixes, drift checks,
    /// the console's media origins and modules, the assistant.
    pub opts: &'a mut akit_admin::Options,
    /// The listeners' engine.
    pub engine: &'a Arc<akio::Engine>,
    /// The running roles' handles.
    pub apis: akit_roles::host::Apis,
    /// The configs the API serves.
    pub configs: &'a akit_admin::Configs,
    /// The encrypted store's sections, when akit keeps its config in one.
    pub store: Option<Arc<dyn Store>>,
    /// Where what a role keeps beside the config goes without a store: the first config file's
    /// prefix (`akit_roles::host::beside_prefix`).
    pub beside: Option<String>,
    /// The listeners of the running config and their ports.
    pub ports: Ports,
    /// What the packages hand each other.
    pub extras: &'a mut Extras,
}

impl fmt::Debug for AdminSetup<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdminSetup")
            .field("opts", &self.opts)
            .field("extras", &self.extras)
            .finish_non_exhaustive()
    }
}

/// What a package started with the Admin API: told when the API runs, closed when `akit run`
/// stops, before the engine.
pub trait Running: Send {
    /// The Admin API listens: what needs it starts now.
    ///
    /// # Errors
    ///
    /// When it cannot start: `akit run` stops.
    fn started(&mut self, _server: &akit_admin::Server, _extras: &Extras) -> Result<(), String> {
        Ok(())
    }

    /// `akit run` stops.
    fn close(&mut self) {}
}

/// The config files the flags name, `akit.json` when none (fit's `fit.json`, renamed: decision
/// 037).
#[must_use]
pub fn config_paths(flags: &[(&str, String)]) -> Vec<String> {
    let paths: Vec<String> = flags
        .iter()
        .filter(|(n, _)| *n == "c")
        .map(|(_, v)| v.clone())
        .collect();
    if paths.is_empty() {
        vec!["akit.json".to_owned()]
    } else {
        paths
    }
}

/// How `-c` is described in a command's usage: what `akit run` and `akit validate` say of it.
pub const CONFIG_USAGE: &str = "a config file, or a directory of them, to use; give -c again for more, which are merged (akit.json when none is given). A file ending in .conf is fit's .conf format, one ending in .yaml or .yml YAML, any other JSON (comments and trailing commas allowed); a directory's files are its .conf, .yaml, .yml and .json files, in its subdirectories too";

/// Prints a config's errors as fit does: each with its file, or with `name`, the files' names,
/// when it has none.
pub fn print_errors(name: &str, errs: &Errors) {
    for e in errs.as_slice() {
        if e.file.is_some() {
            eprintln!("{e}");
        } else {
            eprintln!("{name}: {e}");
        }
    }
}

/// Reads the config at `paths` as `akit run` reads it: its files merged, and the time zones its
/// `log` and `access_log` name loaded.
///
/// # Errors
///
/// The config's errors.
pub fn read_config(paths: &[String]) -> Result<Config, Errors> {
    let files = akit_config::read_config_files(paths)?;
    let (config, _) = akit_config::load_config_files(&files)?;
    let zone_error = |path: &str, e: akit_observe::ZoneError| {
        Errors(vec![akit_config::Error {
            file: None,
            path: path.into(),
            line: 0,
            col: 0,
            msg: e.to_string(),
        }])
    };
    let tz = config.log.as_ref().map_or("", |l| l.time_zone.as_str());
    akit_observe::Zone::load(tz).map_err(|e| zone_error("log.time_zone", e))?;
    if let Some(a) = &config.access_log {
        akit_observe::Zone::load(&a.time_zone)
            .map_err(|e| zone_error("access_log.time_zone", e))?;
    }
    Ok(config)
}

/// The names of the [`Extras`] the packages hand each other, and the types of their values.
pub mod extras {
    use std::sync::Arc;

    use akit_config::assistant::Level;

    /// Where `llm.proxy`'s agents' API is bound, which the assistant's `llm_proxy` providers call
    /// (I161): a [`ProxyAddr`], put by the LLM roles.
    pub const LLM_PROXY_ADDR: &str = "llm.proxy.api_addr";
    /// [`LLM_PROXY_ADDR`]'s value: the address, `None` while `llm.proxy` does not run.
    pub type ProxyAddr = Arc<dyn Fn() -> Option<std::net::SocketAddr> + Send + Sync>;

    /// The cluster manager, for the assistant's cluster tools (I169): an
    /// `akit_cluster::assistant::AssistantApi`, put by the cluster, which what joins the two
    /// makes [`ASSISTANT_CLUSTER`] of.
    pub const CLUSTER_ASSISTANT_API: &str = "cluster.assistant_api";
    /// The cluster the assistant's cluster tools read and plan on: an
    /// `Arc<dyn akit_assistant::cluster::Cluster>`.
    pub const ASSISTANT_CLUSTER: &str = "assistant.cluster";
    /// The highest level the assistant has for a user on a manager, by its roles (I169): a
    /// [`LevelCap`], put by the cluster.
    pub const ASSISTANT_LEVEL_CAP: &str = "assistant.level_cap";
    /// [`ASSISTANT_LEVEL_CAP`]'s value.
    pub type LevelCap = Arc<dyn Fn(&str) -> Level + Send + Sync>;
    /// What tells a manager each user's level of the assistant, for its Users page (I169): a
    /// [`SetLevel`], put by the cluster, called by the assistant once it runs.
    pub const ASSISTANT_SET_LEVEL: &str = "assistant.set_level";
    /// [`ASSISTANT_SET_LEVEL`]'s value: given each user's level.
    pub type SetLevel = Arc<dyn Fn(LevelCap) + Send + Sync>;
}

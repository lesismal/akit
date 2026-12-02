//! The console's assistant (I160) as the Admin API serves it without linking it (I215, fit's
//! `module.RegisterAssistant`): the assistant's crate makes it ([`Maker`],
//! `akit_assistant::attach`) from what the API gives it ([`Host`]), and the console serves it as
//! the module [`MODULE_ID`], its MCP server at [`MCP_PATH`].

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use akit_roles::pages::ModuleRef;

/// The console module the assistant is served as: `akit_assistant::MODULE_ID`.
pub const MODULE_ID: &str = "ai";

/// Where the console serves the assistant's MCP server (I166): `akit_assistant::mcp::PATH`.
pub const MCP_PATH: &str = "/mcp";

/// The largest body the console takes for the assistant's module (its settings and keys come
/// whole): `akit_assistant::settings::MAX_BODY_BYTES`, fit's.
pub const MAX_BODY_BYTES: usize =
    (256 << 10) + akit_config::assistant::MAX_PROVIDERS * 4096 + (64 << 10);

/// What the assistant is made with.
pub struct Host {
    /// `admin.assistant`, as akit started with it.
    pub settings: akit_config::assistant::Assistant,
    /// `admin.console`, whose users the settings name.
    pub console: akit_config::Console,
    /// The running config's effective JSON, read when asked.
    pub running: Arc<dyn Fn() -> String + Send + Sync>,
    /// The Admin API in process, for the read tools and the proposals' changes (I162, I163).
    pub api: crate::server::LocalApi,
}

impl fmt::Debug for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Host").finish_non_exhaustive()
    }
}

/// The assistant, as the console serves it.
pub trait ConsoleAssistant: Send + Sync {
    /// The console module it is served as, [`MODULE_ID`].
    fn module(&self) -> ModuleRef;

    /// Itself, for its crate's own use (`akit_assistant::attach::assistant_of`).
    fn as_any(&self) -> &dyn Any;
}

/// What makes the assistant: called once, when the Admin API starts with `admin.assistant` and
/// `admin.console`.
pub type Maker = Arc<dyn Fn(Host) -> Arc<dyn ConsoleAssistant> + Send + Sync>;

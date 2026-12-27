//! The assistant attached to akit's Admin API and console (I215, fit's `assistant/attach`):
//! [`PACKAGE`] makes it when `akit run` starts the Admin API with `admin.assistant` and
//! `admin.console`, with what the API gives it ([`akit_admin::assistant::Host`]) and what the
//! other packages hand it ([`akit_module::extras`]): `llm.proxy`'s address and a manager's
//! cluster. [`maker`] is the same for a caller of its own (the Admin API's tests).

use std::any::Any;
use std::sync::Arc;

use akit_admin::assistant::{ConsoleAssistant, Host, Maker};
use akit_module::extras::{self, LevelCap, ProxyAddr, SetLevel};
use akit_module::{AdminSetup, Extras, Package, Running};
use akit_roles::pages::ModuleRef;

use crate::{Api, ApiAnswer, Assistant, Options};

/// The assistant, served by the console as the module `ai`.
pub const PACKAGE: Package = Package {
    admin: Some(admin),
    ..Package::new("akit-assistant")
};

/// What the assistant is made with besides what the Admin API gives it: [`Options`]' fields of
/// the same names.
#[derive(Default)]
pub struct Attach {
    /// The store the settings and keys are kept in, the encrypted store's section `assistant`.
    pub store: Option<Arc<dyn crate::Store>>,
    /// The engine the model calls go out on: the listeners'.
    pub engine: Option<Arc<akio::Engine>>,
    /// The CAs the https providers are checked against.
    pub roots: Option<akio::tls::RootCerts>,
    /// Where `llm.proxy`'s API is bound.
    pub proxy_addr: Option<ProxyAddr>,
    /// The cluster this akit manages.
    pub cluster: Option<Arc<dyn crate::cluster::Cluster>>,
    /// The bound of each user's level, the manager's roles'.
    pub level_cap: Option<LevelCap>,
}

impl std::fmt::Debug for Attach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attach")
            .field("store", &self.store.is_some())
            .field("engine", &self.engine.is_some())
            .field("cluster", &self.cluster.is_some())
            .finish_non_exhaustive()
    }
}

/// What makes the assistant of the Admin API's console: [`akit_admin::Options::assistant`].
#[must_use]
pub fn maker(a: Attach) -> Maker {
    let a = Arc::new(a);
    Arc::new(move |h: Host| {
        let o = Options {
            settings: h.settings,
            console: Some(h.console),
            store: a.store.clone(),
            running: Some(h.running),
            engine: a.engine.clone(),
            roots: a.roots.clone(),
            limits: crate::model::Limits::default(),
            proxy_addr: a.proxy_addr.clone(),
            // The read tools read the Admin API in process (I162).
            api: Some(Arc::new(AdminApi(h.api))),
            // On a manager, the cluster tools and the roles' bound (I169).
            cluster: a.cluster.clone(),
            level_cap: a.level_cap.clone(),
            log: Arc::new(|msg: String| {
                akit_observe::logger::log(
                    akit_observe::logger::Logger::Admin,
                    akit_observe::logger::Level::Info,
                    format_args!("{msg}"),
                );
            }),
        };
        Arc::new(Assistant::new(o)) as Arc<dyn ConsoleAssistant>
    })
}

/// The assistant `server`'s console serves, when it serves one.
#[must_use]
pub fn assistant_of(server: &akit_admin::Server) -> Option<&Assistant> {
    server.assistant()?.as_any().downcast_ref::<Assistant>()
}

impl ConsoleAssistant for Assistant {
    fn module(&self) -> ModuleRef {
        Assistant::module(self)
    }

    fn state_for_user(&self, user: &str) -> (bool, &'static str) {
        (self.enabled(), self.level(user).name())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The Admin API in process, as the assistant's tools call it.
struct AdminApi(akit_admin::LocalApi);

fn answer(a: akit_admin::LocalAnswer) -> ApiAnswer {
    ApiAnswer {
        status: a.status,
        headers: a.headers,
        body: a.body,
    }
}

impl Api for AdminApi {
    fn call(&self, method: &str, target: &str, body: Vec<u8>) -> ApiAnswer {
        answer(self.0.call(method, target, body))
    }

    fn change(
        &self,
        method: &str,
        target: &str,
        if_match: &str,
        body: Vec<u8>,
        done: Box<dyn FnOnce(ApiAnswer) + Send>,
    ) {
        self.0.change(
            method,
            target,
            if_match,
            body,
            Box::new(move |a| done(answer(a))),
        );
    }

    fn act(
        &self,
        user: &str,
        method: &str,
        target: &str,
        body: Vec<u8>,
        done: Box<dyn FnOnce(ApiAnswer) + Send>,
    ) {
        self.0.act(
            user,
            method,
            target,
            body,
            Box::new(move |a| done(answer(a))),
        );
    }
}

/// The store's sections, as the assistant keeps its settings and keys (I160).
struct Store(Arc<dyn akit_module::Store>);

impl crate::Store for Store {
    fn section(&self, name: &str) -> Option<Vec<u8>> {
        self.0.section(name)
    }

    fn set_section(&self, name: &str, data: &[u8]) -> Result<(), String> {
        self.0.set_section(name, data)
    }
}

fn admin(s: &mut AdminSetup<'_>) -> Result<Option<Box<dyn Running>>, String> {
    if s.admin.console.is_none() {
        return Ok(None);
    }
    // Its settings and keys kept in the store (I160); its model calls on the listeners' engine,
    // https ones checked against the system's CAs, read now (I161).
    let roots = match akio::tls::RootCerts::system() {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("akit run: admin.assistant: the system's CAs: {e}");
            None
        }
    };
    let a = Attach {
        store: s
            .store
            .as_ref()
            .map(|st| Arc::new(Store(Arc::clone(st))) as Arc<dyn crate::Store>),
        engine: Some(Arc::clone(s.engine)),
        roots,
        proxy_addr: s
            .extras
            .get::<ProxyAddr>(extras::LLM_PROXY_ADDR)
            .map(|p| ProxyAddr::clone(&p)),
        cluster: s
            .extras
            .get::<Arc<dyn crate::cluster::Cluster>>(extras::ASSISTANT_CLUSTER)
            .map(|c| Arc::clone(c.as_ref())),
        level_cap: s
            .extras
            .get::<LevelCap>(extras::ASSISTANT_LEVEL_CAP)
            .map(|c| LevelCap::clone(&c)),
    };
    s.opts.assistant = Some(maker(a));
    Ok(Some(Box::new(Started)))
}

/// Once the console serves the assistant, a manager's Users page shows each user's level of it
/// (I169).
struct Started;

impl Running for Started {
    fn started(&mut self, server: &akit_admin::Server, x: &Extras) -> Result<(), String> {
        if let (Some(set), Some(ai)) = (
            x.get::<SetLevel>(extras::ASSISTANT_SET_LEVEL),
            assistant_of(server),
        ) {
            let ai = ai.clone();
            set(Arc::new(move |user: &str| ai.settings().level(user)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    /// The names the Admin API serves the assistant by are the assistant's.
    #[test]
    fn admin_knows_the_assistant_by_its_names() {
        assert_eq!(akit_admin::assistant::MODULE_ID, crate::MODULE_ID);
        assert_eq!(akit_admin::assistant::MCP_PATH, crate::mcp::PATH);
        assert_eq!(
            akit_admin::assistant::MAX_BODY_BYTES,
            crate::settings::MAX_BODY_BYTES
        );
    }
}

//! What cluster management adds to akit (I215, fit's `cluster/clustercli`): `akit cluster`, and
//! what `akit run` starts beside the Admin API: the manager of other akits (`admin.cluster`,
//! I132), its members kept in the store and served by the console, its endpoints for `akit
//! cluster` on the Admin API alone (I139c); and a member's link out to its manager
//! (`admin.cluster_member`, I139b), the manager's calls answered by this akit's Admin API.
//!
//! The assistant is reached through [`akit_module::Extras`], as neither crate links the other:
//! the manager's [`AssistantApi`](crate::assistant::AssistantApi), the bound its roles set on each
//! user's level of the assistant (I169), and what tells the manager each user's level, for its
//! Users page ([`akit_module::extras`]).

use std::sync::Arc;

use akit_module::extras::{self, LevelCap, SetLevel};
use akit_module::{AdminSetup, Command, Extras, Package, Running};

/// `akit cluster`, the manager and a member's link.
pub const PACKAGE: Package = Package {
    commands: &[Command {
        name: "cluster",
        help: "  cluster    see a running manager's members, their states, certificates,\n             metrics and logs, and plan, start and steer its rollouts, through\n             its Admin API\n",
        run: crate::cli::cluster,
    }],
    admin: Some(admin),
    ..Package::new("akit-cluster")
};

/// The store, as the manager keeps its members in it (I132), its section `cluster`, and a member
/// its link's state.
struct Store(Arc<dyn akit_module::Store>);

impl crate::Store for Store {
    fn section(&self, name: &str) -> Option<Vec<u8>> {
        self.0.section(name)
    }

    fn set_section(&self, name: &str, data: &[u8]) -> Result<(), String> {
        self.0.set_section(name, data)
    }
}

fn log(msg: String) {
    akit_observe::logger::log(
        akit_observe::logger::Logger::Admin,
        akit_observe::logger::Level::Info,
        format_args!("{msg}"),
    );
}

/// The manager and the member's link, once started.
struct Cluster {
    manager: Option<crate::Manager>,
    member: Option<akit_config::cluster::ClusterMember>,
    admin: akit_config::Admin,
    engine: Arc<akio::Engine>,
    store: Option<Arc<dyn akit_module::Store>>,
    beside: Option<String>,
    node_id: String,
    link: Option<crate::linkmember::MemberLink>,
}

fn admin(s: &mut AdminSetup<'_>) -> Result<Option<Box<dyn Running>>, String> {
    let a = s.admin;
    let mut manager = None;
    if let Some(c) = &a.cluster {
        let Some(store) = &s.store else {
            return Err(
                "admin.cluster keeps its members in the store: set admin.store, or run with -admin"
                    .to_owned(),
            );
        };
        let o = crate::Options {
            engine: Arc::clone(s.engine),
            settings: c.clone(),
            store: Arc::new(Store(Arc::clone(store))),
            log: Arc::new(log),
            system_roots: None,
            schema: akit_admin::node::schema(),
            node_id: s.configs.node().id.clone(),
            // The console's users, for the roles page (I139): admin.console's and those the
            // store keeps.
            console_users: Some({
                let (cs, written) = (s.configs.clone(), a.console.clone());
                Arc::new(move || {
                    let mut names: Vec<String> = cs
                        .console_users()
                        .0
                        .into_iter()
                        .map(|u| u.username)
                        .collect();
                    if let Some(c) = &written {
                        names.extend(c.users.iter().map(|u| u.username.clone()));
                    }
                    names.sort();
                    names.dedup();
                    names
                })
            }),
        };
        let m = crate::Manager::new(o).map_err(|e| format!("admin.cluster: {e}"))?;
        s.opts.cluster = Some(m.module());
        // The assistant's cluster tools, and its level bounded by the users' roles here (I169).
        s.extras
            .put(extras::CLUSTER_ASSISTANT_API, Arc::new(m.assistant()));
        let roles = m.clone();
        let cap: LevelCap = Arc::new(move |user: &str| roles.assistant_cap(user));
        s.extras.put(extras::ASSISTANT_LEVEL_CAP, Arc::new(cap));
        let me = m.clone();
        let set: SetLevel = Arc::new(move |level| me.set_assistant_level(level));
        s.extras.put(extras::ASSISTANT_SET_LEVEL, Arc::new(set));
        // Its endpoints for akit cluster, on the Admin API alone (I139c).
        let me = m.clone();
        s.opts.cluster_api = Some(Arc::new(move |ctx: &mut akio_http::Context| {
            me.serve_admin_api(ctx)
        }));
        s.opts.cluster_max_body = usize::try_from(c.response_bytes()).unwrap_or(usize::MAX);
        manager = Some(m);
    }
    if manager.is_none() && a.cluster_member.is_none() {
        return Ok(None);
    }
    Ok(Some(Box::new(Cluster {
        manager,
        member: a.cluster_member.clone(),
        admin: a.clone(),
        engine: Arc::clone(s.engine),
        store: s.store.clone(),
        beside: s.beside.clone(),
        node_id: s.configs.node().id.clone(),
        link: None,
    })))
}

impl Running for Cluster {
    /// A member links out to its manager (I139b), the manager's calls answered by this akit's
    /// Admin API.
    fn started(&mut self, server: &akit_admin::Server, _extras: &Extras) -> Result<(), String> {
        let Some(cm) = &self.member else {
            return Ok(());
        };
        let keeper: Arc<dyn crate::linkmember::Keeper> = match &self.store {
            Some(st) => Arc::new(crate::linkmember::StoreKeeper(Arc::new(Store(Arc::clone(
                st,
            ))))),
            None => {
                let prefix = self.beside.clone().unwrap_or_else(|| "akit".to_owned());
                Arc::new(crate::linkmember::FileKeeper(
                    format!("{prefix}{}", crate::linkmember::FILE_SUFFIX).into(),
                ))
            }
        };
        let token = self
            .admin
            .token_file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty());
        let o = crate::linkmember::Options {
            engine: Arc::clone(&self.engine),
            settings: cm.clone(),
            api: crate::linkmember::local_api(server.local_call(), token),
            max_request_bytes: self.admin.max_config_bytes.max(4 << 20),
            keeper,
            node_id: self.node_id.clone(),
            hostname: akit_config::roles::host_name(),
            log: Arc::new(log),
        };
        let l = crate::linkmember::MemberLink::start(o)
            .map_err(|e| format!("admin.cluster_member: {e}"))?;
        self.link = Some(l);
        Ok(())
    }

    /// The manager's members logged out, before the engine its calls go out on (I132); a
    /// member's link to its manager ended (I139b).
    fn close(&mut self) {
        if let Some(m) = &self.manager {
            m.close();
        }
        if let Some(l) = &self.link {
            l.close();
        }
    }
}

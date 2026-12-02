#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! fit's LLM feature on akio (I104-I107, fit's `llm`, decision 038): the mesh a hub, its nodes
//! and its proxies link with ([`wire`], [`mesh`]), byte for byte fit's, so that akit's roles and
//! fit's link with each other.
//!
//! Everything runs on the listeners' akio engine, driven by callbacks: a link is read in its
//! WebSocket's `on_message`, a call is answered whenever its handler is ready, a stream's data is
//! handed on as it comes and given back as it is consumed; timers run on akio's timer thread.
//! Each stream sends at most a window its reader has not given back, and a link whose send queue
//! passes its high water holds its streams and, for a while, its reads (rules 8 and 9).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` (I104-I109).

pub mod actions;
pub mod exec;
pub mod form;
pub mod gpu;
pub mod hub;
pub mod hw;
pub mod jobs;
pub mod json;
pub mod local;
pub mod mesh;
pub mod model;
pub mod node;
pub mod pages;
pub mod proxy;
pub mod role;
#[cfg(test)]
mod stand_ins;
pub mod tls;
pub mod wire;

/// The LLM feature's roles (I105-I107), as a package of akit (I215); it hands the assistant
/// where `llm.proxy`'s agents' API is bound ([`akit_module::extras::LLM_PROXY_ADDR`]), which its
/// `llm_proxy` providers call (I161).
pub const PACKAGE: akit_module::Package = akit_module::Package {
    roles: &[hub::HUB, node::NODE, proxy::PROXY],
    admin: Some(|s| {
        let apis = s.apis.clone();
        let addr: akit_module::extras::ProxyAddr = std::sync::Arc::new(move || {
            akit_roles::host::api_in(&apis, "llm.proxy")?
                .downcast_ref::<local::Local>()?
                .api_addr()
        });
        s.extras.put(
            akit_module::extras::LLM_PROXY_ADDR,
            std::sync::Arc::new(addr),
        );
        Ok(None)
    }),
    ..akit_module::Package::new("akit-llm")
};

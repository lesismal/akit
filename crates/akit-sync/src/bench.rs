//! What the benchmark of the WASM transform (I172b, `benches/sync_transform.rs`) needs beyond the
//! public API: a built-in transform made of its config, as a pipeline makes it, and the form a
//! plugin is offered. Only with the feature `bench`, which nothing but that benchmark turns on.

use akit_config::sync::Transform as Conf;

use crate::Transform;

/// The built-in transform `t` (`route`, `filter` and the like), as a pipeline makes it.
///
/// # Errors
///
/// `t` is not a built-in transform, or does not load.
pub fn builtin(t: &Conf) -> Result<Box<dyn Transform>, String> {
    crate::transform::build(t)
        .ok_or_else(|| "not a built-in transform".to_owned())?
        .map_err(|(at, e)| format!("{at}: {e}"))
}

/// Runs `f` with the `wasm` modules it makes on this thread offering their plugin `form`
/// ([`FORM_BINARY`](crate::wasm::FORM_BINARY), the default, or
/// [`FORM_JSON`](crate::wasm::FORM_JSON) alone, as a plugin built before the binary form sees it).
pub fn with_form<R>(form: u32, f: impl FnOnce() -> R) -> R {
    let old = crate::wasm::pool::OFFER.with(|o| o.replace(form));
    let r = f();
    crate::wasm::pool::OFFER.with(|o| o.set(old));
    r
}

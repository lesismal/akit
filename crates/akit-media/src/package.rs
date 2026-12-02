//! What the media roles add to akit (I215, fit's `streaming/mediaadmin` and `mediaauth`'s
//! command): media_auth's policies, the media libraries and the streaming role; `akit
//! media-token`; and their Admin API endpoints: the libraries' at `/media/library` (I141), the
//! channels' at `/streaming/channels` (I145) and their push targets at `/streaming/push` (I146),
//! the console's media pages' at `/media/preview`, `/media/auth` and `/media/stats` (I149), each
//! made in process too for the assistant's media tools (I168), and the origins the console's
//! pages may load media from.

use std::sync::{Arc, Mutex, PoisonError};

use akio_http::{Context, Response};
use akit_admin::LocalRequest;
use akit_module::{AdminSetup, Command, Package, Running};

/// The capability `GET /node` lists for the endpoints below `/media/` and `/streaming/`.
pub const CAP_MEDIA: &str = "media";

/// The media roles, `akit media-token` and their endpoints.
pub const PACKAGE: Package = Package {
    capabilities: &[CAP_MEDIA],
    roles: &[
        // I121: media_auth's policies, before the roles that name them.
        crate::role::MEDIA_AUTH,
        // I141: the media libraries, before the handlers that serve them and the streaming
        // role's channels (I145) that play them.
        crate::library::MEDIA_LIBRARY,
        // I122: the streaming role.
        crate::streaming::STREAMING,
    ],
    commands: &[Command {
        name: "media-token",
        help: "  media-token\n             print a token a media_auth policy's secret signs, for a publisher\n             or player of the streaming role\n",
        run: crate::cli::media_token,
    }],
    admin: Some(admin),
    ..Package::new("akit-media")
};

/// What the console's media pages read of the running config and where its listeners listen
/// (I149): the config as it was applied, parsed, and each listener's bound port by name.
fn view(configs: &akit_admin::Configs, ports: &akit_module::Ports) -> crate::workbench::View {
    let cur = configs.current();
    let config = akit_config::from_json(cur.effective(), None)
        .ok()
        .map(Arc::new);
    crate::workbench::View::new(config, &ports())
}

fn admin(s: &mut AdminSetup<'_>) -> Result<Option<Box<dyn Running>>, String> {
    // A media library's uploads stream their bodies in, the reads held while each piece is
    // written (I149); its other endpoints read theirs themselves.
    s.opts.streamed.push(crate::library::admin::PREFIX);
    let key = crate::library::key(s.engine);
    let view: crate::workbench::ViewFn = {
        let (configs, ports) = (s.configs.clone(), Arc::clone(&s.ports));
        Arc::new(move || view(&configs, &ports))
    };
    {
        let view = Arc::clone(&view);
        s.opts.endpoints.push((
            crate::library::admin::PREFIX,
            Arc::new(move |ctx: &mut Context| {
                crate::library::admin::serve_with(key, Some(&view), ctx)
            }),
        ));
    }
    s.opts.endpoints.push((
        crate::channels::PREFIX,
        Arc::new(move |ctx: &mut Context| crate::channels::serve(key, ctx)),
    ));
    s.opts.endpoints.push((
        crate::channels::PUSH_PREFIX,
        Arc::new(move |ctx: &mut Context| crate::channels::serve_push(key, ctx)),
    ));
    // The console may load media from the listeners of the running `vod` and `hls` routes: the
    // origins are read again once the running config's version changes.
    s.opts.media_origins = Some({
        let view = Arc::clone(&view);
        let configs = s.configs.clone();
        let cached: Arc<Mutex<Option<(u64, crate::workbench::View)>>> = Arc::default();
        Arc::new(move |host: &str| {
            let n = configs.current().number;
            let mut g = cached.lock().unwrap_or_else(PoisonError::into_inner);
            if g.as_ref().is_none_or(|(m, _)| *m != n) {
                *g = Some((n, view()));
            }
            g.as_ref().map(|(_, v)| v.origins(host)).unwrap_or_default()
        })
    });
    for prefix in crate::workbench::PREFIXES {
        let view = Arc::clone(&view);
        s.opts.endpoints.push((
            prefix,
            Arc::new(move |ctx: &mut Context| crate::workbench::serve(key, &view, ctx)),
        ));
    }
    // The same endpoints, made in process for the assistant's media tools and the media steps
    // of its proposals (I168).
    {
        let view = Arc::clone(&view);
        s.opts.local.push((
            crate::library::admin::PREFIX,
            Arc::new(move |r: LocalRequest, reply| {
                crate::library::admin::local(
                    key,
                    Some(&view),
                    &r.method,
                    &r.path,
                    &r.query,
                    &r.body,
                    reply,
                );
            }),
        ));
    }
    for prefix in [crate::channels::PREFIX, crate::channels::PUSH_PREFIX] {
        s.opts.local.push((
            prefix,
            Arc::new(move |r: LocalRequest, reply| {
                reply(
                    crate::channels::local(key, &r.method, &r.path, &r.body).unwrap_or_else(|| {
                        Response::with_body(
                            404,
                            "application/json",
                            b"{\"error\":\"there is no such endpoint\"}\n".to_vec(),
                        )
                    }),
                );
            }),
        ));
    }
    for prefix in crate::workbench::PREFIXES {
        let view = Arc::clone(&view);
        s.opts.local.push((
            prefix,
            Arc::new(move |r: LocalRequest, reply| {
                crate::workbench::local(
                    key, &view, &r.method, &r.path, &r.query, &r.user, &r.body, reply,
                );
            }),
        ));
    }
    Ok(None)
}

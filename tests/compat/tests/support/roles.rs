//! The samples of the roles' fields (I98): for each field of `tunnel` and `llm`, a config that
//! sets it and either another that differs only in it, both valid, which akit-config must read as
//! different configs, or, for a field fit refuses in that role (`llm.hub.listen.hub_password`), the
//! refusal its check gives, not "unknown field".

/// How a sample shows its field is read.
pub(crate) enum Read {
    /// The two configs differ only in the field: their models differ.
    Differs(String),
    /// The config is refused by the field's own check, with this message.
    Refused(&'static str),
}

const H64: &str = "abababababababababababababababababababababababababababababababab";
const C64: &str = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";
const TOK_A: &str = "akitt1.0123456789abcdef.AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const TOK_B: &str = "akitt1.0123456789abcdef.BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
const HASH_A: &str = "$2a$04$5xt5UjNNUVWTqOgf9FDZm.bfWVyXg.U2as/rOFV.Ny5IQstc/jC26";
const HASH_B: &str = "$2a$04$5xt5UjNNUVWTqOgf9FDZm.bfWVyXg.U2as/rOFV.Ny5IQstc/jC27";
// Two self-signed EC certificates and their keys, made for this test (openssl, P-256).
const CERT_A: &str = r#""-----BEGIN CERTIFICATE-----\nMIIBZTCCAQygAwIBAgIUHbSe+D/8lFj//T18SoXsQ5N5lxIwCgYIKoZIzj0EAwIw\nGDEWMBQGA1UEAwwNYWtpdC1jb21wYXQtYTAgFw0yNjExMjYxODAwNTVaGA8yMTI2\nMTEwMjE4MDA1NVowGDEWMBQGA1UEAwwNYWtpdC1jb21wYXQtYTBZMBMGByqGSM49\nAgEGCCqGSM49AwEHA0IABG4Ytk27PBBxHipzgVQ+mSxIr6M1izYwkKaOp94tpRyw\nBVAj04tqJ/D61zCSbs/PZAdg3SnwxdZIkdzdHpKaatSjMjAwMB0GA1UdDgQWBBRr\nW6ncyPSw7Zln9PlqMPrHMuZ8xzAPBgNVHRMBAf8EBTADAQH/MAoGCCqGSM49BAMC\nA0cAMEQCIGRJ1EuS+IvbXnDJbpy3Zh9XwL3Ze4pODEGTojLkrZa3AiAPeOh36Jmg\n8ompTorBetXBf9zprsN4ju/gVrnx9kP2vw==\n-----END CERTIFICATE-----\n""#;
const CERT_B: &str = r#""-----BEGIN CERTIFICATE-----\nMIIBZTCCAQygAwIBAgIUQvpi0CyFqEPvJQ/AAu6rYTuLbbgwCgYIKoZIzj0EAwIw\nGDEWMBQGA1UEAwwNYWtpdC1jb21wYXQtYjAgFw0yNjExMjYxODAwNTVaGA8yMTI2\nMTEwMjE4MDA1NVowGDEWMBQGA1UEAwwNYWtpdC1jb21wYXQtYjBZMBMGByqGSM49\nAgEGCCqGSM49AwEHA0IABC2yqiOtizo6Sr+OEbtlnbpaldNhivg+74V3QI35HVMq\noQBmlcvppc8h++BhlnplRaQVwBP9MydrzpvGCdDMeISjMjAwMB0GA1UdDgQWBBS1\nK1Ub4N8OM4FiJ4lgdZFrFmKupzAPBgNVHRMBAf8EBTADAQH/MAoGCCqGSM49BAMC\nA0cAMEQCIHaGvD/kenQrXN2/+mY+XZgY4b//YqKPV1LcC0zSPpEWAiAdwOpm1iPb\nvFKWoAvCvTw/nfAEQccbQCAf48stio6fgw==\n-----END CERTIFICATE-----\n""#;
const KEY_A: &str = r#""-----BEGIN PRIVATE KEY-----\nMIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgmq0GaJ7+BFMNIKA6\nT5lJWwSi1ARPRp+jSg/dvCYZ+IWhRANCAARuGLZNuzwQcR4qc4FUPpksSK+jNYs2\nMJCmjqfeLaUcsAVQI9OLaifw+tcwkm7Pz2QHYN0p8MXWSJHc3R6SmmrU\n-----END PRIVATE KEY-----\n""#;
const KEY_B: &str = r#""-----BEGIN PRIVATE KEY-----\nMIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgGSSsv5aZQGjxoXnf\n70VTmS0ofXnQf+TYrPdF3/73hwmhRANCAAQtsqojrYs6Okq/jhG7ZZ26WpXTYYr4\nPu+Fd0CN+R1TKqEAZpXL6aXPIfvgYZZ6ZUWkFcAT/TMna86bxgnQzHiE\n-----END PRIVATE KEY-----\n""#;

fn q(s: &str) -> String {
    format!("\"{s}\"")
}

/// A field: its key, two values, and members it needs beside it (a value of "" leaves a member
/// the object needs out).
struct F {
    key: &'static str,
    a: String,
    b: Read,
    extra: Vec<(&'static str, String)>,
}

fn f(key: &'static str, a: impl Into<String>, b: impl Into<String>) -> F {
    F {
        key,
        a: a.into(),
        b: Read::Differs(b.into()),
        extra: Vec::new(),
    }
}

fn fx(
    key: &'static str,
    a: impl Into<String>,
    b: impl Into<String>,
    extra: &[(&'static str, &str)],
) -> F {
    F {
        key,
        a: a.into(),
        b: Read::Differs(b.into()),
        extra: extra.iter().map(|(k, v)| (*k, (*v).to_owned())).collect(),
    }
}

fn refused(key: &'static str, a: impl Into<String>, msg: &'static str) -> F {
    F {
        key,
        a: a.into(),
        b: Read::Refused(msg),
        extra: Vec::new(),
    }
}

/// An object's members: what it needs, then the field's extras over them, then the field.
fn members(need: &[(&str, String)], field: &F, value: &str) -> String {
    let mut out: Vec<(String, String)> = need
        .iter()
        .filter(|(k, _)| *k != field.key)
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect();
    for (k, v) in &field.extra {
        out.retain(|(o, _)| o != k);
        if !v.is_empty() {
            out.push(((*k).to_owned(), v.clone()));
        }
    }
    out.push((field.key.to_owned(), value.to_owned()));
    out.iter()
        .map(|(k, v)| format!("\"{k}\": {v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

type Wrap<'a> = &'a dyn Fn(&str) -> String;

fn emit(
    out: &mut Vec<(String, String, Read)>,
    path: &str,
    wrap: Wrap<'_>,
    need: &[(&str, String)],
    fields: Vec<F>,
) {
    for field in fields {
        let doc_a = wrap(&format!("{{{}}}", members(need, &field, &field.a)));
        let read = match &field.b {
            Read::Differs(b) => Read::Differs(wrap(&format!("{{{}}}", members(need, &field, b)))),
            Read::Refused(m) => Read::Refused(m),
        };
        out.push((format!("{path}.{}", field.key), doc_a, read));
    }
}

fn console(port: u16) -> String {
    format!(
        r#"{{"address": "127.0.0.1:{port}", "users": [{{"username": "a", "password_hash": "{HASH_A}"}}]}}"#
    )
}

fn access_fields() -> Vec<F> {
    vec![
        f("allow", r#"["10.0.0.0/8"]"#, r#"["10.0.0.0/9"]"#),
        f("deny", r#"["10.0.0.0/8"]"#, r#"["10.0.0.0/9"]"#),
        f("allow_files", r#"["a"]"#, r#"["b"]"#),
        f("deny_files", r#"["a"]"#, r#"["b"]"#),
    ]
}

/// A role's `console` and `access` at `path`, `wrap` putting members into the role.
fn console_and_access(
    out: &mut Vec<(String, String, Read)>,
    path: &str,
    wrap: Wrap<'_>,
    access: bool,
) {
    let c = format!("{path}.console");
    let cw = |m: &str| wrap(&format!(r#""console": {m}"#));
    let need = [
        ("address", q("127.0.0.1:7080")),
        (
            "users",
            format!(r#"[{{"username": "a", "password_hash": "{HASH_A}"}}]"#),
        ),
    ];
    emit(
        out,
        &c,
        &cw,
        &need,
        vec![
            f("address", q("127.0.0.1:7080"), q("127.0.0.1:7081")),
            fx(
                "cert_file",
                q("a.pem"),
                q("b.pem"),
                &[("key_file", r#""k.pem""#)],
            ),
            fx(
                "key_file",
                q("a.pem"),
                q("b.pem"),
                &[("cert_file", r#""c.pem""#)],
            ),
            f(
                "users",
                format!(r#"[{{"username": "a", "password_hash": "{HASH_A}"}}]"#),
                format!(r#"[{{"username": "b", "password_hash": "{HASH_A}"}}]"#),
            ),
            f("session_timeout", q("1m"), q("2m")),
            f("session_lifetime", q("1h"), q("2h")),
            f("max_sessions", "1", "2"),
            f("max_conns", "1", "2"),
            f("access", "{}", r#"{"allow": ["10.0.0.0/8"]}"#),
        ],
    );
    let uw = |m: &str| {
        wrap(&format!(
            r#""console": {{"address": "127.0.0.1:7080", "users": [{m}]}}"#
        ))
    };
    emit(
        out,
        &format!("{c}.users[]"),
        &uw,
        &[("username", q("a")), ("password_hash", q(HASH_A))],
        vec![
            f("username", q("a"), q("b")),
            f("password_hash", q(HASH_A), q(HASH_B)),
        ],
    );
    let aw = |m: &str| {
        wrap(&format!(
            r#""console": {{"address": "127.0.0.1:7080", "users": [{{"username": "a", "password_hash": "{HASH_A}"}}], "access": {m}}}"#
        ))
    };
    emit(out, &format!("{c}.access"), &aw, &[], access_fields());
    if access {
        let aw = |m: &str| wrap(&format!(r#""access": {m}"#));
        emit(out, &format!("{path}.access"), &aw, &[], access_fields());
    }
}

fn token_fields() -> Vec<F> {
    vec![
        f("id", q("0123456789abcdef"), q("0123456789abcde0")),
        f("name", q("a"), q("b")),
        f("hash", q(H64), q(C64)),
        f("created_at", "1", "2"),
        f("expires_at", "1", "2"),
        f("note", q("a"), q("b")),
        f("members", r#"["a"]"#, r#"["b"]"#),
    ]
}

fn tokens(out: &mut Vec<(String, String, Read)>, path: &str, wrap: Wrap<'_>) {
    let tw = |m: &str| wrap(&format!(r#""tokens": [{m}]"#));
    emit(
        out,
        &format!("{path}.tokens[]"),
        &tw,
        &[
            ("id", q("0123456789abcdef")),
            ("name", q("a")),
            ("hash", q(H64)),
        ],
        token_fields(),
    );
}

fn uplinks(out: &mut Vec<(String, String, Read)>, path: &str, wrap: Wrap<'_>) {
    let hw = |m: &str| wrap(&format!(r#""hubs": [{m}]"#));
    emit(
        out,
        &format!("{path}.hubs[]"),
        &hw,
        &[
            ("endpoints", r#"[{"address": "127.0.0.1:7000"}]"#.to_owned()),
            ("password", q("p")),
        ],
        vec![
            f("name", q("a"), q("b")),
            f(
                "endpoints",
                r#"[{"address": "127.0.0.1:7000"}]"#,
                r#"[{"address": "127.0.0.1:7001"}]"#,
            ),
            fx("token", q(TOK_A), q(TOK_B), &[("password", "")]),
            f("password", q("a"), q("b")),
            f("body_password", q("a"), q("b")),
            f("pin", q(H64), q(C64)),
            f("quic_pin", q(H64), q(C64)),
            f("ca_file", q("a.pem"), q("b.pem")),
            f("quic_insecure", "true", "false"),
            f("pool_size", "1", "2"),
            f("dial_timeout", q("1s"), q("2s")),
            f("call_timeout", q("1s"), q("2s")),
            f("retry_interval", q("1s"), q("2s")),
            f("ping_interval", q("1s"), q("2s")),
            f("ping_timeout", q("1s"), q("2s")),
        ],
    );
    let ew = |m: &str| {
        wrap(&format!(
            r#""hubs": [{{"password": "p", "endpoints": [{m}, {{"address": "127.0.0.1:7999"}}]}}]"#
        ))
    };
    emit(
        out,
        &format!("{path}.hubs[].endpoints[]"),
        &ew,
        &[("address", q("127.0.0.1:7000"))],
        vec![
            f("address", q("127.0.0.1:7000"), q("127.0.0.1:7001")),
            f("disabled", "true", "false"),
        ],
    );
}

fn tunnel(out: &mut Vec<(String, String, Read)>) {
    out.push((
        "tunnel".into(),
        r#"{"tunnel": {}}"#.into(),
        Read::Differs(r#"{"tunnel": {"hub": {}}}"#.into()),
    ));
    let uplink = r#"[{"endpoints": [{"address": "127.0.0.1:7000"}], "password": "p"}]"#;
    // The hub.
    let hub = |m: &str| format!(r#"{{"tunnel": {{"hub": {m}}}}}"#);
    out.push((
        "tunnel.hub".into(),
        hub("{}"),
        Read::Differs(hub(r#"{"name": "a"}"#)),
    ));
    let hw = |m: &str| hub(&format!("{{{m}}}"));
    emit(
        out,
        "tunnel.hub",
        &|m: &str| hub(m),
        &[],
        vec![
            f("name", q("a"), q("b")),
            f("password", q("a"), q("b")),
            f(
                "tokens",
                "[]",
                format!(r#"[{{"id": "0123456789abcdef", "name": "a", "hash": "{H64}"}}]"#),
            ),
            f("body_password", q("a"), q("b")),
            f(
                "listeners",
                "[]",
                r#"[{"protocol": "tcp", "address": "127.0.0.1:7000"}]"#,
            ),
            f("access", "{}", r#"{"allow": ["10.0.0.0/8"]}"#),
            fx(
                "console_socket",
                r#"{"address": "127.0.0.1:7002"}"#,
                r#"{"address": "127.0.0.1:7003"}"#,
                &[("password", r#""p""#), ("console", &console(7080))],
            ),
            f("quic", "{}", r#"{"idle_timeout": "5s"}"#),
            f("register_timeout", q("1s"), q("2s")),
            f("call_timeout", q("1s"), q("2s")),
            f("max_links", "1", "2"),
            f("max_unregistered", "1", "2"),
            f("max_unregistered_per_ip", "1", "2"),
            f("max_links_per_peer", "1", "2"),
            f("max_peers", "1", "2"),
            f("max_tunnels", "1", "2"),
            f("allow_proxy_services", "true", "false"),
            f("console", console(7080), console(7081)),
        ],
    );
    let lw = |m: &str| hw(&format!(r#""listeners": [{m}]"#));
    emit(
        out,
        "tunnel.hub.listeners[]",
        &lw,
        &[("protocol", q("tcp")), ("address", q("127.0.0.1:7000"))],
        vec![
            f("protocol", q("tcp"), q("ws")),
            f("address", q("127.0.0.1:7000"), q("127.0.0.1:7001")),
            fx("path", q("/a"), q("/b"), &[("protocol", r#""ws""#)]),
            fx(
                "cert_file",
                q("a.pem"),
                q("b.pem"),
                &[("protocol", r#""tls""#), ("key_file", r#""k.pem""#)],
            ),
            fx(
                "key_file",
                q("a.pem"),
                q("b.pem"),
                &[("protocol", r#""tls""#), ("cert_file", r#""c.pem""#)],
            ),
        ],
    );
    let sw = |m: &str| {
        hw(&format!(
            r#""password": "p", "console": {}, "console_socket": {m}"#,
            console(7080)
        ))
    };
    emit(
        out,
        "tunnel.hub.console_socket",
        &sw,
        &[("address", q("127.0.0.1:7002"))],
        vec![
            f("address", q("127.0.0.1:7002"), q("127.0.0.1:7003")),
            f("password", q("a"), q("b")),
            f("max_conns", "1", "2"),
        ],
    );
    let qw = |m: &str| hw(&format!(r#""quic": {m}"#));
    emit(
        out,
        "tunnel.hub.quic",
        &qw,
        &[],
        vec![
            fx("cert", CERT_A, CERT_B, &[("key", KEY_A)]),
            fx("key", KEY_A, KEY_B, &[("cert", CERT_A)]),
            f("idle_timeout", q("1s"), q("2s")),
            f("keep_alive", q("1s"), q("2s")),
            f("handshake_timeout", q("1s"), q("2s")),
            f("max_handshakes", "1", "2"),
        ],
    );
    tokens(out, "tunnel.hub", &hw);
    console_and_access(out, "tunnel.hub", &hw, true);

    // The node.
    let node = |m: &str| format!(r#"{{"tunnel": {{"node": {m}}}}}"#);
    out.push((
        "tunnel.node".into(),
        node("{}"),
        Read::Differs(node(r#"{"name": "a"}"#)),
    ));
    let nw = |m: &str| node(&format!("{{{m}}}"));
    emit(
        out,
        "tunnel.node",
        &|m: &str| node(m),
        &[],
        vec![
            f("name", q("a"), q("b")),
            f("meta", r#"{"a": "1"}"#, r#"{"a": "2"}"#),
            f("hubs", "[]", uplink),
            f(
                "services",
                "[]",
                r#"[{"name": "s", "address": "127.0.0.1:22"}]"#,
            ),
            f("allow_hub_services", "true", "false"),
            f("dial_timeout", q("1s"), q("2s")),
            f("idle_timeout", q("1s"), q("2s")),
            f("max_tunnels", "1", "2"),
            f("console", console(7080), console(7081)),
        ],
    );
    uplinks(out, "tunnel.node", &nw);
    let svw = |m: &str| nw(&format!(r#""services": [{m}]"#));
    emit(
        out,
        "tunnel.node.services[]",
        &svw,
        &[("name", q("s")), ("address", q("127.0.0.1:22"))],
        vec![
            f("name", q("a"), q("b")),
            f("address", q("127.0.0.1:22"), q("127.0.0.1:23")),
            f("description", q("a"), q("b")),
        ],
    );
    console_and_access(out, "tunnel.node", &nw, false);

    // The proxy.
    let proxy = |m: &str| format!(r#"{{"tunnel": {{"proxy": {m}}}}}"#);
    out.push((
        "tunnel.proxy".into(),
        proxy("{}"),
        Read::Differs(proxy(r#"{"name": "a"}"#)),
    ));
    let pw = |m: &str| proxy(&format!("{{{m}}}"));
    emit(
        out,
        "tunnel.proxy",
        &|m: &str| proxy(m),
        &[],
        vec![
            f("name", q("a"), q("b")),
            f("meta", r#"{"a": "1"}"#, r#"{"a": "2"}"#),
            f("hubs", "[]", uplink),
            f(
                "forwards",
                "[]",
                r#"[{"listen": "127.0.0.1:1", "node": "n", "service": "s"}]"#,
            ),
            f(
                "web_proxies",
                "[]",
                r#"[{"listen": "127.0.0.1:2", "url": "ws://h:1/", "password": "p"}]"#,
            ),
            f("access", "{}", r#"{"allow": ["10.0.0.0/8"]}"#),
            f("open_timeout", q("1s"), q("2s")),
            f("idle_timeout", q("1s"), q("2s")),
            f("max_tunnels", "1", "2"),
            f("console", console(7080), console(7081)),
        ],
    );
    uplinks(out, "tunnel.proxy", &pw);
    let fw = |m: &str| {
        pw(&format!(
            r#""hubs": [{{"name": "a", "endpoints": [{{"address": "127.0.0.1:7000"}}], "password": "p"}}, {{"name": "b", "endpoints": [{{"address": "127.0.0.1:7001"}}], "password": "p"}}], "forwards": [{m}]"#
        ))
    };
    emit(
        out,
        "tunnel.proxy.forwards[]",
        &fw,
        &[
            ("listen", q("127.0.0.1:1")),
            ("node", q("n")),
            ("service", q("s")),
        ],
        vec![
            f("listen", q("127.0.0.1:1"), q("127.0.0.1:2")),
            f("node", q("a"), q("b")),
            f("service", q("a"), q("b")),
            f("hub", q("a"), q("b")),
        ],
    );
    let ww = |m: &str| pw(&format!(r#""web_proxies": [{m}]"#));
    emit(
        out,
        "tunnel.proxy.web_proxies[]",
        &ww,
        &[
            ("listen", q("127.0.0.1:2")),
            ("url", q("ws://h:1/")),
            ("password", q("p")),
        ],
        vec![
            f("name", q("a"), q("b")),
            f("listen", q("127.0.0.1:2"), q("127.0.0.1:3")),
            f("url", q("ws://h:1/"), q("ws://h:2/")),
            f("password", q("a"), q("b")),
            f("max_conns", "1", "2"),
        ],
    );
    console_and_access(out, "tunnel.proxy", &pw, true);
}

fn llm(out: &mut Vec<(String, String, Read)>) {
    out.push((
        "llm".into(),
        r#"{"llm": {}}"#.into(),
        Read::Differs(r#"{"llm": {"hub": {}}}"#.into()),
    ));
    for (role, peer_role, other_role) in [
        ("hub", "node", "proxy"),
        ("node", "hub", "proxy"),
        ("proxy", "hub", "node"),
    ] {
        let path = format!("llm.{role}");
        let whole = |m: &str| format!(r#"{{"llm": {{"{role}": {m}}}}}"#);
        out.push((
            path.clone(),
            whole("{}"),
            Read::Differs(whole(r#"{"name": "a"}"#)),
        ));
        let rw = |m: &str| whole(&format!("{{{m}}}"));
        let peer =
            format!(r#"[{{"address": "127.0.0.1:1", "password": "p", "role": "{peer_role}"}}]"#);
        let mut fields = vec![
            f("id", q("a"), q("b")),
            f("name", q("a"), q("b")),
            f("console", console(7080), console(7081)),
            f(
                "listen",
                r#"{"address": "127.0.0.1:9200"}"#,
                r#"{"address": "127.0.0.1:9201"}"#,
            ),
            f("access", "{}", r#"{"allow": ["10.0.0.0/8"]}"#),
            f(
                "tokens",
                "[]",
                format!(r#"[{{"id": "0123456789abcdef", "name": "a", "hash": "{H64}"}}]"#),
            ),
            f("peers", "[]", peer.as_str()),
            f("limits", "{}", r#"{"max_conns": 1}"#),
        ];
        match role {
            "hub" => fields.push(f("max_nodes", "1", "2")),
            "node" => fields.extend([
                f("description", q("a"), q("b")),
                f(
                    "models",
                    "[]",
                    r#"[{"name": "m", "api": "openai", "base_url": "http://h"}]"#,
                ),
                f("settings", "{}", r#"{"allow_hub_manage": true}"#),
                f("proxy", "{}", r#"{"timeout": "1m"}"#),
            ]),
            _ => fields.extend([
                f(
                    "api",
                    r#"{"address": "127.0.0.1:9300"}"#,
                    r#"{"address": "127.0.0.1:9301"}"#,
                ),
                f(
                    "api_keys",
                    "[]",
                    format!(r#"[{{"id": "0123456789abcdef", "name": "k", "hash": "{H64}"}}]"#),
                ),
            ]),
        }
        emit(out, &path, &|m: &str| whole(m), &[], fields);
        // listen: a role's own password is refused on its own listener.
        let lw = |m: &str| rw(&format!(r#""listen": {m}"#));
        let mut lf = vec![
            f("address", q("127.0.0.1:9200"), q("127.0.0.1:9201")),
            f("password", q("a"), q("b")),
            fx(
                "cert_file",
                q("a.pem"),
                q("b.pem"),
                &[("key_file", r#""k.pem""#)],
            ),
            fx(
                "key_file",
                q("a.pem"),
                q("b.pem"),
                &[("cert_file", r#""c.pem""#)],
            ),
            f("self_signed", "true", "false"),
            fx("cert", CERT_A, CERT_B, &[("key", KEY_A)]),
            fx("key", KEY_A, KEY_B, &[("cert", CERT_A)]),
        ];
        for r in ["node", "proxy", "hub"] {
            let key: &'static str = match r {
                "node" => "node_password",
                "proxy" => "proxy_password",
                _ => "hub_password",
            };
            if r == role {
                lf.push(refused(
                    key,
                    q("a"),
                    match role {
                        "hub" => "a hub takes no links from hubs",
                        "node" => "a node takes no links from nodes",
                        _ => "a proxy takes no links from proxys",
                    },
                ));
            } else {
                lf.push(f(key, q("a"), q("b")));
            }
        }
        emit(
            out,
            &format!("{path}.listen"),
            &lw,
            &[("address", q("127.0.0.1:9200"))],
            lf,
        );
        let pw = |m: &str| rw(&format!(r#""peers": [{m}]"#));
        emit(
            out,
            &format!("{path}.peers[]"),
            &pw,
            &[
                ("address", q("127.0.0.1:1")),
                ("password", q("p")),
                ("role", q(peer_role)),
            ],
            vec![
                f("address", q("127.0.0.1:1"), q("127.0.0.1:2")),
                fx("token", q(TOK_A), q(TOK_B), &[("password", "")]),
                f("password", q("a"), q("b")),
                f("role", q(peer_role), q(other_role)),
                f("pin", q(H64), q(C64)),
                f("ca_file", q("a.pem"), q("b.pem")),
                fx("server_name", q("a"), q("b"), &[("ca_file", r#""ca.pem""#)]),
            ],
        );
        let limw = |m: &str| rw(&format!(r#""limits": {m}"#));
        emit(
            out,
            &format!("{path}.limits"),
            &limw,
            &[],
            vec![
                f("max_conns", "1", "2"),
                f("max_inflight", "1", "2"),
                f("ping_interval", q("1s"), q("2s")),
                f("slow_timeout", q("1s"), q("2s")),
                f("retry_interval", q("1s"), q("2s")),
                f("stream_idle", q("1s"), q("2s")),
            ],
        );
        tokens(out, &path, &rw);
        console_and_access(out, &path, &rw, true);
        if role == "node" {
            let mw = |m: &str| rw(&format!(r#""models": [{m}]"#));
            emit(
                out,
                "llm.node.models[]",
                &mw,
                &[
                    ("name", q("m")),
                    ("api", q("openai")),
                    ("base_url", q("http://h")),
                ],
                vec![
                    f("name", q("a"), q("b")),
                    f("api", q("openai"), q("ollama")),
                    f("base_url", q("http://h"), q("http://i")),
                    f("upstream", q("a"), q("b")),
                    f("api_key", q("a"), q("b")),
                    fx(
                        "api_version",
                        q("v1"),
                        q("v2"),
                        &[("api", r#""azure_openai""#)],
                    ),
                    f("disabled", "true", "false"),
                    f("description", q("a"), q("b")),
                    f("max_inflight", "1", "2"),
                ],
            );
            let sw = |m: &str| rw(&format!(r#""settings": {m}"#));
            emit(
                out,
                "llm.node.settings",
                &sw,
                &[],
                vec![
                    f("allow_hub_manage", "true", "false"),
                    f("gpu_sudo", "true", "false"),
                    f("refresh_interval", q("10s"), q("20s")),
                    f("job_timeout", q("20s"), q("30s")),
                    f("gpu_data_dir", q("a"), q("b")),
                ],
            );
            let xw = |m: &str| rw(&format!(r#""proxy": {m}"#));
            emit(
                out,
                "llm.node.proxy",
                &xw,
                &[],
                vec![
                    f("connect_timeout", q("1s"), q("2s")),
                    f("first_byte_timeout", q("1s"), q("2s")),
                    f("idle_timeout", q("1s"), q("2s")),
                    f("timeout", q("1s"), q("2s")),
                    f("max_inflight", "1", "2"),
                    f("max_body_bytes", "1", "2"),
                ],
            );
        }
        if role == "proxy" {
            let aw = |m: &str| rw(&format!(r#""api": {m}"#));
            emit(
                out,
                "llm.proxy.api",
                &aw,
                &[("address", q("127.0.0.1:9300"))],
                vec![
                    f("address", q("127.0.0.1:9300"), q("127.0.0.1:9301")),
                    fx(
                        "cert_file",
                        q("a.pem"),
                        q("b.pem"),
                        &[("key_file", r#""k.pem""#)],
                    ),
                    fx(
                        "key_file",
                        q("a.pem"),
                        q("b.pem"),
                        &[("cert_file", r#""c.pem""#)],
                    ),
                    f("max_body_bytes", "1", "2"),
                    f("max_conns", "1", "2"),
                    f("max_inflight", "1", "2"),
                    f("first_byte_timeout", q("1s"), q("2s")),
                    f("timeout", q("1s"), q("2s")),
                ],
            );
            let kw = |m: &str| rw(&format!(r#""api_keys": [{m}]"#));
            emit(
                out,
                "llm.proxy.api_keys[]",
                &kw,
                &[
                    ("id", q("0123456789abcdef")),
                    ("name", q("k")),
                    ("hash", q(H64)),
                ],
                vec![
                    f("id", q("0123456789abcdef"), q("0123456789abcde0")),
                    f("name", q("a"), q("b")),
                    f("prefix", q("a"), q("b")),
                    f("hash", q(H64), q(C64)),
                    f("created_at", "1", "2"),
                ],
            );
        }
    }
}

/// The WebRTC roles' fields (I110), and the `whip`, `whep` and `webrtc_proxy` handlers' params.
fn webrtc(out: &mut Vec<(String, String, Read)>) {
    let turn_need = [
        ("listen", r#"["127.0.0.1:3478"]"#.to_owned()),
        ("realm", q("r")),
        ("relay_ip", q("10.0.0.5")),
        ("secret", q("s")),
    ];
    let turn_min =
        r#"{"listen": ["127.0.0.1:3478"], "realm": "r", "relay_ip": "10.0.0.5", "secret": "s"}"#;
    let w = |m: &str| format!(r#"{{"webrtc": {m}}}"#);
    out.push((
        "webrtc".into(),
        w("{}"),
        Read::Differs(w(r#"{"media": {"listen": "127.0.0.1:8189"}}"#)),
    ));
    emit(
        out,
        "webrtc",
        &w,
        &[],
        vec![
            f("turn", turn_min, turn_min.replace("\"r\"", "\"q\"")),
            f(
                "media",
                r#"{"listen": "127.0.0.1:8189"}"#,
                r#"{"listen": "127.0.0.1:8188"}"#,
            ),
            f(
                "proxy",
                r#"{"listen": "127.0.0.1:8190"}"#,
                r#"{"listen": "127.0.0.1:8191"}"#,
            ),
        ],
    );
    // The TURN server.
    let tw = |m: &str| w(&format!(r#"{{"turn": {m}}}"#));
    let tls = |cert: &str| {
        format!(r#"{{"certificates": [{{"cert_file": "{cert}", "key_file": "k.pem"}}]}}"#)
    };
    emit(
        out,
        "webrtc.turn",
        &tw,
        &turn_need,
        vec![
            f("listen", r#"["127.0.0.1:3478"]"#, r#"["127.0.0.1:3479"]"#),
            f("listen_tcp", "[]", r#"["127.0.0.1:3478"]"#),
            fx(
                "listen_tls",
                r#"["127.0.0.1:5349"]"#,
                r#"["127.0.0.1:5350"]"#,
                &[("tls", &tls("c.pem"))],
            ),
            f("mptcp", "true", "false"),
            fx(
                "tls",
                tls("a.pem"),
                tls("b.pem"),
                &[("listen_tls", r#"["127.0.0.1:5349"]"#)],
            ),
            f("access", "{}", r#"{"allow": ["10.0.0.0/8"]}"#),
            f("realm", q("r"), q("q")),
            f(
                "users",
                r#"[{"name": "a", "password": "p"}]"#,
                r#"[{"name": "b", "password": "p"}]"#,
            ),
            f("secret", q("s"), q("t")),
            f("relay_ip", q("10.0.0.5"), q("10.0.0.6")),
            f("public_ip", q("203.0.113.5"), q("203.0.113.6")),
            fx("port_min", "1000", "1001", &[("port_max", "2000")]),
            fx("port_max", "2000", "2001", &[("port_min", "1000")]),
            f("max_allocations", "1", "2"),
            f("max_allocations_per_user", "1", "2"),
            f("max_permissions", "1", "2"),
            f("max_channels", "1", "2"),
            f("max_stream_message", "4096", "4097"),
            f("stream_idle_timeout", q("1s"), q("2s")),
            f("user_bandwidth", "1", "2"),
            f("default_lifetime", q("1m"), q("2m")),
            f("max_lifetime", q("1h"), q("2h")),
            f("nonce_lifetime", q("1m"), q("2m")),
            f("nonce_secret", q("a"), q("b")),
            f("allowed_peers", r#"["10.0.0.0/8"]"#, r#"["10.0.0.0/9"]"#),
            f("denied_peers", r#"["10.0.0.0/8"]"#, r#"["10.0.0.0/9"]"#),
        ],
    );
    let base =
        r#""listen": ["127.0.0.1:3478"], "realm": "r", "relay_ip": "10.0.0.5", "secret": "s""#;
    let tlsw = |m: &str| {
        tw(&format!(
            r#"{{{base}, "listen_tls": ["127.0.0.1:5349"], "tls": {m}}}"#
        ))
    };
    emit(
        out,
        "webrtc.turn.tls",
        &tlsw,
        &[],
        vec![f(
            "certificates",
            r#"[{"cert_file": "a.pem", "key_file": "k.pem"}]"#,
            r#"[{"cert_file": "b.pem", "key_file": "k.pem"}]"#,
        )],
    );
    let cw = |m: &str| tlsw(&format!(r#"{{"certificates": [{m}]}}"#));
    emit(
        out,
        "webrtc.turn.tls.certificates[]",
        &cw,
        &[("cert_file", q("c.pem")), ("key_file", q("k.pem"))],
        vec![
            f("cert_file", q("a.pem"), q("b.pem")),
            f("key_file", q("a.pem"), q("b.pem")),
        ],
    );
    let uw = |m: &str| tw(&format!(r#"{{{base}, "users": [{m}]}}"#));
    emit(
        out,
        "webrtc.turn.users[]",
        &uw,
        &[("name", q("a")), ("password", q("p"))],
        vec![
            f("name", q("a"), q("b")),
            f("password", q("p"), q("q")),
            fx(
                "key",
                q("0123456789abcdef0123456789abcdef"),
                q("0123456789abcdef0123456789abcdee"),
                &[("password", "")],
            ),
        ],
    );
    let aw = |m: &str| tw(&format!(r#"{{{base}, "access": {m}}}"#));
    emit(out, "webrtc.turn.access", &aw, &[], access_fields());
    // The media server; webrtc.turn beside it, whose secret turn_urls needs.
    let mw = |m: &str| w(&format!(r#"{{"turn": {turn_min}, "media": {m}}}"#));
    emit(
        out,
        "webrtc.media",
        &mw,
        &[("listen", q("127.0.0.1:8189"))],
        vec![
            f("listen", q("127.0.0.1:8189"), q("127.0.0.1:8188")),
            f("public_ips", r#"["203.0.113.5"]"#, r#"["203.0.113.6"]"#),
            f("access", "{}", r#"{"allow": ["10.0.0.0/8"]}"#),
            f(
                "ice_servers",
                r#"[{"urls": ["stun:a"]}]"#,
                r#"[{"urls": ["stun:b"]}]"#,
            ),
            f("turn_urls", r#"["turn:a"]"#, r#"["turn:b"]"#),
            f("turn_credential_ttl", q("1m"), q("2m")),
            f("codecs", r#"["opus"]"#, r#"["VP8"]"#),
            f("max_peer_connections", "1", "2"),
            f("max_streams", "1", "2"),
            f("max_viewers", "1", "2"),
            f("max_bitrate", "1", "2"),
            f("max_sdp_bytes", "1", "2"),
            f("connect_timeout", q("1s"), q("2s")),
            f("ice_timeout", q("1s"), q("2s")),
            f("key_frame_interval", q("1s"), q("2s")),
        ],
    );
    let maw = |m: &str| mw(&format!(r#"{{"listen": "127.0.0.1:8189", "access": {m}}}"#));
    emit(out, "webrtc.media.access", &maw, &[], access_fields());
    let iw = |m: &str| {
        mw(&format!(
            r#"{{"listen": "127.0.0.1:8189", "ice_servers": [{m}]}}"#
        ))
    };
    emit(
        out,
        "webrtc.media.ice_servers[]",
        &iw,
        &[("urls", r#"["stun:a"]"#.to_owned())],
        vec![
            f("urls", r#"["stun:a"]"#, r#"["stun:b"]"#),
            f("username", q("a"), q("b")),
            f("credential", q("a"), q("b")),
        ],
    );
    // The proxy.
    let pw = |m: &str| w(&format!(r#"{{"proxy": {m}}}"#));
    emit(
        out,
        "webrtc.proxy",
        &pw,
        &[("listen", q("127.0.0.1:8190"))],
        vec![
            f("listen", q("127.0.0.1:8190"), q("127.0.0.1:8191")),
            f("public_ips", r#"["203.0.113.5"]"#, r#"["203.0.113.6"]"#),
            f("access", "{}", r#"{"allow": ["10.0.0.0/8"]}"#),
            f("max_sessions", "1", "2"),
            f("max_relays", "1", "2"),
            f("session_timeout", q("1s"), q("2s")),
            f("idle_timeout", q("1s"), q("2s")),
            f("relay_ip", q("10.0.0.5"), q("10.0.0.6")),
            fx("port_min", "1000", "1001", &[("port_max", "2000")]),
            fx("port_max", "2000", "2001", &[("port_min", "1000")]),
        ],
    );
    let paw = |m: &str| pw(&format!(r#"{{"listen": "127.0.0.1:8190", "access": {m}}}"#));
    emit(out, "webrtc.proxy.access", &paw, &[], access_fields());
    // The handlers.
    let route = |module: &str, params: &str| {
        format!(
            r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "routes": [{{"handler": {{"module": "{module}"{params}}}}}]}}"#
        )
    };
    for h in ["whip", "whep"] {
        let other = if h == "whip" { "whep" } else { "whip" };
        out.push((
            format!("routes[].handler<{h}>"),
            route(h, ""),
            Read::Differs(route(other, "")),
        ));
        out.push((
            format!("routes[].handler<{h}>.params"),
            route(h, ""),
            Read::Differs(route(h, r#", "params": {"stream": "a"}"#)),
        ));
        out.push((
            format!("routes[].handler<{h}>.params.stream"),
            route(h, r#", "params": {"stream": "a"}"#),
            Read::Differs(route(h, r#", "params": {"stream": "b"}"#)),
        ));
        // I126: a media_auth policy.
        let auth = |a: &str| {
            format!(
                r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "media_auth": [{{"name": "p", "public": ["play"]}}, {{"name": "q", "public": ["publish"]}}], "routes": [{{"handler": {{"module": "{h}", "params": {{"auth": "{a}"}}}}}}]}}"#
            )
        };
        out.push((
            format!("routes[].handler<{h}>.params.auth"),
            auth("p"),
            Read::Differs(auth("q")),
        ));
    }
    let wp = |m: &str| route("webrtc_proxy", &format!(r#", "params": {m}"#));
    out.push((
        "routes[].handler<webrtc_proxy>".into(),
        wp(r#"{"upstream": "m"}"#),
        Read::Differs(route("whip", "")),
    ));
    out.push((
        "routes[].handler<webrtc_proxy>.params".into(),
        wp(r#"{"upstream": "m"}"#),
        Read::Differs(wp(r#"{"upstream": "m", "timeout": "1s"}"#)),
    ));
    emit(
        out,
        "routes[].handler<webrtc_proxy>.params",
        &wp,
        &[("upstream", q("m"))],
        vec![
            f("upstream", q("m"), q("n")),
            f(
                "media_addrs",
                r#"{"10.0.0.2:8080": "10.0.0.2"}"#,
                r#"{"10.0.0.2:8080": "10.0.0.3"}"#,
            ),
            f("timeout", q("1s"), q("2s")),
            f("max_sdp_bytes", "1", "2"),
            f("action", q("publish"), q("play")),
        ],
    );
    // I126: `auth`, a media_auth policy, with its action.
    let pa = |a: &str| {
        format!(
            r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "upstreams": [{{"name": "m", "addresses": ["10.0.0.2:8080"]}}], "media_auth": [{{"name": "p", "public": ["play"]}}, {{"name": "q", "public": ["publish"]}}], "routes": [{{"handler": {{"module": "webrtc_proxy", "params": {{"upstream": "m", "action": "publish", "auth": "{a}"}}}}}}]}}"#
        )
    };
    out.push((
        "routes[].handler<webrtc_proxy>.params.auth".into(),
        pa("p"),
        Read::Differs(pa("q")),
    ));
}

/// I150: `bittorrent`'s client and tracker.
fn bittorrent(out: &mut Vec<(String, String, Read)>) {
    out.push((
        "bittorrent".into(),
        r#"{"bittorrent": {}}"#.into(),
        Read::Differs(r#"{"bittorrent": {"tracker": {}}}"#.into()),
    ));
    let client = |m: &str| format!(r#"{{"bittorrent": {{"client": {m}}}}}"#);
    out.push((
        "bittorrent.client".into(),
        r#"{"bittorrent": {"tracker": {}}}"#.into(),
        Read::Differs(client(r#"{"listen": "127.0.0.1:6881", "data_dir": "d"}"#)),
    ));
    let need = [("listen", q("127.0.0.1:6881")), ("data_dir", q("d"))];
    emit(
        out,
        "bittorrent.client",
        &|m: &str| client(m),
        &need,
        vec![
            f("listen", q("127.0.0.1:6881"), q("127.0.0.1:6882")),
            f("data_dir", q("a"), q("b")),
            f("download_dir", q("a"), q("b")),
            f("encryption", q("allow"), q("require")),
            f("dht", "true", "false"),
            f("pex", "true", "false"),
            f("utp", "true", "false"),
            f("lsd", "true", "false"),
            f("disk_workers", "1", "2"),
            f("save_interval", q("1s"), q("2s")),
            f("limits", "{}", r#"{"upload_rate": 1}"#),
            f("console", console(7080), console(7081)),
            f("categories", "[]", r#"[{"name": "a"}]"#),
            f("watch_dir", q("a"), q("b")),
            f("watch_interval", q("1s"), q("2s")),
            f("watch_max_files", "1", "2"),
            f("url_timeout", q("1s"), q("2s")),
            f("alt_speed", "{}", r#"{"upload_rate": 1}"#),
            f("publish", "[]", r#"[{"name": "a", "dir": "/srv/a"}]"#),
            f("access", "{}", r#"{"allow": ["10.0.0.0/8"]}"#),
            f("disk_queue_bytes", "1", "2"),
            f("rss", "{}", r#"{"history_size": 5}"#),
        ],
    );
    // I159: the RSS auto-download.
    let rss = |m: &str| {
        client(&format!(
            r#"{{"listen": "127.0.0.1:6881", "data_dir": "d", "categories": [{{"name": "tv"}}, {{"name": "tv2"}}], "rss": {m}}}"#
        ))
    };
    emit(
        out,
        "bittorrent.client.rss",
        &rss,
        &[],
        vec![
            f("feeds", "[]", r#"[{"name": "a", "url": "http://x/"}]"#),
            f("rules", "[]", r#"[{"name": "a"}]"#),
            f("history_size", "500", "600"),
            f("max_feed_bytes", "1", "2"),
            f("timeout", q("1s"), q("2s")),
        ],
    );
    let rf = |m: &str| rss(&format!(r#"{{"feeds": [{m}]}}"#));
    emit(
        out,
        "bittorrent.client.rss.feeds[]",
        &rf,
        &[("name", q("a")), ("url", q("http://x/"))],
        vec![
            f("name", q("a"), q("b")),
            f("url", q("http://x/"), q("https://y/")),
            f("interval", q("1m"), q("2m")),
            f("enabled", "true", "false"),
            f("max_items", "1", "2"),
            f("headers", r#"{"Cookie": "a"}"#, r#"{"Cookie": "b"}"#),
            f("headers_env", r#"{"X-A": "A"}"#, r#"{"X-A": "B"}"#),
        ],
    );
    let rr = |m: &str| {
        rss(&format!(
            r#"{{"feeds": [{{"name": "a", "url": "http://x/"}}], "rules": [{m}]}}"#
        ))
    };
    emit(
        out,
        "bittorrent.client.rss.rules[]",
        &rr,
        &[("name", q("r"))],
        vec![
            f("name", q("r"), q("s")),
            f("feeds", "[]", r#"["a"]"#),
            f("patterns", r#"["*a*"]"#, r#"["re:b"]"#),
            f("exclude", r#"["*a*"]"#, r#"["re:b"]"#),
            f("category", q("tv"), q("tv2")),
            f("paused", "true", "false"),
            f("min_size", "1", "2"),
            f("max_size", "10", "20"),
            f("episodes", "true", "false"),
            f("max_per_poll", "1", "2"),
            f("enabled", "true", "false"),
        ],
    );
    let pw = |m: &str| {
        client(&format!(
            r#"{{"listen": "127.0.0.1:6881", "data_dir": "d", "publish": [{m}]}}"#
        ))
    };
    emit(
        out,
        "bittorrent.client.publish[]",
        &pw,
        &[("name", q("a")), ("dir", q("/srv/a"))],
        vec![
            f("name", q("a"), q("b")),
            f("dir", q("/srv/a"), q("/srv/b")),
            f("mode", q("per_file"), q("whole_dir")),
            f("web_seed", q("http://x/a/"), q("http://y/a/")),
            f("announce", r#"["http://x/announce"]"#, r#"["udp://x:1"]"#),
            f("private", "true", "false"),
            f("piece_length", "16384", "32768"),
            f("files", r#"["*.iso"]"#, r#"["*.img"]"#),
            f("exclude", r#"["*.part"]"#, r#"["*.tmp"]"#),
            f("check_interval", q("1s"), q("2s")),
            f("max_files", "1", "2"),
            f("max_total_bytes", "1", "2"),
            f("max_hashing", "1", "2"),
        ],
    );
    let aw = |m: &str| {
        client(&format!(
            r#"{{"listen": "127.0.0.1:6881", "data_dir": "d", "alt_speed": {m}}}"#
        ))
    };
    emit(
        out,
        "bittorrent.client.alt_speed",
        &aw,
        &[],
        vec![
            f("upload_rate", "1", "2"),
            f("download_rate", "1", "2"),
            f("schedules", "[]", r#"[{"from": "01:00", "to": "02:00"}]"#),
            f("time_zone", q("utc"), q("local")),
        ],
    );
    let sw = |m: &str| {
        client(&format!(
            r#"{{"listen": "127.0.0.1:6881", "data_dir": "d", "alt_speed": {{"schedules": [{m}]}}}}"#
        ))
    };
    emit(
        out,
        "bittorrent.client.alt_speed.schedules[]",
        &sw,
        &[("from", q("01:00")), ("to", q("02:00"))],
        vec![
            f("days", r#"["mon"]"#, r#"["tue"]"#),
            f("from", q("01:00"), q("01:30")),
            f("to", q("02:00"), q("03:00")),
        ],
    );
    let clw = |m: &str| {
        client(&format!(
            r#"{{"listen": "127.0.0.1:6881", "data_dir": "d", "categories": [{{"name": "a", "limits": {m}}}]}}"#
        ))
    };
    emit(
        out,
        "bittorrent.client.categories[].limits",
        &clw,
        &[],
        vec![
            f("upload_rate", "1", "2"),
            f("download_rate", "1", "2"),
            f("max_conns", "1", "-1"),
            f("upload_slots", "1", "-1"),
            f("seed_ratio", "1", "2"),
            f("seed_time", q("1h"), q("2h")),
        ],
    );
    let catw = |m: &str| {
        client(&format!(
            r#"{{"listen": "127.0.0.1:6881", "data_dir": "d", "categories": [{m}]}}"#
        ))
    };
    emit(
        out,
        "bittorrent.client.categories[]",
        &catw,
        &[("name", q("a"))],
        vec![
            f("name", q("a"), q("b")),
            f("dir", q("a"), q("b")),
            f("limits", "{}", r#"{"upload_rate": 1}"#),
        ],
    );
    let lw = |m: &str| {
        client(&format!(
            r#"{{"listen": "127.0.0.1:6881", "data_dir": "d", "limits": {m}}}"#
        ))
    };
    emit(
        out,
        "bittorrent.client.limits",
        &lw,
        &[],
        vec![
            f("upload_rate", "1", "2"),
            f("download_rate", "1", "2"),
            f("max_conns_per_torrent", "1", "2"),
            f("upload_slots", "1", "2"),
            f("seed_ratio", "1", "1.5"),
            f("seed_time", q("1h"), q("2h")),
            f("max_torrents", "1", "2"),
            f("max_active_downloads", "1", "2"),
            f("max_active_seeds", "1", "2"),
            f("min_free_bytes", "1", "2"),
            f("max_conns", "1", "2"),
            f("max_half_open", "1", "2"),
        ],
    );
    let cw = |m: &str| {
        client(&format!(
            r#"{{"listen": "127.0.0.1:6881", "data_dir": "d", {m}}}"#
        ))
    };
    console_and_access(out, "bittorrent.client", &cw, true);
    // The tracker.
    let tracker = |m: &str| format!(r#"{{"bittorrent": {{"tracker": {m}}}}}"#);
    out.push((
        "bittorrent.tracker".into(),
        r#"{"bittorrent": {}}"#.into(),
        Read::Differs(tracker("{}")),
    ));
    let h40a = "ab".repeat(20);
    let h40b = "cd".repeat(20);
    emit(
        out,
        "bittorrent.tracker",
        &|m: &str| tracker(m),
        &[],
        vec![
            f("listen", q("127.0.0.1:6969"), q("127.0.0.1:6970")),
            f("interval", q("1m"), q("2m")),
            f("min_interval", q("1s"), q("2s")),
            f("peer_ttl", q("2h"), q("3h")),
            f("max_torrents", "1", "2"),
            f("max_peers_per_torrent", "1", "2"),
            f("max_peers", "1", "2"),
            f("max_numwant", "1", "2"),
            f("max_scrape", "1", "2"),
            f(
                "allow",
                format!("[{}]", q(&h40a)),
                format!("[{}]", q(&h40b)),
            ),
            f("allow_files", r#"["a"]"#, r#"["b"]"#),
            f("access", "{}", r#"{"allow": ["10.0.0.0/8"]}"#),
            f("console", console(7080), console(7081)),
        ],
    );
    // I159: a private tracker, with a policy it may name.
    let ta = |m: &str| {
        format!(
            r#"{{"media_auth": [{{"name": "p", "public": ["play"]}}], "bittorrent": {{"tracker": {m}}}}}"#
        )
    };
    emit(
        out,
        "bittorrent.tracker",
        &ta,
        &[],
        vec![f("auth", q("p"), q(""))],
    );
    let tw = |m: &str| tracker(&format!("{{{m}}}"));
    console_and_access(out, "bittorrent.tracker", &tw, true);
    // I159: the store the trackers of several instances share, in Redis.
    emit(
        out,
        "bittorrent.tracker",
        &|m: &str| tracker(m),
        &[],
        vec![f(
            "store",
            r#"{"redis": {}}"#,
            r#"{"redis": {}, "queue": 1}"#,
        )],
    );
    let sw = |m: &str| tracker(&format!(r#"{{"store": {m}}}"#));
    emit(
        out,
        "bittorrent.tracker.store",
        &sw,
        &[("redis", "{}".to_owned())],
        vec![
            f("redis", "{}", r#"{"db": 1}"#),
            f("prefix", q("a/"), q("b/")),
            f("request_timeout", q("1s"), q("2s")),
            f("refresh", q("1s"), q("2s")),
            f("queue", "1", "2"),
            f("cache_torrents", "1", "2"),
            f("cache_peers", "1", "2"),
        ],
    );
    let rw = |m: &str| tracker(&format!(r#"{{"store": {{"redis": {m}}}}}"#));
    emit(
        out,
        "bittorrent.tracker.store.redis",
        &rw,
        &[],
        vec![
            f("address", q("10.0.0.1:6379"), q("10.0.0.2:6379")),
            fx("username", q("a"), q("b"), &[("password_file", r#""p""#)]),
            f("password_file", q("a"), q("b")),
            f("db", "1", "2"),
            f("tls", "true", "false"),
            fx("ca_file", q("a"), q("b"), &[("tls", "true")]),
            fx(
                "cert_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("key_file", r#""k""#)],
            ),
            fx(
                "key_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("cert_file", r#""c""#)],
            ),
        ],
    );
}

/// `media_auth` and `streaming` (I120).
fn media(out: &mut Vec<(String, String, Read)>) {
    const P: &str = r#"{"name": "p", "public": ["play"]}"#;
    out.push((
        "media_auth".into(),
        r#"{"media_auth": []}"#.into(),
        Read::Differs(format!(r#"{{"media_auth": [{P}]}}"#)),
    ));
    let pw = |m: &str| format!(r#"{{"media_auth": [{m}]}}"#);
    emit(
        out,
        "media_auth[]",
        &pw,
        &[("name", q("p")), ("public", r#"["play"]"#.into())],
        vec![
            f("name", q("a"), q("b")),
            f("public", r#"["play"]"#, r#"["publish"]"#),
            f("secret", q("0123456789abcdef"), q("0123456789abcdeg")),
            f("secret_file", q("a"), q("b")),
            f("token_ttl", q("1h"), q("2h")),
            f("tokens", "[]", r#"[{"token": "0123456789abcdef"}]"#),
            f("users", "[]", r#"[{"name": "u", "password": "p"}]"#),
        ],
    );
    let tw = |m: &str| pw(&format!(r#"{{"name": "p", "tokens": [{m}]}}"#));
    emit(
        out,
        "media_auth[].tokens[]",
        &tw,
        &[("token", q("0123456789abcdef"))],
        vec![
            f("name", q("a"), q("b")),
            f("token", q("0123456789abcdef"), q("0123456789abcdeg")),
            fx("token_sha256", q(H64), q(C64), &[("token", "")]),
            f("publish", r#"["a"]"#, r#"["b"]"#),
            f("play", r#"["a"]"#, r#"["b"]"#),
        ],
    );
    let uw = |m: &str| pw(&format!(r#"{{"name": "p", "users": [{m}]}}"#));
    emit(
        out,
        "media_auth[].users[]",
        &uw,
        &[("name", q("u")), ("password", q("p"))],
        vec![
            f("name", q("a"), q("b")),
            f("password", q("a"), q("b")),
            fx("password_hash", q(HASH_A), q(HASH_B), &[("password", "")]),
            f("publish", r#"["a"]"#, r#"["b"]"#),
            f("play", r#"["a"]"#, r#"["b"]"#),
        ],
    );
    // The role, with a policy its listeners may name.
    let sw = |m: &str| format!(r#"{{"media_auth": [{P}], "streaming": {m}}}"#);
    let rtmp = r#"{"listen": "127.0.0.1:1935"}"#;
    out.push((
        "streaming".into(),
        sw(&format!(r#"{{"rtmp": {rtmp}}}"#)),
        Read::Differs(sw(&format!(r#"{{"rtmp": {rtmp}, "max_streams": 1}}"#))),
    ));
    emit(
        out,
        "streaming",
        &sw,
        &[("rtmp", rtmp.into())],
        vec![
            f("max_streams", "1", "2"),
            f("max_players", "1", "2"),
            f("gop_cache_bytes", "1", "2"),
            f(
                "rtmp",
                r#"{"listen": "127.0.0.1:1935"}"#,
                r#"{"listen": "127.0.0.1:1936"}"#,
            ),
            f(
                "rtsp",
                r#"{"listen": "127.0.0.1:8554"}"#,
                r#"{"listen": "127.0.0.1:8555"}"#,
            ),
            f(
                "srt",
                r#"{"listen": "127.0.0.1:8890"}"#,
                r#"{"listen": "127.0.0.1:8891"}"#,
            ),
            f(
                "webrtc",
                r#"{"listen": "127.0.0.1:8188"}"#,
                r#"{"listen": "127.0.0.1:8189"}"#,
            ),
            f("access", "{}", r#"{"allow": ["10.0.0.0/8"]}"#),
        ],
    );
    let aw = |m: &str| sw(&format!(r#"{{"rtmp": {rtmp}, "access": {m}}}"#));
    emit(out, "streaming.access", &aw, &[], access_fields());
    for (name, port, extra) in [
        (
            "rtmp",
            1935_u16,
            vec![
                f("handshake_timeout", q("1s"), q("2s")),
                f("idle_timeout", q("1s"), q("2s")),
                f("max_message_bytes", "2048", "4096"),
            ],
        ),
        (
            "rtsp",
            8554,
            vec![
                f("session_timeout", q("1s"), q("2s")),
                f("idle_timeout", q("1s"), q("2s")),
                f("realm", q("a"), q("b")),
                f("auth_methods", r#"["digest"]"#, r#"["basic"]"#),
            ],
        ),
        (
            "srt",
            8890,
            vec![
                f("latency", q("1s"), q("2s")),
                f("passphrase", q("0123456789"), q("0123456780")),
                f("peer_idle_timeout", q("1s"), q("2s")),
            ],
        ),
    ] {
        let lw = |m: &str| sw(&format!(r#"{{"{name}": {m}}}"#));
        let mut fields = vec![
            f(
                "listen",
                q(&format!("127.0.0.1:{port}")),
                q(&format!("127.0.0.1:{}", port.saturating_add(1))),
            ),
            f("auth", q("p"), q("")),
            f("max_conns", "1", "2"),
            f("play_wait", q("1s"), q("2s")),
        ];
        fields.extend(extra);
        emit(
            out,
            &format!("streaming.{name}"),
            &lw,
            &[("listen", q(&format!("127.0.0.1:{port}")))],
            fields,
        );
    }
    let ww = |m: &str| sw(&format!(r#"{{"webrtc": {m}}}"#));
    emit(
        out,
        "streaming.webrtc",
        &ww,
        &[("listen", q("127.0.0.1:8188"))],
        vec![
            f("listen", q("127.0.0.1:8188"), q("127.0.0.1:8189")),
            f("public_ips", r#"["10.0.0.1"]"#, r#"["10.0.0.2"]"#),
            f("ice_servers", "[]", r#"[{"urls": ["stun:a"]}]"#),
            f("max_sessions", "1", "2"),
            f("connect_timeout", q("1s"), q("2s")),
            f("play_wait", q("1s"), q("2s")),
            f("max_offer_bytes", "1", "2"),
        ],
    );
    let iw = |m: &str| {
        sw(&format!(
            r#"{{"webrtc": {{"listen": "127.0.0.1:8188", "ice_servers": [{m}]}}}}"#
        ))
    };
    emit(
        out,
        "streaming.webrtc.ice_servers[]",
        &iw,
        &[("urls", r#"["stun:a"]"#.into())],
        vec![
            f("urls", r#"["stun:a"]"#, r#"["stun:b"]"#),
            f("username", q("a"), q("b")),
            f("credential", q("a"), q("b")),
        ],
    );
}

/// The `httpflv` and `hls` handlers' params (I123), `stream_whip` and `stream_whep`'s (I124).
fn media_handlers(out: &mut Vec<(String, String, Read)>) {
    const P: &str = r#"{"name": "p", "public": ["play"]}"#;
    for (module, fields) in [
        (
            "httpflv",
            vec![
                f("prefix", q("/a/"), q("/b/")),
                f("auth", q("p"), q("")),
                f("wait", q("1s"), q("2s")),
                f("cors", q("*"), q("https://a")),
            ],
        ),
        (
            "hls",
            vec![
                f("prefix", q("/a/"), q("/b/")),
                f("auth", q("p"), q("")),
                f("format", q("ts"), q("fmp4")),
                f("target_duration", q("1s"), q("2s")),
                f("part_duration", q("200ms"), q("300ms")),
                f("playlist_size", "3", "4"),
                f("max_bytes", "1", "2"),
                f("play_wait", q("1s"), q("2s")),
                f("idle_timeout", q("1s"), q("2s")),
                f("cors", q("*"), q("https://a")),
            ],
        ),
        // I124.
        (
            "stream_whip",
            vec![
                f("stream", q("live/a"), q("live/b")),
                f("prefix", q("/a/"), q("/b/")),
                f("auth", q("p"), q("")),
            ],
        ),
        (
            "stream_whep",
            vec![
                f("stream", q("live/a"), q("live/b")),
                f("prefix", q("/a/"), q("/b/")),
                f("auth", q("p"), q("")),
            ],
        ),
    ] {
        let w = |m: &str| {
            format!(
                r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "media_auth": [{P}], "routes": [{{"handler": {{"module": "{module}", "params": {m}}}}}]}}"#
            )
        };
        let wm = |m: &str| {
            format!(
                r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "routes": [{{"handler": {m}}}]}}"#
            )
        };
        out.push((
            format!("routes[].handler<{module}>"),
            wm(&format!(r#"{{"module": "{module}"}}"#)),
            Read::Differs(wm(r#"{"module": "respond"}"#)),
        ));
        out.push((
            format!("routes[].handler<{module}>.params"),
            w("{}"),
            Read::Differs(w(r#"{"prefix": "/x/"}"#)),
        ));
        emit(
            out,
            &format!("routes[].handler<{module}>.params"),
            &w,
            &[],
            fields,
        );
    }
}

/// The `media_pages` handler's params (I125).
fn media_pages(out: &mut Vec<(String, String, Read)>) {
    const P: &str = r#"{"name": "p", "public": ["play"]}"#;
    const L: &str = r#"[{"name": "l", "roots": ["/srv/a"]}, {"name": "m", "roots": ["/srv/b"]}]"#;
    let w = |m: &str| {
        format!(
            r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "media_auth": [{P}], "media_library": {L}, "routes": [{{"handler": {{"module": "media_pages", "params": {m}}}}}]}}"#
        )
    };
    let wm = |m: &str| {
        format!(
            r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "routes": [{{"handler": {m}}}]}}"#
        )
    };
    out.push((
        "routes[].handler<media_pages>".into(),
        wm(r#"{"module": "media_pages"}"#),
        Read::Differs(wm(r#"{"module": "respond"}"#)),
    ));
    out.push((
        "routes[].handler<media_pages>.params".into(),
        w("{}"),
        Read::Differs(w(r#"{"prefix": "/x"}"#)),
    ));
    emit(
        out,
        "routes[].handler<media_pages>.params",
        &w,
        &[],
        vec![
            f("prefix", q("/a"), q("/b")),
            f("title", q("a"), q("b")),
            f("auth", q("p"), q("")),
            f("login", "true", "false"),
            f("pages", "false", "true"),
            f("whip", q("/a/{stream}"), q("/b/{stream}")),
            f("whep", q("/a/{stream}"), q("/b/{stream}")),
            f("hls", q("/a/{stream}"), q("/b/{stream}")),
            f("links", "[]", r#"[{"name": "a", "url": "b"}]"#),
            f("ice_servers", "[]", r#"[{"urls": ["stun:a"]}]"#),
            f("max_rooms", "1", "2"),
            f("max_members", "1", "2"),
            f("max_message_bytes", "300", "400"),
            f("mic_default", "true", "false"),
            f("cam_default", "true", "false"),
            f("chat", "false", "true"),
            f("max_file_bytes", "2048", "4096"),
            f("member_ttl", q("3s"), q("4s")),
            f("stall_timeout", q("1s"), q("2s")),
            // I148: the library pages.
            f("libraries", r#"["l"]"#, r#"["m"]"#),
            fx(
                "vod",
                q("/a/{library}/{id}/i.m3u8"),
                q("/b/{library}/{id}/i.m3u8"),
                &[("libraries", r#"["l"]"#)],
            ),
            f("channels", "false", "true"),
        ],
    );
    let lw = |m: &str| w(&format!(r#"{{"links": [{m}]}}"#));
    emit(
        out,
        "routes[].handler<media_pages>.params.links[]",
        &lw,
        &[("name", q("a")), ("url", q("b"))],
        vec![f("name", q("a"), q("c")), f("url", q("b"), q("d"))],
    );
    let iw = |m: &str| w(&format!(r#"{{"ice_servers": [{m}]}}"#));
    emit(
        out,
        "routes[].handler<media_pages>.params.ice_servers[]",
        &iw,
        &[("urls", r#"["stun:a"]"#.into())],
        vec![
            f("urls", r#"["stun:a"]"#, r#"["stun:b"]"#),
            f("username", q("a"), q("b")),
            f("credential", q("a"), q("b")),
        ],
    );
}

/// Every sample of the roles' fields.
pub(crate) fn samples() -> Vec<(String, String, Read)> {
    let mut out = Vec::new();
    tunnel(&mut out);
    llm(&mut out);
    webrtc(&mut out);
    bittorrent(&mut out);
    bt_stream(&mut out);
    sync_ingest(&mut out);
    media(&mut out);
    media_handlers(&mut out);
    media_pages(&mut out);
    media_library(&mut out);
    vod(&mut out);
    media_tokens(&mut out);
    channels(&mut out);
    sync(&mut out);
    out
}

/// `media_auth`'s `keys` and the `media_tokens` handler's params (I143), and `url_signing`
/// (I144).
fn media_tokens(out: &mut Vec<(String, String, Read)>) {
    let kw = |m: &str| format!(r#"{{"media_auth": [{{"name": "p", "keys": [{m}]}}]}}"#);
    out.push((
        "media_auth[].keys".into(),
        r#"{"media_auth": [{"name": "p", "keys": [{"key": "a", "secret": "0123456789abcdef"}]}]}"#.into(),
        Read::Differs(r#"{"media_auth": [{"name": "p", "keys": [{"key": "b", "secret": "0123456789abcdef"}]}]}"#.into()),
    ));
    emit(
        out,
        "media_auth[].keys[]",
        &kw,
        &[("key", q("a")), ("secret", q("0123456789abcdef"))],
        vec![
            f("key", q("a"), q("b")),
            f("secret", q("0123456789abcdef"), q("0123456789abcdeg")),
            fx("secret_file", q("a"), q("b"), &[("secret", "")]),
        ],
    );
    const P: &str = r#"{"name": "p", "secret_file": "/s"}"#;
    const MW: &str = r#"[{"module": "basic_auth", "params": {"users": [{"username": "u", "password_hash": "$2y$04$n.ddWQ.hfkNRsx7o3Y1w3eongqIP2oVF8Ka9OEQQwsoVnWY6O.jlW"}]}}]"#;
    let w = |m: &str| {
        format!(
            r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "media_auth": [{P}, {{"name": "q", "secret_file": "/t"}}], "routes": [{{"middleware": {MW}, "handler": {{"module": "media_tokens", "params": {m}}}}}]}}"#
        )
    };
    out.push((
        "routes[].handler<media_tokens>".into(),
        w(r#"{"auth": "p"}"#),
        Read::Differs(format!(
            r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "media_auth": [{P}], "routes": [{{"middleware": {MW}, "handler": {{"module": "respond"}}}}]}}"#
        )),
    ));
    out.push((
        "routes[].handler<media_tokens>.params".into(),
        w(r#"{"auth": "p"}"#),
        Read::Differs(w(r#"{"auth": "p", "prefix": "/x"}"#)),
    ));
    emit(
        out,
        "routes[].handler<media_tokens>.params",
        &w,
        &[("auth", q("p"))],
        vec![
            f("prefix", q("/a"), q("/b")),
            f("auth", q("p"), q("q")),
            f("prefixes", r#"["a-"]"#, r#"["b-"]"#),
            f("max_ttl", q("1h"), q("2h")),
            f("max_tokens", "1", "2"),
            f("max_body_bytes", "256", "512"),
            f("revoke_timeout", q("1s"), q("2s")),
            f(
                "url_base",
                q("https://a.example.com"),
                q("https://b.example.com"),
            ),
            f("url_prefixes", r#"["/a/"]"#, r#"["/b/"]"#),
        ],
    );
    // I144: url_signing.
    out.push((
        "media_auth[].url_signing".into(),
        r#"{"media_auth": [{"name": "p", "secret": "0123456789abcdef"}]}"#.into(),
        Read::Differs(
            r#"{"media_auth": [{"name": "p", "secret": "0123456789abcdef", "url_signing": {}}]}"#
                .into(),
        ),
    ));
    let u = |m: &str| {
        format!(
            r#"{{"media_auth": [{{"name": "p", "secret": "0123456789abcdef", "url_signing": {m}}}]}}"#
        )
    };
    emit(
        out,
        "media_auth[].url_signing",
        &u,
        &[],
        vec![
            f("ttl", q("1m"), q("2m")),
            f("bind_address", q("ip"), q("subnet")),
            f("play_grace", q("1m"), q("2m")),
            f("cookie", "true", "false"),
            f("max_sessions", "1", "2"),
            f("on_limit", q("refuse"), q("end_oldest")),
            f("session_idle", q("1m"), q("2m")),
            f("max_tracked_sessions", "1", "2"),
            f(
                "referers",
                r#"["https://a.example.com"]"#,
                r#"["https://b.example.com"]"#,
            ),
            f(
                "origins",
                r#"["https://a.example.com"]"#,
                r#"["https://b.example.com"]"#,
            ),
            f("trusted_proxies", r#"["10.0.0.1"]"#, r#"["10.0.0.2"]"#),
        ],
    );
}

/// The `vod` handler's params (I142).
fn vod(out: &mut Vec<(String, String, Read)>) {
    const P: &str = r#"{"name": "p", "public": ["play"]}"#;
    const L: &str = r#"[{"name": "l", "roots": ["/srv/a"], "secret": "0123456789abcdef"}, {"name": "m", "roots": ["/srv/b"], "secret": "0123456789abcdef"}]"#;
    let w = |m: &str| {
        format!(
            r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "media_auth": [{P}], "media_library": {L}, "routes": [{{"handler": {{"module": "vod", "params": {m}}}}}]}}"#
        )
    };
    out.push((
        "routes[].handler<vod>".into(),
        w(r#"{"library": "l"}"#),
        Read::Differs(format!(
            r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "media_auth": [{P}], "media_library": {L}, "routes": [{{"handler": {{"module": "respond"}}}}]}}"#
        )),
    ));
    out.push((
        "routes[].handler<vod>.params".into(),
        w(r#"{"library": "l"}"#),
        Read::Differs(w(r#"{"library": "l", "prefix": "/x/"}"#)),
    ));
    emit(
        out,
        "routes[].handler<vod>.params",
        &w,
        &[("library", q("l"))],
        vec![
            f("library", q("l"), q("m")),
            f("prefix", q("/a/"), q("/b/")),
            f("auth", q("p"), q("")),
            f("container", q("ts"), q("fmp4")),
            f("segment_duration", q("2s"), q("3s")),
            f("max_cache_bytes", "1048576", "2097152"),
            f("max_segment_bytes", "65536", "131072"),
            f("cache_control", q("public"), q("private")),
            f("cors", q("*"), q("https://a")),
            f("timeout", q("1s"), q("2s")),
            // I147: with auth, and a library with a secret.
            fx("encrypt", "false", "true", &[("auth", r#""p""#)]),
        ],
    );
}

/// `sync_ingest` (I178).
fn sync_ingest(out: &mut Vec<(String, String, Read)>) {
    let w = |m: &str| {
        format!(
            r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "routes": [{{"handler": {{"module": "sync_ingest", "params": {m}}}}}]}}"#
        )
    };
    out.push((
        "routes[].handler<sync_ingest>".into(),
        w(r#"{"pipeline": "p"}"#),
        Read::Differs(
            r#"{"listeners": [{"name": "web", "address": ":8080"}], "routes": [{"handler": {"module": "respond"}}]}"#
                .into(),
        ),
    ));
    out.push((
        "routes[].handler<sync_ingest>.params".into(),
        w(r#"{"pipeline": "p"}"#),
        Read::Differs(w(r#"{"pipeline": "q"}"#)),
    ));
    emit(
        out,
        "routes[].handler<sync_ingest>.params",
        &w,
        &[("pipeline", q("p"))],
        vec![
            f("pipeline", q("a"), q("b")),
            f("timeout", q("1s"), q("2s")),
            f("max_body_bytes", "1", "2"),
            f("retry_after", q("1s"), q("2s")),
        ],
    );
}

/// `bt_stream` (I155).
fn bt_stream(out: &mut Vec<(String, String, Read)>) {
    const P: &str = r#"{"name": "p", "public": ["play"]}"#;
    let w = |m: &str| {
        format!(
            r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "media_auth": [{P}], "routes": [{{"handler": {{"module": "bt_stream", "params": {m}}}}}]}}"#
        )
    };
    out.push((
        "routes[].handler<bt_stream>".into(),
        w("{}"),
        Read::Differs(format!(
            r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "media_auth": [{P}], "routes": [{{"handler": {{"module": "respond"}}}}]}}"#
        )),
    ));
    out.push((
        "routes[].handler<bt_stream>.params".into(),
        w("{}"),
        Read::Differs(w(r#"{"prefix": "/x/"}"#)),
    ));
    emit(
        out,
        "routes[].handler<bt_stream>.params",
        &w,
        &[],
        vec![
            f("prefix", q("/a/"), q("/b/")),
            f("auth", q("p"), q("")),
            f("max_streams", "1", "2"),
            f("read_timeout", q("1s"), q("2s")),
            f("readahead_bytes", "65536", "131072"),
            fx("magnet", "false", "true", &[("auth", r#""p""#)]),
            f("info_timeout", q("1s"), q("2s")),
            f("max_temporary", "1", "2"),
            f("max_temporary_bytes", "1", "2"),
            f("temporary_ttl", q("1m"), q("2m")),
            f("cache_control", q("public"), q("private")),
            f("cors", q("*"), q("https://a")),
        ],
    );
}

/// `media_library` (I140).
fn media_library(out: &mut Vec<(String, String, Read)>) {
    const L: &str = r#"{"name": "l", "roots": ["/srv/a"]}"#;
    out.push((
        "media_library".into(),
        r#"{"media_library": []}"#.into(),
        Read::Differs(format!(r#"{{"media_library": [{L}]}}"#)),
    ));
    let lw = |m: &str| format!(r#"{{"media_library": [{m}]}}"#);
    emit(
        out,
        "media_library[]",
        &lw,
        &[("name", q("l")), ("roots", r#"["/srv/a"]"#.into())],
        vec![
            f("name", q("a"), q("b")),
            f("roots", r#"["/srv/a"]"#, r#"["/srv/b"]"#),
            f("files", r#"["*.mp4"]"#, r#"["*.m4v"]"#),
            f("exclude", r#"["a"]"#, r#"["b"]"#),
            f("follow_symlinks", "false", "true"),
            f("scan_interval", q("1m"), q("2m")),
            f("max_items", "1", "2"),
            f("max_files", "1", "2"),
            f("max_catalog_bytes", "1", "2"),
            f("max_probes", "1", "2"),
            f("max_sidecar_bytes", "1", "2"),
            f("max_subtitle_bytes", "1", "2"),
            f("max_table_bytes", "1", "2"),
            f("file_workers", "1", "2"),
            f("file_queue", "1", "2"),
            f("file_timeout", q("1s"), q("2s")),
            f("secret", q("0123456789abcdef"), q("0123456789abcdeg")),
            f("secret_file", q("a"), q("b")),
            // I149: the uploads.
            f("upload_dir", q("/srv/a/up"), q("/srv/a/in")),
            f("max_upload_bytes", "1", "2"),
            f("max_uploads", "1", "2"),
            f("min_free_bytes", "1", "2"),
            f("upload_expiry", q("1h"), q("2h")),
        ],
    );
}

/// The streaming role's channels (I145).
fn channels(out: &mut Vec<(String, String, Read)>) {
    const L: &str = r#"[{"name": "l", "roots": ["/srv/a"], "secret": "0123456789abcdef"}, {"name": "m", "roots": ["/srv/b"], "secret": "0123456789abcdef"}]"#;
    let s = |c: &str| {
        format!(
            r#"{{"media_library": {L}, "streaming": {{"rtmp": {{"listen": ":1935"}}, "channels": {c}}}}}"#
        )
    };
    out.push((
        "streaming.channels".into(),
        s(r#"[{"name": "a", "library": "l", "items": ["x"]}]"#),
        Read::Differs(s(r#"[{"name": "b", "library": "l", "items": ["x"]}]"#)),
    ));
    let w = |m: &str| s(&format!("[{m}]"));
    emit(
        out,
        "streaming.channels[]",
        &w,
        &[
            ("name", q("a")),
            ("library", q("l")),
            ("items", r#"["x"]"#.into()),
        ],
        vec![
            f("name", q("a"), q("b")),
            f("library", q("l"), q("m")),
            f("items", r#"["x"]"#, r#"["y"]"#),
            f("order", q("sequence"), q("shuffle")),
            f("loop", "true", "false"),
            f(
                "schedule",
                r#"[{"at": "10:00", "item": "x"}]"#,
                r#"[{"at": "11:00", "item": "x"}]"#,
            ),
            f("time_zone", q("UTC"), q("Asia/Shanghai")),
            f("rendition", q("a"), q("b")),
            f("read_ahead", q("1s"), q("2s")),
            f("max_buffer_bytes", "1048576", "2097152"),
            // I147: of a library with a secret.
            f("encrypt", "false", "true"),
            fx("key_rotation", "2", "3", &[("encrypt", "true")]),
        ],
    );
    // I146: push targets.
    let push_fields = |stream: Option<F>| {
        let mut v = vec![
            f("name", q("a"), q("b")),
            f("url", q("rtmp://h/a/k"), q("rtmp://h/a/l")),
            f("retry_min", q("1s"), q("2s")),
            f("retry_max", q("30s"), q("40s")),
            f("connect_timeout", q("1s"), q("2s")),
        ];
        v.extend(stream);
        v
    };
    out.push((
        "streaming.channels[].push".into(),
        w(r#"{"name": "a", "library": "l", "items": ["x"]}"#),
        Read::Differs(w(
            r#"{"name": "a", "library": "l", "items": ["x"], "push": [{"url": "rtmp://h/a/k"}]}"#,
        )),
    ));
    let cp = |m: &str| {
        w(&format!(
            r#"{{"name": "a", "library": "l", "items": ["x"], "push": [{m}]}}"#
        ))
    };
    emit(
        out,
        "streaming.channels[].push[]",
        &cp,
        &[("url", q("rtmp://h/a/k"))],
        push_fields(Some(refused("stream", q("b"), "leave stream out"))),
    );
    let sp =
        |p: &str| format!(r#"{{"streaming": {{"rtmp": {{"listen": ":1935"}}, "push": {p}}}}}"#);
    out.push((
        "streaming.push".into(),
        sp(r#"[{"stream": "x/a", "url": "rtmp://h/a/k"}]"#),
        Read::Differs(sp(r#"[{"stream": "x/b", "url": "rtmp://h/a/k"}]"#)),
    ));
    let pw = |m: &str| sp(&format!("[{m}]"));
    emit(
        out,
        "streaming.push[]",
        &pw,
        &[("stream", q("x/a")), ("url", q("rtmp://h/a/k"))],
        push_fields(Some(f("stream", q("x/a"), q("x/b")))),
    );
    let sl = |m: &str| {
        w(&format!(
            r#"{{"name": "a", "library": "l", "schedule": [{m}]}}"#
        ))
    };
    emit(
        out,
        "streaming.channels[].schedule[]",
        &sl,
        &[("at", q("10:00")), ("item", q("x"))],
        vec![f("at", q("10:00"), q("11:00")), f("item", q("x"), q("y"))],
    );
}

/// fit's `sync` (I170): the role's pipelines, their sinks, and the modules akit reads the params
/// of (`generate`, `memory`, `stdout`).
/// The `mssql` source's and sink's connection params (I206), SQL authentication's `username` and
/// `password_env` (and the source's `database`) beside each.
fn mssql_conn_fields() -> Vec<F> {
    vec![
        f("address", q("a:1433"), q("b:1433")),
        f("username", q("a"), q("b")),
        f("password_env", q("A"), q("B")),
        f("database", q("a"), q("b")),
        f("encrypt", q("on"), q("strict")),
        fx("ca_file", q("a.pem"), q("b.pem"), &[("encrypt", r#""on""#)]),
        fx("server_name", q("a"), q("b"), &[("encrypt", r#""strict""#)]),
        f("timeout", q("1s"), q("2s")),
        f("auth", r#"{"method": "ntlm"}"#, r#"{"method": "kerberos"}"#),
    ]
}

/// The `mssql` connection's `auth` at `path` (Kerberos, NTLMv2 and Entra ID logins, I206b),
/// `wrap` putting the object into the params: each method's own params
/// beside the `method` that takes them, entra's with the one way to a token it needs.
fn mssql_auth(out: &mut Vec<(String, String, Read)>, path: &str, wrap: Wrap<'_>) {
    emit(
        out,
        path,
        wrap,
        &[],
        vec![f("method", q("ntlm"), q("kerberos"))],
    );
    let principal: &[(&str, &str)] = &[
        ("token_env", ""),
        ("tenant_id", r#""t""#),
        ("client_id", r#""c""#),
    ];
    emit(
        out,
        path,
        wrap,
        &[("method", q("entra")), ("token_env", q("T"))],
        vec![
            f("tenant_id", q("a"), q("b")),
            f("client_id", q("a"), q("b")),
            fx("client_secret_env", q("A"), q("B"), principal),
            fx("client_certificate_file", q("a.pem"), q("b.pem"), principal),
            f("token_env", q("A"), q("B")),
            fx("token_file", q("a"), q("b"), &[("token_env", "")]),
            f("authority", q("https://a"), q("https://b")),
        ],
    );
    // One way to a token alone: managed_identity true, against false with token_env.
    out.push((
        format!("{path}.managed_identity"),
        wrap(r#"{"method": "entra", "managed_identity": true}"#),
        Read::Differs(wrap(
            r#"{"method": "entra", "managed_identity": false, "token_env": "T"}"#,
        )),
    ));
    emit(
        out,
        path,
        wrap,
        &[("method", q("kerberos"))],
        vec![
            f("realm", q("A"), q("B")),
            f("kdc", r#"["a"]"#, r#"["b:88"]"#),
            f("krb5_conf", q("a"), q("b")),
            f("keytab_file", q("a"), q("b")),
            f("spn", q("a"), q("b")),
        ],
    );
}

fn sync(out: &mut Vec<(String, String, Read)>) {
    const P: &str = r#"{"name": "p", "source": {"module": "generate"}, "sinks": [{"name": "m", "sink": {"module": "stdout"}}]}"#;
    const SRC: &str = r#"{"module": "generate"}"#;
    const SINKS: &str = r#"[{"name": "m", "sink": {"module": "stdout"}}]"#;
    const STDOUT: &str = r#"{"module": "stdout"}"#;
    let s =
        |pipelines: &str| format!(r#"{{"sync": {{"state_dir": "/s", "pipelines": {pipelines}}}}}"#);
    out.push((
        "sync".into(),
        r#"{"sync": {"state_dir": "/s"}}"#.into(),
        Read::Differs("{}".into()),
    ));
    let top = |m: &str| format!(r#"{{"sync": {m}}}"#);
    emit(
        out,
        "sync",
        &top,
        &[("state_dir", q("/s"))],
        vec![
            f("state_dir", q("/a"), q("/b")),
            f("pipelines", "[]", format!("[{P}]")),
        ],
    );
    let pw = |m: &str| s(&format!("[{m}]"));
    let need = [
        ("name", q("p")),
        ("source", SRC.to_owned()),
        ("sinks", SINKS.to_owned()),
    ];
    emit(
        out,
        "sync.pipelines[]",
        &pw,
        &need,
        vec![
            f("name", q("a"), q("b")),
            f("source", SRC, r#"{"module": "other"}"#),
            f("transforms", r#"[{"module": "x"}]"#, r#"[{"module": "y"}]"#),
            f(
                "sinks",
                SINKS,
                r#"[{"name": "m", "sink": {"module": "memory"}}]"#,
            ),
            f("mode", q("stream"), q("once")),
            f("on_error", q("skip"), q("stop")),
            fx(
                "dead_letter",
                r#"{"name": "dl", "sink": {"module": "stdout"}}"#,
                r#"{"name": "dl", "sink": {"module": "memory"}}"#,
                &[("on_error", "\"dead_letter\"")],
            ),
            f("checkpoint_interval", q("1s"), q("2s")),
            f("queue", r#"{"max_records": 1}"#, r#"{"max_records": 2}"#),
            f("retry", r#"{"max_attempts": 1}"#, r#"{"max_attempts": 2}"#),
            fx(
                "job",
                r#"{"max_parallel": 1}"#,
                r#"{"max_parallel": 2}"#,
                &[("mode", "\"once\"")],
            ),
        ],
    );
    // I174: a job's settings, on a pipeline of mode once.
    let jw = |m: &str| {
        pw(&format!(
            r#"{{"name": "p", "mode": "once", "source": {SRC}, "sinks": {SINKS}, "job": {m}}}"#
        ))
    };
    emit(
        out,
        "sync.pipelines[].job",
        &jw,
        &[],
        vec![
            f("max_parallel", "1", "2"),
            f("schedule", q("@daily"), q("@hourly")),
            f("time_zone", q("UTC"), q("Asia/Shanghai")),
        ],
    );
    // The pipeline of `need`, with its member `key` set to `m`.
    let with = |key: &str, m: &str| {
        let mut members: Vec<(String, String)> = need
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect();
        match members.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = m.to_owned(),
            None => members.push((key.to_owned(), m.to_owned())),
        }
        let body = members
            .iter()
            .map(|(k, v)| format!("\"{k}\": {v}"))
            .collect::<Vec<_>>()
            .join(", ");
        s(&format!("[{{{body}}}]"))
    };
    let sw = |m: &str| with("source", m);
    emit(
        out,
        "sync.pipelines[].source",
        &sw,
        &[("module", q("generate"))],
        vec![
            f("module", q("generate"), q("other")),
            f("params", "{}", r#"{"records": 1}"#),
        ],
    );
    let tw = |m: &str| with("transforms", &format!("[{m}]"));
    emit(
        out,
        "sync.pipelines[].transforms[]",
        &tw,
        &[("module", q("x"))],
        vec![
            f("module", q("x"), q("y")),
            f("params", r#"{"a": 1}"#, r#"{"a": 2}"#),
        ],
    );
    // The sinks and the dead letter sink alike.
    let dl = |m: &str| {
        s(&format!(
            r#"[{{"name": "p", "source": {SRC}, "sinks": {SINKS}, "on_error": "dead_letter", "dead_letter": {m}}}]"#
        ))
    };
    let sk = |m: &str| with("sinks", &format!("[{m}]"));
    let places: [(&str, &str, Wrap<'_>); 2] = [
        ("sync.pipelines[].sinks[]", "m", &sk),
        ("sync.pipelines[].dead_letter", "dl", &dl),
    ];
    for (path, name, wrap) in places {
        emit(
            out,
            path,
            wrap,
            &[("name", q(name)), ("sink", STDOUT.to_owned())],
            vec![
                f("name", q("a"), q("b")),
                f("sink", STDOUT, r#"{"module": "memory"}"#),
                f("batch", r#"{"max_records": 1}"#, r#"{"max_records": 2}"#),
            ],
        );
        let in_sink = |m: &str| wrap(&format!(r#"{{"name": "{name}", "sink": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink"),
            &in_sink,
            &[("module", q("stdout"))],
            vec![
                f("module", q("stdout"), q("memory")),
                fx(
                    "params",
                    r#"{"store": "a"}"#,
                    r#"{"store": "b"}"#,
                    &[("module", "\"memory\"")],
                ),
            ],
        );
        let in_batch = |m: &str| {
            wrap(&format!(
                r#"{{"name": "{name}", "sink": {STDOUT}, "batch": {m}}}"#
            ))
        };
        emit(
            out,
            &format!("{path}.batch"),
            &in_batch,
            &[],
            vec![
                f("max_records", "1", "2"),
                f("max_bytes", "1", "2"),
                f("max_wait", q("1s"), q("2s")),
            ],
        );
        let memory = |params: &str| in_sink(&format!(r#"{{"module": "memory"{params}}}"#));
        out.push((
            format!("{path}.sink<memory>"),
            memory(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<memory>.params"),
            memory(r#", "params": {}"#),
            Read::Differs(memory(r#", "params": {"store": "a"}"#)),
        ));
        let mp = |m: &str| memory(&format!(r#", "params": {m}"#));
        emit(
            out,
            &format!("{path}.sink<memory>.params"),
            &mp,
            &[],
            vec![f("store", q("a"), q("b")), f("max_records", "1", "2")],
        );
        // I196: the sink dead_letters, only a pipeline's dead_letter sink.
        let dls = |params: &str| in_sink(&format!(r#"{{"module": "dead_letters"{params}}}"#));
        let dlp = |m: &str| dls(&format!(r#", "params": {m}"#));
        let dl_fields = [
            ("path", q("a"), q("b")),
            ("max_records", "1".to_owned(), "2".to_owned()),
            ("max_bytes", "1".to_owned(), "2".to_owned()),
            ("when_full", q("refuse"), q("drop_oldest")),
        ];
        if path.ends_with("sinks[]") {
            const ONLY: &str = "only a pipeline's dead_letter sink";
            out.push((
                format!("{path}.sink<dead_letters>"),
                dls(""),
                Read::Refused(ONLY),
            ));
            out.push((
                format!("{path}.sink<dead_letters>.params"),
                dlp("{}"),
                Read::Refused(ONLY),
            ));
            for (k, a, _) in &dl_fields {
                out.push((
                    format!("{path}.sink<dead_letters>.params.{k}"),
                    dlp(&format!("{{\"{k}\": {a}}}")),
                    Read::Refused(ONLY),
                ));
            }
        } else {
            out.push((
                format!("{path}.sink<dead_letters>"),
                dls(""),
                Read::Differs(in_sink(STDOUT)),
            ));
            out.push((
                format!("{path}.sink<dead_letters>.params"),
                dlp("{}"),
                Read::Differs(dlp(r#"{"max_records": 1}"#)),
            ));
            emit(
                out,
                &format!("{path}.sink<dead_letters>.params"),
                &dlp,
                &[],
                dl_fields.iter().map(|(k, a, b)| f(k, a, b)).collect(),
            );
        }
        out.push((
            format!("{path}.sink<stdout>"),
            in_sink(STDOUT),
            Read::Differs(memory("")),
        ));
        out.push((
            format!("{path}.sink<stdout>.params"),
            in_sink(r#"{"module": "stdout", "params": {}}"#),
            Read::Differs(memory("")),
        ));
        // I172: the sink wasm.
        let wasm = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "wasm", "params": {{"path": "a.wasm"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<wasm>"),
            wasm(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<wasm>.params"),
            wasm(""),
            Read::Differs(wasm(r#", "config": "b""#)),
        ));
        let wp = |m: &str| in_sink(&format!(r#"{{"module": "wasm", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<wasm>.params"),
            &wp,
            &[("path", q("a.wasm"))],
            vec![
                f("path", q("a.wasm"), q("b.wasm")),
                f("config", q("a"), q("b")),
                f("allow_hosts", r#"["a.example"]"#, r#"["b.example"]"#),
                f("timeout", q("1s"), q("2s")),
                f("max_memory_bytes", "1", "2"),
                f("max_response_bytes", "1", "2"),
            ],
        );
        // I192: the sink kafka.
        let kafka = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "kafka", "params": {{"brokers": ["a:1"]{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<kafka>"),
            kafka(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<kafka>.params"),
            kafka(""),
            Read::Differs(kafka(r#", "acks": "leader""#)),
        ));
        let kp = |m: &str| in_sink(&format!(r#"{{"module": "kafka", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<kafka>.params"),
            &kp,
            &[("brokers", r#"["a:1"]"#.to_owned())],
            vec![
                f("brokers", r#"["a:1"]"#, r#"["b:1"]"#),
                f("client_id", q("a"), q("b")),
                f("tls", "false", "true"),
                fx("ca_file", q("a"), q("b"), &[("tls", "true")]),
                fx(
                    "cert_file",
                    q("a"),
                    q("b"),
                    &[("tls", "true"), ("key_file", "\"k\"")],
                ),
                fx(
                    "key_file",
                    q("a"),
                    q("b"),
                    &[("tls", "true"), ("cert_file", "\"c\"")],
                ),
                fx("server_name", q("a"), q("b"), &[("tls", "true")]),
                fx(
                    "sasl",
                    q("PLAIN"),
                    q("SCRAM-SHA-256"),
                    &[("username", "\"u\""), ("password_env", "\"P\"")],
                ),
                fx(
                    "username",
                    q("a"),
                    q("b"),
                    &[("sasl", "\"PLAIN\""), ("password_env", "\"P\"")],
                ),
                fx(
                    "password_env",
                    q("A"),
                    q("B"),
                    &[("sasl", "\"PLAIN\""), ("username", "\"u\"")],
                ),
                f("timeout", q("1s"), q("2s")),
                f("topic", q("a"), q("b")),
                f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
                f("deletes", q("tombstone"), q("encode")),
                f("acks", q("all"), q("leader")),
                f("compression", q("gzip"), q("zstd")),
                f("compression_level", "1", "2"),
                f("max_batch_bytes", "1", "2"),
                f(
                    "create_topics",
                    r#"{"partitions": 1}"#,
                    r#"{"partitions": 2}"#,
                ),
            ],
        );
        let kt = |m: &str| kafka(&format!(r#", "create_topics": {m}"#));
        emit(
            out,
            &format!("{path}.sink<kafka>.params.create_topics"),
            &kt,
            &[],
            vec![
                f("partitions", "1", "2"),
                f("replication_factor", "1", "2"),
                f("configs", r#"{"a": "1"}"#, r#"{"a": "2"}"#),
            ],
        );
        let kc = |m: &str| kafka(&format!(r#", "codec": {m}"#));
        codecs(out, &format!("{path}.sink<kafka>.params"), &kc);
        // I203: the sink nats.
        let nats = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "nats", "params": {{"servers": ["a:1"]{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<nats>"),
            nats(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<nats>.params"),
            nats(""),
            Read::Differs(nats(r#", "mode": "core""#)),
        ));
        let np = |m: &str| in_sink(&format!(r#"{{"module": "nats", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<nats>.params"),
            &np,
            &[("servers", r#"["a:1"]"#.to_owned())],
            vec![
                f("servers", r#"["a:1"]"#, r#"["b:1"]"#),
                f("name", q("a"), q("b")),
                f("tls", "false", "true"),
                fx("ca_file", q("a"), q("b"), &[("tls", "true")]),
                fx(
                    "cert_file",
                    q("a"),
                    q("b"),
                    &[("tls", "true"), ("key_file", "\"k\"")],
                ),
                fx(
                    "key_file",
                    q("a"),
                    q("b"),
                    &[("tls", "true"), ("cert_file", "\"c\"")],
                ),
                fx("server_name", q("a"), q("b"), &[("tls", "true")]),
                f("token_env", q("A"), q("B")),
                fx("username", q("a"), q("b"), &[("password_env", "\"P\"")]),
                fx("password_env", q("A"), q("B"), &[("username", "\"u\"")]),
                f("nkey_file", q("a"), q("b")),
                f("creds_file", q("a"), q("b")),
                f("timeout", q("1s"), q("2s")),
                f("mode", q("jetstream"), q("core")),
                f("subject", q("a"), q("b")),
                f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
                f("max_in_flight", "1", "2"),
            ],
        );
        let nc = |m: &str| nats(&format!(r#", "codec": {m}"#));
        codecs(out, &format!("{path}.sink<nats>.params"), &nc);
        // I202: the sink rabbitmq.
        let rabbitmq = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "rabbitmq", "params": {{"addresses": ["a:1"], "username": "u", "password_env": "P"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<rabbitmq>"),
            rabbitmq(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<rabbitmq>.params"),
            rabbitmq(""),
            Read::Differs(rabbitmq(r#", "transient": true"#)),
        ));
        let rp = |m: &str| in_sink(&format!(r#"{{"module": "rabbitmq", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<rabbitmq>.params"),
            &rp,
            &[
                ("addresses", r#"["a:1"]"#.to_owned()),
                ("username", q("u")),
                ("password_env", q("P")),
            ],
            vec![
                f("addresses", r#"["a:1"]"#, r#"["b:1"]"#),
                f("vhost", q("a"), q("b")),
                f("username", q("a"), q("b")),
                f("password_env", q("A"), q("B")),
                f("tls", "false", "true"),
                fx("ca_file", q("a"), q("b"), &[("tls", "true")]),
                fx(
                    "cert_file",
                    q("a"),
                    q("b"),
                    &[("tls", "true"), ("key_file", "\"k\"")],
                ),
                fx(
                    "key_file",
                    q("a"),
                    q("b"),
                    &[("tls", "true"), ("cert_file", "\"c\"")],
                ),
                fx("server_name", q("a"), q("b"), &[("tls", "true")]),
                f("timeout", q("1s"), q("2s")),
                f("heartbeat", q("1s"), q("2s")),
                f("frame_max", "4096", "8192"),
                f("max_message_bytes", "1", "2"),
                f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
                f("exchange", q("a"), q("b")),
                f("routing_key", q("a"), q("b")),
                f("content_type", q("a"), q("b")),
                f("transient", "false", "true"),
                f("unroutable", q("error"), q("drop")),
            ],
        );
        // auth: PLAIN's user, or EXTERNAL's certificate and no user.
        out.push((
            format!("{path}.sink<rabbitmq>.params.auth"),
            rp(r#"{"addresses": ["a:1"], "auth": "PLAIN", "username": "u", "password_env": "P"}"#),
            Read::Differs(rp(
                r#"{"addresses": ["a:1"], "auth": "EXTERNAL", "tls": true, "cert_file": "c", "key_file": "k"}"#,
            )),
        ));
        let rc = |m: &str| rabbitmq(&format!(r#", "codec": {m}"#));
        codecs(out, &format!("{path}.sink<rabbitmq>.params"), &rc);
        // I205: the sink mqtt.
        let mqtt = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "mqtt", "params": {{"servers": ["a:1"]{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<mqtt>"),
            mqtt(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<mqtt>.params"),
            mqtt(""),
            Read::Differs(mqtt(r#", "retain": true"#)),
        ));
        let mp = |m: &str| in_sink(&format!(r#"{{"module": "mqtt", "params": {m}}}"#));
        let mut fields = mqtt_conn_fields();
        fields.extend([
            f("topic", q("a"), q("b")),
            f("qos", "1", "2"),
            f("retain", "false", "true"),
            f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
            f("message_expiry", q("1s"), q("2s")),
            f("content_type", q("a"), q("b")),
            f("user_properties", r#"{"a": "1"}"#, r#"{"a": "2"}"#),
            f("max_inflight", "1", "2"),
        ]);
        emit(
            out,
            &format!("{path}.sink<mqtt>.params"),
            &mp,
            &[("servers", r#"["a:1"]"#.to_owned())],
            fields,
        );
        let mw = |m: &str| mqtt(&format!(r#", "will": {m}"#));
        emit(
            out,
            &format!("{path}.sink<mqtt>.params.will"),
            &mw,
            &[("topic", q("t"))],
            mqtt_will_fields(),
        );
        let mc = |m: &str| mqtt(&format!(r#", "codec": {m}"#));
        codecs(out, &format!("{path}.sink<mqtt>.params"), &mc);
        // I204: the sink pulsar.
        const SSL: &str = "\"pulsar+ssl://b\"";
        let pulsar = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "pulsar", "params": {{"url": "pulsar://b"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<pulsar>"),
            pulsar(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<pulsar>.params"),
            pulsar(""),
            Read::Differs(pulsar(r#", "dedup": "off""#)),
        ));
        let pp = |m: &str| in_sink(&format!(r#"{{"module": "pulsar", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<pulsar>.params"),
            &pp,
            &[("url", q("pulsar://b"))],
            vec![
                f("url", q("pulsar://a"), q("pulsar://b")),
                fx("ca_file", q("a"), q("b"), &[("url", SSL)]),
                fx(
                    "cert_file",
                    q("a"),
                    q("b"),
                    &[("url", SSL), ("key_file", "\"k\"")],
                ),
                fx(
                    "key_file",
                    q("a"),
                    q("b"),
                    &[("url", SSL), ("cert_file", "\"c\"")],
                ),
                fx("server_name", q("a"), q("b"), &[("url", SSL)]),
                f("token_env", q("A"), q("B")),
                f("timeout", q("1s"), q("2s")),
                f("topic", q("a"), q("b")),
                f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
                f("deletes", q("tombstone"), q("encode")),
                f("producer_name", q("a"), q("b")),
                f("compression", q("none"), q("zstd")),
                f("max_batch_bytes", "1", "2"),
                f("max_batch_messages", "1", "2"),
                f("dedup", q("read_back"), q("off")),
            ],
        );
        let pc = |m: &str| pulsar(&format!(r#", "codec": {m}"#));
        codecs(out, &format!("{path}.sink<pulsar>.params"), &pc);
        // I193: the sink redis.
        let redis =
            |params: &str| in_sink(&format!(r#"{{"module": "redis", "params": {{{params}}}}}"#));
        out.push((
            format!("{path}.sink<redis>"),
            redis(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<redis>.params"),
            redis(""),
            Read::Differs(redis(r#""db": 1"#)),
        ));
        let rp = |m: &str| in_sink(&format!(r#"{{"module": "redis", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<redis>.params"),
            &rp,
            &[],
            vec![
                f("address", q("a:1"), q("b:1")),
                fx("username", q("a"), q("b"), &[("password_env", "\"P\"")]),
                f("password_env", q("A"), q("B")),
                f("db", "1", "2"),
                f("protocol", "2", "3"),
                f("tls", "false", "true"),
                fx("ca_file", q("a"), q("b"), &[("tls", "true")]),
                fx(
                    "cert_file",
                    q("a"),
                    q("b"),
                    &[("tls", "true"), ("key_file", "\"k\"")],
                ),
                fx(
                    "key_file",
                    q("a"),
                    q("b"),
                    &[("tls", "true"), ("cert_file", "\"c\"")],
                ),
                fx("server_name", q("a"), q("b"), &[("tls", "true")]),
                f("timeout", q("1s"), q("2s")),
                f("mode", q("stream"), q("keys")),
                f("stream", q("a"), q("b")),
                f("form", q("fields"), q("record")),
                f("op_field", q("a"), q("b")),
                f("entry_id", q("auto"), q("key")),
                f("max_len", "1", "2"),
                fx("key", q("a"), q("b"), &[("mode", "\"keys\"")]),
                fx("value", q("json"), q("hash"), &[("mode", "\"keys\"")]),
                fx("ttl", q("1s"), q("2s"), &[("mode", "\"keys\"")]),
                f("max_pipeline", "1", "2"),
            ],
        );
        // I173: the sink file.
        let file = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "file", "params": {{"path": "a"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<file>"),
            file(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<file>.params"),
            file(""),
            Read::Differs(file(r#", "time_zone": "utc""#)),
        ));
        let fp = |m: &str| in_sink(&format!(r#"{{"module": "file", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<file>.params"),
            &fp,
            &[("path", q("a"))],
            vec![
                f("path", q("a"), q("b")),
                f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
                f("template", q("{a}"), q("{b}")),
                f("rotate", r#"{"max_bytes": 1}"#, r#"{"max_bytes": 2}"#),
                f("time_zone", q("utc"), q("local")),
            ],
        );
        let rw = |m: &str| file(&format!(r#", "rotate": {m}"#));
        emit(
            out,
            &format!("{path}.sink<file>.params.rotate"),
            &rw,
            &[],
            vec![
                f("max_bytes", "1", "2"),
                f("interval", q("1s"), q("2s")),
                f("max_age", q("1s"), q("2s")),
                f("max_files", "1", "2"),
                f("max_total_bytes", "1", "2"),
                f("compress", "true", "false"),
            ],
        );
        let cw = |m: &str| file(&format!(r#", "codec": {m}"#));
        codecs(out, &format!("{path}.sink<file>.params"), &cw);
        // I175: the sink elasticsearch.
        let es = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "elasticsearch", "params": {{"urls": ["http://a:9200"]{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<elasticsearch>"),
            es(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<elasticsearch>.params"),
            es(""),
            Read::Differs(es(r#", "routing": "b""#)),
        ));
        let ep = |m: &str| in_sink(&format!(r#"{{"module": "elasticsearch", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<elasticsearch>.params"),
            &ep,
            &[("urls", r#"["http://a:9200"]"#.to_owned())],
            vec![
                f("urls", r#"["http://a:9200"]"#, r#"["https://b:9200"]"#),
                fx("username", q("a"), q("b"), &[("password_env", r#""P""#)]),
                fx("password_env", q("A"), q("B"), &[("username", r#""u""#)]),
                f("api_key_env", q("A"), q("B")),
                f("ca_file", q("a.pem"), q("b.pem")),
                fx(
                    "cert_file",
                    q("a.pem"),
                    q("b.pem"),
                    &[("key_file", r#""k""#)],
                ),
                fx(
                    "key_file",
                    q("a.key"),
                    q("b.key"),
                    &[("cert_file", r#""c""#)],
                ),
                f("server_name", q("a"), q("b")),
                f("timeout", q("1s"), q("2s")),
                f("index", q("a"), q("b-{yyyy}")),
                f("time_zone", q("utc"), q("local")),
                f("action", q("index"), q("create")),
                f("routing", q("a"), q("b")),
                f("pipeline", q("a"), q("b")),
                f("max_request_bytes", "1", "2"),
            ],
        );
        // I177: the sink clickhouse.
        let ch = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "clickhouse", "params": {{"urls": ["http://a:8123"]{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<clickhouse>"),
            ch(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<clickhouse>.params"),
            ch(""),
            Read::Differs(ch(r#", "database": "b""#)),
        ));
        let cp = |m: &str| in_sink(&format!(r#"{{"module": "clickhouse", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<clickhouse>.params"),
            &cp,
            &[("urls", r#"["http://a:8123"]"#.to_owned())],
            vec![
                f("urls", r#"["http://a:8123"]"#, r#"["https://b:8443"]"#),
                f("username", q("a"), q("b")),
                fx("password_env", q("A"), q("B"), &[("username", r#""u""#)]),
                f("database", q("a"), q("b")),
                f("ca_file", q("a.pem"), q("b.pem")),
                fx(
                    "cert_file",
                    q("a.pem"),
                    q("b.pem"),
                    &[("key_file", r#""k""#)],
                ),
                fx(
                    "key_file",
                    q("a.key"),
                    q("b.key"),
                    &[("cert_file", r#""c""#)],
                ),
                f("server_name", q("a"), q("b")),
                f("timeout", q("1s"), q("2s")),
                f("settings", r#"{"a": "1"}"#, r#"{"a": "2"}"#),
                f("table", q("a"), q("b_{namespace}")),
                fx("plain", "false", "true", &[("deletes", r#""ignore""#)]),
                f("version_column", q("a"), q("b")),
                f("version_field", q("a"), q("b")),
                f("deleted_column", q("a"), q("b")),
                f("deletes", q("flag"), q("delete")),
                f("max_request_bytes", "1", "2"),
            ],
        );
        // I209: the sink doris.
        let doris = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "doris", "params": {{"urls": ["http://a:8030"], "username": "u"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<doris>"),
            doris(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<doris>.params"),
            doris(""),
            Read::Differs(doris(r#", "database": "b""#)),
        ));
        let dp = |m: &str| in_sink(&format!(r#"{{"module": "doris", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<doris>.params"),
            &dp,
            &[
                ("urls", r#"["http://a:8030"]"#.to_owned()),
                ("username", q("u")),
            ],
            vec![
                f("urls", r#"["http://a:8030"]"#, r#"["https://b:8040"]"#),
                f("username", q("a"), q("b")),
                f("password_env", q("A"), q("B")),
                f("ca_file", q("a.pem"), q("b.pem")),
                fx(
                    "cert_file",
                    q("a.pem"),
                    q("b.pem"),
                    &[("key_file", r#""k""#)],
                ),
                fx(
                    "key_file",
                    q("a.key"),
                    q("b.key"),
                    &[("cert_file", r#""c""#)],
                ),
                f("server_name", q("a"), q("b")),
                f("timeout", q("1s"), q("2s")),
                f("flavor", q("doris"), q("starrocks")),
                f("database", q("a"), q("b")),
                f("table", q("a"), q("b_{namespace}")),
                f("format", q("json"), q("csv")),
                f("deletes", q("sign"), q("ignore")),
                f("partial_columns", "false", "true"),
                f("label_prefix", q("a"), q("b")),
                f("time_zone", q("utc"), q("local")),
                f("properties", r#"{"a": "1"}"#, r#"{"a": "2"}"#),
                f("max_request_bytes", "1", "2"),
            ],
        );
        // I211: the sink influxdb.
        let influx = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "influxdb", "params": {{"url": "http://a:8086", "bucket": "b"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<influxdb>"),
            influx(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<influxdb>.params"),
            influx(""),
            Read::Differs(influx(r#", "gzip": false"#)),
        ));
        let ip = |m: &str| in_sink(&format!(r#"{{"module": "influxdb", "params": {m}}}"#));
        let b = &[("bucket", "\"b\"")][..];
        let v1 = &[("api", "\"v1\""), ("database", "\"d\"")][..];
        emit(
            out,
            &format!("{path}.sink<influxdb>.params"),
            &ip,
            &[("url", q("http://a:8086"))],
            vec![
                fx("url", q("http://a:8086"), q("https://b:8086"), b),
                fx("api", q("v3"), q("v1"), &[("database", "\"d\"")]),
                fx("org", q("a"), q("b"), b),
                f("bucket", q("a"), q("b")),
                fx("database", q("a"), q("b"), &[("api", "\"v3\"")]),
                fx("retention_policy", q("a"), q("b"), v1),
                fx("token_env", q("A"), q("B"), b),
                fx(
                    "username",
                    q("a"),
                    q("b"),
                    &[
                        ("api", "\"v1\""),
                        ("database", "\"d\""),
                        ("password_env", "\"P\""),
                    ],
                ),
                fx(
                    "password_env",
                    q("A"),
                    q("B"),
                    &[
                        ("api", "\"v1\""),
                        ("database", "\"d\""),
                        ("username", "\"u\""),
                    ],
                ),
                fx("ca_file", q("a.pem"), q("b.pem"), b),
                fx(
                    "cert_file",
                    q("a.pem"),
                    q("b.pem"),
                    &[("bucket", "\"b\""), ("key_file", "\"k\"")],
                ),
                fx(
                    "key_file",
                    q("a.key"),
                    q("b.key"),
                    &[("bucket", "\"b\""), ("cert_file", "\"c\"")],
                ),
                fx("server_name", q("a"), q("b"), b),
                fx("timeout", q("1s"), q("2s"), b),
                fx("measurement", q("a"), q("{namespace}_b"), b),
                fx("tags", r#"["a"]"#, r#"["b"]"#, b),
                fx("fields", r#"["a"]"#, r#"["b"]"#, b),
                fx("time_field", q("a"), q("b"), b),
                fx("precision", q("ns"), q("ms"), b),
                fx("deletes", q("skip"), q("fail"), b),
                fx("gzip", "true", "false", b),
                fx("max_request_bytes", "1", "2", b),
            ],
        );
        // I211: the sink tdengine.
        let td = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "tdengine", "params": {{"url": "http://a:6041", "username": "root", "password_env": "P", "database": "d"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<tdengine>"),
            td(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<tdengine>.params"),
            td(""),
            Read::Differs(td(r#", "mode": "sql""#)),
        ));
        let tp = |m: &str| in_sink(&format!(r#"{{"module": "tdengine", "params": {m}}}"#));
        let sql = &[("mode", "\"sql\"")][..];
        emit(
            out,
            &format!("{path}.sink<tdengine>.params"),
            &tp,
            &[
                ("url", q("http://a:6041")),
                ("username", q("root")),
                ("password_env", q("P")),
                ("database", q("d")),
            ],
            vec![
                f("url", q("http://a:6041"), q("https://b:6041")),
                f("username", q("a"), q("b")),
                f("password_env", q("A"), q("B")),
                f("ca_file", q("a.pem"), q("b.pem")),
                fx(
                    "cert_file",
                    q("a.pem"),
                    q("b.pem"),
                    &[("key_file", "\"k\"")],
                ),
                fx(
                    "key_file",
                    q("a.key"),
                    q("b.key"),
                    &[("cert_file", "\"c\"")],
                ),
                f("server_name", q("a"), q("b")),
                f("timeout", q("1s"), q("2s")),
                f("database", q("a"), q("b")),
                f("mode", q("schemaless"), q("sql")),
                f("measurement", q("a"), q("{namespace}_b")),
                fx("subtable", q("a"), q("d_{dev}"), sql),
                f("tags", r#"["a"]"#, r#"["b"]"#),
                f("fields", r#"["a"]"#, r#"["b"]"#),
                f("time_field", q("a"), q("b")),
                fx("time_column", q("a"), q("b"), sql),
                f("precision", q("ms"), q("ns")),
                f("deletes", q("skip"), q("fail")),
                f("max_request_bytes", "1", "2"),
            ],
        );
        // I178: the sink http.
        let http = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "http", "params": {{"url": "http://a/i"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<http>"),
            http(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<http>.params"),
            http(""),
            Read::Differs(http(r#", "method": "PUT""#)),
        ));
        let hp = |m: &str| in_sink(&format!(r#"{{"module": "http", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<http>.params"),
            &hp,
            &[("url", q("http://a/i"))],
            vec![
                f("url", q("http://a/i"), q("https://b/j")),
                f("method", q("POST"), q("PUT")),
                f("format", q("ndjson"), q("json")),
                f("form", q("plain"), q("record")),
                f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
                fx(
                    "content_type",
                    q("text/a"),
                    q("text/b"),
                    &[("codec", r#"{"module": "line"}"#)],
                ),
                f("headers", r#"{"X-A": "1"}"#, r#"{"X-A": "2"}"#),
                fx("username", q("a"), q("b"), &[("password_env", "\"P\"")]),
                fx("password_env", q("A"), q("B"), &[("username", "\"u\"")]),
                f("bearer_token_env", q("A"), q("B")),
                f("idempotency_header", q("X-A"), q("X-B")),
                f("ca_file", q("a.pem"), q("b.pem")),
                fx(
                    "cert_file",
                    q("a.pem"),
                    q("b.pem"),
                    &[("key_file", "\"k\"")],
                ),
                fx(
                    "key_file",
                    q("a.key"),
                    q("b.key"),
                    &[("cert_file", "\"c\"")],
                ),
                f("server_name", q("a"), q("b")),
                f("timeout", q("1s"), q("2s")),
                f("max_request_bytes", "1", "2"),
            ],
        );
        let hc = |m: &str| http(&format!(r#", "codec": {m}"#));
        codecs(out, &format!("{path}.sink<http>.params"), &hc);
        // I194: the sink s3.
        let s3 = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "s3", "params": {{"bucket": "logs"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<s3>"),
            s3(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<s3>.params"),
            s3(""),
            Read::Differs(s3(r#", "gzip": true"#)),
        ));
        let sp = |m: &str| in_sink(&format!(r#"{{"module": "s3", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<s3>.params"),
            &sp,
            &[("bucket", q("logs"))],
            vec![
                f("endpoint", q("http://a:9000"), q("http://b:9000")),
                f("region", q("us-east-1"), q("eu-west-1")),
                f("bucket", q("logs"), q("other")),
                f("addressing", q("path"), q("virtual")),
                fx(
                    "access_key_id",
                    q("a"),
                    q("b"),
                    &[("secret_access_key_env", "\"S\"")],
                ),
                fx(
                    "secret_access_key_env",
                    q("A"),
                    q("B"),
                    &[("access_key_id", "\"k\"")],
                ),
                fx(
                    "session_token_env",
                    q("A"),
                    q("B"),
                    &[
                        ("access_key_id", "\"k\""),
                        ("secret_access_key_env", "\"S\""),
                    ],
                ),
                f("ca_file", q("a.pem"), q("b.pem")),
                f("server_name", q("a"), q("b")),
                f("timeout", q("1s"), q("2s")),
                f("key", q("{position}"), q("a/{position}")),
                f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
                f("gzip", "false", "true"),
                f("max_object_bytes", "1", "2"),
            ],
        );
        let sc = |m: &str| s3(&format!(r#", "codec": {m}"#));
        codecs(out, &format!("{path}.sink<s3>.params"), &sc);
        // I210: the sinks loki and otlp_logs.
        for (module, more) in [("loki", false), ("otlp_logs", true)] {
            let lk = |params: &str| {
                in_sink(&format!(
                    r#"{{"module": "{module}", "params": {{"urls": ["http://a:3100"]{params}}}}}"#
                ))
            };
            out.push((
                format!("{path}.sink<{module}>"),
                lk(""),
                Read::Differs(in_sink(STDOUT)),
            ));
            out.push((
                format!("{path}.sink<{module}>.params"),
                lk(""),
                Read::Differs(lk(r#", "encoding": "json""#)),
            ));
            let lp = |m: &str| in_sink(&format!(r#"{{"module": "{module}", "params": {m}}}"#));
            let mut fields = vec![
                f("urls", r#"["http://a:3100"]"#, r#"["https://b:3100"]"#),
                f("username", q("a"), q("b")),
                fx("password_env", q("A"), q("B"), &[("username", r#""u""#)]),
                f("bearer_token_env", q("A"), q("B")),
                f("ca_file", q("a.pem"), q("b.pem")),
                fx(
                    "cert_file",
                    q("a.pem"),
                    q("b.pem"),
                    &[("key_file", r#""k""#)],
                ),
                fx(
                    "key_file",
                    q("a.key"),
                    q("b.key"),
                    &[("cert_file", r#""c""#)],
                ),
                f("server_name", q("a"), q("b")),
                f("timeout", q("1s"), q("2s")),
                f("encoding", q("protobuf"), q("json")),
                f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
                f("timestamp_field", q("a"), q("b")),
                f("max_request_bytes", "1", "2"),
            ];
            if more {
                fields.extend([
                    f("headers_file", q("a"), q("b")),
                    f("compression", q("gzip"), q("none")),
                    f("service_name", q("a"), q("b")),
                    f("resource", r#"{"a": "x"}"#, r#"{"a": "{y}"}"#),
                    f("attributes", r#"{"a": "x"}"#, r#"{"a": "{y}"}"#),
                    f("body", q("line"), q("row")),
                    f("severity_field", q("a"), q("b")),
                    f("trace_id_field", q("a"), q("b")),
                    f("span_id_field", q("a"), q("b")),
                ]);
            } else {
                fields.extend([
                    f("tenant", q("a"), q("b")),
                    f("tenant_field", q("a"), q("b")),
                    f("labels", r#"{"a": "x"}"#, r#"{"a": "{y}"}"#),
                    f("structured_metadata", r#"{"a": "x"}"#, r#"{"a": "{y}"}"#),
                ]);
            }
            emit(
                out,
                &format!("{path}.sink<{module}>.params"),
                &lp,
                &[("urls", r#"["http://a:3100"]"#.to_owned())],
                fields,
            );
            let lc = |m: &str| lk(&format!(r#", "codec": {m}"#));
            codecs(out, &format!("{path}.sink<{module}>.params"), &lc);
        }
        // I212: the sinks qdrant and milvus.
        for module in ["qdrant", "milvus"] {
            let vk = |params: &str| {
                in_sink(&format!(
                    r#"{{"module": "{module}", "params": {{"url": "http://a:6333", "collection": "c"{params}}}}}"#
                ))
            };
            out.push((
                format!("{path}.sink<{module}>"),
                vk(""),
                Read::Differs(in_sink(STDOUT)),
            ));
            out.push((
                format!("{path}.sink<{module}>.params"),
                vk(""),
                Read::Differs(vk(r#", "timeout": "1s""#)),
            ));
            let vp = |m: &str| in_sink(&format!(r#"{{"module": "{module}", "params": {m}}}"#));
            let mut fields = vec![
                f("url", q("http://a:6333"), q("https://b:6333")),
                f("collection", q("c"), q("{namespace}")),
                f("ca_file", q("a.pem"), q("b.pem")),
                fx(
                    "cert_file",
                    q("a.pem"),
                    q("b.pem"),
                    &[("key_file", r#""k""#)],
                ),
                fx(
                    "key_file",
                    q("a.key"),
                    q("b.key"),
                    &[("cert_file", r#""c""#)],
                ),
                f("server_name", q("a"), q("b")),
                f("timeout", q("1s"), q("2s")),
                f("max_request_bytes", "1", "2"),
            ];
            if module == "qdrant" {
                fields.extend([
                    f("api_key_env", q("A"), q("B")),
                    f("vector_field", q("a"), q("b")),
                    f("vector_name", q("a"), q("b")),
                    f("payload", r#"["a"]"#, r#"["b"]"#),
                ]);
            } else {
                fields.extend([
                    f("token_env", q("A"), q("B")),
                    fx("username", q("a"), q("b"), &[("password_env", r#""P""#)]),
                    fx("password_env", q("A"), q("B"), &[("username", r#""u""#)]),
                    f("database", q("a"), q("b")),
                    f("primary_key", q("a"), q("b")),
                    f("fields", r#"["a"]"#, r#"["b"]"#),
                ]);
            }
            emit(
                out,
                &format!("{path}.sink<{module}>.params"),
                &vp,
                &[
                    ("url", r#""http://a:6333""#.to_owned()),
                    ("collection", r#""c""#.to_owned()),
                ],
                fields,
            );
        }
        // I190, I190b: the sink mongo.
        let mongo = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "mongo", "params": {{"uri": "mongodb://a"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<mongo>"),
            mongo(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<mongo>.params"),
            mongo(""),
            Read::Differs(mongo(r#", "collection": "b""#)),
        ));
        let mp = |m: &str| in_sink(&format!(r#"{{"module": "mongo", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<mongo>.params"),
            &mp,
            &[("uri", q("mongodb://a"))],
            vec![
                f("uri", q("mongodb://a"), q("mongodb://b")),
                fx("hosts", r#"["a"]"#, r#"["b:27018"]"#, &[("uri", "")]),
                f("replica_set", q("a"), q("b")),
                fx("username", q("a"), q("b"), &[("password_env", r#""P""#)]),
                f("password_env", q("A"), q("B")),
                f("auth_source", q("a"), q("b")),
                f("tls", "true", "false"),
                fx("ca_file", q("a.pem"), q("b.pem"), &[("tls", "true")]),
                fx("cert_file", q("a.pem"), q("b.pem"), &[("tls", "true")]),
                fx(
                    "key_file",
                    q("a.key"),
                    q("b.key"),
                    &[("tls", "true"), ("cert_file", r#""c""#)],
                ),
                fx("server_name", q("a"), q("b"), &[("tls", "true")]),
                f("connect_timeout", q("1s"), q("2s")),
                f("timeout", q("1s"), q("2s")),
                f("max_conns", "1", "2"),
                f("database", q("a"), q("b")),
                f("collection", q("a"), q("b")),
                f("write_concern", q("majority"), q("1")),
                f("journal", "true", "false"),
                f("write_timeout", q("1s"), q("2s")),
                f("max_request_bytes", "1", "2"),
            ],
        );
        // I206, I208: the sink mssql.
        let mssql = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "mssql", "params": {{"username": "u", "password_env": "P"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<mssql>"),
            mssql(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<mssql>.params"),
            mssql(""),
            Read::Differs(mssql(r#", "table": "b""#)),
        ));
        let mp = |m: &str| in_sink(&format!(r#"{{"module": "mssql", "params": {m}}}"#));
        let mut fields = mssql_conn_fields();
        fields.extend([
            f("table", q("a"), q("b")),
            f("upsert", q("merge"), q("update_insert")),
            f("identity_insert", "true", "false"),
            f("transactions", q("source"), q("batch")),
            f("ddl", q("report"), q("stop")),
            f("checkpoint", q("file"), q("sink")),
            f("checkpoint_table", q("a"), q("b")),
            f("bulk_rows", "1", "2"),
        ]);
        emit(
            out,
            &format!("{path}.sink<mssql>.params"),
            &mp,
            &[("username", q("u")), ("password_env", q("P"))],
            fields,
        );
        let aw = |m: &str| mp(&format!(r#"{{"username": "u", "auth": {m}}}"#));
        mssql_auth(out, &format!("{path}.sink<mssql>.params.auth"), &aw);
        // I187: the sink postgres.
        let pgs = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "postgres", "params": {{"user": "u"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<postgres>"),
            pgs(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<postgres>.params"),
            pgs(""),
            Read::Differs(pgs(r#", "table": "b""#)),
        ));
        let pp = |m: &str| in_sink(&format!(r#"{{"module": "postgres", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<postgres>.params"),
            &pp,
            &[("user", q("u"))],
            vec![
                f("address", q("a:1"), q("b:2")),
                f("user", q("a"), q("b")),
                f("password_env", q("A"), q("B")),
                f("database", q("a"), q("b")),
                f("sslmode", q("require"), q("verify-ca")),
                f("ca_file", q("a.pem"), q("b.pem")),
                fx(
                    "cert_file",
                    q("a.pem"),
                    q("b.pem"),
                    &[("key_file", r#""k""#)],
                ),
                fx(
                    "key_file",
                    q("a.key"),
                    q("b.key"),
                    &[("cert_file", r#""c""#)],
                ),
                f("server_name", q("a"), q("b")),
                f("channel_binding", q("prefer"), q("require")),
                f("timeout", q("1s"), q("2s")),
                f("table", q("a"), q("b")),
                f("key_columns", r#"["a"]"#, r#"["b"]"#),
                f("transactions", q("batch"), q("source")),
                f("checkpoint", q("file"), q("sink")),
                f("checkpoint_table", q("a"), q("b")),
                f("copy", q("auto"), q("never")),
                f("copy_min_rows", "1", "2"),
                f("max_statement_rows", "1", "2"),
            ],
        );
        // I183: the sink mysql.
        let mysql = |params: &str| {
            in_sink(&format!(
                r#"{{"module": "mysql", "params": {{"username": "u"{params}}}}}"#
            ))
        };
        out.push((
            format!("{path}.sink<mysql>"),
            mysql(""),
            Read::Differs(in_sink(STDOUT)),
        ));
        out.push((
            format!("{path}.sink<mysql>.params"),
            mysql(""),
            Read::Differs(mysql(r#", "table": "b""#)),
        ));
        let myp = |m: &str| in_sink(&format!(r#"{{"module": "mysql", "params": {m}}}"#));
        emit(
            out,
            &format!("{path}.sink<mysql>.params"),
            &myp,
            &[("username", q("u"))],
            vec![
                f("address", q("a:3306"), q("b:3306")),
                f("username", q("a"), q("b")),
                f("password_env", q("A"), q("B")),
                f("database", q("a"), q("b")),
                f("tls", "true", "false"),
                fx("ca_file", q("a.pem"), q("b.pem"), &[("tls", "true")]),
                fx(
                    "cert_file",
                    q("a.pem"),
                    q("b.pem"),
                    &[("tls", "true"), ("key_file", r#""k""#)],
                ),
                fx(
                    "key_file",
                    q("a.key"),
                    q("b.key"),
                    &[("tls", "true"), ("cert_file", r#""c""#)],
                ),
                fx("server_name", q("a"), q("b"), &[("tls", "true")]),
                refused("tls_rsa", "true", "tls_rsa needs tls"),
                f("server_public_key_file", q("a.pem"), q("b.pem")),
                f("timeout", q("30s"), q("40s")),
                f("table", q("a"), q("b")),
                f("transactions", q("source"), q("batch")),
                f("ddl", q("report"), q("stop")),
                fx(
                    "checkpoint",
                    q("file"),
                    q("sink"),
                    &[("database", r#""d""#)],
                ),
                f("checkpoint_table", q("a"), q("b")),
                f("max_transaction_bytes", "1", "2"),
            ],
        );
    }
    let qw = |m: &str| with("queue", m);
    emit(
        out,
        "sync.pipelines[].queue",
        &qw,
        &[],
        vec![f("max_records", "1", "2"), f("max_bytes", "1", "2")],
    );
    let rw = |m: &str| with("retry", m);
    emit(
        out,
        "sync.pipelines[].retry",
        &rw,
        &[],
        vec![
            f("max_attempts", "1", "2"),
            f("backoff", q("1s"), q("2s")),
            f("max_backoff", q("3s"), q("4s")),
        ],
    );
    let generate = |params: &str| sw(&format!(r#"{{"module": "generate"{params}}}"#));
    out.push((
        "sync.pipelines[].source<generate>".into(),
        generate(""),
        Read::Differs(sw(r#"{"module": "other"}"#)),
    ));
    out.push((
        "sync.pipelines[].source<generate>.params".into(),
        generate(r#", "params": {}"#),
        Read::Differs(generate(r#", "params": {"records": 1}"#)),
    ));
    let gp = |m: &str| generate(&format!(r#", "params": {m}"#));
    emit(
        out,
        "sync.pipelines[].source<generate>.params",
        &gp,
        &[],
        vec![
            f("records", "1", "2"),
            f("tx_size", "1", "2"),
            f("namespace", q("a"), q("b")),
            f("interval", q("1s"), q("2s")),
            f("chunk_records", "1", "2"),
        ],
    );
    // I172: the source wasm.
    let wasm = |params: &str| {
        sw(&format!(
            r#"{{"module": "wasm", "params": {{"path": "a.wasm"{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<wasm>".into(),
        wasm(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<wasm>.params".into(),
        wasm(""),
        Read::Differs(wasm(r#", "config": "b""#)),
    ));
    let wp = |m: &str| sw(&format!(r#"{{"module": "wasm", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<wasm>.params",
        &wp,
        &[("path", q("a.wasm"))],
        vec![
            f("path", q("a.wasm"), q("b.wasm")),
            f("config", q("a"), q("b")),
            f("allow_hosts", r#"["a.example"]"#, r#"["b.example"]"#),
            f("poll_interval", q("1s"), q("2s")),
            f("timeout", q("1s"), q("2s")),
            f("max_memory_bytes", "1", "2"),
            f("max_output_bytes", "1", "2"),
            f("max_response_bytes", "1", "2"),
        ],
    );
    // I192: the source kafka.
    let kafka = |params: &str| {
        sw(&format!(
            r#"{{"module": "kafka", "params": {{"brokers": ["a:1"], "topics": ["t"]{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<kafka>".into(),
        kafka(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<kafka>.params".into(),
        kafka(""),
        Read::Differs(kafka(r#", "start": "latest""#)),
    ));
    let kp = |m: &str| sw(&format!(r#"{{"module": "kafka", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<kafka>.params",
        &kp,
        &[
            ("brokers", r#"["a:1"]"#.to_owned()),
            ("topics", r#"["t"]"#.to_owned()),
        ],
        vec![
            f("brokers", r#"["a:1"]"#, r#"["b:1"]"#),
            f("client_id", q("a"), q("b")),
            f("tls", "false", "true"),
            fx("ca_file", q("a"), q("b"), &[("tls", "true")]),
            fx(
                "cert_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("key_file", "\"k\"")],
            ),
            fx(
                "key_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("cert_file", "\"c\"")],
            ),
            fx("server_name", q("a"), q("b"), &[("tls", "true")]),
            fx(
                "sasl",
                q("PLAIN"),
                q("SCRAM-SHA-256"),
                &[("username", "\"u\""), ("password_env", "\"P\"")],
            ),
            fx(
                "username",
                q("a"),
                q("b"),
                &[("sasl", "\"PLAIN\""), ("password_env", "\"P\"")],
            ),
            fx(
                "password_env",
                q("A"),
                q("B"),
                &[("sasl", "\"PLAIN\""), ("username", "\"u\"")],
            ),
            f("timeout", q("1s"), q("2s")),
            f("topics", r#"["a"]"#, r#"["b"]"#),
            f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
            f("namespace", q("a"), q("b")),
            f("start", q("earliest"), q("latest")),
            f("offset_reset", q("earliest"), q("latest")),
            f("tombstones", q("delete"), q("skip")),
            f("read_uncommitted", "false", "true"),
            f("max_wait", q("1s"), q("2s")),
            f("partition_max_bytes", "1", "2"),
        ],
    );
    let kc = |m: &str| kafka(&format!(r#", "codec": {m}"#));
    codecs(out, "sync.pipelines[].source<kafka>.params", &kc);
    // I192b: the source tidb, its kafka the kafka source's params, without codec.
    const TK: &str = r#"{"brokers": ["a:1"], "topics": ["t"]}"#;
    let tidb = |params: &str| {
        sw(&format!(
            r#"{{"module": "tidb", "params": {{"tables": ["d.t"], "kafka": {TK}{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<tidb>".into(),
        tidb(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<tidb>.params".into(),
        tidb(""),
        Read::Differs(tidb(r#", "page_rows": 5"#)),
    ));
    let tp = |m: &str| sw(&format!(r#"{{"module": "tidb", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<tidb>.params",
        &tp,
        &[
            ("tables", r#"["d.t"]"#.to_owned()),
            ("kafka", TK.to_owned()),
        ],
        vec![
            f("address", q("a:1"), q("b:1")),
            f("username", q("a"), q("b")),
            f("password_env", q("A"), q("B")),
            f("tls", "false", "true"),
            fx("ca_file", q("a"), q("b"), &[("tls", "true")]),
            fx(
                "cert_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("key_file", "\"k\"")],
            ),
            fx(
                "key_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("cert_file", "\"c\"")],
            ),
            fx("server_name", q("a"), q("b"), &[("tls", "true")]),
            f("timeout", q("1s"), q("2s")),
            f("tables", r#"["a.b"]"#, r#"["c.d"]"#),
            f("snapshot", q("initial"), q("never")),
            f("page_rows", "1", "2"),
            f("protocol", q("canal-json"), q("simple")),
            f("time_zone", q("UTC"), q("Asia/Shanghai")),
            f("kafka", TK, r#"{"brokers": ["a:1"], "topics": ["u"]}"#),
        ],
    );
    let tk = |m: &str| tp(&format!(r#"{{"tables": ["d.t"], "kafka": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<tidb>.params.kafka",
        &tk,
        &[
            ("brokers", r#"["a:1"]"#.to_owned()),
            ("topics", r#"["t"]"#.to_owned()),
        ],
        vec![
            f("brokers", r#"["a:1"]"#, r#"["b:1"]"#),
            f("client_id", q("a"), q("b")),
            f("tls", "false", "true"),
            fx("ca_file", q("a"), q("b"), &[("tls", "true")]),
            fx(
                "cert_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("key_file", "\"k\"")],
            ),
            fx(
                "key_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("cert_file", "\"c\"")],
            ),
            fx("server_name", q("a"), q("b"), &[("tls", "true")]),
            fx(
                "sasl",
                q("PLAIN"),
                q("SCRAM-SHA-256"),
                &[("username", "\"u\""), ("password_env", "\"P\"")],
            ),
            fx(
                "username",
                q("a"),
                q("b"),
                &[("sasl", "\"PLAIN\""), ("password_env", "\"P\"")],
            ),
            fx(
                "password_env",
                q("A"),
                q("B"),
                &[("sasl", "\"PLAIN\""), ("username", "\"u\"")],
            ),
            f("timeout", q("1s"), q("2s")),
            f("topics", r#"["a"]"#, r#"["b"]"#),
            refused(
                "codec",
                r#"{"module": "raw"}"#,
                "codec is protocol's to pick",
            ),
            f("namespace", q("a"), q("b")),
            f("start", q("earliest"), q("latest")),
            f("offset_reset", q("earliest"), q("latest")),
            f("tombstones", q("delete"), q("skip")),
            f("read_uncommitted", "false", "true"),
            f("max_wait", q("1s"), q("2s")),
            f("partition_max_bytes", "1", "2"),
        ],
    );
    // I203: the source nats.
    let nats = |params: &str| {
        sw(&format!(
            r#"{{"module": "nats", "params": {{"servers": ["a:1"], "stream": "S", "consumer": "C"{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<nats>".into(),
        nats(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<nats>.params".into(),
        nats(""),
        Read::Differs(nats(r#", "batch": 5"#)),
    ));
    let np = |m: &str| sw(&format!(r#"{{"module": "nats", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<nats>.params",
        &np,
        &[
            ("servers", r#"["a:1"]"#.to_owned()),
            ("stream", q("S")),
            ("consumer", q("C")),
        ],
        vec![
            f("servers", r#"["a:1"]"#, r#"["b:1"]"#),
            f("name", q("a"), q("b")),
            f("tls", "false", "true"),
            fx("ca_file", q("a"), q("b"), &[("tls", "true")]),
            fx(
                "cert_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("key_file", "\"k\"")],
            ),
            fx(
                "key_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("cert_file", "\"c\"")],
            ),
            fx("server_name", q("a"), q("b"), &[("tls", "true")]),
            f("token_env", q("A"), q("B")),
            fx("username", q("a"), q("b"), &[("password_env", "\"P\"")]),
            fx("password_env", q("A"), q("B"), &[("username", "\"u\"")]),
            f("nkey_file", q("a"), q("b")),
            f("creds_file", q("a"), q("b")),
            f("timeout", q("1s"), q("2s")),
            fx(
                "mode",
                q("jetstream"),
                q("core"),
                &[("subjects", r#"["a"]"#)],
            ),
            f("stream", q("a"), q("b")),
            f("consumer", q("a"), q("b")),
            f("create_consumer", "false", "true"),
            f("subjects", r#"["a"]"#, r#"["b"]"#),
            fx(
                "queue",
                q("a"),
                q("b"),
                &[("mode", "\"core\""), ("subjects", r#"["a"]"#)],
            ),
            f("start", q("all"), q("new")),
            f("ack_wait", q("1s"), q("2s")),
            f("max_ack_pending", "1", "2"),
            f("batch", "1", "2"),
            f("max_wait", q("1s"), q("2s")),
            f("buffer", "1", "2"),
            f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
            f("namespace", q("a"), q("b")),
            f("metadata_field", q("a"), q("b")),
        ],
    );
    let nc = |m: &str| nats(&format!(r#", "codec": {m}"#));
    codecs(out, "sync.pipelines[].source<nats>.params", &nc);
    // I202: the source rabbitmq.
    let rabbitmq = |params: &str| {
        sw(&format!(
            r#"{{"module": "rabbitmq", "params": {{"addresses": ["a:1"], "username": "u", "password_env": "P", "queues": ["q"]{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<rabbitmq>".into(),
        rabbitmq(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<rabbitmq>.params".into(),
        rabbitmq(""),
        Read::Differs(rabbitmq(r#", "prefetch": 5"#)),
    ));
    let rp = |m: &str| sw(&format!(r#"{{"module": "rabbitmq", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<rabbitmq>.params",
        &rp,
        &[
            ("addresses", r#"["a:1"]"#.to_owned()),
            ("username", q("u")),
            ("password_env", q("P")),
            ("queues", r#"["q"]"#.to_owned()),
        ],
        vec![
            f("addresses", r#"["a:1"]"#, r#"["b:1"]"#),
            f("vhost", q("a"), q("b")),
            f("username", q("a"), q("b")),
            f("password_env", q("A"), q("B")),
            f("tls", "false", "true"),
            fx("ca_file", q("a"), q("b"), &[("tls", "true")]),
            fx(
                "cert_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("key_file", "\"k\"")],
            ),
            fx(
                "key_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("cert_file", "\"c\"")],
            ),
            fx("server_name", q("a"), q("b"), &[("tls", "true")]),
            f("timeout", q("1s"), q("2s")),
            f("heartbeat", q("1s"), q("2s")),
            f("frame_max", "4096", "8192"),
            f("max_message_bytes", "1", "2"),
            f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
            f("queues", r#"["a"]"#, r#"["b"]"#),
            f("streams", r#"["s"]"#, r#"["t"]"#),
            f("stream_start", q("first"), q("next")),
            f("prefetch", "1", "2"),
            f("namespace", q("a"), q("b")),
            f("metadata_field", q("a"), q("b")),
            f("idle_end", q("1s"), q("2s")),
        ],
    );
    out.push((
        "sync.pipelines[].source<rabbitmq>.params.auth".into(),
        rp(r#"{"addresses": ["a:1"], "auth": "PLAIN", "username": "u", "password_env": "P", "queues": ["q"]}"#),
        Read::Differs(rp(
            r#"{"addresses": ["a:1"], "auth": "EXTERNAL", "tls": true, "cert_file": "c", "key_file": "k", "queues": ["q"]}"#,
        )),
    ));
    let rc = |m: &str| rabbitmq(&format!(r#", "codec": {m}"#));
    codecs(out, "sync.pipelines[].source<rabbitmq>.params", &rc);
    // I205: the source mqtt.
    let mqtt = |params: &str| {
        sw(&format!(
            r#"{{"module": "mqtt", "params": {{"servers": ["a:1"], "client_id": "c", "topics": ["t"]{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<mqtt>".into(),
        mqtt(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<mqtt>.params".into(),
        mqtt(""),
        Read::Differs(mqtt(r#", "namespace": "n""#)),
    ));
    let mp = |m: &str| sw(&format!(r#"{{"module": "mqtt", "params": {m}}}"#));
    let mut fields = mqtt_conn_fields();
    fields.extend([
        f("topics", r#"["a"]"#, r#"["b"]"#),
        f("qos", "1", "2"),
        f("session_expiry", q("1s"), q("2s")),
        f("receive_maximum", "1", "2"),
        f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
        f("namespace", q("a"), q("b")),
        f("idle", q("1s"), q("2s")),
    ]);
    emit(
        out,
        "sync.pipelines[].source<mqtt>.params",
        &mp,
        &[
            ("servers", r#"["a:1"]"#.to_owned()),
            ("client_id", q("c")),
            ("topics", r#"["t"]"#.to_owned()),
        ],
        fields,
    );
    let mw = |m: &str| mqtt(&format!(r#", "will": {m}"#));
    emit(
        out,
        "sync.pipelines[].source<mqtt>.params.will",
        &mw,
        &[("topic", q("t"))],
        mqtt_will_fields(),
    );
    let mc = |m: &str| mqtt(&format!(r#", "codec": {m}"#));
    codecs(out, "sync.pipelines[].source<mqtt>.params", &mc);
    // I204: the source pulsar.
    const SSL: &str = "\"pulsar+ssl://b\"";
    let pulsar = |params: &str| {
        sw(&format!(
            r#"{{"module": "pulsar", "params": {{"url": "pulsar://b", "topics": ["t"]{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<pulsar>".into(),
        pulsar(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<pulsar>.params".into(),
        pulsar(""),
        Read::Differs(pulsar(r#", "start": "latest""#)),
    ));
    let pp = |m: &str| sw(&format!(r#"{{"module": "pulsar", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<pulsar>.params",
        &pp,
        &[("url", q("pulsar://b")), ("topics", r#"["t"]"#.to_owned())],
        vec![
            f("url", q("pulsar://a"), q("pulsar://b")),
            fx("ca_file", q("a"), q("b"), &[("url", SSL)]),
            fx(
                "cert_file",
                q("a"),
                q("b"),
                &[("url", SSL), ("key_file", "\"k\"")],
            ),
            fx(
                "key_file",
                q("a"),
                q("b"),
                &[("url", SSL), ("cert_file", "\"c\"")],
            ),
            fx("server_name", q("a"), q("b"), &[("url", SSL)]),
            f("token_env", q("A"), q("B")),
            f("timeout", q("1s"), q("2s")),
            f("topics", r#"["a"]"#, r#"["b"]"#),
            // mode subscription needs subscription, which mode reader refuses: the second
            // value carries it.
            f(
                "mode",
                q("reader"),
                r#""subscription", "subscription": "s""#,
            ),
            fx(
                "subscription",
                q("a"),
                q("b"),
                &[("mode", "\"subscription\"")],
            ),
            fx(
                "subscription_type",
                q("exclusive"),
                q("failover"),
                &[("mode", "\"subscription\""), ("subscription", "\"s\"")],
            ),
            f("start", q("earliest"), q("latest")),
            f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
            f("namespace", q("a"), q("b")),
            f("metadata_field", q("a"), q("b")),
            f("tombstones", q("delete"), q("skip")),
            f("receiver_queue", "1", "2"),
        ],
    );
    let pc = |m: &str| pulsar(&format!(r#", "codec": {m}"#));
    codecs(out, "sync.pipelines[].source<pulsar>.params", &pc);
    // I193: the source redis.
    let redis = |params: &str| {
        sw(&format!(
            r#"{{"module": "redis", "params": {{"streams": ["a"]{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<redis>".into(),
        redis(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<redis>.params".into(),
        redis(""),
        Read::Differs(redis(r#", "count": 2"#)),
    ));
    let rp = |m: &str| sw(&format!(r#"{{"module": "redis", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<redis>.params",
        &rp,
        &[("streams", r#"["a"]"#.to_owned())],
        vec![
            f("address", q("a:1"), q("b:1")),
            fx("username", q("a"), q("b"), &[("password_env", "\"P\"")]),
            f("password_env", q("A"), q("B")),
            f("db", "1", "2"),
            f("protocol", "2", "3"),
            f("tls", "false", "true"),
            fx("ca_file", q("a"), q("b"), &[("tls", "true")]),
            fx(
                "cert_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("key_file", "\"k\"")],
            ),
            fx(
                "key_file",
                q("a"),
                q("b"),
                &[("tls", "true"), ("cert_file", "\"c\"")],
            ),
            fx("server_name", q("a"), q("b"), &[("tls", "true")]),
            f("timeout", q("1s"), q("2s")),
            f("streams", r#"["a"]"#, r#"["b"]"#),
            f("form", q("fields"), q("record")),
            f("namespace", q("a"), q("b")),
            f("snapshot", q("initial"), q("never")),
            f("count", "1", "2"),
            f("block", q("1s"), q("2s")),
        ],
    );
    // I173: the source file.
    let file = |params: &str| {
        sw(&format!(
            r#"{{"module": "file", "params": {{"paths": ["a"]{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<file>".into(),
        file(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<file>.params".into(),
        file(""),
        Read::Differs(file(r#", "max_files": 2"#)),
    ));
    let fp = |m: &str| sw(&format!(r#"{{"module": "file", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<file>.params",
        &fp,
        &[("paths", r#"["a"]"#.to_owned())],
        vec![
            f("paths", r#"["a"]"#, r#"["b"]"#),
            f("scan_interval", q("1s"), q("2s")),
            f("poll_interval", q("1s"), q("2s")),
            f("close_after", q("1s"), q("2s")),
            f("max_line_bytes", "1", "2"),
            f("multiline", r#"{"start": "a"}"#, r#"{"start": "b"}"#),
            f("max_open_files", "1", "2"),
            f("max_files", "1", "2"),
            f("fingerprint_bytes", "1", "2"),
            f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
        ],
    );
    let mw = |m: &str| file(&format!(r#", "multiline": {m}"#));
    emit(
        out,
        "sync.pipelines[].source<file>.params.multiline",
        &mw,
        &[("start", q("a"))],
        vec![f("start", q("a"), q("b")), f("max_lines", "1", "2")],
    );
    let cw = |m: &str| file(&format!(r#", "codec": {m}"#));
    codecs(out, "sync.pipelines[].source<file>.params", &cw);
    // I176: the source elasticsearch.
    let es = |params: &str| {
        sw(&format!(
            r#"{{"module": "elasticsearch", "params": {{"urls": ["http://a:9200"], "index": "i"{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<elasticsearch>".into(),
        es(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<elasticsearch>.params".into(),
        es(""),
        Read::Differs(es(r#", "cursor": "b""#)),
    ));
    let ep = |m: &str| sw(&format!(r#"{{"module": "elasticsearch", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<elasticsearch>.params",
        &ep,
        &[
            ("urls", r#"["http://a:9200"]"#.to_owned()),
            ("index", q("i")),
            ("cursor", q("u")),
        ],
        vec![
            f("urls", r#"["http://a:9200"]"#, r#"["https://b:9200"]"#),
            fx("username", q("a"), q("b"), &[("password_env", r#""P""#)]),
            fx("password_env", q("A"), q("B"), &[("username", r#""u""#)]),
            f("api_key_env", q("A"), q("B")),
            f("ca_file", q("a.pem"), q("b.pem")),
            fx(
                "cert_file",
                q("a.pem"),
                q("b.pem"),
                &[("key_file", r#""k""#)],
            ),
            fx(
                "key_file",
                q("a.key"),
                q("b.key"),
                &[("cert_file", r#""c""#)],
            ),
            f("server_name", q("a"), q("b")),
            f("timeout", q("1s"), q("2s")),
            f("index", q("a"), q("b-*")),
            f("cursor", q("a"), q("b")),
            f("snapshot", q("cursor"), q("none")),
            f("deleted_field", q("a"), q("b")),
            f("poll_interval", q("1s"), q("2s")),
            f("delay", q("1s"), q("2s")),
            f("page_size", "1", "2"),
            f("max_page_bytes", "1", "2"),
            f("keep_alive", q("1s"), q("2s")),
            f("chunk_documents", "1", "2"),
        ],
    );
    // I178: the source http.
    let http = |params: &str| sw(&format!(r#"{{"module": "http", "params": {{{params}}}}}"#));
    out.push((
        "sync.pipelines[].source<http>".into(),
        http(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<http>.params".into(),
        http(""),
        Read::Differs(http(r#""namespace": "b""#)),
    ));
    let hp = |m: &str| sw(&format!(r#"{{"module": "http", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<http>.params",
        &hp,
        &[],
        vec![
            f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
            fx(
                "framing",
                q("lines"),
                q("body"),
                &[("codec", r#"{"module": "line"}"#)],
            ),
            f("form", q("plain"), q("record")),
            f("namespace", q("a"), q("b")),
            f("max_pending_requests", "1", "2"),
            f("max_pending_bytes", "1", "2"),
        ],
    );
    let hc = |m: &str| http(&format!(r#""codec": {m}"#));
    codecs(out, "sync.pipelines[].source<http>.params", &hc);
    // I209: the source doris.
    let doris = |params: &str| {
        sw(&format!(
            r#"{{"module": "doris", "params": {{"username": "u", "table": "t", "key": ["id"]{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<doris>".into(),
        doris(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<doris>.params".into(),
        doris(""),
        Read::Differs(doris(r#", "cursor": "b""#)),
    ));
    let dp = |m: &str| sw(&format!(r#"{{"module": "doris", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<doris>.params",
        &dp,
        &[
            ("username", q("u")),
            ("table", q("t")),
            ("key", r#"["id"]"#.to_owned()),
            ("cursor", q("c")),
        ],
        vec![
            f("address", q("a:1"), q("b:2")),
            f("username", q("a"), q("b")),
            f("password_env", q("A"), q("B")),
            f("database", q("a"), q("b")),
            f("tls", "false", "true"),
            fx("ca_file", q("a.pem"), q("b.pem"), &[("tls", "true")]),
            fx(
                "cert_file",
                q("a.pem"),
                q("b.pem"),
                &[("tls", "true"), ("key_file", r#""k""#)],
            ),
            fx(
                "key_file",
                q("a.key"),
                q("b.key"),
                &[("tls", "true"), ("cert_file", r#""c""#)],
            ),
            fx("server_name", q("a"), q("b"), &[("tls", "true")]),
            f("timeout", q("1s"), q("2s")),
            f("table", q("a"), q("b")),
            fx(
                "query",
                q("SELECT * FROM a"),
                q("SELECT * FROM b"),
                &[("table", "")],
            ),
            f("key", r#"["a"]"#, r#"["b"]"#),
            f("cursor", q("a"), q("b")),
            f("deleted_column", q("a"), q("b")),
            f("namespace", q("a"), q("b")),
            f("snapshot", q("initial"), q("never")),
            f("page_rows", "1", "2"),
            f("poll_interval", q("1s"), q("2s")),
        ],
    );
    // I185: the source postgres; I186: its snapshot.
    let pg = |params: &str| {
        sw(&format!(
            r#"{{"module": "postgres", "params": {{"user": "u", "database": "d", "publication": "p", "slot": "s", "snapshot": "never"{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<postgres>".into(),
        pg(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<postgres>.params".into(),
        pg(""),
        Read::Differs(pg(r#", "lag_warning": 7"#)),
    ));
    let pp = |m: &str| sw(&format!(r#"{{"module": "postgres", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<postgres>.params",
        &pp,
        &[
            ("user", q("u")),
            ("database", q("d")),
            ("publication", q("p")),
            ("slot", q("s")),
            ("snapshot", q("never")),
        ],
        vec![
            f("address", q("a:1"), q("b:2")),
            f("user", q("a"), q("b")),
            f("password_env", q("A"), q("B")),
            f("database", q("a"), q("b")),
            f("sslmode", q("require"), q("verify-ca")),
            f("ca_file", q("a.pem"), q("b.pem")),
            fx(
                "cert_file",
                q("a.pem"),
                q("b.pem"),
                &[("key_file", r#""k""#)],
            ),
            fx(
                "key_file",
                q("a.key"),
                q("b.key"),
                &[("cert_file", r#""c""#)],
            ),
            f("server_name", q("a"), q("b")),
            f("channel_binding", q("prefer"), q("require")),
            f("connect_timeout", q("1s"), q("2s")),
            f("publication", q("a"), q("b")),
            f("slot", q("a"), q("b")),
            f("tables", r#"["a"]"#, r#"["b"]"#),
            fx("create", "false", "true", &[("tables", r#"["t"]"#)]),
            f("snapshot", q("initial"), q("never")),
            f("snapshot_parallel", "1", "2"),
            f("chunk_rows", "1", "2"),
            f("streaming", q("auto"), q("off")),
            f("spool_dir", q("a"), q("b")),
            f("status_interval", q("1s"), q("2s")),
            f("lag_warning", "1", "2"),
        ],
    );
    // I177: the source clickhouse.
    let ch = |params: &str| {
        sw(&format!(
            r#"{{"module": "clickhouse", "params": {{"urls": ["http://a:8123"], "table": "t", "key": ["id"]{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<clickhouse>".into(),
        ch(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<clickhouse>.params".into(),
        ch(""),
        Read::Differs(ch(r#", "cursor": "b""#)),
    ));
    let cp = |m: &str| sw(&format!(r#"{{"module": "clickhouse", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<clickhouse>.params",
        &cp,
        &[
            ("urls", r#"["http://a:8123"]"#.to_owned()),
            ("table", q("t")),
            ("key", r#"["id"]"#.to_owned()),
            ("cursor", q("c")),
        ],
        vec![
            f("urls", r#"["http://a:8123"]"#, r#"["https://b:8443"]"#),
            f("username", q("a"), q("b")),
            fx("password_env", q("A"), q("B"), &[("username", r#""u""#)]),
            f("database", q("a"), q("b")),
            f("ca_file", q("a.pem"), q("b.pem")),
            fx(
                "cert_file",
                q("a.pem"),
                q("b.pem"),
                &[("key_file", r#""k""#)],
            ),
            fx(
                "key_file",
                q("a.key"),
                q("b.key"),
                &[("cert_file", r#""c""#)],
            ),
            f("server_name", q("a"), q("b")),
            f("timeout", q("1s"), q("2s")),
            f("settings", r#"{"a": "1"}"#, r#"{"a": "2"}"#),
            f("table", q("a"), q("b")),
            fx(
                "query",
                q("SELECT * FROM a"),
                q("SELECT * FROM b"),
                &[("table", "")],
            ),
            f("key", r#"["a"]"#, r#"["b"]"#),
            f("cursor", q("a"), q("b")),
            f("deleted_column", q("a"), q("b")),
            f("namespace", q("a"), q("b")),
            f("snapshot", q("initial"), q("never")),
            f("page_rows", "1", "2"),
            f("poll_interval", q("1s"), q("2s")),
            f("chunk_rows", "1", "2"),
        ],
    );
    // I194: the source s3.
    let s3 = |params: &str| {
        sw(&format!(
            r#"{{"module": "s3", "params": {{"bucket": "logs"{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<s3>".into(),
        s3(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<s3>.params".into(),
        s3(""),
        Read::Differs(s3(r#", "prefix": "a/""#)),
    ));
    let sp = |m: &str| sw(&format!(r#"{{"module": "s3", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<s3>.params",
        &sp,
        &[("bucket", q("logs"))],
        vec![
            f("endpoint", q("http://a:9000"), q("http://b:9000")),
            f("region", q("us-east-1"), q("eu-west-1")),
            f("bucket", q("logs"), q("other")),
            f("addressing", q("path"), q("virtual")),
            fx(
                "access_key_id",
                q("a"),
                q("b"),
                &[("secret_access_key_env", "\"S\"")],
            ),
            fx(
                "secret_access_key_env",
                q("A"),
                q("B"),
                &[("access_key_id", "\"k\"")],
            ),
            fx(
                "session_token_env",
                q("A"),
                q("B"),
                &[
                    ("access_key_id", "\"k\""),
                    ("secret_access_key_env", "\"S\""),
                ],
            ),
            f("ca_file", q("a.pem"), q("b.pem")),
            f("server_name", q("a"), q("b")),
            f("timeout", q("1s"), q("2s")),
            f("prefix", q("a/"), q("b/")),
            f("start_after", q("a"), q("b")),
            f("codec", r#"{"module": "line"}"#, r#"{"module": "json"}"#),
            f("decompress", q("auto"), q("none")),
            f("namespace", q("a"), q("b")),
            f("poll_interval", q("1s"), q("2s")),
            f("range_bytes", "1", "2"),
            f("max_line_bytes", "1", "2"),
        ],
    );
    let sc = |m: &str| s3(&format!(r#", "codec": {m}"#));
    codecs(out, "sync.pipelines[].source<s3>.params", &sc);
    // I189: the source mongo.
    let mongo = |params: &str| {
        sw(&format!(
            r#"{{"module": "mongo", "params": {{"uri": "mongodb://a"{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<mongo>".into(),
        mongo(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<mongo>.params".into(),
        mongo(""),
        Read::Differs(mongo(r#", "database": "b""#)),
    ));
    let mp = |m: &str| sw(&format!(r#"{{"module": "mongo", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<mongo>.params",
        &mp,
        &[("uri", q("mongodb://a"))],
        vec![
            f("uri", q("mongodb://a"), q("mongodb://b")),
            fx("hosts", r#"["a"]"#, r#"["b:27018"]"#, &[("uri", "")]),
            f("replica_set", q("a"), q("b")),
            fx("username", q("a"), q("b"), &[("password_env", r#""P""#)]),
            f("password_env", q("A"), q("B")),
            f("auth_source", q("a"), q("b")),
            f("tls", "true", "false"),
            fx("ca_file", q("a.pem"), q("b.pem"), &[("tls", "true")]),
            fx("cert_file", q("a.pem"), q("b.pem"), &[("tls", "true")]),
            fx(
                "key_file",
                q("a.key"),
                q("b.key"),
                &[("tls", "true"), ("cert_file", r#""c""#)],
            ),
            fx("server_name", q("a"), q("b"), &[("tls", "true")]),
            f("connect_timeout", q("1s"), q("2s")),
            f("timeout", q("1s"), q("2s")),
            f("max_conns", "1", "2"),
            f("database", q("a"), q("b")),
            fx(
                "collections",
                r#"["a"]"#,
                r#"["b"]"#,
                &[("database", r#""d""#)],
            ),
            f("full_document", q("updateLookup"), q("required")),
            f("full_document_before_change", q("off"), q("whenAvailable")),
            f("snapshot", q("initial"), q("never")),
            f("batch_size", "1", "2"),
            f("max_await", q("1s"), q("2s")),
            f("chunk_documents", "1", "2"),
        ],
    );
    // I206, I207: the source mssql.
    let mssql = |params: &str| {
        sw(&format!(
            r#"{{"module": "mssql", "params": {{"username": "u", "password_env": "P", "database": "d"{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<mssql>".into(),
        mssql(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<mssql>.params".into(),
        mssql(""),
        Read::Differs(mssql(r#", "mode": "change_tracking""#)),
    ));
    let mp = |m: &str| sw(&format!(r#"{{"module": "mssql", "params": {m}}}"#));
    let mut fields = mssql_conn_fields();
    fields.extend([
        f("tables", r#"["dbo.a"]"#, r#"["dbo.*"]"#),
        f("exclude", r#"["dbo.a"]"#, r#"["dbo.*"]"#),
        f("keys", r#"{"dbo.a": ["id"]}"#, r#"{"dbo.a": ["id", "k"]}"#),
        f("mode", q("cdc"), q("change_tracking")),
        f("snapshot", q("initial"), q("never")),
        f("batch_size", "1", "2"),
        f("poll_interval", q("1s"), q("2s")),
        f("window_transactions", "1", "2"),
        f("window_rows", "1", "2"),
    ]);
    emit(
        out,
        "sync.pipelines[].source<mssql>.params",
        &mp,
        &[
            ("username", q("u")),
            ("password_env", q("P")),
            ("database", q("d")),
        ],
        fields,
    );
    let aw = |m: &str| {
        mp(&format!(
            r#"{{"username": "u", "database": "d", "auth": {m}}}"#
        ))
    };
    mssql_auth(out, "sync.pipelines[].source<mssql>.params.auth", &aw);
    // I181 and I182: the source mysql; its samples read the binlog alone, but the snapshot's.
    let mysql = |params: &str| {
        sw(&format!(
            r#"{{"module": "mysql", "params": {{"username": "u", "server_id": 1, "snapshot": "never"{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].source<mysql>".into(),
        mysql(""),
        Read::Differs(generate("")),
    ));
    out.push((
        "sync.pipelines[].source<mysql>.params".into(),
        mysql(""),
        Read::Differs(mysql(r#", "heartbeat": "2s""#)),
    ));
    let myp = |m: &str| sw(&format!(r#"{{"module": "mysql", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].source<mysql>.params",
        &myp,
        &[
            ("username", q("u")),
            ("server_id", "1".to_owned()),
            ("snapshot", q("never")),
        ],
        vec![
            f("address", q("a:3306"), q("b:3306")),
            f("username", q("a"), q("b")),
            f("password_env", q("A"), q("B")),
            f("tls", "true", "false"),
            fx("ca_file", q("a.pem"), q("b.pem"), &[("tls", "true")]),
            fx(
                "cert_file",
                q("a.pem"),
                q("b.pem"),
                &[("tls", "true"), ("key_file", r#""k""#)],
            ),
            fx(
                "key_file",
                q("a.key"),
                q("b.key"),
                &[("tls", "true"), ("cert_file", r#""c""#)],
            ),
            fx("server_name", q("a"), q("b"), &[("tls", "true")]),
            refused("tls_rsa", "true", "tls_rsa needs tls"),
            f("server_public_key_file", q("a.pem"), q("b.pem")),
            f("timeout", q("30s"), q("40s")),
            f("server_id", "1", "2"),
            f("tables", r#"["a.b"]"#, r#"["a.*"]"#),
            f("exclude", r#"["a.b"]"#, r#"["a.*"]"#),
            f("keys", r#"{"a.b": ["id"]}"#, r#"{"a.b": ["id", "k"]}"#),
            f("heartbeat", q("1s"), q("2s")),
            f("snapshot", q("initial"), q("always")),
            f("batch_size", "1", "2"),
            f("chunk_rows", "1", "2"),
        ],
    );
    transforms(out, &tw);
    // I172: the transform wasm.
    let wasm = |params: &str| {
        tw(&format!(
            r#"{{"module": "wasm", "params": {{"path": "a.wasm"{params}}}}}"#
        ))
    };
    out.push((
        "sync.pipelines[].transforms[]<wasm>".into(),
        wasm(""),
        Read::Differs(tw(r#"{"module": "x"}"#)),
    ));
    out.push((
        "sync.pipelines[].transforms[]<wasm>.params".into(),
        wasm(""),
        Read::Differs(wasm(r#", "config": "b""#)),
    ));
    let wp = |m: &str| tw(&format!(r#"{{"module": "wasm", "params": {m}}}"#));
    emit(
        out,
        "sync.pipelines[].transforms[]<wasm>.params",
        &wp,
        &[("path", q("a.wasm"))],
        vec![
            f("path", q("a.wasm"), q("b.wasm")),
            f("config", q("a"), q("b")),
            f("instances", "1", "2"),
            f("batch_records", "1", "2"),
            f("timeout", q("1s"), q("2s")),
            f("max_memory_bytes", "1", "2"),
            f("max_output_bytes", "1", "2"),
        ],
    );
}

/// A connector's `codec` at `<at>.codec` (I173): the module reference, and the codecs `line`,
/// `json`, `csv` and `wasm` with their params, `cw` putting a codec into the connector's params.
fn codecs(out: &mut Vec<(String, String, Read)>, at: &str, cw: Wrap<'_>) {
    let c = format!("{at}.codec");
    emit(
        out,
        &c,
        cw,
        &[("module", q("line"))],
        vec![
            f("module", q("line"), q("json")),
            f("params", r#"{"field": "a"}"#, r#"{"field": "b"}"#),
        ],
    );
    let codec = |m: &str, params: &str| cw(&format!(r#"{{"module": "{m}", "params": {params}}}"#));
    let line = cw(r#"{"module": "line"}"#);
    for (m, need, other) in [
        ("line", "{}", r#"{"field": "a"}"#),
        ("json", "{}", r#"{"form": "record"}"#),
        ("csv", "{}", r#"{"comma": ";"}"#),
        ("raw", "{}", r#"{"field": "a"}"#),
        // I192b: the change codecs.
        ("canal_json", "{}", r#"{"time_zone": "UTC"}"#),
        ("ticdc_simple", "{}", r#"{"time_zone": "UTC"}"#),
        (
            "wasm",
            r#"{"path": "a.wasm"}"#,
            r#"{"path": "a.wasm", "config": "b"}"#,
        ),
    ] {
        let differs = if m == "line" {
            cw(r#"{"module": "json"}"#)
        } else {
            line.clone()
        };
        out.push((format!("{c}<{m}>"), codec(m, need), Read::Differs(differs)));
        out.push((
            format!("{c}<{m}>.params"),
            codec(m, need),
            Read::Differs(codec(m, other)),
        ));
    }
    let lp = |p: &str| codec("line", p);
    emit(
        out,
        &format!("{c}<line>.params"),
        &lp,
        &[],
        vec![f("field", q("a"), q("b"))],
    );
    let rp = |p: &str| codec("raw", p);
    emit(
        out,
        &format!("{c}<raw>.params"),
        &rp,
        &[],
        vec![f("field", q("a"), q("b"))],
    );
    for z in ["canal_json", "ticdc_simple"] {
        let zp = |p: &str| codec(z, p);
        emit(
            out,
            &format!("{c}<{z}>.params"),
            &zp,
            &[],
            vec![f("time_zone", q("UTC"), q("Asia/Shanghai"))],
        );
    }
    // debezium has no params: its params an object, as any codec's.
    out.push((
        format!("{c}<debezium>"),
        codec("debezium", "{}"),
        Read::Differs(line.clone()),
    ));
    out.push((
        format!("{c}<debezium>.params"),
        codec("debezium", "[]"),
        Read::Refused("expected an object, got an array"),
    ));
    let jp = |p: &str| codec("json", p);
    emit(
        out,
        &format!("{c}<json>.params"),
        &jp,
        &[],
        vec![f("form", q("plain"), q("record"))],
    );
    let cp = |p: &str| codec("csv", p);
    emit(
        out,
        &format!("{c}<csv>.params"),
        &cp,
        &[],
        vec![
            f("columns", r#"["a"]"#, r#"["b"]"#),
            f("comma", q(";"), q("|")),
        ],
    );
    let wp = |p: &str| codec("wasm", p);
    emit(
        out,
        &format!("{c}<wasm>.params"),
        &wp,
        &[("path", q("a.wasm"))],
        vec![
            f("path", q("a.wasm"), q("b.wasm")),
            f("config", q("a"), q("b")),
            f("timeout", q("1s"), q("2s")),
            f("max_memory_bytes", "1", "2"),
            f("max_output_bytes", "1", "2"),
        ],
    );
}

/// The built-in transforms (I171): each module, its params and their fields, `tw` putting a
/// transform into a pipeline.
#[allow(clippy::too_many_lines)]
fn transforms(out: &mut Vec<(String, String, Read)>, tw: Wrap<'_>) {
    const T: &str = "sync.pipelines[].transforms[]";
    // Each module with a valid params object, and another.
    let modules: [(&str, &str, &str); 8] = [
        ("filter", r#"{"ops": ["insert"]}"#, r#"{"ops": ["update"]}"#),
        ("route", r#"{"map": {"a": "b"}}"#, r#"{"map": {"a": "c"}}"#),
        ("fields", r#"{"drop": ["a"]}"#, r#"{"drop": ["b"]}"#),
        ("key", r#"{"fields": ["a"]}"#, r#"{"fields": ["b"]}"#),
        (
            "cast",
            r#"{"fields": {"a": "int"}}"#,
            r#"{"fields": {"a": "uint"}}"#,
        ),
        (
            "mask",
            r#"{"fields": ["a"], "with": "sha256"}"#,
            r#"{"fields": ["b"], "with": "sha256"}"#,
        ),
        ("envelope", r#"{}"#, r#"{"shape": "pair"}"#),
        // I212: embed (fit's I221).
        (
            "embed",
            r#"{"url": "http://a/v1", "model": "m", "fields": ["a"]}"#,
            r#"{"url": "http://a/v1", "model": "n", "fields": ["a"]}"#,
        ),
    ];
    for (m, a, b) in modules {
        let module = |params: &str| tw(&format!(r#"{{"module": "{m}", "params": {params}}}"#));
        out.push((
            format!("{T}<{m}>"),
            module(a),
            Read::Differs(tw(r#"{"module": "x"}"#)),
        ));
        out.push((
            format!("{T}<{m}>.params"),
            module(a),
            Read::Differs(module(b)),
        ));
    }
    let params =
        |m: &'static str| move |p: &str| tw(&format!(r#"{{"module": "{m}", "params": {p}}}"#));
    let filter = params("filter");
    emit(
        out,
        &format!("{T}<filter>.params"),
        &filter,
        &[("ops", r#"["insert"]"#.to_owned())],
        vec![
            f("namespaces", r#"["a.*"]"#, r#"["b.*"]"#),
            f("exclude_namespaces", r#"["a.*"]"#, r#"["b.*"]"#),
            f("ops", r#"["insert"]"#, r#"["update"]"#),
            f(
                "where",
                r#"[{"field": "a", "present": true}]"#,
                r#"[{"field": "b", "present": true}]"#,
            ),
            f("action", q("keep"), q("drop")),
        ],
    );
    let cond = |c: &str| filter(&format!(r#"{{"where": [{c}]}}"#));
    emit(
        out,
        &format!("{T}<filter>.params.where[]"),
        &cond,
        &[("field", q("a")), ("present", "true".to_owned())],
        vec![
            f("field", q("a"), q("b")),
            fx("equals", q("1"), q("2"), &[("present", "")]),
            fx("in", r#"["1"]"#, r#"["2"]"#, &[("present", "")]),
            f("present", "true", "false"),
        ],
    );
    let route = params("route");
    emit(
        out,
        &format!("{T}<route>.params"),
        &route,
        &[("map", r#"{"a": "b"}"#.to_owned())],
        vec![
            f("map", r#"{"a": "b"}"#, r#"{"a": "c"}"#),
            f(
                "rules",
                r#"[{"match": "*", "to": "x"}]"#,
                r#"[{"match": "*", "to": "y"}]"#,
            ),
            f("unmatched", q("keep"), q("drop")),
        ],
    );
    let rule = |r: &str| route(&format!(r#"{{"rules": [{r}]}}"#));
    emit(
        out,
        &format!("{T}<route>.params.rules[]"),
        &rule,
        &[("match", q("*")), ("to", q("x"))],
        vec![f("match", q("*"), q("a*")), f("to", q("x"), q("{last}"))],
    );
    let fields = params("fields");
    emit(
        out,
        &format!("{T}<fields>.params"),
        &fields,
        &[("drop", r#"["a"]"#.to_owned())],
        vec![
            f("unnest", r#"["a"]"#, r#"["b"]"#),
            f(
                "nest",
                r#"[{"into": "m", "fields": ["a"]}]"#,
                r#"[{"into": "n", "fields": ["a"]}]"#,
            ),
            f("rename", r#"{"a": "b"}"#, r#"{"a": "c"}"#),
            f("drop", r#"["a"]"#, r#"["b"]"#),
            fx("keep", r#"["a"]"#, r#"["b"]"#, &[("drop", "")]),
            f("set", r#"{"a": "x"}"#, r#"{"a": "y"}"#),
        ],
    );
    let nest = |n: &str| fields(&format!(r#"{{"nest": [{n}]}}"#));
    emit(
        out,
        &format!("{T}<fields>.params.nest[]"),
        &nest,
        &[("into", q("m")), ("fields", r#"["a"]"#.to_owned())],
        vec![
            f("into", q("m"), q("n")),
            f("fields", r#"["a"]"#, r#"["b"]"#),
        ],
    );
    emit(
        out,
        &format!("{T}<key>.params"),
        &params("key"),
        &[("fields", r#"["a"]"#.to_owned())],
        vec![
            f("fields", r#"["a"]"#, r#"["b"]"#),
            f("format", q("map"), q("join")),
            f("separator", q("/"), q("-")),
        ],
    );
    emit(
        out,
        &format!("{T}<cast>.params"),
        &params("cast"),
        &[],
        vec![f("fields", r#"{"a": "int"}"#, r#"{"a": "uint"}"#)],
    );
    emit(
        out,
        &format!("{T}<mask>.params"),
        &params("mask"),
        &[("fields", r#"["a"]"#.to_owned()), ("with", q("sha256"))],
        vec![
            f("fields", r#"["a"]"#, r#"["b"]"#),
            f("with", q("sha256"), q("null")),
            fx("key_env", q("A"), q("B"), &[("with", "")]),
        ],
    );
    emit(
        out,
        &format!("{T}<envelope>.params"),
        &params("envelope"),
        &[],
        vec![
            f("shape", q("flat"), q("pair")),
            f("meta", r#"{"op": "o"}"#, r#"{"op": "p"}"#),
            f("deletes", q("keep"), q("drop")),
        ],
    );
    // I212: embed (fit's I221).
    emit(
        out,
        &format!("{T}<embed>.params"),
        &params("embed"),
        &[
            ("url", q("http://a/v1")),
            ("model", q("m")),
            ("fields", r#"["a"]"#.to_owned()),
        ],
        vec![
            f("url", q("http://a/v1"), q("https://b/v1")),
            f("model", q("m"), q("n")),
            f("api_key_env", q("A"), q("B")),
            f("fields", r#"["a"]"#, r#"["b"]"#),
            f("separator", q("/"), q("-")),
            f("into", q("a"), q("b")),
            f("dimensions", "1", "2"),
            f("batch_records", "1", "2"),
            f("max_parallel", "1", "2"),
            f("max_text_bytes", "1", "2"),
            f("cache_bytes", "1", "2"),
            f("timeout", q("1s"), q("2s")),
            f("attempts", "1", "2"),
            f("ca_file", q("a.pem"), q("b.pem")),
            f("server_name", q("a"), q("b")),
        ],
    );
}

/// The params the mqtt source and sink share (I205), with the members each needs beside it.
fn mqtt_conn_fields() -> Vec<F> {
    vec![
        f("servers", r#"["a:1"]"#, r#"["b:1"]"#),
        f("client_id", q("a"), q("b")),
        f("version", q("3.1.1"), q("5")),
        f("username", q("a"), q("b")),
        f("password_env", q("A"), q("B")),
        f("tls", "false", "true"),
        fx("ca_file", q("a"), q("b"), &[("tls", "true")]),
        fx(
            "cert_file",
            q("a"),
            q("b"),
            &[("tls", "true"), ("key_file", "\"k\"")],
        ),
        fx(
            "key_file",
            q("a"),
            q("b"),
            &[("tls", "true"), ("cert_file", "\"c\"")],
        ),
        fx("server_name", q("a"), q("b"), &[("tls", "true")]),
        f("timeout", q("1s"), q("2s")),
        f("keep_alive", q("1s"), q("2s")),
        f("max_packet_size", "1", "2"),
        f("will", r#"{"topic": "a"}"#, r#"{"topic": "b"}"#),
        fx(
            "auth_method",
            q("SCRAM-SHA-256"),
            q("SCRAM-SHA-512"),
            &[("username", "\"u\""), ("password_env", "\"P\"")],
        ),
    ]
}

/// The fields of an mqtt connection's `will` (I205).
fn mqtt_will_fields() -> Vec<F> {
    vec![
        f("topic", q("a"), q("b")),
        f("payload", q("a"), q("b")),
        f("qos", "1", "2"),
        f("retain", "false", "true"),
        f("delay", q("1s"), q("2s")),
        f("message_expiry", q("1s"), q("2s")),
        f("content_type", q("a"), q("b")),
        f("user_properties", r#"{"a": "1"}"#, r#"{"a": "2"}"#),
    ]
}

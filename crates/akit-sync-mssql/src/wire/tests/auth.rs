//! The logins other than SQL authentication's against the fake server: fit's `auth_test.go`
//! (FEDAUTH, the SSPI exchange, NTLM's login; its routing is in `client`).

use std::sync::{Arc, Mutex};

use akit_sync::Ctx;

use super::super::packet::PKT_SSPI;
use super::super::prelogin::ENCRYPT_ON;
use super::super::tokens::*;
use super::super::*;
use super::fake::{Fake, login_field, net, test_cert};
use super::{bvarchar, t_done, t_env, t_login_ack, t_message, t_sspi};

/// A pre-login answer of options, each a token and its data.
fn pre_answer(opts: &[Vec<u8>]) -> Vec<u8> {
    let mut off = opts.len() * 5 + 1;
    let (mut head, mut data) = (Vec::new(), Vec::new());
    for o in opts {
        head.push(o[0]);
        head.extend_from_slice(&(off as u16).to_be_bytes());
        head.extend_from_slice(&((o.len() - 1) as u16).to_be_bytes());
        data.extend_from_slice(&o[1..]);
        off += o.len() - 1;
    }
    head.push(0xff);
    head.extend_from_slice(&data);
    head
}

/// A pre-login option's data.
fn pre_option(b: &[u8], token: u8) -> Option<Vec<u8>> {
    let mut i = 0;
    while i + 5 <= b.len() && b[i] != 0xff {
        let o = usize::from(u16::from_be_bytes([b[i + 1], b[i + 2]]));
        let n = usize::from(u16::from_be_bytes([b[i + 3], b[i + 4]]));
        if b[i] == token {
            return Some(b[o..o + n].to_vec());
        }
        i += 5;
    }
    None
}

fn ack() -> Vec<Vec<u8>> {
    vec![
        t_env(1, &bvarchar("shop")),
        t_login_ack(),
        t_done(TOK_DONE, 0, 0),
    ]
}

fn le16(b: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn le32(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize
}

fn ucs2(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// An access token: FEDAUTHREQUIRED in the pre-login, and LOGIN7 with no user or password,
/// fExtension, and the FEDAUTH feature extension of the token, the echo of the server's
/// FEDAUTHREQUIRED and its nonce.
#[test]
fn fed_auth() {
    let nonce = vec![7u8; 32];
    for echo in [true, false] {
        let (files, server, _dir) = test_cert(None);
        let f = Fake::new();
        let mut n = vec![7u8];
        n.extend_from_slice(&nonce);
        f.set(|o| {
            o.tls = Some(server);
            o.enc = ENCRYPT_ON;
            o.pre = Some(pre_answer(&[
                vec![0, 16, 0, 0x10, 0x2d, 0, 0],
                vec![1, ENCRYPT_ON],
                vec![6, u8::from(echo)],
                n,
            ]));
        });
        let got = Arc::new(Mutex::new(Vec::new()));
        let g2 = Arc::clone(&got);
        f.login(move |p, body| {
            *g2.lock().unwrap() = body.to_vec();
            p.reply(&ack());
        });
        let f = f.start();
        let mut cfg = f.config();
        cfg.encrypt = Encrypt::On;
        cfg.tls = files;
        let calls = Arc::new(Mutex::new(0));
        let c2 = Arc::clone(&calls);
        cfg.access_token = Some(Arc::new(move |_: &Ctx| {
            *c2.lock().unwrap() += 1;
            Ok("eyJ0b2tlbg".to_owned())
        }));
        let c = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap();
        assert!(c.tls());
        assert_eq!(pre_option(&f.pre_in(), 6), Some(vec![1]));
        let body = got.lock().unwrap().clone();
        assert!(login_field(&body, 40).is_empty() && login_field(&body, 44).is_empty());
        assert_ne!(body[27] & 0x10, 0, "fExtension");
        assert_eq!(*calls.lock().unwrap(), 1);
        let (ib, cb) = (le16(&body, 56), le16(&body, 58));
        assert_eq!(cb, 4);
        let ext = &body[le32(&body, ib)..];
        let tok = ucs2("eyJ0b2tlbg");
        let mut want = vec![0x02];
        want.extend_from_slice(&((1 + 4 + tok.len() + 32) as u32).to_le_bytes());
        want.push(if echo { 0x03 } else { 0x02 });
        want.extend_from_slice(&(tok.len() as u32).to_le_bytes());
        want.extend_from_slice(&tok);
        want.extend_from_slice(&nonce);
        want.push(0xff);
        assert_eq!(ext, want.as_slice(), "echo {echo}");
        assert_eq!(le32(&body, 0), body.len(), "LOGIN7's length");
    }
}

/// A token's error, an empty token, a token with encryption off, a token and SSPI at once.
#[test]
fn fed_auth_refusals() {
    let f = Fake::new().start();
    let mut cfg = f.config();
    cfg.access_token = Some(Arc::new(|_: &Ctx| Ok("t".to_owned())));
    let e = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap_err();
    assert!(e.to_string().contains("needs encrypt on or strict"), "{e}");
    cfg.sspi = Some(Arc::new(|| Box::new(Ntlm::default()) as Box<dyn Sspi>));
    let e = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap_err();
    assert!(e.to_string().contains("SSPI at once"), "{e}");
    let (files, server, _dir) = test_cert(None);
    let f = Fake::new();
    f.set(|o| {
        o.tls = Some(server);
        o.enc = ENCRYPT_ON;
    });
    let f = f.start();
    let mut cfg = f.config();
    cfg.encrypt = Encrypt::On;
    cfg.tls = files;
    cfg.access_token = Some(Arc::new(|_: &Ctx| Err("no token today".to_owned())));
    let e = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap_err();
    assert!(
        e.to_string()
            .contains("getting an access token: no token today"),
        "{e}"
    );
    cfg.access_token = Some(Arc::new(|_: &Ctx| Ok(String::new())));
    let e = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap_err();
    assert!(e.to_string().contains("the access token is empty"), "{e}");
}

/// What a [`Scripted`] saw: the SPN, and the server's tokens.
type Seen = Arc<Mutex<(String, Vec<Vec<u8>>)>>;

/// Answers each server token with the next of `out`, and records what it was given.
#[derive(Default)]
struct Scripted {
    first: Option<Vec<u8>>,
    out: Vec<Vec<u8>>,
    /// Refuses the server's n-th token (from 1); 0 never.
    fail_at: usize,
    seen: Seen,
}

impl Sspi for Scripted {
    fn start(&mut self, _: &Ctx, spn: &str) -> Result<Vec<u8>, String> {
        spn.clone_into(&mut self.seen.lock().unwrap().0);
        self.first.clone().ok_or_else(|| "no ticket".to_owned())
    }

    fn next(&mut self, _: &Ctx, input: &[u8]) -> Result<Option<Vec<u8>>, String> {
        let mut s = self.seen.lock().unwrap();
        s.1.push(input.to_vec());
        if s.1.len() == self.fail_at {
            return Err("a bad token".to_owned());
        }
        Ok(if self.out.is_empty() {
            None
        } else {
            Some(self.out.remove(0))
        })
    }
}

fn scripted(first: Option<&[u8]>, out: &[&[u8]], fail_at: usize) -> (SspiFactory, Seen) {
    let seen: Seen = Arc::default();
    let (first, out, s2) = (
        first.map(<[u8]>::to_vec),
        out.iter().map(|o| o.to_vec()).collect::<Vec<_>>(),
        Arc::clone(&seen),
    );
    let f: SspiFactory = Arc::new(move || {
        Box::new(Scripted {
            first: first.clone(),
            out: out.clone(),
            fail_at,
            seen: Arc::clone(&s2),
        }) as Box<dyn Sspi>
    });
    (f, seen)
}

/// Integrated authentication: fIntSecurity, the first token in LOGIN7 (and cbSSPILong for a
/// long one), the server's tokens in answers that end without a DONE, the client's in SSPI
/// messages, until the LOGINACK; a last token beside the LOGINACK is taken too.
#[test]
fn sspi() {
    for long in [false, true] {
        let first = if long {
            vec![b'n'; 70_000]
        } else {
            b"negotiate".to_vec()
        };
        let got = Arc::new(Mutex::new(Vec::new()));
        let g2 = Arc::clone(&got);
        let f = Fake::new();
        f.login(move |p, body| {
            assert_ne!(body[25] & 0x80, 0, "fIntSecurity");
            assert!(login_field(body, 40).is_empty());
            let (ib, mut cb) = (le16(body, 78), le16(body, 80));
            if cb == 0xffff {
                cb = le32(body, 90);
            }
            g2.lock().unwrap().push(body[ib..ib + cb].to_vec());
            p.reply(&[t_sspi(b"challenge")]);
            let Ok((ty, b)) = p.read_msg() else { return };
            assert_eq!(ty, PKT_SSPI);
            g2.lock().unwrap().push(b);
            let mut r = vec![t_sspi(b"done")];
            r.extend(ack());
            p.reply(&r);
        });
        let f = f.start();
        let mut cfg = f.config();
        let (sspi, seen) = scripted(Some(&first), &[b"authenticate"], 0);
        cfg.sspi = Some(sspi);
        let c = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap();
        assert_eq!(c.database(), "shop");
        assert_eq!(*got.lock().unwrap(), vec![first, b"authenticate".to_vec()]);
        let port = f.addr.rsplit_once(':').unwrap().1;
        let s = seen.lock().unwrap();
        assert_eq!(s.0, format!("MSSQLSvc/127.0.0.1:{port}"));
        assert_eq!(s.1, vec![b"challenge".to_vec(), b"done".to_vec()]);
    }
}

/// A first token not made, a server token refused, a login refused after the exchange, an SSPI
/// token to a login without SSPI, an answer ending without a DONE, an SSPI token after the
/// login, tokens cut short, the SSPI message's write failing.
#[test]
fn sspi_failures() {
    let f = Fake::new();
    f.login(|p, _| {
        p.reply(&[t_sspi(b"challenge")]);
        if p.read_msg().is_err() {
            return;
        }
        p.reply(&[
            t_message(
                TOK_ERROR,
                18452,
                14,
                "Login failed. The login is from an untrusted domain.",
            ),
            t_done(TOK_DONE, DONE_ERROR, 0),
        ]);
    });
    let f = f.start();
    let mut cfg = f.config();
    cfg.spn = "MSSQLSvc/db.example.com:1433".into();
    let (s, _) = scripted(None, &[], 0);
    cfg.sspi = Some(s);
    let e = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap_err();
    assert!(e.to_string().contains("SSPI: no ticket"), "{e}");
    let (s, _) = scripted(Some(b"x"), &[], 1);
    cfg.sspi = Some(s);
    let e = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap_err();
    assert!(e.to_string().contains("SSPI: a bad token"), "{e}");
    let (s, seen) = scripted(Some(b"x"), &[b"y"], 0);
    cfg.sspi = Some(s);
    let e = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap_err();
    assert!(e.to_string().contains("18452"), "{e}");
    assert_eq!(seen.lock().unwrap().0, "MSSQLSvc/db.example.com:1433");

    // An SSPI token to SQL authentication; an answer ending without a DONE.
    let f = Fake::new();
    f.login(|p, _| p.reply(&[t_sspi(b"?")]));
    let f = f.start();
    let cfg = f.config();
    let e = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap_err();
    assert!(e.to_string().contains("to a login without SSPI"), "{e}");
    f.login(|p, _| p.reply(&[t_login_ack()]));
    let e = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap_err();
    assert!(e.to_string().contains("ended without a DONE"), "{e}");
    // An SSPI token after the login.
    f.login(|p, _| p.reply(&ack()));
    f.handle(|p, _, _| p.reply(&[t_sspi(b"late"), t_done(TOK_DONE, 0, 0)]));
    let mut c = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap();
    let e = c.exec(&Ctx::new(), "SELECT 1", &[]).unwrap_err();
    assert!(e.to_string().contains("outside the login"), "{e}");
    // SSPI tokens cut short.
    let mut cfg = f.config();
    for b in [vec![TOK_SSPI, 5], vec![TOK_SSPI, 5, 0, 1]] {
        f.login(move |p, _| p.send(packet::PKT_REPLY, &b));
        let (s, _) = scripted(Some(b"x"), &[], 0);
        cfg.sspi = Some(s);
        assert!(Conn::dial(&net(), &cfg, &Ctx::new()).is_err());
    }
    // The SSPI message cannot be sent: the server is gone.
    f.login(|p, _| {
        p.reply(&[t_sspi(b"challenge")]);
        p.close();
    });
    let big = vec![1u8; 1 << 16];
    let (s, _) = scripted(Some(b"x"), &[&big], 0);
    cfg.sspi = Some(s);
    assert!(Conn::dial(&net(), &cfg, &Ctx::new()).is_err());
}

/// A mechanism with nothing to answer the server's token with (Kerberos's AP-REP checked) sends
/// no SSPI message: SQL Server goes on by itself to its answer, a refusal here, which the login
/// returns, whether the server waits for the client to leave or closes the connection after
/// its answer (sending an empty message then failed the login with a write error).
#[test]
fn sspi_nothing_to_send() {
    for close in [false, true] {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let f = Fake::new();
        f.login(move |p, _| {
            p.reply(&[t_sspi(b"ap-rep")]);
            p.reply(&[
                t_message(
                    TOK_ERROR,
                    18452,
                    14,
                    "Login failed. The login is from an untrusted domain.",
                ),
                t_done(TOK_DONE, DONE_ERROR, 0),
            ]);
            if close {
                p.close();
            } else {
                // What the client sent after the answer: nothing, its end.
                let next = p.read_msg().ok().map(|(ty, _)| ty);
                let _ = tx.lock().unwrap().send(next);
            }
        });
        let f = f.start();
        let mut cfg = f.config();
        let (s, seen) = scripted(Some(b"ap-req"), &[], 0);
        cfg.sspi = Some(s);
        let e = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap_err();
        assert!(e.to_string().contains("18452"), "close {close}: {e}");
        assert_eq!(seen.lock().unwrap().1, vec![b"ap-rep".to_vec()]);
        if !close {
            let next = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
            assert_eq!(next, None, "a message after the server's last token");
        }
    }
}

/// NTLM's login through the SSPI exchange: NEGOTIATE in LOGIN7, AUTHENTICATE in the SSPI
/// message answering the CHALLENGE.
#[test]
fn ntlm_login() {
    let f = Fake::new();
    f.login(|p, body| {
        let (ib, cb) = (le16(body, 78), le16(body, 80));
        assert!(
            body[ib..].starts_with(b"NTLMSSP\0") && cb == 32,
            "no NEGOTIATE"
        );
        let mut ch = b"NTLMSSP\0".to_vec();
        ch.extend_from_slice(&2u32.to_le_bytes());
        ch.extend_from_slice(&[0; 36]);
        p.reply(&[t_sspi(&ch)]);
        let Ok((ty, b)) = p.read_msg() else { return };
        assert_eq!(ty, PKT_SSPI);
        assert_eq!(u32::from_le_bytes(b[8..12].try_into().unwrap()), 3);
        p.reply(&ack());
    });
    let f = f.start();
    let mut cfg = f.config();
    let n = Ntlm {
        domain: "D".into(),
        user: "u".into(),
        password: "p".into(),
        workstation: String::new(),
    };
    cfg.sspi = Some(Arc::new(move || Box::new(n.clone()) as Box<dyn Sspi>));
    let c = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap();
    assert!(!c.tls(), "TLS without encryption");
}

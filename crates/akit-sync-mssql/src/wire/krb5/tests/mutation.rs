//! Every prefix and every byte changed of the messages, outer and encrypted (fit's
//! `TestPrefixes` and `mutation_test.go`): errors, never a panic, and never a ticket of a part
//! that lost a field the client needs.

use std::sync::Arc;

use akio_crypto::der::Writer;
use akit_sync::Ctx;

use super::super::crypto::*;
use super::super::gss::*;
use super::super::msg::*;
use super::super::*;
use super::kdc::*;

/// `f` called with `b` changed at each byte to each of a few values.
fn mutations(b: &[u8], mut f: impl FnMut(&[u8])) {
    for i in 0..b.len() {
        for v in [0x00, 0x01, 0x30, 0x7f, 0xff] {
            if b[i] == v {
                continue;
            }
            let mut m = b.to_vec();
            m[i] = v;
            f(&m);
        }
    }
}

/// A mutation changing byte `i` to `v`.
fn at(i: usize, v: u8) -> impl Fn(Vec<u8>) -> Vec<u8> {
    move |mut b| {
        if let Some(x) = b.get_mut(i) {
            *x = v;
        }
        b
    }
}

/// An AS-REP of the KDC's TGT, its part through `mutate`, of nonce 7.
fn as_rep(
    k: &FakeKdc,
    key: &Key,
    sk: &Key,
    pa: Option<&[u8]>,
    mutate: &dyn Fn(Vec<u8>) -> Vec<u8>,
) -> Vec<u8> {
    let end = Stamp::now().add_secs(3600);
    let tkt = ticket_for(&k.tgt_key, &krbtgt(), &fituser(), sk, end, &same);
    rep(
        APP_AS_REP,
        APP_ENC_AS_REP_PART,
        USAGE_AS_REP_PART,
        key,
        &fituser(),
        &krbtgt(),
        &tkt,
        sk,
        7,
        end,
        pa,
        mutate,
    )
}

/// A client of the KDC's user whose key is in a keytab.
fn keytab_client(k: &FakeKdc) -> Arc<Client> {
    let mut cfg = k.client_config();
    cfg.password.clear();
    cfg.keytab = Some(Keytab {
        entries: vec![KeytabEntry {
            realm: FAKE_REALM.to_owned(),
            parts: vec!["fituser".to_owned()],
            kvno: 1,
            key: k.user_key.clone(),
        }],
    });
    Arc::new(Client::new(net(), cfg))
}

#[test]
fn prefixes() {
    let ctx = Ctx::new();
    let k = new_kdc(ETYPE_AES256);
    let mut init = Initiator::new(k.client(), "");
    let tok = init.start_token(&ctx, SPN).unwrap();
    let acc = Acceptor::new(k.svc_keytab());
    let (resp, _) = acc.accept(&tok).unwrap();
    let rf = unwrap_resp(&resp);
    let (_, ap_rep) = unframe(&rf).unwrap();
    for n in 0..tok.len() {
        assert!(acc.accept(&tok[..n]).is_err(), "a {n}-byte token accepted");
    }
    for n in 0..ap_rep.len() - 2 {
        assert!(
            init.check_ap_rep(&ap_rep[2..2 + n]).is_err(),
            "a {n}-byte AP-REP"
        );
    }
    let e = krb_error(25, Some(&k.etype_info2()));
    for n in 0..e.len() {
        drop(read_error(&e[..n]));
    }
    let info = k.etype_info2();
    let pa = read_pa_data(&info).unwrap();
    for n in 1..pa[0].value.len() {
        assert!(
            read_etype_info2(&pa[0].value[..n]).is_none(),
            "a {n}-byte ETYPE-INFO2"
        );
    }
    for n in 0..info.len() {
        drop(read_pa_data(&info[..n]));
    }
    // AS-REPs cut short, or of a wrong key.
    let sk = k.session_key();
    let good = as_rep(&k, &k.user_key, &sk, Some(&info), &same);
    let c = k.client();
    c.as_rep(&good, 7, Vec::new()).unwrap();
    for n in 0..good.len() {
        assert!(
            c.as_rep(&good[..n], 7, Vec::new()).is_err(),
            "a {n}-byte AS-REP"
        );
    }
    let other = as_rep(&k, &k.tgt_key, &sk, None, &same);
    let salted = vec![EtypeInfo {
        etype: ETYPE_AES256,
        salt: Some(k.salt.clone()),
        iterations: 0,
    }];
    assert!(
        c.as_rep(&other, 7, salted).is_err(),
        "a part of another key"
    );
    let aes128 = string_to_key(ETYPE_AES128, "pw", &k.salt, 0).unwrap();
    c.as_rep(&as_rep(&k, &aes128, &sk, None, &same), 7, Vec::new())
        .unwrap();
    // A session key that is not AES; a part of another tag.
    let bad = Key {
        etype: 23,
        value: vec![0; 16],
    };
    assert!(
        c.as_rep(&as_rep(&k, &k.user_key, &bad, None, &same), 7, Vec::new())
            .is_err(),
        "an RC4 session key"
    );
    let end = Stamp::now().add_secs(3600);
    let tkt = ticket_for(&k.tgt_key, &krbtgt(), &fituser(), &sk, end, &same);
    let ap_part = rep(
        APP_AS_REP,
        APP_ENC_AP_REP_PART,
        USAGE_AS_REP_PART,
        &k.user_key,
        &fituser(),
        &krbtgt(),
        &tkt,
        &sk,
        7,
        end,
        None,
        &same,
    );
    assert!(
        c.as_rep(&ap_part, 7, Vec::new()).is_err(),
        "an EncAPRepPart"
    );
    // The TGS's answers cut short.
    let c = k.client();
    c.service_ticket(&ctx, SPN).unwrap();
    let tgt_key = c.state.lock().unwrap().tgt.clone().unwrap().key;
    let st = ticket_for(&k.svc_key, &svc(), &fituser(), &sk, end, &same);
    let tgs_rep = rep(
        APP_TGS_REP,
        APP_ENC_TGS_REP_PART,
        USAGE_TGS_REP_PART,
        &tgt_key,
        &fituser(),
        &svc(),
        &st,
        &sk,
        9,
        end,
        None,
        &same,
    );
    for n in (0..tgs_rep.len()).step_by(7) {
        let cut = tgs_rep[..n].to_vec();
        k.set_answer(Some(Arc::new(move |tag, _| {
            (tag == APP_TGS_REQ).then(|| cut.clone())
        })));
        c.state.lock().unwrap().tickets.clear();
        assert!(c.service_ticket(&ctx, SPN).is_err(), "a {n}-byte TGS-REP");
    }
    k.set_answer(None);
}

#[test]
fn mutated_messages() {
    let ctx = Ctx::new();
    let k = new_kdc(ETYPE_AES256);
    // The user's key from a keytab: each AS-REP read without PBKDF2's 4096 rounds.
    let c = keytab_client(&k);
    let sk = k.session_key();
    let end = Stamp::now().add_secs(3600);

    // The AS-REP, outside and in its encrypted part.
    let good = as_rep(&k, &k.user_key, &sk, Some(&k.etype_info2()), &same);
    mutations(&good, |m| drop(c.as_rep(m, 7, Vec::new())));
    let plain_len = 200;
    for i in 0..plain_len {
        for v in [0x00, 0x05, 0xff] {
            let r = as_rep(&k, &k.user_key, &sk, None, &at(i, v));
            if let Ok(t) = c.as_rep(&r, 7, Vec::new()) {
                // A ticket read from a changed part still has what the client needs.
                assert_eq!(t.key.value.len(), key_size(t.key.etype));
            }
        }
    }

    // The AP-REQ the acceptor reads, outside and in the ticket.
    let mut init = Initiator::new(Arc::clone(&c), "");
    let tok = init.start_token(&ctx, SPN).unwrap();
    let acc = Acceptor::new(k.svc_keytab());
    mutations(&tok, |m| drop(acc.accept(m)));
    for i in 0..plain_len {
        for v in [0x00, 0x05, 0xff] {
            let st = ticket_for(&k.svc_key, &svc(), &fituser(), &sk, end, &at(i, v));
            let t = Ticket {
                raw: st,
                key: sk.clone(),
                end,
                realm: String::new(),
                name: Principal::default(),
            };
            let ap = c
                .ap_req(
                    &t,
                    USAGE_AP_REQ_AUTH,
                    AP_OPTION_MUTUAL,
                    CKSUM_GSS,
                    Some(&[0; 24]),
                    Stamp::now(),
                )
                .unwrap();
            let mut mt = vec![1, 0];
            mt.extend_from_slice(&ap);
            drop(acc.accept(&gss_token(OID_KRB5, &mt)));
        }
    }

    // The AP-REP, outside and in its encrypted part.
    let (resp, _) = acc.accept(&tok).unwrap();
    mutations(&resp, |m| {
        init.done = false;
        drop(init.check_answer(m));
    });
    let session = init.ticket.clone().unwrap().key;
    let ap_rep = |plain: &[u8]| {
        let ct = encrypt(&session, USAGE_AP_REP_PART, plain).unwrap();
        let mut r = Writer::new();
        r.nested(app_tag(APP_AP_REP), |r| {
            r.sequence(|r| {
                add_int(r, 0, 5);
                add_int(r, 1, i64::from(APP_AP_REP));
                add_encrypted(r, 2, session.etype, &ct);
            });
        });
        r.into_vec()
    };
    let mut p = Writer::new();
    p.nested(app_tag(APP_ENC_AP_REP_PART), |p| {
        p.sequence(|p| {
            add_time(p, 0, init.ctime);
            add_int(p, 1, i64::from(init.ctime.micros));
        });
    });
    let part = p.into_vec();
    init.check_ap_rep(&ap_rep(&part)).unwrap();
    mutations(&part, |m| drop(init.check_ap_rep(&ap_rep(m))));

    // KRB-ERROR and ETYPE-INFO2.
    mutations(&krb_error(25, Some(&k.etype_info2())), |m| {
        drop(read_error(m));
    });
    let pa = read_pa_data(&k.etype_info2()).unwrap();
    mutations(&pa[0].value, |m| drop(read_etype_info2(m)));
    mutations(&k.etype_info2(), |m| drop(read_pa_data(m)));
}

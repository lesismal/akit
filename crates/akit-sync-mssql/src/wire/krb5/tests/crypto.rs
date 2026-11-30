//! RFC 3961's and RFC 3962's vectors: n-fold, string-to-key, AES-CTS; encryption round trips.

use super::super::crypto::*;
use super::super::msg::*;
use super::{hex, unhex};

#[test]
fn nfold_vectors() {
    // RFC 3961 A.1.
    for (input, bits, want) in [
        ("012345", 64, "be072631276b1955"),
        ("password", 56, "78a07b6caf85fa"),
        ("Rough Consensus, and Running Code", 64, "bb6ed30870b7f0e0"),
        (
            "password",
            168,
            "59e4a8ca7c0385c3c37b3f6d2000247cb6e6bd5b3e",
        ),
        (
            "MASSACHVSETTS INSTITVTE OF TECHNOLOGY",
            192,
            "db3b0d8f0b061e603282b308a50841229ad798fab9540c1b",
        ),
        ("Q", 168, "518a54a215a8452a518a54a215a8452a518a54a215"),
        ("ba", 168, "fb25d531ae8974499f52fd92ea9857c4ba24cf297e"),
        ("kerberos", 64, "6b65726265726f73"),
        ("kerberos", 128, "6b65726265726f737b9b5b2b93132b93"),
        (
            "kerberos",
            168,
            "8372c236344e5f1550cd0747e15d62ca7a5a3bcea4",
        ),
        (
            "kerberos",
            256,
            "6b65726265726f737b9b5b2b93132b935c9bdcdad95c9899c4cae4dee6d6cae4",
        ),
    ] {
        assert_eq!(
            hex(&nfold(input.as_bytes(), bits / 8)),
            want,
            "{bits}-fold({input:?})"
        );
    }
    assert_eq!(nfold(b"", 4), vec![0; 4]);
}

#[test]
fn string_to_key_vectors() {
    // RFC 3962 B.
    for (iter, k128, k256) in [
        (
            1,
            "42263c6e89f4fc28b8df68ee09799f15",
            "fe697b52bc0d3ce14432ba036a92e65bbb52280990a2fa27883998d72af30161",
        ),
        (
            2,
            "c651bf29e2300ac27fa469d693bdda13",
            "a2e16d16b36069c135d5e9d2e25f896102685618b95914b467c67622225824ff",
        ),
        (
            1200,
            "4c01cd46d632d01e6dbe230a01ed642a",
            "55a6ac740ad17b4846941051e1e8b0a7548d93b0ab30a8bc3ff16280382b8c2a",
        ),
    ] {
        let k = string_to_key(ETYPE_AES128, "password", "ATHENA.MIT.EDUraeburn", iter).unwrap();
        assert_eq!(hex(&k.value), k128, "aes128, {iter}");
        let k = string_to_key(ETYPE_AES256, "password", "ATHENA.MIT.EDUraeburn", iter).unwrap();
        assert_eq!(hex(&k.value), k256, "aes256, {iter}");
    }
    // The default count is 4096: the same key as asking for it.
    assert_eq!(
        string_to_key(ETYPE_AES128, "p", "s", 0).unwrap(),
        string_to_key(ETYPE_AES128, "p", "s", 4096).unwrap()
    );
    assert!(string_to_key(ETYPE_AES128, "p", "s", MAX_ITERATIONS + 1).is_err());
    assert_eq!(
        string_to_key(23, "p", "s", 0).unwrap_err().to_string(),
        ERR_ETYPE
    );
}

#[test]
fn cts_vectors() {
    // RFC 3962 B, key "chicken teriyaki"; every length from a block to four goes round.
    let key = b"chicken teriyaki";
    let plain = b"I would like the General Gau's Chicken, please, and wonton soup.";
    for (n, want) in [
        (17, "c6353568f2bf8cb4d8a580362da7ff7f97"),
        (
            31,
            "fc00783e0efdb2c1d445d4c8eff7ed2297687268d6ecccc0c07b25e25ecfe5",
        ),
        (
            32,
            "39312523a78662d5be7fcbcc98ebf5a897687268d6ecccc0c07b25e25ecfe584",
        ),
        (
            47,
            "97687268d6ecccc0c07b25e25ecfe584b3fffd940c16a18c1b5549d2f838029e39312523a78662d5be7fcbcc98ebf5",
        ),
        (
            48,
            "97687268d6ecccc0c07b25e25ecfe5849dad8bbb96c4cdc03bc103e1a194bbd839312523a78662d5be7fcbcc98ebf5a8",
        ),
        (
            64,
            "97687268d6ecccc0c07b25e25ecfe58439312523a78662d5be7fcbcc98ebf5a84807efe836ee89a526730dbc2f7bc8409dad8bbb96c4cdc03bc103e1a194bbd8",
        ),
    ] {
        let got = cts_encrypt(key, &plain[..n]).unwrap();
        assert_eq!(hex(&got), want, "{n} bytes");
        assert_eq!(
            cts_decrypt(key, &got).unwrap(),
            &plain[..n],
            "{n} bytes back"
        );
        assert_eq!(cts_decrypt(key, &unhex(want)).unwrap(), &plain[..n]);
    }
    for n in 16..=64 {
        let ct = cts_encrypt(key, &plain[..n]).unwrap();
        assert_eq!(ct.len(), n);
        assert_eq!(cts_decrypt(key, &ct).unwrap(), &plain[..n], "{n}");
    }
    assert!(cts_encrypt(key, &plain[..15]).is_err());
    assert!(cts_decrypt(key, &plain[..15]).is_err());
    assert!(cts_encrypt(b"short", plain).is_err());
    assert!(cts_decrypt(b"short", plain).is_err());
}

#[test]
fn encrypt_round_trips() {
    for et in [ETYPE_AES128, ETYPE_AES256] {
        let k = string_to_key(et, "pw", "REALMuser", 0).unwrap();
        for n in [0, 1, 16, 33] {
            let msg = vec![b'm'; n];
            let mut ct = encrypt(&k, 7, &msg).unwrap();
            assert_eq!(decrypt(&k, 7, &ct).unwrap(), msg);
            assert!(decrypt(&k, 8, &ct).is_err(), "another usage decrypted");
            ct[0] ^= 1;
            assert!(decrypt(&k, 7, &ct).is_err(), "a changed message decrypted");
        }
        assert!(decrypt(&k, 7, &[0; 20]).is_err(), "a short message");
        let c1 = checksum(&k, 6, b"x").unwrap();
        let c2 = checksum(&k, 6, b"y").unwrap();
        assert_eq!(c1.len(), 12);
        assert_ne!(c1, c2);
    }
    let bad = Key {
        etype: 23,
        value: vec![0; 16],
    };
    assert_eq!(encrypt(&bad, 1, &[]).unwrap_err().to_string(), ERR_ETYPE);
    assert_eq!(decrypt(&bad, 1, &[]).unwrap_err().to_string(), ERR_ETYPE);
    assert_eq!(checksum(&bad, 1, &[]).unwrap_err().to_string(), ERR_ETYPE);
    let short = Key {
        etype: ETYPE_AES128,
        value: b"short".to_vec(),
    };
    assert!(encrypt(&short, 1, &[]).is_err());
    assert!(decrypt(&short, 1, &[0; 40]).is_err());
    assert!(checksum(&short, 1, &[]).is_err());
    // A key's Debug does not show it.
    assert!(!format!("{short:?}").contains("115"));
}

#[test]
fn der_pieces() {
    // INTEGERs both signs, minimal, and too long for an i64.
    for v in [
        0i64,
        1,
        127,
        128,
        255,
        256,
        -1,
        -128,
        -129,
        i64::MAX,
        i64::MIN,
        0x7fff_ffff,
    ] {
        let mut w = akio_crypto::der::Writer::new();
        int(&mut w, v);
        assert_eq!(read_int(w.as_bytes()), Some(v), "{v}");
    }
    assert_eq!(read_int(&[2, 9, 1, 0, 0, 0, 0, 0, 0, 0, 0]), None);
    assert_eq!(read_int(&[2, 2, 0, 1]), None, "not minimal");
    // Times round trip to the second; a time of another form is refused.
    for secs in [0i64, 1_700_000_000, 951_782_400, 4_102_444_799] {
        let mut w = akio_crypto::der::Writer::new();
        w.sequence(|w| add_time(w, 0, Stamp { secs, micros: 7 }));
        let f = fields(w.as_bytes()).unwrap();
        assert_eq!(f.time(0), Some(Stamp { secs, micros: 0 }), "{secs}");
    }
    for bad in [
        "20240230000000Z",
        "2024010100000Z",
        "20240101000000",
        "20241301000000Z",
        "20240101240000Z",
        "2024010100000aZ",
        "20240101000000.5Z",
    ] {
        let mut w = akio_crypto::der::Writer::new();
        w.sequence(|w| {
            w.nested(ctx_tag(0), |w| {
                w.tlv(akio_crypto::der::tag::GENERALIZED_TIME, bad.as_bytes());
            });
        });
        assert_eq!(fields(w.as_bytes()).unwrap().time(0), None, "{bad}");
    }
    assert_eq!(tag_of(&[]), None);
    assert_eq!(tag_of(&[0x30]), None);
    assert_eq!(tag_of(&[0x7e]), Some(30));
    assert_eq!(
        KdcError {
            code: 999,
            ..KdcError::default()
        }
        .to_string(),
        "krb5: the KDC answered error 999"
    );
    assert_eq!(
        Principal {
            name_type: 1,
            parts: vec!["a".into(), "b".into()]
        }
        .to_string(),
        "a/b"
    );
}

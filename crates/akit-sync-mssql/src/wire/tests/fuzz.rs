//! Arbitrary bytes: the decoder, the packet and pre-login readers, a `sql_variant`, NTLM's
//! CHALLENGE and `parse_type` never panic, and whatever the decoder takes it takes within the
//! bytes given.

use super::super::prelogin;
use super::super::value::variant;
use super::*;

/// xorshift64*, seeded: the same bytes every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

/// Every token of `b` the decoder reads, until an error or the end.
fn drain(b: &[u8], max: usize) {
    let mut d = Decoder::new(max);
    let mut pos = 0;
    while pos < b.len() {
        match d.next(&b[pos..]) {
            Ok((_, n)) => {
                assert!(
                    n > 0 && pos + n <= b.len(),
                    "took {n} at {pos} of {}",
                    b.len()
                );
                pos += n;
            }
            Err(Error::NeedMore { need }) => {
                assert!(
                    need > b.len() - pos,
                    "needs {need} with {} there",
                    b.len() - pos
                );
                break;
            }
            Err(_) => break,
        }
    }
}

/// A valid answer of every kind of token, to mutate.
fn corpus() -> Vec<Vec<u8>> {
    let (cols, ins, _) = all_types();
    let (cols, ins): (Vec<Column>, Vec<Value>) = cols
        .into_iter()
        .zip(ins)
        .filter(|(c, v)| append_value(&mut Vec::new(), c, v).is_ok())
        .unzip();
    // Small values, so that mutations land everywhere.
    let small: Vec<Value> = cols
        .iter()
        .zip(&ins)
        .map(|(c, v)| {
            let w = match v {
                Value::String(s) if s.len() > 20 => Value::String("ü".into()),
                Value::Bytes(b) if b.len() > 20 => Value::Bytes(vec![1, 2]),
                other => other.clone(),
            };
            if append_value(&mut Vec::new(), c, &w).is_ok() {
                w
            } else {
                v.clone()
            }
        })
        .collect();
    let int4 = Column::new(TYPE_INTN, 4);
    let mut variant_row = vec![TOK_ROW];
    variant_row.extend_from_slice(&6u32.to_le_bytes());
    variant_row.extend_from_slice(&[TYPE_INT4, 0, 9, 0, 0, 0]);
    vec![
        cat(&[
            t_colmeta(&cols),
            t_row(&cols, &small),
            t_nbcrow(&cols, &small),
            t_done(TOK_DONE, DONE_COUNT, 2),
        ]),
        cat(&[
            t_env(1, &bvarchar("db")),
            t_env(4, &bvarchar("8192")),
            t_env(7, &[5, 9, 4, 0xd0, 0, 0x34]),
            t_env(8, &[8, 1, 2, 3, 4, 5, 6, 7, 8]),
            t_env(9, &[0]),
            t_message(TOK_ERROR, 1, 16, "e"),
            t_info(2, "i"),
            t_login_ack(),
            t_feature_ack(),
            t_sspi(b"tok"),
            vec![TOK_ORDER, 2, 0, 1, 0],
            vec![TOK_SESSIONSTATE, 1, 0, 0, 0, 1],
            t_return_value("@o", &int4, &Value::Int(5)),
            t_return_status(3),
            t_done(TOK_DONEPROC, 0, 0),
        ]),
        cat(&[
            t_colmeta(&[Column::new(TYPE_VARIANT, 8016)]),
            variant_row,
            t_done(TOK_DONE, 0, 0),
        ]),
    ]
}

#[test]
fn decoder_never_panics() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    // Random bytes, often starting with a token the decoder knows.
    let toks = [
        TOK_COLMETADATA,
        TOK_ROW,
        TOK_NBCROW,
        TOK_DONE,
        TOK_RETURNSTATUS,
        TOK_RETURNVALUE,
        TOK_ERROR,
        TOK_INFO,
        TOK_ENVCHANGE,
        TOK_LOGINACK,
        TOK_ORDER,
        TOK_FEATUREEXTACK,
        TOK_SESSIONSTATE,
        TOK_SSPI,
    ];
    for _ in 0..30_000 {
        let n = rng.below(64);
        let mut b = rng.bytes(n);
        if let Some(first) = b.first_mut() {
            if rng.below(4) != 0 {
                *first = toks[rng.below(toks.len())];
            }
        }
        drain(&b, 1 << 16);
    }
    // Valid answers mutated: bytes flipped, set to the ends of their range, cut, repeated.
    for base in corpus() {
        drain(&base, 1 << 20);
        for _ in 0..4000 {
            let mut b = base.clone();
            for _ in 0..1 + rng.below(4) {
                let i = rng.below(b.len());
                b[i] = match rng.below(4) {
                    0 => 0,
                    1 => 0xff,
                    2 => b[i] ^ (1 << rng.below(8)),
                    _ => rng.next() as u8,
                };
            }
            if rng.below(8) == 0 {
                b.truncate(rng.below(b.len()));
            }
            drain(&b, 1 << 12);
        }
    }
}

#[test]
fn readers_never_panic() {
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    let ntlm = Ntlm::default();
    for _ in 0..20_000 {
        let n = rng.below(80);
        let mut b = rng.bytes(n);
        let _ = next_packet(&b);
        let _ = prelogin::parse(&b);
        let _ = variant(&b);
        let _ = read_typed(&b, 1 << 12);
        if b.len() >= 12 {
            b[..8].copy_from_slice(b"NTLMSSP\0");
            b[8..12].copy_from_slice(&2u32.to_le_bytes());
        }
        let _ = ntlm.authenticate(&b, 0, [0; 8]);
        let s: String = b
            .iter()
            .map(|&x| char::from(b"(), 0123456789maxintcharvdeimlnu"[usize::from(x) % 32]))
            .collect();
        let _ = parse_type(&s, Collation::default());
        let _ = Uuid::parse(&s);
    }
}

/// Every value the encoder takes is read back by the decoder, for random values of the types
/// a parameter goes as.
#[test]
fn values_round_trip() {
    let mut rng = Rng(42);
    for _ in 0..5000 {
        let v = match rng.below(9) {
            0 => Value::Int(rng.next() as i64),
            1 => Value::Bool(rng.below(2) == 1),
            2 => Value::F64(f64::from_bits(rng.next())),
            3 => Value::F32(f32::from_bits(rng.next() as u32)),
            4 => {
                let n = rng.below(40);
                Value::Bytes(rng.bytes(n))
            }
            5 => {
                let n = rng.below(40);
                Value::String(String::from_utf8_lossy(&rng.bytes(n)).into_owned())
            }
            6 => Value::Duration((rng.next() % (86_400 * 10_000_000)) as i64 * 100),
            7 => Value::Uuid(Uuid(rng.bytes(16).try_into().unwrap())),
            _ => Value::DateTime(Time {
                secs: (rng.next() % 200_000_000_000) as i64 - 62_135_596_800 + 86_400,
                nanos: (rng.next() % 10_000_000) as u32 * 100,
                offset: (rng.below(1681) as i32 - 840) * 60,
            }),
        };
        let c = query::type_of(&v).unwrap();
        let mut b = Vec::new();
        append_value(&mut b, &c, &v).unwrap();
        let got = read_value(&mut reader(&b), &c, 1 << 20).unwrap();
        match (&v, &got) {
            (Value::F64(x), Value::F64(y)) if x.is_nan() => assert!(y.is_nan()),
            (Value::F32(x), Value::F32(y)) if x.is_nan() => assert!(y.is_nan()),
            _ => assert_eq!(got, v),
        }
    }
}

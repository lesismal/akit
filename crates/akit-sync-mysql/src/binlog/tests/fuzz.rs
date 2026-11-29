//! No input makes the decoder panic (fit's `fuzz_test.go`): every captured event with each byte
//! changed and cut at each length, its checksum made right (`TestMutations`), and the reader
//! over random mutations of the captured files, from a fixed seed (fit's `FuzzReader`, run as an
//! ordinary test: akit has no cargo-fuzz target).

use super::super::*;
use super::helpers::fix_crc;
use super::workload::{CAPTURED, captured};

/// A captured file's events.
fn split_events(name: &str) -> Vec<Vec<u8>> {
    let b = captured(name);
    let mut b = &b[MAGIC.len()..];
    let mut evs = Vec::new();
    while b.len() >= HEADER_SIZE {
        let n = u32::from_le_bytes(b[9..13].try_into().unwrap()) as usize;
        evs.push(b[..n].to_vec());
        b = &b[n..];
    }
    evs
}

/// A captured file without its CRC32s, its format description saying so, for the fuzzer, whose
/// changes a checksum would refuse before they reach the decoding.
fn without_checksums(name: &str) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    for (i, mut ev) in split_events(name).into_iter().enumerate() {
        if i == 0 {
            let at = ev.len() - 5;
            ev[at] = CHECKSUM_OFF;
        } else {
            ev.truncate(ev.len() - 4);
            let n = ev.len() as u32;
            ev[9..13].copy_from_slice(&n.to_le_bytes());
        }
        out.extend(ev);
    }
    out
}

/// Decodes each event of the captured binlogs with every byte changed and cut at every length,
/// its checksum made right: errors, never a panic.
#[test]
fn mutations() {
    for name in CAPTURED {
        let mut base = Decoder::new();
        for (k, ev) in split_events(name).into_iter().enumerate() {
            if k > 0 {
                let body = ev.len() - 4;
                let mut m = ev.clone();
                for i in 0..body {
                    for f in [|_: u8| 0u8, |_: u8| 0xffu8, |c: u8| c ^ 1] {
                        m.copy_from_slice(&ev);
                        m[i] = f(m[i]);
                        fix_crc(&mut m);
                        let _ = base.clone_state().decode(&m);
                    }
                }
                for n in HEADER_SIZE..body {
                    let mut c = ev[..n].to_vec();
                    c.extend([0; 4]);
                    c[9..13].copy_from_slice(&((n + 4) as u32).to_le_bytes());
                    fix_crc(&mut c);
                    let _ = base.clone_state().decode(&c);
                }
            }
            if let Err(e) = base.decode(&ev) {
                panic!("{name}: event {k}: {e}");
            }
        }
    }
}

/// SplitMix64, the fuzzer's random numbers: a fixed seed, the same run every time.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Reads a binlog file of `data` (after the magic number) to its end or its first error: it
/// must not panic.
fn read_all(data: &[u8]) {
    let file = [&MAGIC[..], data].concat();
    let mut r = Reader::new(&file[..]).unwrap();
    for _ in 0..10_000 {
        match r.next_event() {
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }
}

/// Changes `b` as a fuzzer does: bytes set, flipped, inserted, removed, copied from elsewhere,
/// a length field made large, the end cut.
fn mutate(rng: &mut Rng, b: &mut Vec<u8>) {
    for _ in 0..1 + rng.below(8) {
        let at = rng.below(b.len());
        match rng.below(8) {
            0 => {
                if let Some(c) = b.get_mut(at) {
                    *c = rng.next() as u8;
                }
            }
            1 => {
                if let Some(c) = b.get_mut(at) {
                    *c ^= 1 << rng.below(8);
                }
            }
            2 => b.insert(at.min(b.len()), rng.next() as u8),
            3 => {
                if at < b.len() {
                    b.remove(at);
                }
            }
            4 => {
                let n = rng.below(64);
                let from = rng.below(b.len());
                let chunk: Vec<u8> = b.iter().skip(from).take(n).copied().collect();
                for (i, c) in chunk.into_iter().enumerate() {
                    if let Some(x) = b.get_mut(at + i) {
                        *x = c;
                    }
                }
            }
            5 => {
                for (i, c) in [0xff, 0xff, 0xff, 0x7f].into_iter().enumerate() {
                    if let Some(x) = b.get_mut(at + i) {
                        *x = c;
                    }
                }
            }
            6 => {
                let v = [0u8, 1, 0x7f, 0x80, 0xfb, 0xfc, 0xfd, 0xfe, 0xff][rng.below(9)];
                if let Some(c) = b.get_mut(at) {
                    *c = v;
                }
            }
            _ => b.truncate(at),
        }
    }
}

/// The reader over random mutations of the captured files: no panic.
#[test]
fn fuzz_reader() {
    // fit's corpus entry, a crash it once found.
    read_all(b"00000000000A\x00000000");
    read_all(&[]);
    let seeds: Vec<Vec<u8>> = CAPTURED
        .iter()
        .map(|n| without_checksums(n)[MAGIC.len()..].to_vec())
        .collect();
    for s in &seeds {
        read_all(s);
    }
    let mut rng = Rng(0x0005_eedb_1a10);
    for _ in 0..4000 {
        let mut b = seeds[rng.below(seeds.len())].clone();
        mutate(&mut rng, &mut b);
        read_all(&b);
    }
    // Events of random types and random bodies after a valid format description.
    let fd = &seeds[1][..u32::from_le_bytes(seeds[1][9..13].try_into().unwrap()) as usize];
    for _ in 0..3000 {
        let mut file = fd.to_vec();
        for _ in 0..1 + rng.below(4) {
            let n = rng.below(256);
            let body: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
            let t = if rng.below(4) == 0 {
                rng.next() as u8
            } else {
                [
                    2, 4, 15, 16, 19, 23, 30, 31, 32, 33, 35, 39, 40, 41, 42, 162, 163, 165, 166,
                    169,
                ][rng.below(20)]
            };
            file.extend(super::helpers::event(EventType(t), &body, false));
        }
        read_all(&file);
    }
}

//! Each event's decoder, on events built by hand (fit's `decode_test.go`).

use akit_observe::Zone;
use akit_sync::{Date, Time, Value};

use super::super::rd::Rd;
use super::super::rows::DUMMY_TABLE_ID;
use super::super::serial::{Message, read_varlen};
use super::super::tablemap::string_type;
use super::super::values::{decode_decimal, fraction, read_frac};
use super::super::*;
use super::helpers::*;

#[test]
fn event_type_string() {
    assert_eq!(EventType::QUERY.to_string(), "Query");
    assert_eq!(EventType(99).to_string(), "type 99");
    assert_eq!(RowsKind::Insert.to_string(), "insert");
    assert_eq!(RowsKind::Update.to_string(), "update");
    assert_eq!(RowsKind::Delete.to_string(), "delete");
}

#[test]
fn format_description() {
    let mut d = Decoder::new();
    assert!(d.format_description().is_none());
    let ev = must(
        &mut d,
        &fde("8.0.40-log", 19, &post_headers(), CHECKSUM_CRC32),
    );
    let fd = body!(ev, FormatDescription);
    assert_eq!(fd.server_version, "8.0.40-log");
    assert_eq!(fd.checksum, CHECKSUM_CRC32);
    assert!(!fd.mariadb());
    assert_eq!(d.format_description(), Some(&fd));
    assert_eq!(fd.post_header_lengths.len(), 42);
    // Checksums off: the CRC's bytes are there, not checked.
    let mut d = Decoder::new();
    let mut b = fde("10.11.6-MariaDB-log", 19, &post_headers(), CHECKSUM_OFF);
    *b.last_mut().unwrap() ^= 0xff;
    let fd = body!(must(&mut d, &b), FormatDescription);
    assert!(fd.mariadb() && fd.checksum == CHECKSUM_OFF && !d.checksum);
    // A version before checksums.
    let fd = body!(
        must(&mut d, &fde("5.5.62", 19, &post_headers(), 0)),
        FormatDescription
    );
    assert_eq!(fd.checksum, CHECKSUM_UNDEFINED);
    assert_eq!(fd.post_header_lengths.len(), 42);
    let bad_crc = {
        let mut b = fde("8.0.40", 19, &post_headers(), CHECKSUM_CRC32);
        b[30] ^= 1;
        b
    };
    let v3 = {
        let mut b = fde("5.5.62", 19, &[], 0);
        b[HEADER_SIZE] = 3;
        b
    };
    for (name, b, want) in [
        ("bad crc", bad_crc, ErrorKind::Checksum),
        ("version 3", v3, ErrorKind::Malformed),
        (
            "short",
            event(EventType::FORMAT_DESCRIPTION, &[0; 10], false),
            ErrorKind::Malformed,
        ),
        (
            "no checksum",
            event(
                EventType::FORMAT_DESCRIPTION,
                &cat(&[&le(4, 2), b"8.0.40", &[0; 44], &le(0, 4), &[19, 1]]),
                false,
            ),
            ErrorKind::Malformed,
        ),
    ] {
        assert_eq!(kind(Decoder::new().decode(&b)), Some(want), "{name}");
    }
    for (v, want) in [
        ("5.6.0", false),
        ("5.6.1", true),
        ("8.4.3", true),
        ("5.5.5-10.11.6-MariaDB", true),
        ("5.2.1-MariaDB", false),
        ("10.6", true),
        ("x", false),
    ] {
        assert_eq!(has_checksum_alg(v), want, "{v}");
    }
}

#[test]
fn decode_errors() {
    let mut d = new_decoder();
    let xid = event(EventType::XID, &le(42, 8), true);
    let ev = must(&mut d, &xid);
    assert_eq!(ev.header.event_type, EventType::XID);
    assert_eq!(ev.header.size as usize, xid.len());
    assert_eq!(body!(ev, Xid).xid, 42);
    let mut bad = xid.clone();
    bad[HEADER_SIZE] ^= 1;
    let long = event(EventType::XID, &[0; 100], true);
    let short = event(EventType::XID, &[], false);
    for (name, b, want) in [
        ("header", xid[..10].to_vec(), ErrorKind::Malformed),
        ("size", xid[..xid.len() - 1].to_vec(), ErrorKind::Malformed),
        ("crc", bad, ErrorKind::Checksum),
        ("no room for crc", short, ErrorKind::Malformed),
        (
            "xid",
            event(EventType::XID, &le(1, 2), true),
            ErrorKind::Malformed,
        ),
        (
            "rotate",
            event(EventType::ROTATE, &le(1, 2), true),
            ErrorKind::Malformed,
        ),
    ] {
        assert_eq!(kind(d.decode(&b)), Some(want), "{name}");
    }
    d.max_event_size = 50;
    assert_eq!(kind(d.decode(&long)), Some(ErrorKind::TooLarge));
    // A header longer than 19 bytes, from the format description.
    let mut d = Decoder::new();
    must(&mut d, &fde("8.0.40", 21, &post_headers(), CHECKSUM_OFF));
    let b = event(EventType::XID, &cat(&[&[9, 9], &le(5, 8)]), false);
    assert_eq!(body!(must(&mut d, &b), Xid).xid, 5);
    assert_eq!(
        kind(d.decode(&event(EventType::XID, &[], false))),
        Some(ErrorKind::Malformed)
    );
    // Checksums turned on before a description.
    let mut d = Decoder::new();
    d.set_checksum(true);
    let ev = must(
        &mut d,
        &event(
            EventType::ROTATE,
            &cat(&[&le(4, 8), b"binlog.000002"]),
            true,
        ),
    );
    let r = body!(ev, Rotate);
    assert_eq!((r.position, r.next_file.as_str()), (4, "binlog.000002"));
}

#[test]
fn query_events() {
    let mut d = new_decoder();
    let vars = [0u8; 5];
    let body = cat(&[
        &le(7, 4),
        &le(2, 4),
        &[4],
        &le(0, 2),
        &le(vars.len() as u64, 2),
        &vars,
        b"shop\x00",
        b"ALTER TABLE t ADD c INT",
    ]);
    let q = body!(must(&mut d, &event(EventType::QUERY, &body, true)), Query);
    assert_eq!(q.thread_id, 7);
    assert_eq!(q.exec_time, 2);
    assert_eq!(q.schema, "shop");
    assert_eq!(q.sql, "ALTER TABLE t ADD c INT");
    assert_eq!(q.status_vars, vars);
    assert_eq!(
        kind(d.decode(&event(EventType::QUERY, &body[..12], true))),
        Some(ErrorKind::Malformed)
    );
    // MariaDB's compressed query.
    let sql = "INSERT INTO t VALUES (1); ".repeat(20);
    let head = cat(&[&le(7, 4), &le(2, 4), &[0], &le(0, 2), &le(0, 2), &[0]]);
    let cbody = cat(&[&head, &compress(sql.as_bytes())]);
    let q = body!(
        must(
            &mut d,
            &event(EventType::MARIA_QUERY_COMPRESSED, &cbody, true)
        ),
        Query
    );
    assert_eq!(q.sql, sql);
    let z = compress(sql.as_bytes());
    for (name, c) in [
        ("header", vec![0x10, 1, 2]),
        ("lenlen", vec![0x87]),
        ("short len", vec![0x82, 1]),
        ("zlib", vec![0x81, 5, 1, 2, 3]),
        ("shorter", cat(&[&[0x82, 0x10, 0], &z[3..]])),
        ("longer", cat(&[&[0x81, 4], &z[3..]])),
        ("too large", vec![0x84, 0x7f, 0xff, 0xff, 0xff]),
    ] {
        let b = cat(&[&head, &c]);
        assert!(
            d.decode(&event(EventType::MARIA_QUERY_COMPRESSED, &b, true))
                .is_err(),
            "{name}"
        );
    }
    // A post-header without the status variables' length (binlog v3's).
    let mut d = Decoder::new();
    let mut ph = post_headers();
    ph[usize::from(EventType::QUERY.0) - 1] = 11;
    must(&mut d, &fde("8.0.40", 19, &ph, CHECKSUM_OFF));
    let q = body!(
        must(
            &mut d,
            &event(
                EventType::QUERY,
                &cat(&[&le(7, 4), &le(2, 4), &[0], &le(0, 2), &[0], b"BEGIN"]),
                false
            )
        ),
        Query
    );
    assert_eq!(q.sql, "BEGIN");
}

#[test]
fn small_events() {
    let mut d = new_decoder();
    let r = body!(
        must(
            &mut d,
            &event(EventType::ROWS_QUERY, &cat(&[&[3], b"DELETE"]), true)
        ),
        RowsQuery
    );
    assert_eq!(r.sql, "DELETE");
    assert_eq!(
        kind(d.decode(&event(EventType::ROWS_QUERY, &[], true))),
        Some(ErrorKind::Malformed)
    );
    let r = body!(
        must(
            &mut d,
            &event(EventType::MARIA_ANNOTATE_ROWS, b"UPDATE t", true)
        ),
        RowsQuery
    );
    assert_eq!(r.sql, "UPDATE t");
    let mut b = event(EventType::HEARTBEAT, b"binlog.000003", true);
    b[13..17].copy_from_slice(&le(1234, 4));
    fix_crc(&mut b);
    let h = body!(must(&mut d, &b), Heartbeat);
    assert_eq!((h.log_file.as_str(), h.position), ("binlog.000003", 1234));
    let u = body!(
        must(&mut d, &event(EventType::INTVAR, &[1, 2, 3], true)),
        Unknown
    );
    assert_eq!(u, [1, 2, 3]);
    let c = body!(
        must(
            &mut d,
            &event(
                EventType::MARIA_BINLOG_CHECKPOINT,
                &cat(&[&le(9, 4), b"bin.00001"]),
                true
            )
        ),
        BinlogCheckpoint
    );
    assert_eq!(c.file, "bin.00001");
    assert_eq!(
        kind(d.decode(&event(
            EventType::MARIA_BINLOG_CHECKPOINT,
            &cat(&[&le(90, 4), b"bin"]),
            true
        ))),
        Some(ErrorKind::Malformed)
    );
    assert_eq!(
        kind(d.decode(&event(EventType::HEARTBEAT_V2, &[0x02], true))),
        Some(ErrorKind::Malformed)
    );
}

/// MySQL's serialization of an unsigned integer.
fn varlen_u(v: u64) -> Vec<u8> {
    for n in 1..=8usize {
        if v < 1u64 << (7 * n) {
            let x = v << n | ((1 << (n - 1)) - 1);
            return le(x, n);
        }
    }
    cat(&[&[0xff], &le(v, 8)])
}

fn varlen_s(v: i64) -> Vec<u8> {
    varlen_u(((v << 1) ^ (v >> 63)) as u64)
}

/// A serialized message of `fields`, with `last` the last field a reader must know.
fn msg(last: u64, fields: &[&[u8]]) -> Vec<u8> {
    let b = cat(&[&varlen_u(last), &fields.concat()]);
    let mut n = 1 + b.len() + 1;
    if varlen_u(n as u64).len() > 1 {
        n += 1;
    }
    cat(&[&varlen_u(1), &varlen_u(n as u64), &b])
}

fn lstr_var(s: &str) -> Vec<u8> {
    cat(&[&varlen_u(s.len() as u64), s.as_bytes()])
}

#[test]
fn serialization() {
    for v in [0, 1, 127, 128, 1 << 20, (1 << 56) - 1, 1 << 56, u64::MAX] {
        let (got, n) = read_varlen(&varlen_u(v));
        assert_eq!((got, n), (v, varlen_u(v).len()), "{v}");
    }
    assert_eq!(read_varlen(&[0x03]).1, 0);
    assert_eq!(read_varlen(&[]).1, 0);
    let mut d = new_decoder();
    let hb = msg(
        1,
        &[
            &varlen_u(0),
            &lstr_var("binlog.000009"),
            &varlen_u(1),
            &varlen_u(1 << 40),
            &varlen_u(5),
            &varlen_u(3),
        ],
    );
    let h = body!(
        must(&mut d, &event(EventType::HEARTBEAT_V2, &hb, true)),
        Heartbeat
    );
    assert_eq!(
        (h.log_file.as_str(), h.position),
        ("binlog.000009", 1 << 40)
    );
    // A field it does not know, which it must.
    assert_eq!(
        kind(d.decode(&event(
            EventType::HEARTBEAT_V2,
            &msg(5, &[&varlen_u(5), &varlen_u(3)]),
            true
        ))),
        Some(ErrorKind::Unsupported)
    );
    for (name, m) in [
        ("string", msg(1, &[&varlen_u(0), &varlen_u(50), b"x"])),
        ("int", msg(1, &[&varlen_u(1), &[0x03]])),
        ("size", cat(&[&varlen_u(1), &varlen_u(200), &varlen_u(0)])),
        ("header", cat(&[&varlen_u(1), &varlen_u(2)])),
    ] {
        assert_eq!(
            kind(d.decode(&event(EventType::HEARTBEAT_V2, &m, true))),
            Some(ErrorKind::Malformed),
            "{name}"
        );
    }
    let mut m = Message::of(&[1]);
    assert!(m.fixed(4).is_none() && m.err.is_some());
    let mut m = Message::of(&[1, 2]);
    assert_eq!(m.fixed(2), Some(&[1u8, 2][..]));
}

const SID: [u8; 16] = [
    0x07, 0xbf, 0x9a, 0x8d, 0xdb, 0x83, 0x11, 0xf1, 0xbf, 0x7e, 2, 0x42, 0xac, 0x11, 0, 0x0a,
];

#[test]
fn gtids() {
    let mut d = new_decoder();
    // 5.6's: flags, SID and GNO.
    let g = body!(
        must(
            &mut d,
            &event(EventType::GTID, &cat(&[&[1], &SID, &le(9, 8)]), true)
        ),
        Gtid
    );
    assert_eq!(g.to_string(), "07bf9a8d-db83-11f1-bf7e-0242ac11000a:9");
    assert!(g.flags == 1 && !g.anonymous);
    // 8.0's, with every part.
    let ts: u64 = 1_794_150_211_367_378;
    let body = cat(&[
        &[0],
        &SID,
        &le(10, 8),
        &[2],
        &le(3, 8),
        &le(4, 8),
        &le(ts | 1 << 55, 7),
        &le(ts - 5, 7),
        &[0xfc],
        &le(300, 2),
        &le(80040 | 1 << 31, 4),
        &le(50700, 4),
        &le(77, 8),
    ]);
    let g = body!(
        must(&mut d, &event(EventType::ANONYMOUS_GTID, &body, true)),
        Gtid
    );
    assert!(g.anonymous);
    assert_eq!(g.last_committed, 3);
    assert_eq!(g.sequence_number, 4);
    assert_eq!(g.immediate_commit_timestamp, ts);
    assert_eq!(g.original_commit_timestamp, ts - 5);
    assert_eq!(g.transaction_length, 300);
    assert_eq!(g.immediate_server_version, 80040);
    assert_eq!(g.original_server_version, 50700);
    assert_eq!(g.commit_group_ticket, 77);
    for (name, b) in [
        ("short", cat(&[&[0], &SID[..8]])),
        (
            "clock",
            cat(&[&[0], &SID, &le(10, 8), &[1], &le(3, 8), &le(4, 8)]),
        ),
        ("lc", cat(&[&[0], &SID, &le(10, 8), &[2], &le(3, 4)])),
    ] {
        assert_eq!(
            kind(d.decode(&event(EventType::GTID, &b, true))),
            Some(ErrorKind::Malformed),
            "{name}"
        );
    }
    // 8.3's tagged GTID, with the optional fields.
    let sidf: Vec<u8> = SID.iter().flat_map(|c| varlen_u(u64::from(*c))).collect();
    let tagged = msg(
        9,
        &[
            &varlen_u(0),
            &varlen_u(1),
            &varlen_u(1),
            &sidf,
            &varlen_u(2),
            &varlen_s(5),
            &varlen_u(3),
            &lstr_var("fit"),
            &varlen_u(4),
            &varlen_s(12),
            &varlen_u(5),
            &varlen_s(16),
            &varlen_u(6),
            &varlen_u(ts),
            &varlen_u(7),
            &varlen_u(ts - 1),
            &varlen_u(8),
            &varlen_u(310),
            &varlen_u(9),
            &varlen_u(80413),
            &varlen_u(10),
            &varlen_u(80013),
            &varlen_u(11),
            &varlen_u(9),
            &varlen_u(12),
            &varlen_u(1),
        ],
    );
    let g = body!(
        must(&mut d, &event(EventType::GTID_TAGGED, &tagged, true)),
        Gtid
    );
    assert_eq!(g.to_string(), "07bf9a8d-db83-11f1-bf7e-0242ac11000a:fit:5");
    assert_eq!(g.flags, 1);
    assert_eq!(g.last_committed, 12);
    assert_eq!(g.sequence_number, 16);
    assert_eq!(g.original_commit_timestamp, ts - 1);
    assert_eq!(g.original_server_version, 80013);
    assert_eq!(g.commit_group_ticket, 9);
    assert_eq!(
        kind(d.decode(&event(EventType::GTID_TAGGED, &[2], true))),
        Some(ErrorKind::Malformed)
    );
    assert_eq!(
        kind(d.decode(&event(
            EventType::GTID_TAGGED,
            &msg(1, &[&varlen_u(2), &[0x03]]),
            true
        ))),
        Some(ErrorKind::Malformed)
    );
    // Previous GTIDs, untagged and tagged.
    let prev = cat(&[
        &le(1, 8),
        &SID,
        &le(2, 8),
        &le(1, 8),
        &le(6, 8),
        &le(7, 8),
        &le(8, 8),
    ]);
    let p = body!(
        must(&mut d, &event(EventType::PREVIOUS_GTIDS, &prev, true)),
        PreviousGtids
    );
    assert_eq!(p.to_string(), "07bf9a8d-db83-11f1-bf7e-0242ac11000a:1-5:7");
    let tprev = cat(&[
        &[1],
        &le(2, 6),
        &[1],
        &SID,
        &varlen_u(0),
        &le(1, 8),
        &le(1, 8),
        &le(3, 8),
        &SID,
        &lstr_var("fit"),
        &le(1, 8),
        &le(1, 8),
        &le(2, 8),
    ]);
    let p = body!(
        must(&mut d, &event(EventType::PREVIOUS_GTIDS, &tprev, true)),
        PreviousGtids
    );
    assert_eq!(
        p.to_string(),
        "07bf9a8d-db83-11f1-bf7e-0242ac11000a:1-2,07bf9a8d-db83-11f1-bf7e-0242ac11000a:fit:1"
    );
    for (name, b) in [
        ("count", cat(&[&le(5, 8), &SID])),
        ("intervals", cat(&[&le(1, 8), &SID, &le(9, 8), &le(1, 8)])),
        (
            "interval",
            cat(&[&le(1, 8), &SID, &le(1, 8), &le(1, 8), &le(1, 4)]),
        ),
        (
            "tag",
            cat(&[&[1], &le(1, 6), &[1], &SID, &varlen_u(40), &[0; 40]]),
        ),
        ("head", le(1, 4)),
    ] {
        assert_eq!(
            kind(d.decode(&event(EventType::PREVIOUS_GTIDS, &b, true))),
            Some(ErrorKind::Malformed),
            "{name}"
        );
    }
    assert_eq!(
        format_uuid(&[0; 16]),
        "00000000-0000-0000-0000-000000000000"
    );
}

#[test]
fn mariadb_gtids() {
    let mut d = new_decoder();
    let mut b = event(
        EventType::MARIA_GTID,
        &cat(&[&le(31, 8), &le(2, 4), &[MARIA_FLAG_STANDALONE], &[0; 6]]),
        true,
    );
    b[5..9].copy_from_slice(&le(3, 4));
    fix_crc(&mut b);
    let g = body!(must(&mut d, &b), MariaGtid);
    assert_eq!(g.to_string(), "2-3-31");
    assert!(g.standalone() && g.flags_extra == 0);
    let full = cat(&[
        &le(32, 8),
        &le(0, 4),
        &[MARIA_FLAG_GROUP_COMMIT_ID | MARIA_FLAG_PREPARED_XA],
        &le(99, 8),
        &le(1, 4),
        &[2, 1],
        b"abc",
        &[5],
    ]);
    let g = body!(
        must(&mut d, &event(EventType::MARIA_GTID, &full, true)),
        MariaGtid
    );
    assert_eq!(g.commit_id, 99);
    assert_eq!(g.xa_format, 1);
    assert_eq!(g.xa_gtrid, b"ab");
    assert_eq!(g.xa_bqual, b"c");
    assert_eq!(g.flags_extra, 5);
    assert!(!g.standalone());
    assert_eq!(
        kind(d.decode(&event(EventType::MARIA_GTID, &le(1, 8), true))),
        Some(ErrorKind::Malformed)
    );
    let l = body!(
        must(
            &mut d,
            &event(
                EventType::MARIA_GTID_LIST,
                &cat(&[
                    &le(2 | 1 << 28, 4),
                    &le(0, 4),
                    &le(1, 4),
                    &le(5, 8),
                    &le(1, 4),
                    &le(1, 4),
                    &le(6, 8)
                ]),
                true
            )
        ),
        MariaGtidList
    );
    assert_eq!(l.flags, 1);
    assert_eq!(l.gtids.len(), 2);
    assert_eq!(l.gtids[1].to_string(), "1-1-6");
    assert_eq!(
        kind(d.decode(&event(
            EventType::MARIA_GTID_LIST,
            &cat(&[&le(9, 4), &le(0, 4)]),
            true
        ))),
        Some(ErrorKind::Malformed)
    );
}

fn first_after(rows: &Rows) -> &Value {
    &rows.rows[0].after.as_ref().unwrap()[0]
}

#[test]
fn payload() {
    let mut d = new_decoder();
    let tm = event(
        EventType::TABLE_MAP,
        &tm_body(3, "db", "t", &[TYPE_LONG], &[], &[]),
        false,
    );
    let rows = event(
        EventType::WRITE_ROWS_V2,
        &rows_body(3, true, false, 1, &cat(&[&[0], &le(5, 4)])),
        false,
    );
    let xid = event(EventType::XID, &le(9, 8), false);
    let inner = cat(&[&tm, &rows, &xid]);
    let field = |f: u8, v: usize| cat(&[&[f], &lenenc(lenenc(v).len()), &lenenc(v)]);
    let head_n = |size: usize, comp: usize, n: usize| {
        cat(&[&field(1, size), &field(2, comp), &field(3, n), &[0]])
    };
    let head = |size: usize, comp: usize| head_n(size, comp, inner.len());
    let none = COMPRESSION_NONE as usize;
    let zstd = COMPRESSION_ZSTD as usize;
    let ev = must(
        &mut d,
        &event(
            EventType::TRANSACTION_PAYLOAD,
            &cat(&[&head(inner.len(), none), &inner]),
            true,
        ),
    );
    let p = body!(ev, Payload);
    assert_eq!(p.events.len(), 3);
    assert_eq!(p.uncompressed_size, inner.len() as u64);
    assert_eq!(first_after(&body!(p.events[1].clone(), Rows)).as_int(), 5);
    assert!(d.checksum, "checksums left off");
    // ZSTD, as binlog_transaction_compression writes it.
    let z = akio_zstd::compress(akio_zstd::Level::DEFAULT, &inner);
    let p = body!(
        must(
            &mut d,
            &event(
                EventType::TRANSACTION_PAYLOAD,
                &cat(&[&head(z.len(), zstd), &z]),
                true
            )
        ),
        Payload
    );
    assert_eq!(p.events.len(), 3);
    assert_eq!(p.compression, COMPRESSION_ZSTD);
    assert_eq!(first_after(&body!(p.events[1].clone(), Rows)).as_int(), 5);
    let p = body!(
        must(
            &mut d,
            &event(
                EventType::TRANSACTION_PAYLOAD,
                &cat(&[&head_n(z.len(), zstd, 0), &z]),
                true
            )
        ),
        Payload
    );
    assert_eq!(p.events.len(), 3);
    for (name, b, want) in [
        (
            "type",
            cat(&[&head(inner.len(), 7), &inner]),
            ErrorKind::Unsupported,
        ),
        (
            "zstd",
            cat(&[&head(inner.len(), zstd), &inner]),
            ErrorKind::Malformed,
        ),
        (
            "zstd size",
            cat(&[&head_n(z.len(), zstd, inner.len() + 1), &z]),
            ErrorKind::Malformed,
        ),
        (
            "too large",
            cat(&[&head_n(z.len(), zstd, 1 << 40), &z]),
            ErrorKind::TooLarge,
        ),
    ] {
        assert_eq!(
            kind(d.decode(&event(EventType::TRANSACTION_PAYLOAD, &b, true))),
            Some(want),
            "{name}"
        );
    }
    // More than max_event_size uncompressed, without saying so.
    let big = akio_zstd::compress(akio_zstd::Level::DEFAULT, &vec![0u8; 1 << 20]);
    let mut small = new_decoder();
    small.max_event_size = 64 << 10;
    assert_eq!(
        kind(small.decode(&event(
            EventType::TRANSACTION_PAYLOAD,
            &cat(&[&head_n(big.len(), zstd, 0), &big]),
            true
        ))),
        Some(ErrorKind::TooLarge)
    );
    let fde_inside = {
        let mut x = xid.clone();
        x[4] = EventType::FORMAT_DESCRIPTION.0;
        x
    };
    let bad_size = {
        let mut x = xid.clone();
        x[9] = 100;
        x
    };
    let bad_rows = {
        let mut x = rows.clone();
        x[HEADER_SIZE] = 9;
        x
    };
    for (name, b) in [
        ("size", cat(&[&head(inner.len() + 1, none), &inner])),
        ("header", vec![1, 5]),
        ("inner", cat(&[&head(10, none), &inner[..10]])),
        ("fde", cat(&[&head(xid.len(), none), &fde_inside])),
        ("bad", cat(&[&head(xid.len(), none), &bad_size])),
        ("rows", cat(&[&head(rows.len(), none), &bad_rows])),
    ] {
        assert!(
            d.decode(&event(EventType::TRANSACTION_PAYLOAD, &b, true))
                .is_err(),
            "{name}"
        );
    }
}

fn tlv(t: u8, v: &[u8]) -> Vec<u8> {
    cat(&[&[t], &lenenc(v.len()), v])
}

#[test]
fn table_map() {
    let mut d = new_decoder();
    let types = [
        TYPE_LONG,
        TYPE_VARCHAR,
        TYPE_STRING,
        TYPE_STRING,
        TYPE_STRING,
        TYPE_GEOMETRY,
        TYPE_BLOB,
        TYPE_NEWDECIMAL,
        TYPE_LONG,
        TYPE_ENUM,
    ];
    let meta = cat(&[
        &le(40, 2),
        &[TYPE_STRING, 40],
        &[TYPE_ENUM, 1],
        &[TYPE_SET, 1],
        &[4],
        &[2],
        &[10, 2],
        &[TYPE_ENUM, 2],
    ]);
    let names: Vec<u8> = ["id", "v", "c", "e", "s", "g", "b", "d", "u", "e2"]
        .iter()
        .flat_map(|n| lstr(n))
        .collect();
    let opt = cat(&[
        &tlv(META_SIGNEDNESS, &[0b0010_0000]),
        &tlv(
            META_DEFAULT_CHARSET,
            &cat(&[&lenenc(255), &lenenc(1), &lenenc(63)]),
        ),
        &tlv(
            META_ENUM_AND_SET_DEFAULT_CHARSET,
            &cat(&[&lenenc(8), &lenenc(0), &lenenc(45)]),
        ),
        &tlv(META_COLUMN_NAME, &names),
        &tlv(
            META_SET_STR_VALUE,
            &cat(&[&lenenc(2), &lstr("x"), &lstr("y")]),
        ),
        &tlv(
            META_ENUM_STR_VALUE,
            &cat(&[&lenenc(1), &lstr("a"), &lenenc(0)]),
        ),
        &tlv(META_GEOMETRY_TYPE, &lenenc(1)),
        &tlv(
            META_PRIMARY_KEY_WITH_PREFIX,
            &cat(&[&lenenc(0), &lenenc(0), &lenenc(1), &lenenc(10)]),
        ),
        &tlv(META_COLUMN_VISIBILITY, &[0b1011_1111, 0b1100_0000]),
        &tlv(99, &[1, 2]),
    ]);
    let tm = body!(
        must(
            &mut d,
            &event(
                EventType::TABLE_MAP,
                &tm_body(1 << 40, "shop", "orders", &types, &meta, &opt),
                true
            )
        ),
        TableMap
    );
    let c = &tm.columns;
    assert_eq!(tm.table_id, 1 << 40);
    assert_eq!((tm.schema.as_str(), tm.table.as_str()), ("shop", "orders"));
    assert_eq!(c.len(), 10);
    assert!(Arc::ptr_eq(d.table(1 << 40).unwrap(), &tm));
    assert_eq!(c[0].name, "id");
    assert_eq!(c[2].col_type, TYPE_STRING);
    assert_eq!(c[3].col_type, TYPE_ENUM);
    assert_eq!(c[4].col_type, TYPE_SET);
    assert_eq!(
        [c[1].charset, c[2].charset, c[3].charset, c[4].charset],
        [255, 63, 45, 8]
    );
    assert!(c[8].unsigned && !c[0].unsigned);
    assert_eq!(c[4].set_values.as_ref().unwrap()[1], "y");
    assert_eq!(c[3].enum_values.as_ref().unwrap()[0], "a");
    assert_eq!(c[9].enum_values.as_ref().map_or(0, Vec::len), 0);
    assert_eq!(c[5].geometry_type, 1);
    assert_eq!(c[7].meta, 10 << 8 | 2);
    assert!(c[1].invisible && !c[0].invisible && c[9].nullable);
    assert_eq!(tm.primary_key, [0, 1]);
    assert_eq!(tm.primary_key_prefix[1], 10);
    assert_ne!(tm.metadata & (1 << META_COLUMN_NAME), 0);
    // Column charsets, a simple key, and MariaDB's GEOMETRY among the character columns.
    let opt2 = cat(&[
        &tlv(
            META_COLUMN_CHARSET,
            &cat(&[&lenenc(33), &lenenc(63), &lenenc(28)]),
        ),
        &tlv(
            META_ENUM_AND_SET_COLUMN_CHARSET,
            &cat(&[&lenenc(8), &lenenc(8), &lenenc(8)]),
        ),
        &tlv(META_SIMPLE_PRIMARY_KEY, &lenenc(0)),
    ]);
    let tm = body!(
        must(
            &mut d,
            &event(
                EventType::TABLE_MAP,
                &tm_body(2, "s", "t", &types, &meta, &opt2),
                true
            )
        ),
        TableMap
    );
    let c = &tm.columns;
    assert_eq!(
        [c[1].charset, c[6].charset, c[5].charset, c[9].charset],
        [33, 28, 0, 8]
    );
    let mut dm = Decoder::new();
    must(
        &mut dm,
        &fde("10.11.6-MariaDB-log", 19, &post_headers(), CHECKSUM_OFF),
    );
    let opt3 = tlv(
        META_COLUMN_CHARSET,
        &cat(&[&lenenc(33), &lenenc(63), &lenenc(63), &lenenc(28)]),
    );
    let tm = body!(
        must(
            &mut dm,
            &event(
                EventType::TABLE_MAP,
                &tm_body(2, "s", "t", &types, &meta, &opt3),
                false
            )
        ),
        TableMap
    );
    assert_eq!((tm.columns[5].charset, tm.columns[6].charset), (63, 28));
    // A CHAR of more than 255 bytes: its length's high bits in the type byte.
    assert_eq!(
        string_type(TYPE_STRING, 0xce << 8 | 0xfc),
        (TYPE_STRING, 1020)
    );
    let full = tm_body(1, "s", "t", &types, &meta, &[]);
    for (name, b) in [
        ("short", full[..12].to_vec()),
        (
            "columns",
            cat(&[
                &le(1, 6),
                &le(0, 2),
                &[1, b's', 0, 1, b't', 0],
                &lenenc(5000),
            ]),
        ),
        ("meta", tm_body(1, "s", "t", &types, &meta[..3], &[])),
        ("nulls", full[..full.len() - 1].to_vec()),
        ("tlv", tm_body(1, "s", "t", &types, &meta, &[1, 9])),
        (
            "sign bits",
            tm_body(1, "s", "t", &types, &meta, &tlv(META_SIGNEDNESS, &[])),
        ),
        (
            "vis bits",
            tm_body(
                1,
                "s",
                "t",
                &types,
                &meta,
                &tlv(META_COLUMN_VISIBILITY, &[1]),
            ),
        ),
        (
            "charset",
            tm_body(
                1,
                "s",
                "t",
                &types,
                &meta,
                &tlv(
                    META_DEFAULT_CHARSET,
                    &cat(&[&lenenc(1), &lenenc(9), &lenenc(1)]),
                ),
            ),
        ),
        (
            "names",
            tm_body(
                1,
                "s",
                "t",
                &types,
                &meta,
                &tlv(META_COLUMN_NAME, &lstr("id")),
            ),
        ),
        (
            "set",
            tm_body(
                1,
                "s",
                "t",
                &types,
                &meta,
                &tlv(META_SET_STR_VALUE, &cat(&[&lenenc(9), &lstr("x")])),
            ),
        ),
        (
            "pk",
            tm_body(
                1,
                "s",
                "t",
                &types,
                &meta,
                &tlv(META_SIMPLE_PRIMARY_KEY, &lenenc(20)),
            ),
        ),
        (
            "enum cs",
            tm_body(
                1,
                "s",
                "t",
                &types,
                &meta,
                &tlv(META_ENUM_AND_SET_COLUMN_CHARSET, &lenenc(8)),
            ),
        ),
        (
            "geometry",
            tm_body(1, "s", "t", &types, &meta, &tlv(META_GEOMETRY_TYPE, &[])),
        ),
    ] {
        assert_eq!(
            kind(d.decode(&event(EventType::TABLE_MAP, &b, true))),
            Some(ErrorKind::Malformed),
            "{name}"
        );
    }
    // A table ID of four bytes, from an old format description.
    let mut d = Decoder::new();
    let mut ph = post_headers();
    ph[usize::from(EventType::TABLE_MAP.0) - 1] = 6;
    ph[usize::from(EventType::WRITE_ROWS_V1.0) - 1] = 6;
    must(&mut d, &fde("8.0.40", 19, &ph, CHECKSUM_OFF));
    let tm = body!(
        must(
            &mut d,
            &event(
                EventType::TABLE_MAP,
                &cat(&[
                    &le(9, 4),
                    &tm_body(9, "s", "t", &[TYPE_TINY], &[], &[])[6..]
                ]),
                false
            )
        ),
        TableMap
    );
    assert_eq!((tm.table_id, tm.schema.as_str()), (9, "s"));
    let r = body!(
        must(
            &mut d,
            &event(
                EventType::WRITE_ROWS_V1,
                &cat(&[&le(9, 4), &rows_body(9, false, false, 1, &[0, 0xfe])[6..]]),
                false
            )
        ),
        Rows
    );
    assert_eq!(first_after(&r).as_int(), -2);
    // Past max_tables, the maps are forgotten.
    d.max_tables = 2;
    for id in 0..3u64 {
        must(
            &mut d,
            &event(
                EventType::TABLE_MAP,
                &cat(&[
                    &le(id, 4),
                    &tm_body(id, "s", "t", &[TYPE_TINY], &[], &[])[6..],
                ]),
                false,
            ),
        );
    }
    assert!(d.table(0).is_none() && d.table(2).is_some(), "tables kept");
}

#[test]
fn rows() {
    let mut d = new_decoder();
    must(
        &mut d,
        &event(
            EventType::TABLE_MAP,
            &tm_body(5, "db", "t", &[TYPE_LONG, TYPE_VARCHAR], &le(20, 2), &[]),
            true,
        ),
    );
    // An update, with a column not in the after image (MINIMAL).
    let body = cat(&[
        &le(5, 6),
        &le(0, 2),
        &le(4, 2),
        &[1, 2],
        &lenenc(2),
        &[3],
        &[2],
        &[0],
        &le(1, 4),
        &lstr("a"),
        &[0],
        &lstr("b"),
        &[2],
        &le(2, 4),
        &[0],
        &lstr("c"),
    ]);
    let r = body!(
        must(&mut d, &event(EventType::UPDATE_ROWS_V2, &body, true)),
        Rows
    );
    assert_eq!(r.kind, RowsKind::Update);
    assert_eq!(r.extra, [1, 2]);
    assert_eq!(r.rows.len(), 2);
    assert!(!r.present_after[0]);
    let (b0, a0) = (
        r.rows[0].before.as_ref().unwrap(),
        r.rows[0].after.as_ref().unwrap(),
    );
    let (b1, a1) = (
        r.rows[1].before.as_ref().unwrap(),
        r.rows[1].after.as_ref().unwrap(),
    );
    assert_eq!(b0[1].text(), "a");
    assert_eq!(a0[1].text(), "b");
    assert!(a0[0].is_null());
    assert!(b1[1].is_null());
    assert_eq!(a1[1].text(), "c");
    let r = body!(
        must(
            &mut d,
            &event(
                EventType::DELETE_ROWS_V1,
                &rows_body(5, false, false, 2, &cat(&[&[2], &le(7, 4)])),
                true
            )
        ),
        Rows
    );
    assert_eq!(r.kind, RowsKind::Delete);
    assert_eq!(r.rows[0].before.as_ref().unwrap()[0].as_int(), 7);
    assert!(r.rows[0].after.is_none());
    // The dummy event that ends a statement.
    let r = body!(
        must(
            &mut d,
            &event(
                EventType::WRITE_ROWS_V2,
                &cat(&[&le(DUMMY_TABLE_ID, 6), &le(1, 2), &le(2, 2), &lenenc(0)]),
                true
            )
        ),
        Rows
    );
    assert!(r.table.is_none() && r.rows.is_empty());
    // MariaDB's compressed rows.
    let r = body!(
        must(
            &mut d,
            &event(
                EventType::MARIA_UPDATE_ROWS_COMPRESSED_V1,
                &rows_body(
                    5,
                    false,
                    true,
                    2,
                    &compress(&cat(&[
                        &[0],
                        &le(1, 4),
                        &lstr("x"),
                        &[0],
                        &le(1, 4),
                        &lstr("y")
                    ]))
                ),
                true
            )
        ),
        Rows
    );
    assert_eq!(r.rows[0].after.as_ref().unwrap()[1].text(), "y");
    for (name, t, body, want) in [
        (
            "no table",
            EventType::WRITE_ROWS_V2,
            rows_body(6, true, false, 2, &[0]),
            ErrorKind::NoTableMap,
        ),
        (
            "columns",
            EventType::WRITE_ROWS_V2,
            rows_body(5, true, false, 3, &[0]),
            ErrorKind::Malformed,
        ),
        (
            "header",
            EventType::WRITE_ROWS_V2,
            le(5, 6),
            ErrorKind::Malformed,
        ),
        (
            "bitmap",
            EventType::UPDATE_ROWS_V2,
            cat(&[&le(5, 6), &le(0, 2), &le(2, 2), &lenenc(2), &[3]]),
            ErrorKind::Malformed,
        ),
        (
            "null bits",
            EventType::WRITE_ROWS_V2,
            cat(&[&le(5, 6), &le(0, 2), &le(2, 2), &lenenc(2), &[0], &[1]]),
            ErrorKind::Malformed,
        ),
        (
            "value",
            EventType::WRITE_ROWS_V2,
            rows_body(5, true, false, 2, &cat(&[&[0], &le(1, 2)])),
            ErrorKind::Malformed,
        ),
        (
            "compressed",
            EventType::MARIA_WRITE_ROWS_COMPRESSED_V1,
            rows_body(5, false, false, 2, &[0x10]),
            ErrorKind::Malformed,
        ),
    ] {
        assert_eq!(kind(d.decode(&event(t, &body, true))), Some(want), "{name}");
    }
    // max_rows_size bounds the values of an event.
    d.max_rows_size = 100;
    let many = cat(&[&[0], &le(1, 4), &lstr("x")]).repeat(10);
    assert_eq!(
        kind(d.decode(&event(
            EventType::WRITE_ROWS_V2,
            &rows_body(5, true, false, 2, &many),
            true
        ))),
        Some(ErrorKind::TooLarge)
    );
}

fn frac_bytes(us: u64, fsp: u32) -> Vec<u8> {
    match fsp {
        1 | 2 => vec![(us / 10000) as u8],
        3 | 4 => be(us / 100, 2),
        5 | 6 => be(us, 3),
        _ => vec![],
    }
}

fn negate(mut b: Vec<u8>) -> Vec<u8> {
    for c in &mut b {
        *c = !*c;
    }
    b
}

/// TIME(6) -00:00:01.5, as MySQL packs it.
fn time_neg6() -> Vec<u8> {
    let v = 0x8000_0000_0000i64 - ((1 << 24) + 500_000);
    be(v as u64, 6)
}

/// TIME(4) -00:00:01.5: the integer part rounded up, the fraction below it.
fn time_neg4() -> Vec<u8> {
    let ip = -2i64;
    let frac = 0x10000i64 - 5000;
    cat(&[&be((ip + 0x80_0000) as u64, 3), &be(frac as u64, 2)])
}

fn dt(y: u64, mo: u64, dd: u64, h: u64, mi: u64, s: u64, us: u64) -> Vec<u8> {
    let v = ((y * 13 + mo) << 22 | dd << 17 | h << 12 | mi << 6 | s) + 0x80_0000_0000;
    cat(&[&be(v, 5), &frac_bytes(us, 6)])
}

/// 2024-02-29 12:34:56 UTC, in seconds since the epoch.
fn ts() -> i64 {
    akit_observe::time::days_from_civil(2024, 2, 29) * 86400 + 12 * 3600 + 34 * 60 + 56
}

#[test]
fn values() {
    let mut d = new_decoder();
    let unsigned: fn(&mut Column) = |c| c.unsigned = true;
    let binary: fn(&mut Column) = |c| c.charset = CHARSET_BINARY;
    let text: fn(&mut Column) = |c| c.charset = 45;
    let named: fn(&mut Column) = |c| {
        c.enum_values = Some(vec!["a".into(), "b".into()]);
        c.set_values = Some(vec!["x".into(), "y".into(), "z".into()]);
    };
    let ts = ts();
    let time = |secs: i64, us: u32| Value::Time(Time::utc(secs, us * 1000));
    let s = |t: &str| Value::String(t.to_owned());
    type Case = (
        &'static str,
        u8,
        Vec<u8>,
        Vec<u8>,
        Option<fn(&mut Column)>,
        Value,
    );
    let cases: Vec<Case> = vec![
        (
            "tiny",
            TYPE_TINY,
            vec![],
            vec![0x80],
            None,
            Value::Int(-128),
        ),
        (
            "tiny unsigned",
            TYPE_TINY,
            vec![],
            vec![0x80],
            Some(unsigned),
            Value::Uint(128),
        ),
        (
            "short",
            TYPE_SHORT,
            vec![],
            le(0xfffe, 2),
            None,
            Value::Int(-2),
        ),
        (
            "int24",
            TYPE_INT24,
            vec![],
            le(0x80_0000, 3),
            None,
            Value::Int(-8_388_608),
        ),
        (
            "long",
            TYPE_LONG,
            vec![],
            le(0xffff_ffff, 4),
            Some(unsigned),
            Value::Uint(4_294_967_295),
        ),
        (
            "longlong",
            TYPE_LONGLONG,
            vec![],
            le(u64::MAX, 8),
            None,
            Value::Int(-1),
        ),
        (
            "float",
            TYPE_FLOAT,
            vec![4],
            le(u64::from(0.1f32.to_bits()), 4),
            None,
            Value::Float(0.1),
        ),
        (
            "double",
            TYPE_DOUBLE,
            vec![8],
            le(1e300f64.to_bits(), 8),
            None,
            Value::Float(1e300),
        ),
        (
            "decimal",
            TYPE_NEWDECIMAL,
            vec![5, 2],
            vec![0x80, 0x0c, 0x22],
            None,
            Value::Decimal("12.34".into()),
        ),
        (
            "decimal neg",
            TYPE_NEWDECIMAL,
            vec![20, 10],
            negate(cat(&[&[0x80], &be(1, 4), &be(1, 4), &be(5, 1)])),
            None,
            Value::Decimal("-1.0000000015".into()),
        ),
        (
            "decimal int",
            TYPE_NEWDECIMAL,
            vec![18, 0],
            cat(&[&[0x80, 0, 0, 1], &be(2, 4)]),
            None,
            Value::Decimal("1000000002".into()),
        ),
        ("year", TYPE_YEAR, vec![], vec![124], None, Value::Int(2024)),
        ("year zero", TYPE_YEAR, vec![], vec![0], None, Value::Int(0)),
        (
            "date",
            TYPE_DATE,
            vec![],
            le(2024 << 9 | 2 << 5 | 29, 3),
            None,
            Value::Date(Date::new(2024, 2, 29)),
        ),
        (
            "newdate zero",
            TYPE_NEWDATE,
            vec![],
            le(0, 3),
            None,
            s("0000-00-00"),
        ),
        (
            "time",
            TYPE_TIME,
            vec![],
            le(0x100_0000 - 123_456, 3),
            None,
            s("-12:34:56"),
        ),
        (
            "time positive",
            TYPE_TIME,
            vec![],
            le(10203, 3),
            None,
            s("01:02:03"),
        ),
        (
            "datetime",
            TYPE_DATETIME,
            vec![],
            le(20_240_229_123_456, 8),
            None,
            time(ts, 0),
        ),
        (
            "datetime zero",
            TYPE_DATETIME,
            vec![],
            le(0, 8),
            None,
            s("0000-00-00 00:00:00"),
        ),
        (
            "timestamp",
            TYPE_TIMESTAMP,
            vec![],
            le(ts as u64, 4),
            None,
            time(ts, 0),
        ),
        (
            "timestamp zero",
            TYPE_TIMESTAMP,
            vec![],
            le(0, 4),
            None,
            s("0000-00-00 00:00:00"),
        ),
        (
            "timestamp2",
            TYPE_TIMESTAMP2,
            vec![6],
            cat(&[&be(ts as u64, 4), &be(5, 3)]),
            None,
            time(ts, 5),
        ),
        (
            "timestamp2 zero",
            TYPE_TIMESTAMP2,
            vec![2],
            cat(&[&be(0, 4), &[0]]),
            None,
            s("0000-00-00 00:00:00.00"),
        ),
        (
            "datetime2",
            TYPE_DATETIME2,
            vec![6],
            dt(2024, 2, 29, 12, 34, 56, 7),
            None,
            time(ts, 7),
        ),
        (
            "datetime2 zero",
            TYPE_DATETIME2,
            vec![0],
            dt(0, 0, 0, 0, 0, 0, 0)[..5].to_vec(),
            None,
            s("0000-00-00 00:00:00"),
        ),
        (
            "time2 fsp5",
            TYPE_TIME2,
            vec![5],
            cat(&[&be(0x80_0000 + (1 << 12 | 2 << 6 | 3), 3), &be(450_000, 3)]),
            None,
            s("01:02:03.45000"),
        ),
        (
            "time2 fsp6 neg",
            TYPE_TIME2,
            vec![6],
            time_neg6(),
            None,
            s("-00:00:01.500000"),
        ),
        (
            "time2 fsp4 neg",
            TYPE_TIME2,
            vec![4],
            time_neg4(),
            None,
            s("-00:00:01.5000"),
        ),
        (
            "time2 fsp4",
            TYPE_TIME2,
            vec![4],
            cat(&[&be(0x80_0000 + 1, 3), &be(5000, 2)]),
            None,
            s("00:00:01.5000"),
        ),
        (
            "bit",
            TYPE_BIT,
            vec![5, 1],
            vec![0x01, 0x23],
            None,
            Value::Uint(0x123),
        ),
        (
            "enum",
            TYPE_STRING,
            vec![TYPE_ENUM, 1],
            vec![2],
            Some(named),
            s("b"),
        ),
        (
            "enum zero",
            TYPE_STRING,
            vec![TYPE_ENUM, 1],
            vec![0],
            Some(named),
            s(""),
        ),
        (
            "enum past",
            TYPE_STRING,
            vec![TYPE_ENUM, 2],
            le(9, 2),
            Some(named),
            Value::Uint(9),
        ),
        (
            "enum unnamed",
            TYPE_ENUM,
            vec![TYPE_ENUM, 1],
            vec![2],
            None,
            Value::Uint(2),
        ),
        (
            "set",
            TYPE_STRING,
            vec![TYPE_SET, 1],
            vec![5],
            Some(named),
            s("x,z"),
        ),
        (
            "set unnamed",
            TYPE_SET,
            vec![TYPE_SET, 1],
            vec![5],
            None,
            Value::Uint(5),
        ),
        (
            "char",
            TYPE_STRING,
            vec![TYPE_STRING, 10],
            lstr("ab"),
            None,
            s("ab"),
        ),
        (
            "binary",
            TYPE_STRING,
            vec![TYPE_STRING, 4],
            vec![2, 0, 1],
            Some(binary),
            Value::Bytes(vec![0, 1]),
        ),
        (
            "long char",
            TYPE_STRING,
            vec![0xce, 0xfc],
            cat(&[&le(2, 2), b"ab"]),
            None,
            s("ab"),
        ),
        (
            "latin1 char",
            TYPE_STRING,
            vec![TYPE_STRING, 10],
            vec![2, b'a', 0xe9],
            Some(text),
            Value::Bytes(vec![b'a', 0xe9]),
        ),
        (
            "varchar",
            TYPE_VARCHAR,
            le(300, 2),
            cat(&[&le(3, 2), b"abc"]),
            None,
            s("abc"),
        ),
        (
            "var_string",
            TYPE_VAR_STRING,
            le(20, 2),
            lstr("abc"),
            None,
            s("abc"),
        ),
        (
            "blob",
            TYPE_BLOB,
            vec![2],
            cat(&[&le(2, 2), &[1, 2]]),
            None,
            Value::Bytes(vec![1, 2]),
        ),
        (
            "text",
            TYPE_MEDIUM_BLOB,
            vec![3],
            cat(&[&le(2, 3), b"hi"]),
            Some(text),
            s("hi"),
        ),
        (
            "geometry",
            TYPE_GEOMETRY,
            vec![4],
            cat(&[&le(1, 4), &[9]]),
            None,
            Value::Bytes(vec![9]),
        ),
        (
            "vector",
            TYPE_VECTOR,
            vec![4],
            cat(&[&le(4, 4), &le(u64::from(1f32.to_bits()), 4)]),
            None,
            Value::Bytes(le(u64::from(1f32.to_bits()), 4)),
        ),
        (
            "json",
            TYPE_JSON,
            vec![4],
            cat(&[
                &le(jdoc(&J::Bool(true)).len() as u64, 4),
                &jdoc(&J::Bool(true)),
            ]),
            None,
            Value::Json("true".into()),
        ),
        (
            "json empty",
            TYPE_JSON,
            vec![4],
            le(0, 4),
            None,
            Value::Json("null".into()),
        ),
        ("null type", TYPE_NULL, vec![], vec![], None, Value::Null),
    ];
    for (name, typ, meta, data, set, want) in cases {
        let got = decode_value(&mut d, typ, &meta, &data, set);
        assert_eq!(got, Ok(want), "{name}");
    }
    // DATETIME in the decoder's zone.
    d.location = Some(Zone::fixed("x", 3600));
    let got = decode_value(&mut d, TYPE_DATETIME, &[], &le(20_240_229_123_456, 8), None).unwrap();
    let Value::Time(t) = got else {
        panic!("{got:?}")
    };
    assert_eq!((t.secs, t.offset), (ts - 3600, 3600));
    d.location = None;
    for (name, typ, meta, data, want) in [
        (
            "old decimal",
            TYPE_DECIMAL,
            vec![],
            vec![1],
            ErrorKind::Unsupported,
        ),
        (
            "decimal meta",
            TYPE_NEWDECIMAL,
            vec![70, 2],
            vec![1],
            ErrorKind::Malformed,
        ),
        (
            "decimal short",
            TYPE_NEWDECIMAL,
            vec![10, 2],
            vec![1],
            ErrorKind::Malformed,
        ),
        (
            "blob meta",
            TYPE_BLOB,
            vec![0],
            vec![1],
            ErrorKind::Malformed,
        ),
        (
            "blob short",
            TYPE_BLOB,
            vec![1],
            vec![5, 1],
            ErrorKind::Malformed,
        ),
        (
            "set size",
            TYPE_STRING,
            vec![TYPE_SET, 9],
            vec![1],
            ErrorKind::Malformed,
        ),
        (
            "datetime2 neg",
            TYPE_DATETIME2,
            vec![0],
            vec![0, 0, 0, 0, 1],
            ErrorKind::Malformed,
        ),
        (
            "time2 short",
            TYPE_TIME2,
            vec![0],
            vec![0],
            ErrorKind::Malformed,
        ),
        (
            "time2 frac",
            TYPE_TIME2,
            vec![3],
            vec![0x80, 0, 0, 1],
            ErrorKind::Malformed,
        ),
        ("tiny", TYPE_TINY, vec![], vec![], ErrorKind::Malformed),
        ("float", TYPE_FLOAT, vec![4], vec![1], ErrorKind::Malformed),
        (
            "double",
            TYPE_DOUBLE,
            vec![8],
            vec![1],
            ErrorKind::Malformed,
        ),
        (
            "timestamp2",
            TYPE_TIMESTAMP2,
            vec![3],
            vec![1, 2, 3, 4, 5],
            ErrorKind::Malformed,
        ),
        (
            "enum",
            TYPE_STRING,
            vec![TYPE_ENUM, 2],
            vec![1],
            ErrorKind::Malformed,
        ),
        (
            "set",
            TYPE_STRING,
            vec![TYPE_SET, 2],
            vec![1],
            ErrorKind::Malformed,
        ),
        (
            "json",
            TYPE_JSON,
            vec![4],
            cat(&[&le(1, 4), &[0x77]]),
            ErrorKind::Malformed,
        ),
        (
            "json short",
            TYPE_JSON,
            vec![4],
            le(5, 4),
            ErrorKind::Malformed,
        ),
    ] {
        assert_eq!(
            kind(decode_value(&mut d, typ, &meta, &data, None)),
            Some(want),
            "{name}"
        );
    }
    assert_eq!(fraction(5, 9), "");
    assert_eq!(read_frac(&mut Rd::new(&[1]), 4), 0);
    assert_eq!(read_frac(&mut Rd::new(&[1]), 6), 0);
    assert_eq!(read_frac(&mut Rd::new(&[]), 0), 0);
    assert_eq!(
        kind(decode_decimal(&mut Rd::new(&[1]), 10, 20)),
        Some(ErrorKind::Malformed)
    );
}

#[test]
fn reader() {
    let file = cat(&[
        &MAGIC,
        &fde("8.0.40", 19, &post_headers(), CHECKSUM_CRC32),
        &event(EventType::XID, &le(1, 8), true),
    ]);
    let mut r = Reader::new(&file[..]).unwrap();
    for _ in 0..2 {
        assert!(r.next_event().unwrap().is_some());
    }
    assert_eq!(r.position(), file.len() as u64);
    assert!(r.next_event().unwrap().is_none());
    assert!(Reader::new(&[1u8, 2][..]).is_err(), "short magic");
    assert_eq!(
        kind(Reader::new(&[1u8, 2, 3, 4][..])),
        Some(ErrorKind::Malformed)
    );
    let eof = ErrorKind::Io(std::io::ErrorKind::UnexpectedEof);
    let big = event(EventType::USER_VAR, &vec![0u8; 2 << 20], true);
    let claims_more = cat(&[
        &event(EventType::XID, &le(1, 8), false)[..9],
        &le(60 << 20, 4),
        &[0; 100],
    ]);
    for (name, b, want) in [
        ("truncated header", cat(&[&MAGIC, &[1, 2, 3]]), eof),
        (
            "truncated event",
            cat(&[&MAGIC, &event(EventType::XID, &le(1, 8), true)[..25]]),
            eof,
        ),
        (
            "small",
            cat(&[&MAGIC, &[0; HEADER_SIZE]]),
            ErrorKind::Malformed,
        ),
        (
            "decode",
            cat(&[&MAGIC, &event(EventType::XID, &le(1, 2), false)]),
            ErrorKind::Malformed,
        ),
        ("large", cat(&[&MAGIC, &big]), ErrorKind::TooLarge),
        ("claims more", cat(&[&MAGIC, &claims_more]), eof),
        (
            "encrypted",
            cat(&[
                &MAGIC,
                &event(EventType::MARIA_START_ENCRYPTION, &[1], false),
            ]),
            ErrorKind::Unsupported,
        ),
    ] {
        let mut r = Reader::new(&b[..]).unwrap();
        if name == "large" {
            r.decoder.max_event_size = 1 << 20;
        }
        assert_eq!(kind(r.next_event()), Some(want), "{name}");
    }
    // A large event, then a small one: the buffer is let go.
    let b = cat(&[&MAGIC, &big, &event(EventType::XID, &le(1, 8), false)]);
    let mut r = Reader::new(&b[..]).unwrap();
    r.decoder.set_checksum(true);
    r.next_event().unwrap().unwrap();
    r.decoder.set_checksum(false);
    r.next_event().unwrap().unwrap();
    assert!(r.buffer_capacity() <= 1 << 20, "{}", r.buffer_capacity());
}

#[test]
fn len_enc() {
    for (b, n, null, bad) in [
        (vec![5], 5, false, false),
        (vec![0xfb], 0, true, false),
        (vec![0xfc, 1, 2], 0x201, false, false),
        (vec![0xfd, 1, 2, 3], 0x30201, false, false),
        (cat(&[&[0xfe], &le(1 << 40, 8)]), 1 << 40, false, false),
        (vec![0xff], 0, false, true),
    ] {
        let mut r = Rd::new(&b);
        assert_eq!(r.len_enc(), (n, null), "{b:x?}");
        assert_eq!(r.bad, bad, "{b:x?}");
    }
    let mut r = Rd::new(&[9, 1]);
    assert!(r.len_enc_bytes().is_empty() && r.bad);
    let mut r = Rd::new(&[1, 2, 3]);
    assert!(r.u56() == 0 && r.bad);
}

/// A value cut short is an error, of the types fit reads without checking too.
#[test]
fn values_cut_short() {
    let mut d = new_decoder();
    for (name, typ, meta, data) in [
        ("bit", TYPE_BIT, vec![5, 1], vec![0x01]),
        ("date", TYPE_DATE, vec![], vec![1, 2]),
        ("year", TYPE_YEAR, vec![], vec![]),
        ("time", TYPE_TIME, vec![], vec![1]),
        ("datetime", TYPE_DATETIME, vec![], vec![1, 2, 3]),
        ("timestamp", TYPE_TIMESTAMP, vec![], vec![1]),
        ("enum of 9 bytes", TYPE_ENUM, vec![TYPE_ENUM, 9], vec![1; 9]),
    ] {
        assert_eq!(
            kind(decode_value(&mut d, typ, &meta, &data, None)),
            Some(ErrorKind::Malformed),
            "{name}"
        );
    }
}

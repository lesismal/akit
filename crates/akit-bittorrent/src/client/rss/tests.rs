//! fit's `bittorrent/rss_test.go`, `rss_parse_test.go` and `rss_edges_test.go`, ported (I159),
//! with the XML reader's own: feeds served by a server of the test's own on loopback, never the
//! internet, each read with a deadline.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use akio_bittorrent::metainfo::{Builder, MetaInfo};
use akit_config::bittorrent::BitTorrentRssRule;

use super::parse::{FeedItem, ItemSource, clip, parse_feed, parse_feed_time, parse_size};
use super::rules::{compile_rules, episode_key};
use super::xml::{Event, Reader, decode};
use super::*;
use crate::client::tests::{ANY, Env, TempDir, admin_server, data, http_req, tmp, wait_for};

// ---- The XML reader ----

fn events(doc: &str) -> Result<Vec<Event<'_>>, String> {
    let mut r = Reader::new(doc);
    let mut out = Vec::new();
    while let Some(e) = r.next().map_err(|e| e.0)? {
        out.push(e);
    }
    Ok(out)
}

fn text(s: &str) -> Event<'_> {
    Event::Text(std::borrow::Cow::Borrowed(s))
}

/// Elements and attributes by their local names; text, CDATA and entities; comments,
/// processing instructions and the doctype skipped; line ends made `\n`.
#[test]
fn xml_reads_what_feeds_hold() {
    let doc = "<?xml version=\"1.0\"?><!DOCTYPE rss [<!ENTITY x \"y\">]><!-- c --><a:rss x:v='1' b=\"&lt;&#65;&#x42;&amp;&quot;&apos;&gt;\"><t>one&nbsp;&copy;&hellip;&mdash;&rsquo;&#233;&bogus;&amp</t><?pi x?><![CDATA[<b>&amp;</b>]]><e/>a\r\nb\rc</a:rss>";
    let ev = events(doc).unwrap();
    assert_eq!(
        ev,
        vec![
            Event::Start("rss", vec![("v", "1".into()), ("b", "<AB&\"'>".into())]),
            Event::Start("t", vec![]),
            text("one\u{a0}\u{a9}\u{2026}\u{2014}\u{2019}\u{e9}&bogus;&amp"),
            Event::End("t"),
            text("<b>&amp;</b>"),
            Event::Start("e", vec![]),
            Event::End("e"),
            text("a\nb\nc"),
            Event::End("rss"),
        ]
    );
}

/// Go's non-strict reading: an attribute without a value or one not quoted; an end tag closing
/// the elements left open inside it.
#[test]
fn xml_non_strict() {
    let ev = events("<a checked x=1 y=two/><b><br><i>x</b>").unwrap();
    assert_eq!(
        ev,
        vec![
            Event::Start(
                "a",
                vec![
                    ("checked", "checked".into()),
                    ("x", "1".into()),
                    ("y", "two".into())
                ]
            ),
            Event::End("a"),
            Event::Start("b", vec![]),
            Event::Start("br", vec![]),
            Event::Start("i", vec![]),
            text("x"),
            Event::End("i"),
            Event::End("br"),
            Event::End("b"),
        ]
    );
}

/// What does not read: cut short, a bad end tag or one closing nothing, a bad name, `<` in an
/// attribute, characters XML does not allow, too deep, too many attributes.
#[test]
fn xml_refuses_malformed_input() {
    let deep = "<a>".repeat(xml::MAX_DEPTH + 1);
    let many = format!(
        "<a {}/>",
        (0..=xml::MAX_ATTRS)
            .map(|i| format!("x{i}=\"1\""))
            .collect::<Vec<_>>()
            .join(" ")
    );
    for (doc, want) in [
        ("<a><b>", "unexpected EOF"),
        ("<a", "unexpected EOF"),
        ("<a x=\"1", "unexpected EOF"),
        ("<a><!-- x", "unexpected EOF"),
        ("<a><![CDATA[x", "unexpected EOF"),
        ("<a></a b>", "invalid characters between </a and >"),
        ("<a></b>", "unexpected end element </b>"),
        ("</a>", "unexpected end element"),
        ("<1a/>", "expected element name"),
        ("<a x=\"<\"/>", "unescaped <"),
        ("<a>\u{1}</a>", "illegal character code U+0001"),
        ("<a x=>", "unquoted or missing attribute value"),
        (deep.as_str(), "nested more than"),
        (many.as_str(), "attributes"),
    ] {
        match events(doc) {
            Err(e) => assert!(e.contains(want), "{doc:.40}: {e}, want {want}"),
            Ok(ev) => panic!("{doc:.40}: read {ev:?}"),
        }
    }
    // Entities that are not, kept as written; a number past Unicode too.
    assert_eq!(
        events("<a>&#xZZ; &#; &#1114112; &#x41</a>").unwrap()[1],
        text("&#xZZ; &#; &#1114112; &#x41")
    );
}

/// fit's `TestCharsetReader`: UTF-8 and ASCII as they are, ISO-8859-1 decoded, the others
/// refused; invalid UTF-8 refused.
#[test]
fn xml_charsets() {
    for decl in ["", "UTF-8", "us-ascii", " ascii ", "utf8"] {
        let doc = format!("<?xml version=\"1.0\" encoding=\"{decl}\"?><a>abc</a>");
        assert!(decode(doc.as_bytes()).is_ok(), "{decl}");
    }
    let latin = b"<?xml version='1.0' encoding='Latin1'?><a>caf\xe9</a>";
    assert!(decode(latin).unwrap().contains("caf\u{e9}"));
    let e = decode(b"<?xml version=\"1.0\" encoding=\"shift_jis\"?><a/>").unwrap_err();
    assert!(e.0.contains("shift_jis"), "{e}");
    assert!(decode(b"<a>caf\xe9</a>").unwrap_err().0.contains("UTF-8"));
    // A BOM is left out.
    assert_eq!(decode(b"\xef\xbb\xbf<a/>").unwrap(), "<a/>");
}

/// No input panics the reader: every prefix of a feed, and bytes flipped in it.
#[test]
fn xml_never_panics() {
    let doc = feed_doc(&[
        item_xml("1", "Show S01E01 &amp; more", MAGNET, "", 7),
        "<item><title><![CDATA[x]]></title><link href='http://a/b' rel=enclosure length=5/></item>"
            .into(),
    ]);
    let b = doc.as_bytes();
    for n in 0..b.len() {
        let _ = parse_feed(&b[..n], 10);
        let mut m = b.to_vec();
        m[n] ^= 0x20;
        let _ = parse_feed(&m, 10);
        m[n] = b'<';
        let _ = parse_feed(&m, 10);
    }
}

// ---- Reading a feed (fit's rss_parse_test.go) ----

const MAGNET: &str = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";

/// fit's `TestParseRSS`.
#[test]
fn parse_rss() {
    let hash = "ab".repeat(20);
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:torrent="http://xmlns.ezrss.it/0.1/" xmlns:nyaa="https://nyaa.si/xmlns/nyaa">
<channel><title>Shows &amp; more</title><link>https://example.com/</link>
<item><title>Show S01E02 1080p</title><guid isPermaLink="false">g-1</guid>
  <torrent><magnetURI><![CDATA[magnet:?xt=urn:btih:{hash}&dn=a]]></magnetURI><contentLength>1048576</contentLength></torrent>
  <pubDate>Mon, 09 Nov 2026 10:00:00 +0000</pubDate></item>
<item><title>Film&nbsp;2026</title><link>https://example.com/film</link>
  <enclosure url="https://example.com/film.torrent" length="2048" type="application/x-bittorrent"/></item>
<item><title>Flat</title><guid>g-3</guid><torrent:magnetURI>magnet:?xt=urn:btih:{hash}</torrent:magnetURI><nyaa:size>1.5 GiB</nyaa:size></item>
<item><title>Linked</title><link>magnet:?xt=urn:btih:{hash}</link></item>
<item><title>Hash only</title><guid>g-5</guid><nyaa:infoHash>{}</nyaa:infoHash></item>
<item><title>Page only</title><guid>g-6</guid><link>https://example.com/page</link></item>
<item><description>nothing</description></item>
</channel></rss>"#,
        hash.to_uppercase()
    );
    let f = parse_feed(doc.as_bytes(), 100).unwrap();
    assert_eq!(f.title, "Shows & more");
    assert!(!f.truncated);
    assert_eq!(f.items.len(), 6, "{:?}", f.items);
    let it = &f.items;
    assert!(it[0].key == "g-1" && !it[0].magnet.is_empty() && it[0].size == 1 << 20);
    assert_eq!(it[0].published, Some(1_794_218_400));
    assert_eq!(
        (
            it[1].key.as_str(),
            it[1].title.as_str(),
            it[1].torrent_url.as_str(),
            it[1].size,
            it[1].magnet.as_str()
        ),
        (
            "https://example.com/film",
            "Film\u{a0}2026",
            "https://example.com/film.torrent",
            2048,
            ""
        )
    );
    assert_eq!(
        it[1].source(),
        Some(ItemSource::Url("https://example.com/film.torrent"))
    );
    assert!(!it[2].magnet.is_empty() && it[2].size == 3 << 29);
    assert!(!it[3].magnet.is_empty() && it[3].link.is_empty() && it[3].key == it[3].magnet);
    assert_eq!(
        it[4].magnet,
        format!("magnet:?xt=urn:btih:{hash}&dn=Hash+only")
    );
    assert_eq!(
        it[5].source(),
        Some(ItemSource::Url("https://example.com/page"))
    );
}

/// fit's `TestParseAtom`.
#[test]
fn parse_atom() {
    let doc = format!(
        r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Atom feed</title>
<entry><title>A S02E03</title><id>urn:a</id><updated>2026-11-09T10:00:00Z</updated>
  <link rel="alternate" href="https://example.com/a"/>
  <link rel="enclosure" href="https://example.com/a.torrent" length="777" type="application/x-bittorrent"/></entry>
<entry><title>B</title><id>urn:b</id><link href="magnet:?xt=urn:btih:{}"/></entry>
<entry><title>C</title><link href="https://example.com/c"/></entry>
</feed>"#,
        "cd".repeat(20)
    );
    let f = parse_feed(doc.as_bytes(), 100).unwrap();
    assert_eq!((f.title.as_str(), f.items.len()), ("Atom feed", 3));
    let (a, b, c) = (&f.items[0], &f.items[1], &f.items[2]);
    assert_eq!(
        (
            a.key.as_str(),
            a.torrent_url.as_str(),
            a.link.as_str(),
            a.size
        ),
        (
            "urn:a",
            "https://example.com/a.torrent",
            "https://example.com/a",
            777
        )
    );
    assert!(a.published.is_some());
    assert!(!b.magnet.is_empty() && b.key == "urn:b");
    assert!(c.key == "https://example.com/c" && c.link == "https://example.com/c");
}

/// fit's `TestParseBounds`.
#[test]
fn parse_bounds() {
    let mut b = String::from("<rss><channel>");
    for i in 0..10 {
        b.push_str(&format!("<item><title>t{i}</title><guid>{i}</guid></item>"));
    }
    let long = "é".repeat(parse::MAX_TITLE);
    b.push_str(&format!(
        "<item><title>{long}</title><guid>{}</guid><link>https://x/{}</link></item>",
        "k".repeat(parse::MAX_KEY + 1),
        "u".repeat(parse::MAX_URL)
    ));
    b.push_str("</channel></rss>");
    let f = parse_feed(b.as_bytes(), 3).unwrap();
    assert!(f.items.len() == 3 && f.truncated && f.items[2].title == "t2");
    let f = parse_feed(b.as_bytes(), 100).unwrap();
    assert_eq!(f.items.len(), 11);
    let last = &f.items[10];
    assert!(last.title.len() <= parse::MAX_TITLE && long.starts_with(&last.title));
    assert!(last.link.is_empty() && last.key.starts_with("sha256:"));

    let rdf = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns="http://purl.org/rss/1.0/">
<channel><title>R</title></channel><item><title>r1</title><link>https://example.com/r1.torrent</link></item></rdf:RDF>"#;
    let f = parse_feed(rdf.as_bytes(), 10).unwrap();
    assert!(f.items.len() == 1 && !f.items[0].link.is_empty());
    let mut latin =
        b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><rss><channel><item><title>caf".to_vec();
    latin.push(0xe9);
    latin.extend_from_slice(b"</title><guid>1</guid></item></channel></rss>");
    assert_eq!(parse_feed(&latin, 10).unwrap().items[0].title, "caf\u{e9}");
}

/// fit's `TestParseErrors` and `TestParseFeedBroken`.
#[test]
fn parse_errors() {
    for doc in [
        "",
        "just text",
        "<html><body>no</body></html>",
        "<rss><channel><item><title>a</title><guid>1</guid></item><item><title>b",
        r#"<?xml version="1.0" encoding="KOI8-R"?><rss><channel></channel></rss>"#,
        "<rss><channel><item><title>a</ti tle></item></channel></rss>",
    ] {
        let e = parse_feed(doc.as_bytes(), 10).unwrap_err();
        assert!(e.contains("the feed could not be read"), "{doc}: {e}");
    }
    for doc in [
        "<rss><channel><item><guid>1</guid></item><item><guid>2</guid>",
        "<rss><channel><title>cut",
    ] {
        assert!(parse_feed(doc.as_bytes(), 1).is_err(), "{doc}");
    }
    // A feed declared ASCII reads.
    let f = parse_feed(
        br#"<?xml version="1.0" encoding="US-ASCII"?><rss><channel><title>T</title><item><guid>1</guid></item></channel></rss>"#,
        10,
    )
    .unwrap();
    assert!(f.title == "T" && f.items.len() == 1);
}

/// fit's `TestParseItemSources`.
#[test]
fn parse_item_sources() {
    let long = format!("http://example.com/{}", "a".repeat(parse::MAX_URL));
    let doc = format!(
        "<rss><channel>\
         <item><title>enc</title><guid>1</guid><enclosure url=\"{MAGNET}\"/></item>\
         <item><title>long</title><guid>2</guid><enclosure url=\"{long}\" length=\"5\"/><link>{long}</link></item>\
         <item><title>only a title</title></item>\
         <item><description>nothing</description></item>\
         <item><title>sized</title><guid>3</guid><size>2 MiB</size><enclosure url=\"http://example.com/a.torrent\" length=\"7\"/></item>\
         <item><title>enc length</title><guid>4</guid><enclosure url=\"http://example.com/b.torrent\" length=\"7\"/></item>\
         </channel></rss>"
    );
    let f = parse_feed(doc.as_bytes(), 10).unwrap();
    assert_eq!(f.items.len(), 5, "{:?}", f.items);
    assert!(f.items[0].magnet == MAGNET && f.items[0].torrent_url.is_empty());
    let l = &f.items[1];
    assert!(l.torrent_url.is_empty() && l.link.is_empty() && l.size == 5);
    assert_eq!(l.source(), None);
    assert_eq!(f.items[2].key, "title:only a title");
    assert_eq!(f.items[3].size, 2 << 20);
    assert!(f.items[4].size == 7 && f.items[4].torrent_url == "http://example.com/b.torrent");
}

/// fit's `TestParseSizeUnits`.
#[test]
fn sizes() {
    for (s, want) in [
        ("", 0),
        ("  ", 0),
        ("1234", 1234),
        ("2 KB", 2 << 10),
        ("2k", 2 << 10),
        ("1.5 GiB", 3 << 29),
        ("700 MB", 700 << 20),
        ("3 TiB", 3 << 40),
        ("5 PB", 0),
        ("abc", 0),
        ("1.2.3 MB", 0),
        ("0 MB", 0),
        ("9e9 TiB", 0),
        ("9000000000 TiB", 0),
    ] {
        assert_eq!(parse_size(s), want, "{s:?}");
    }
}

/// fit's `TestParseFeedTimeLayouts`.
#[test]
fn feed_times() {
    let want = 1_794_227_400; // 2026-11-09T12:30:00Z
    for s in [
        "2026-11-09T12:30:00Z",
        "2026-11-09T14:30:00.123+02:00",
        "Mon, 09 Nov 2026 12:30:00 +0000",
        "Mon, 9 Nov 2026 12:30:00 +0000",
        "Mon, 09 Nov 2026 12:30:00 GMT",
        "9 Nov 2026 12:30:00 +0000",
        "09 Nov 26 12:30 +0000",
        "2026-11-09T12:30:00",
    ] {
        assert_eq!(parse_feed_time(s), Some(want), "{s}");
    }
    assert_eq!(parse_feed_time("2026-11-09"), Some(1_794_182_400));
    for s in [
        "",
        "yesterday",
        "13/40/2026",
        "2026-02-30",
        "Xyz, 09 Nov 2026 12:30:00 +0000",
    ] {
        assert_eq!(parse_feed_time(s), None, "{s}");
    }
    assert_eq!(fmt_ms(1_794_227_400_120), "2026-11-09T12:30:00.12Z");
    assert_eq!(fmt_ms(1_794_227_400_000), "2026-11-09T12:30:00Z");
    assert_eq!(
        parse::rfc3339_ms("2026-11-09T12:30:00.12345678Z"),
        Some(1_794_227_400_123)
    );
}

/// fit's `TestClipRune`.
#[test]
fn clips_on_a_boundary() {
    assert_eq!(clip("héllo", 2), "h");
    assert_eq!(clip("héllo", 3), "hé");
    assert_eq!(clip("abc", 10), "abc");
}

/// fit's `TestEpisodeKey`.
#[test]
fn episode_keys() {
    for (title, want) in [
        ("Show Name S01E02 1080p WEB", "show name|s01e02"),
        ("Show.Name.S01E02.720p.HDTV", "show name|s01e02"),
        ("[Group] Show Name - S1E2 [1080p]", "show name|s01e02"),
        ("Show Name S01E02E03 1080p", "show name|s01e02-e03"),
        ("Show Name S01E02-E03", "show name|s01e02-e03"),
        ("Show Name S01E02-1080p", "show name|s01e02"),
        ("Show Name 1x02 HDTV", "show name|s01e02"),
        ("Daily Show 2026.11.09 Guest 720p", "daily show|2026-11-09"),
        ("Daily Show 2026-11-09", "daily show|2026-11-09"),
        (
            "(Grp)【Raws】Another Show S10E100 x265",
            "another show|s10e100",
        ),
        ("Film 2026 1080p", ""),
        ("Show Name Season 1 Complete", ""),
    ] {
        let got = episode_key(title);
        if want.is_empty() {
            assert_eq!(got, None, "{title}");
        } else {
            assert_eq!(got.as_deref(), Some(want), "{title}");
        }
    }
}

/// fit's `TestRuleMatches` and `TestCompileRulesBadPattern`.
#[test]
fn rules_match() {
    let rule = |name: &str| BitTorrentRssRule {
        name: name.into(),
        ..BitTorrentRssRule::default()
    };
    let rules = compile_rules(&[
        BitTorrentRssRule {
            patterns: vec!["*show name*1080p*".into()],
            exclude: vec!["*hevc*".into()],
            min_size: 100,
            max_size: 1000,
            ..rule("glob")
        },
        BitTorrentRssRule {
            feeds: vec!["b".into()],
            patterns: vec![r"re:S0[1-3]E\d+".into()],
            ..rule("re")
        },
        rule("all"),
    ])
    .unwrap();
    let (glob, re, all) = (&rules[0], &rules[1], &rules[2]);
    let it = |t: &str, size: i64| FeedItem {
        title: t.into(),
        size,
        ..FeedItem::default()
    };
    for (r, feed, item, want) in [
        (glob, "a", it("Show Name S01E01 1080p", 0), true),
        (glob, "a", it("SHOW NAME S01E01 1080P", 500), true),
        (glob, "a", it("Show Name S01E01 720p", 0), false),
        (glob, "a", it("Show Name S01E01 1080p HEVC", 0), false),
        (glob, "a", it("Show Name S01E01 1080p", 99), false),
        (glob, "a", it("Show Name S01E01 1080p", 1001), false),
        (glob, "a", it("Other Show Name 1080p", 0), true),
        (re, "b", it("x s02e10 y", 0), true),
        (re, "a", it("x s02e10 y", 0), false),
        (re, "b", it("x s04e10 y", 0), false),
        (all, "z", it("anything", 0), true),
    ] {
        assert_eq!(
            r.matches(feed, &item),
            want,
            "{} {feed} {}",
            r.name,
            item.title
        );
    }
    let e = compile_rules(&[BitTorrentRssRule {
        exclude: vec!["re:(".into()],
        ..rule("bad")
    }])
    .unwrap_err();
    assert!(e.contains("rss rule bad"), "{e}");
}

/// fit's `TestRSSStateLaterVersion`, a state that does not read, and fit's `rss.json` read and
/// written back alike.
#[test]
fn state_files() {
    let dir = tmp("rss-state");
    std::fs::write(dir.join("rss.json"), r#"{"version": 2}"#).unwrap();
    let (doc, err) = state::load(&dir);
    assert!(err.unwrap().contains("later than"));
    assert!(doc.feeds.is_empty());
    assert!(dir.join("rss.json.bad").exists() && !dir.join("rss.json").exists());

    let fits = r#"{"version":1,"saved":"2026-11-09T12:00:00.123456789Z","feeds":{"f":{"etag":"\"v1\"","enabled":false,"title":"T","last_poll":"2026-11-09T12:00:00Z","last_result":"ok","items":[{"key":"1","title":"one","seen":"2026-11-09T12:00:00.5Z","outcome":"added","rule":"r","torrent":"ab","size":5,"source":"magnet"},{"key":"2","title":"two","seen":"2026-11-09T12:00:01Z","outcome":"failed","error":"x","attempts":2}]}},"rules":{"r":{"episodes":["show|s01e01"],"added":1,"last_added":"2026-11-09T12:00:00Z"}}}"#;
    let doc = state::decode(fits.as_bytes()).unwrap();
    let f = &doc.feeds["f"];
    assert_eq!(
        (f.etag.as_str(), f.enabled, f.items.len(), f.items[0].seen),
        ("\"v1\"", Some(false), 2, 1_794_225_600_500)
    );
    assert_eq!(f.items[1].attempts, 2);
    assert_eq!(doc.rules["r"].episodes, vec!["show|s01e01".to_owned()]);
    let again = state::decode(state::encode(&doc, 0).as_bytes()).unwrap();
    assert_eq!(again, doc);
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSStateNotMovable`: a state that neither reads nor can be moved aside.
#[test]
fn state_not_movable() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp("rss-state-ro");
    std::fs::write(dir.join("rss.json"), "{").unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    // Root may write anyway: nothing to see then.
    let writable = std::fs::write(dir.join("probe"), "x").is_ok();
    let (doc, err) = state::load(&dir);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    if !writable {
        assert!(err.unwrap().contains("nor can it be moved aside"));
        assert!(doc.feeds.is_empty());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestPlainURLBad`, and redirects resolved.
#[test]
fn urls() {
    assert!(parse_http_url("http://[::1").is_none());
    assert_eq!(
        parse_http_url("https://user:pw@example.com/rss?passkey=x#f")
            .unwrap()
            .plain(),
        "https://example.com/rss"
    );
    for (base, loc, want) in [
        ("http://h/a/b?q", "/c", "http://h/c"),
        ("http://h/a/b?q", "c", "http://h/a/c"),
        ("http://h", "c", "http://h/c"),
        ("http://h/a/b", "?x", "http://h/a/b?x"),
        ("https://h/a", "//o/p", "https://o/p"),
        ("http://h/a", "ftp://x/feed", "ftp://x/feed"),
        ("http://h/a", "magnet:?xt=x", "magnet:?xt=x"),
    ] {
        assert_eq!(resolve(base, loc), want, "{base} {loc}");
    }
}

// ---- A feed server of the test's own ----

/// What a path answers.
#[derive(Clone)]
enum Answer2 {
    /// A feed, with its ETag (304 when asked with it).
    Feed(String, String),
    /// A body, of this content type.
    Body(&'static str, Vec<u8>),
    /// A status alone.
    Status(u16),
    /// A redirect to a location.
    Redirect(u16, String),
    /// A feed with a Last-Modified.
    Modified(String, String),
    /// No answer until released or the connection is closed.
    Hang,
    /// A head promising more than the body sent, then the connection closed.
    Cut,
}

#[derive(Default)]
struct Served {
    paths: HashMap<String, Answer2>,
    hits: HashMap<String, usize>,
    if_none: HashMap<String, Vec<String>>,
    if_since: HashMap<String, Vec<String>>,
    headers: Vec<Vec<(String, String)>>,
}

struct FeedServer {
    addr: SocketAddr,
    st: Arc<Mutex<Served>>,
    release: Arc<(Mutex<bool>, Condvar)>,
    stop: Arc<AtomicBool>,
    entered: Arc<AtomicBool>,
}

impl FeedServer {
    fn start() -> FeedServer {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let s = FeedServer {
            addr: l.local_addr().unwrap(),
            st: Arc::default(),
            release: Arc::new((Mutex::new(false), Condvar::new())),
            stop: Arc::default(),
            entered: Arc::default(),
        };
        let (st, release, stop, entered) = (
            Arc::clone(&s.st),
            Arc::clone(&s.release),
            Arc::clone(&s.stop),
            Arc::clone(&s.entered),
        );
        std::thread::spawn(move || {
            for c in l.incoming() {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(c) = c else { continue };
                let (st, release, entered) =
                    (Arc::clone(&st), Arc::clone(&release), Arc::clone(&entered));
                std::thread::spawn(move || serve(c, &st, &release, &entered));
            }
        });
        s
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn set(&self, path: &str, a: Answer2) {
        self.st.lock().unwrap().paths.insert(path.into(), a);
    }

    fn feed(&self, path: &str, body: String, etag: &str) {
        self.set(path, Answer2::Feed(body, etag.into()));
    }

    fn hits(&self, path: &str) -> usize {
        self.st.lock().unwrap().hits.get(path).copied().unwrap_or(0)
    }

    fn if_none(&self, path: &str) -> Vec<String> {
        self.st
            .lock()
            .unwrap()
            .if_none
            .get(path)
            .cloned()
            .unwrap_or_default()
    }

    fn release(&self) {
        let (m, c) = &*self.release;
        *m.lock().unwrap() = true;
        c.notify_all();
    }
}

impl Drop for FeedServer {
    fn drop(&mut self) {
        self.release();
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
    }
}

fn serve(
    mut c: TcpStream,
    st: &Mutex<Served>,
    release: &(Mutex<bool>, Condvar),
    entered: &AtomicBool,
) {
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut head = Vec::new();
    let mut b = [0u8; 4096];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match c.read(&mut b) {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&b[..n]),
        }
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut lines = text.split("\r\n");
    let path = lines
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|t| t.split('?').next())
        .unwrap_or("")
        .to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let h = |k: &str| {
        headers
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let answer = {
        let mut s = st.lock().unwrap();
        *s.hits.entry(path.clone()).or_default() += 1;
        s.if_none
            .entry(path.clone())
            .or_default()
            .push(h("if-none-match"));
        s.if_since
            .entry(path.clone())
            .or_default()
            .push(h("if-modified-since"));
        s.headers.push(headers.clone());
        s.paths.get(&path).cloned()
    };
    let resp = |status: &str, extra: &str, body: &[u8]| {
        let mut r = format!(
            "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        r.extend_from_slice(body);
        r
    };
    let out = match answer {
        None => resp("404 Not Found", "", b""),
        Some(Answer2::Feed(body, etag)) => {
            if !etag.is_empty() && h("if-none-match") == etag {
                resp("304 Not Modified", "", b"")
            } else {
                let e = if etag.is_empty() {
                    String::new()
                } else {
                    format!("ETag: {etag}\r\n")
                };
                resp(
                    "200 OK",
                    &format!("{e}Content-Type: application/rss+xml\r\n"),
                    body.as_bytes(),
                )
            }
        }
        Some(Answer2::Modified(body, lm)) => resp(
            "200 OK",
            &format!("Last-Modified: {lm}\r\n"),
            body.as_bytes(),
        ),
        Some(Answer2::Body(ct, body)) => resp("200 OK", &format!("Content-Type: {ct}\r\n"), &body),
        Some(Answer2::Status(s)) => resp(&format!("{s} X"), "", b""),
        Some(Answer2::Redirect(s, to)) => {
            resp(&format!("{s} X"), &format!("Location: {to}\r\n"), b"")
        }
        Some(Answer2::Hang) => {
            entered.store(true, Ordering::Relaxed);
            let (m, cv) = release;
            let g = m.lock().unwrap();
            let _ = cv.wait_timeout_while(g, Duration::from_secs(30), |r| !*r);
            return;
        }
        Some(Answer2::Cut) => {
            let _ = c.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n<rss><channel><item><title>a</title>",
            );
            return;
        }
    };
    let _ = c.write_all(&out);
}

fn item_xml(guid: &str, title: &str, magnet: &str, enclosure: &str, size: i64) -> String {
    let mut s = format!("<item><title>{title}</title><guid>{guid}</guid>");
    if !magnet.is_empty() {
        s.push_str(&format!(
            "<torrent xmlns=\"http://xmlns.ezrss.it/0.1/\"><magnetURI><![CDATA[{magnet}]]></magnetURI>"
        ));
        if size > 0 {
            s.push_str(&format!("<contentLength>{size}</contentLength>"));
        }
        s.push_str("</torrent>");
    }
    if !enclosure.is_empty() {
        s.push_str(&format!(
            "<enclosure url=\"{enclosure}\" length=\"{size}\" type=\"application/x-bittorrent\"/>"
        ));
    }
    s + "</item>"
}

fn feed_doc(items: &[String]) -> String {
    format!(
        "<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>Test feed</title>{}</channel></rss>",
        items.concat()
    )
}

/// A torrent of its own data.
fn torrent(name: &str, seed: u32) -> MetaInfo {
    let mi = Builder::new(name)
        .piece_length(16 * 1024)
        .build_bytes(&data(40_000 + seed as usize * 4096, seed))
        .unwrap();
    MetaInfo::parse(&mi.to_bytes()).unwrap()
}

fn magnet(mi: &MetaInfo) -> String {
    mi.magnet().to_string()
}

/// A role whose RSS is `rss`, with `extra` members, its feeds' interval checks every 10 ms; the
/// directory it runs in first, so that a test's `let (dir, env)` drops the role before it.
fn role(name: &str, rss: &str, extra: &str) -> (TempDir, Env) {
    let dir = tmp(name);
    let env = Env::start(&dir, ANY, &format!("{extra}, \"rss\": {rss}"));
    (dir, env)
}

fn items_of(api: &ClientApi, feed: &str) -> HashMap<String, RssItem> {
    let (list, _) = api.rss_items(feed, "", 1000).unwrap();
    list.into_iter().map(|it| (it.key.clone(), it)).collect()
}

fn metrics(env: &Env) -> String {
    let mut out = Vec::new();
    akit_roles::host::write_meters(&env.roles.meters(), &mut out);
    String::from_utf8(out).unwrap()
}

// ---- The role's RSS (fit's rss_test.go and rss_edges_test.go) ----

/// fit's `TestRSSPoll`: a magnet item and a .torrent enclosure added in the rule's category, an
/// item no rule picks, a second quality of an episode left out, an item past the size bound;
/// the events, the metrics, and a 304 at the next poll.
#[test]
fn rss_poll() {
    let (ta, tb, tc) = (
        torrent("ra.bin", 1),
        torrent("rb.bin", 2),
        torrent("rc.bin", 3),
    );
    let fs = FeedServer::start();
    fs.set(
        "/b.torrent",
        Answer2::Body("application/x-bittorrent", tb.to_bytes()),
    );
    fs.feed(
        "/feed",
        feed_doc(&[
            item_xml("1", "Show S01E01 1080p", &magnet(&ta), "", 1000),
            item_xml("2", "Show S01E01 720p", &magnet(&tc), "", 1000),
            item_xml("3", "Film 2026 1080p", "", &fs.url("/b.torrent"), 2000),
            item_xml("4", "Unwanted thing", &magnet(&tc), "", 1000),
            item_xml("5", "Huge Show S01E02 1080p", &magnet(&tc), "", 1 << 40),
        ]),
        "\"v1\"",
    );
    let rss = format!(
        r#"{{"feeds": [{{"name": "f", "url": "{}", "enabled": false, "headers": {{"Cookie": "a=b"}},
            "headers_env": {{"X-Feed-Auth": "PATH", "X-None": "AKIT_TEST_RSS_NOT_SET"}}}}],
        "rules": [{{"name": "shows", "patterns": ["*S01E*", "*Huge*"], "episodes": true, "category": "tv", "max_size": 1000000}},
                  {{"name": "films", "patterns": ["re:film \\d{{4}}"], "paused": true}}]}}"#,
        fs.url("/feed")
    );
    let (dir, env) = role("rss-poll", &rss, r#", "categories": [{"name": "tv"}]"#);
    let api = env.api();

    let res = api.poll_feed("f").unwrap();
    assert_eq!(
        (
            res.result.as_str(),
            res.items,
            res.new,
            res.added,
            res.failed,
            res.deferred,
            res.status
        ),
        (RESULT_OK, 5, 5, 2, 0, 0, 200),
        "{res:?}"
    );
    let items = items_of(&api, "f");
    for (k, o) in [
        ("1", ADDED),
        ("2", DUPLICATE),
        ("3", ADDED),
        ("4", UNMATCHED),
        ("5", UNMATCHED),
    ] {
        assert_eq!(items[k].outcome, o, "item {k}: {:?}", items[k]);
    }
    assert!(items["1"].rule == "shows" && items["1"].source == "magnet");
    assert!(items["3"].source == "url" && items["3"].rule == "films");
    assert_eq!(items["1"].torrent, ta.info_hash.to_hex());
    let a = api.get(&ta.info_hash.to_hex()).unwrap();
    let b = api.get(&tb.info_hash.to_hex()).unwrap();
    assert_eq!(api.list().unwrap().len(), 2);
    assert!(a.category == "tv" && b.category.is_empty() && b.paused);
    let ev = api
        .0
        .events
        .kept()
        .into_iter()
        .find(|e| e.kind == events::RSS_ADDED)
        .unwrap();
    assert!(
        ev.feed == "f" && !ev.torrent.is_empty() && !ev.rule.is_empty() && !ev.title.is_empty()
    );
    assert!(ev.json().contains(r#""feed":"f""#));
    let h = fs.st.lock().unwrap().headers[0].clone();
    let hv = |k: &str| h.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    assert_eq!(hv("cookie").as_deref(), Some("a=b"));
    assert_eq!(hv("x-feed-auth"), std::env::var("PATH").ok());
    assert_eq!(hv("x-none"), None);
    assert!(hv("accept").unwrap().contains("rss+xml"));

    let st = api.rss();
    assert!(st.configured && st.feeds.len() == 1 && st.rules.len() == 2);
    let f = &st.feeds[0];
    assert_eq!(
        (
            f.title.as_str(),
            f.enabled,
            f.seen,
            f.added,
            f.polls,
            f.last_result.as_str(),
            f.url.clone()
        ),
        ("Test feed", false, 5, 2, 1, RESULT_OK, fs.url("/feed"))
    );
    assert!(f.last.is_some() && f.next_poll.is_none());
    let rl = &st.rules[0];
    assert_eq!(
        (
            rl.name.as_str(),
            rl.added,
            rl.episodes_seen,
            rl.category.as_str()
        ),
        ("shows", 1, 1, "tv")
    );

    // Unchanged: 304, nothing new.
    let res = api.poll_feed("f").unwrap();
    assert_eq!(
        (res.result.as_str(), res.status),
        (RESULT_NOT_MODIFIED, 304)
    );
    assert_eq!(
        fs.if_none("/feed"),
        vec![String::new(), "\"v1\"".to_owned()]
    );
    // Changed: a new episode, and the old ones not again.
    fs.feed(
        "/feed",
        feed_doc(&[
            item_xml("6", "Show S01E02 1080p", &magnet(&tc), "", 1000),
            item_xml("1", "Show S01E01 1080p", &magnet(&ta), "", 1000),
        ]),
        "\"v2\"",
    );
    let res = api.poll_feed("f").unwrap();
    assert_eq!((res.result.as_str(), res.new, res.added), (RESULT_OK, 1, 1));
    let m = metrics(&env);
    for want in [
        r#"akit_bittorrent_rss_polls_total{feed="f",result="ok"} 2"#,
        r#"akit_bittorrent_rss_polls_total{feed="f",result="not_modified"} 1"#,
        r#"akit_bittorrent_rss_items_added_total{feed="f"} 3"#,
    ] {
        assert!(m.contains(want), "{want}:\n{m}");
    }
    assert_eq!(api.poll_feed("nope"), Err(RssError::NoFeed));
    let (list, total) = api.rss_items("", ADDED, 2).unwrap();
    assert!(total == 3 && list.len() == 2 && list[0].feed == "f");
    assert_eq!(api.rss_items("nope", "", 0), Err(RssError::NoFeed));
    drop(env);
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSMaxPerPoll`: at most max_per_poll torrents a poll, the rest left for the next,
/// whose request is not conditional; max_torrents leaves an item for later.
#[test]
fn rss_max_per_poll() {
    let fs = FeedServer::start();
    let items: Vec<String> = (0..5)
        .map(|i| {
            let t = torrent(&format!("m{i}.bin"), 10 + i);
            item_xml(&i.to_string(), &format!("Item {i}"), &magnet(&t), "", 0)
        })
        .collect();
    fs.feed("/feed", feed_doc(&items), "\"e\"");
    let rss = format!(
        r#"{{"feeds": [{{"name": "f", "url": "{}", "enabled": false}}], "rules": [{{"name": "all", "max_per_poll": 2}}]}}"#,
        fs.url("/feed")
    );
    let (dir, env) = role("rss-per-poll", &rss, r#", "limits": {"max_torrents": 4}"#);
    let api = env.api();
    let res = api.poll_feed("f").unwrap();
    assert_eq!((res.added, res.deferred), (2, 3), "{res:?}");
    let res = api.poll_feed("f").unwrap();
    assert_eq!((res.added, res.deferred, res.new), (2, 1, 3), "{res:?}");
    // max_torrents (4) reached: the last waits.
    let res = api.poll_feed("f").unwrap();
    assert_eq!((res.added, res.deferred), (0, 1), "{res:?}");
    assert!(res.error.contains("max_torrents"), "{res:?}");
    assert!(fs.if_none("/feed").iter().all(String::is_empty));
    assert_eq!(api.list().unwrap().len(), 4);
    assert_eq!(items_of(&api, "f").len(), 4);
    drop(env);
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSHistory`: what was seen, the episodes, the toggles kept across a restart, the
/// oldest items forgotten past history_size; a state that does not read moved aside.
#[test]
fn rss_history() {
    let fs = FeedServer::start();
    let ta = torrent("h.bin", 20);
    let mut items = vec![item_xml("ep", "Show S02E05 1080p", &magnet(&ta), "", 0)];
    for i in 0..4 {
        items.push(item_xml(&format!("x{i}"), &format!("Other {i}"), "", "", 0));
    }
    fs.feed("/feed", feed_doc(&items), "");
    let rss = format!(
        r#"{{"history_size": 5, "feeds": [{{"name": "f", "url": "{}", "enabled": false, "max_items": 5}}],
        "rules": [{{"name": "shows", "patterns": ["show*"], "episodes": true}}]}}"#,
        fs.url("/feed")
    );
    let (dir, env) = role("rss-history", &rss, "");
    let api = env.api();
    let res = api.poll_feed("f").unwrap();
    assert_eq!((res.added, res.new), (1, 5), "{res:?}");
    api.set_rule_enabled("shows", Some(false)).unwrap();
    api.set_feed_enabled("f", Some(false)).unwrap();
    assert_eq!(
        api.set_rule_enabled("nope", Some(false)),
        Err(RssError::NoRule)
    );
    assert_eq!(api.set_feed_enabled("nope", None), Err(RssError::NoFeed));
    drop(env);
    let state_file = dir.join("data").join("rss.json");
    assert!(state_file.exists());

    // Another quality of the episode, under another ID, after a restart.
    let tb = torrent("h2.bin", 21);
    let mut more = items.clone();
    more.push(item_xml("ep2", "Show S02E05 720p", &magnet(&tb), "", 0));
    fs.feed("/feed", feed_doc(&more), "");
    let env = Env::start(&dir, ANY, &format!(", \"rss\": {rss}"));
    let api = env.api();
    let st = api.rss();
    let (f, r) = (&st.feeds[0], &st.rules[0]);
    assert!(f.seen == 5 && f.toggled && !f.enabled, "{f:?}");
    assert!(
        r.toggled && !r.enabled && r.episodes_seen == 1 && r.added == 1,
        "{r:?}"
    );
    api.set_rule_enabled("shows", None).unwrap();
    let res = api.poll_feed("f").unwrap();
    // max_items 5: the document's first five, all seen; the sixth past max_items.
    assert!(res.new == 0 && res.truncated, "{res:?}");
    fs.feed(
        "/feed",
        feed_doc(&[item_xml("ep2", "Show S02E05 720p", &magnet(&tb), "", 0)]),
        "",
    );
    let res = api.poll_feed("f").unwrap();
    assert_eq!((res.new, res.added), (1, 0), "{res:?}");
    let got = items_of(&api, "f");
    assert_eq!(got["ep2"].outcome, DUPLICATE);
    assert_eq!(got.len(), 5);
    assert!(
        !got.contains_key("x0"),
        "the oldest item was kept past history_size"
    );
    assert_eq!(api.list().unwrap().len(), 1);
    drop(env);

    // A state that does not read is moved aside.
    std::fs::write(&state_file, "{not json").unwrap();
    let env = Env::start(&dir, ANY, &format!(", \"rss\": {rss}"));
    assert_eq!(env.api().rss().feeds[0].seen, 0);
    let mut bad = state_file.clone().into_os_string();
    bad.push(".bad");
    assert!(Path::new(&bad).exists());
    drop(env);
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSBadFeeds`: a feed past max_feed_bytes, malformed, not a feed, a server error,
/// a redirect loop, one to another scheme, a server that never answers and one that cuts the
/// body each fail their poll; a redirect to the feed is followed.
#[test]
fn rss_bad_feeds() {
    let fs = FeedServer::start();
    fs.feed(
        "/big",
        feed_doc(&vec![item_xml("x", "y", "", "", 0); 400]),
        "",
    );
    fs.feed(
        "/malformed",
        "<rss><channel><item><title>a</title><guid>1</guid></item><item>".into(),
        "",
    );
    fs.feed("/html", "<html><body>login</body></html>".into(), "");
    fs.feed("/ok", feed_doc(&[item_xml("1", "one", "", "", 0)]), "");
    fs.set("/500", Answer2::Status(500));
    fs.set("/loop", Answer2::Redirect(302, "/loop".into()));
    fs.set("/moved", Answer2::Redirect(301, "/ok".into()));
    fs.set("/ftp", Answer2::Redirect(302, "ftp://x/feed".into()));
    fs.set("/slow", Answer2::Hang);
    fs.set("/cut", Answer2::Cut);
    let names = [
        "big",
        "malformed",
        "html",
        "500",
        "loop",
        "moved",
        "ftp",
        "slow",
        "cut",
    ];
    let feeds: Vec<String> = names
        .iter()
        .map(|n| {
            format!(
                r#"{{"name": "{n}", "url": "{}", "enabled": false}}"#,
                fs.url(&format!("/{n}"))
            )
        })
        .collect();
    let rss = format!(
        r#"{{"max_feed_bytes": 4096, "timeout": "300ms", "feeds": [{}]}}"#,
        feeds.join(",")
    );
    let (dir, env) = role("rss-bad", &rss, "");
    let api = env.api();
    for n in names {
        let res = api.poll_feed(n).unwrap();
        if n == "moved" {
            assert!(res.result == RESULT_OK && res.items == 1, "moved: {res:?}");
            continue;
        }
        assert!(
            res.result == RESULT_ERROR && !res.error.is_empty(),
            "{n}: {res:?}"
        );
        if n == "ftp" {
            assert!(res.error.contains("\"ftp:\""), "{res:?}");
        }
        if n == "loop" {
            assert!(res.error.contains("more than 5 redirects"), "{res:?}");
        }
    }
    for f in api.rss().feeds {
        if f.name != "moved" {
            assert!(
                f.errors == 1 && f.last_result == RESULT_ERROR && !f.last_error.is_empty(),
                "{f:?}"
            );
        }
    }
    assert!(
        metrics(&env).contains(r#"akit_bittorrent_rss_polls_total{feed="cut",result="error"} 1"#)
    );
    drop(env);
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSFailedFetch`: an item whose .torrent file cannot be downloaded tried at three
/// polls, then given up; one that is not a torrent fails at once.
#[test]
fn rss_failed_fetch() {
    let fs = FeedServer::start();
    fs.set(
        "/junk.torrent",
        Answer2::Body("application/x-bittorrent", b"not bencoded".to_vec()),
    );
    fs.feed(
        "/feed",
        feed_doc(&[
            item_xml("gone", "Gone", "", &fs.url("/missing.torrent"), 0),
            item_xml("junk", "Junk", "", &fs.url("/junk.torrent"), 0),
        ]),
        "",
    );
    let rss = format!(
        r#"{{"feeds": [{{"name": "f", "url": "{}", "enabled": false}}], "rules": [{{"name": "all"}}]}}"#,
        fs.url("/feed")
    );
    let (dir, env) = role("rss-failed", &rss, "");
    let api = env.api();
    for i in 1..=4u32 {
        let res = api.poll_feed("f").unwrap();
        let got = items_of(&api, "f");
        let gone = &got["gone"];
        assert!(
            gone.outcome == FAILED
                && gone.attempts == i.min(RSS_MAX_ATTEMPTS)
                && gone.error.contains("404"),
            "poll {i}: {gone:?}"
        );
        let junk = &got["junk"];
        assert!(
            junk.outcome == FAILED && junk.attempts == RSS_MAX_ATTEMPTS,
            "poll {i}: {junk:?}"
        );
        match i {
            1 => assert_eq!(res.failed, 2, "{res:?}"),
            2 | 3 => assert_eq!(res.failed, 1, "{res:?}"),
            _ => assert_eq!(res.new, 0, "{res:?}"),
        }
    }
    assert_eq!(fs.hits("/missing.torrent"), RSS_MAX_ATTEMPTS as usize);
    assert_eq!(fs.hits("/junk.torrent"), 1);
    assert!(metrics(&env).contains(r#"akit_bittorrent_rss_items_failed_total{feed="f"} 4"#));
    drop(env);
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSSchedule`: an enabled feed polled at once, then not before its interval has
/// passed on the role's clock; one turned off not polled, and polled again once turned back.
#[test]
fn rss_schedule() {
    let fs = FeedServer::start();
    fs.feed("/feed", feed_doc(&[item_xml("1", "one", "", "", 0)]), "");
    let rss = format!(
        r#"{{"feeds": [{{"name": "f", "url": "{}", "interval": "1m"}}]}}"#,
        fs.url("/feed")
    );
    let (dir, env) = role("rss-schedule", &rss, "");
    let api = env.api();
    let start = 1_794_225_600_000i64;
    let clock = Arc::new(AtomicI64::new(start));
    let c = Arc::clone(&clock);
    api.0.rss.set_clock(
        Duration::from_millis(10),
        Some(Arc::new(move || c.load(Ordering::Relaxed))),
    );
    wait_for("the first poll", 20, || api.rss().feeds[0].polls == 1);
    let f = &api.rss().feeds[0];
    assert_eq!(
        (f.last_poll, f.next_poll, f.enabled),
        (Some(start), Some(start + 60_000), true)
    );
    clock.store(start + 59_000, Ordering::Relaxed);
    // Ten ticks: no poll before the interval.
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(fs.hits("/feed"), 1);
    clock.store(start + 60_000, Ordering::Relaxed);
    wait_for("the second poll", 20, || fs.hits("/feed") == 2);
    api.set_feed_enabled("f", Some(false)).unwrap();
    clock.store(start + 600_000, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(fs.hits("/feed"), 2);
    let f = &api.rss().feeds[0];
    assert!(!f.enabled && f.next_poll.is_none());
    api.set_feed_enabled("f", None).unwrap();
    wait_for("a poll once back on", 20, || fs.hits("/feed") == 3);
    drop(env);
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSPollsBounded`: no poll of the loop's starts while MAX_RSS_POLLS run.
#[test]
fn rss_polls_bounded() {
    let fs = FeedServer::start();
    fs.feed("/a", feed_doc(&[item_xml("1", "one", "", "", 0)]), "");
    let rss = format!(
        r#"{{"feeds": [{{"name": "a", "url": "{}", "enabled": false}}]}}"#,
        fs.url("/a")
    );
    let (dir, env) = role("rss-bounded", &rss, "");
    let api = env.api();
    let r = &api.0.rss;
    r.set_clock(Duration::from_millis(10), None);
    r.st.lock().unwrap().loop_polls = MAX_RSS_POLLS;
    api.set_feed_enabled("a", Some(true)).unwrap();
    r.start_due();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(fs.hits("/a"), 0, "a poll past MAX_RSS_POLLS");
    r.st.lock().unwrap().loop_polls = 0;
    wait_for("the poll once a place frees", 20, || fs.hits("/a") >= 1);
    drop(env);
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSReload` and `TestRSSReloadTrimsAndRemakes`: a reload drops the feeds and rules
/// no longer in the config with what was seen of them, takes new ones in place, forgets the
/// oldest items past a smaller history at once and makes a new HTTP client for a new timeout;
/// a poll being made is refused another.
#[test]
fn rss_reload() {
    let fs = FeedServer::start();
    fs.feed("/a", feed_doc(&[item_xml("1", "one", "", "", 0)]), "");
    fs.feed("/b", feed_doc(&[item_xml("2", "two", "", "", 0)]), "");
    let five: Vec<String> = (0..5)
        .map(|i| item_xml(&i.to_string(), &format!("t{i}"), "", "", 0))
        .collect();
    fs.feed("/c", feed_doc(&five), "");
    fs.set("/slow", Answer2::Hang);
    let feed = |n: &str, extra: &str| {
        format!(
            r#"{{"name": "{n}", "url": "{}", "enabled": false{extra}}}"#,
            fs.url(&format!("/{n}"))
        )
    };
    let rss = format!(
        r#"{{"timeout": "10s", "feeds": [{}, {}, {}], "rules": [{{"name": "r1"}}]}}"#,
        feed("a", ""),
        feed("slow", ""),
        feed("c", "")
    );
    let (dir, mut env) = role("rss-reload", &rss, "");
    let api = env.api();
    assert_eq!(api.poll_feed("a").unwrap().new, 1);
    assert_eq!(api.poll_feed("c").unwrap().new, 5);
    assert!(api.0.rss.has_client());
    let slow = std::thread::spawn({
        let api = api.clone();
        move || api.poll_feed("slow")
    });
    wait_for("the slow poll to start", 20, || {
        fs.entered.load(Ordering::Relaxed)
    });
    assert_eq!(api.poll_feed("slow"), Err(RssError::Busy));
    fs.release();
    let res = slow.join().unwrap().unwrap();
    assert_eq!(res.result, RESULT_ERROR, "{res:?}");

    // A new history and timeout, the feed a gone.
    let rss = format!(
        r#"{{"history_size": 2, "timeout": "20s", "feeds": [{}, {}], "rules": [{{"name": "r2"}}]}}"#,
        feed("b", r#", "max_items": 2"#),
        feed("c", r#", "max_items": 2"#)
    );
    env.apply(ANY, &format!(", \"rss\": {rss}")).unwrap();
    let st = api.rss();
    assert_eq!(
        (
            st.feeds.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            st.rules.len(),
            st.rules[0].name.as_str()
        ),
        (vec!["b", "c"], 1, "r2")
    );
    let c = items_of(&api, "c");
    assert!(
        c.len() == 2 && c.contains_key("3") && c.contains_key("4"),
        "{c:?}"
    );
    assert!(
        !api.0.rss.has_client(),
        "the old client is kept for a new timeout"
    );
    assert_eq!(api.poll_feed("a"), Err(RssError::NoFeed));
    assert_eq!(api.poll_feed("b").unwrap().new, 1);
    drop(env);
    let data = std::fs::read_to_string(dir.join("data/rss.json")).unwrap();
    assert!(
        !data.contains(r#""a":"#) && data.contains(r#""b":"#),
        "{data}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSStopDuringPoll`: stopping the role ends a poll waiting for a server that never
/// answers; later polls are refused.
#[test]
fn rss_stop_during_poll() {
    let fs = FeedServer::start();
    fs.set("/hang", Answer2::Hang);
    let rss = format!(
        r#"{{"timeout": "1h", "feeds": [{{"name": "h", "url": "{}", "enabled": false}}]}}"#,
        fs.url("/hang")
    );
    let (dir, env) = role("rss-stop", &rss, "");
    let api = env.api();
    let poll = std::thread::spawn({
        let api = api.clone();
        move || api.poll_feed("h")
    });
    wait_for("the poll to start", 20, || {
        fs.entered.load(Ordering::Relaxed)
    });
    let started = Instant::now();
    drop(env);
    let res = poll.join().unwrap().unwrap();
    assert!(started.elapsed() < Duration::from_secs(20));
    assert!(
        res.result == RESULT_ERROR && res.error.contains("stopped"),
        "{res:?}"
    );
    assert_eq!(api.poll_feed("h"), Err(RssError::NotRunning));
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSPollEdges`: an item twice in a document counted once; two items of one magnet
/// link, the second held already; the items filtered by feed and outcome; Last-Modified sent
/// back.
#[test]
fn rss_poll_edges() {
    let fs = FeedServer::start();
    fs.feed(
        "/a",
        feed_doc(&[
            item_xml("1", "one", MAGNET, "", 0),
            item_xml("1", "one again", MAGNET, "", 0),
            item_xml("2", "two", MAGNET, "", 0),
        ]),
        "",
    );
    fs.set(
        "/b",
        Answer2::Modified(
            feed_doc(&[item_xml("b1", "bee", "", "", 0)]),
            "Mon, 09 Nov 2026 12:00:00 GMT".into(),
        ),
    );
    fs.set("/err", Answer2::Status(502));
    let rss = format!(
        r#"{{"feeds": [{{"name": "a", "url": "{}", "enabled": false}}, {{"name": "b", "url": "{}", "enabled": false}},
            {{"name": "err", "url": "{}", "enabled": false}}],
        "rules": [{{"name": "all", "feeds": ["a"], "paused": true}}]}}"#,
        fs.url("/a"),
        fs.url("/b"),
        fs.url("/err")
    );
    let (dir, env) = role("rss-edges", &rss, "");
    let api = env.api();
    // One time for every item: those of a feed before another's, by name.
    api.0
        .rss
        .set_clock(Duration::from_secs(1), Some(Arc::new(|| 1_794_225_600_000)));
    let res = api.poll_feed("a").unwrap();
    assert_eq!((res.items, res.new, res.added), (3, 2, 1), "{res:?}");
    let got = items_of(&api, "a");
    assert!(got.len() == 2 && got["1"].outcome == ADDED && got["2"].outcome == EXISTS);
    for _ in 0..2 {
        let res = api.poll_feed("b").unwrap();
        assert!(res.result == RESULT_OK && res.new <= 1, "{res:?}");
    }
    assert_eq!(
        fs.st.lock().unwrap().if_since["/b"],
        vec![String::new(), "Mon, 09 Nov 2026 12:00:00 GMT".to_owned()]
    );
    assert_eq!(api.poll_feed("err").unwrap().result, RESULT_ERROR);
    let (all, n) = api.rss_items("", "", 0).unwrap();
    assert!(
        n == 3 && all.len() == 3 && all[0].feed == "a" && all[2].feed == "b",
        "{all:?}"
    );
    let (b, n) = api.rss_items("b", "", 0).unwrap();
    assert!(n == 1 && b[0].key == "b1");
    let (none, n) = api.rss_items("a", FAILED, 0).unwrap();
    assert!(n == 0 && none.is_empty());
    let (two, n) = api.rss_items("", "", 2).unwrap();
    assert!(n == 3 && two.len() == 2);
    drop(env);
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSStateBounds`: a rule's episodes past MAX_EPISODES kept to the newest; an
/// episode added past them forgets the oldest.
#[test]
fn rss_state_bounds() {
    let fs = FeedServer::start();
    let m = "magnet:?xt=urn:btih:1123456789abcdef0123456789abcdef01234567";
    fs.feed(
        "/a",
        feed_doc(&[item_xml("1", "Show S01E99 1080p", m, "", 0)]),
        "",
    );
    let rss = format!(
        r#"{{"feeds": [{{"name": "a", "url": "{}", "enabled": false}}], "rules": [{{"name": "tv", "episodes": true, "paused": true}}]}}"#,
        fs.url("/a")
    );
    let dir = tmp("rss-bounds");
    std::fs::create_dir_all(dir.join("data")).unwrap();
    let eps: Vec<String> = (0..=MAX_EPISODES)
        .map(|i| format!("other\u{0}{i}"))
        .collect();
    let doc = state::Doc {
        rules: [(
            "tv".to_owned(),
            RuleDoc {
                episodes: eps,
                ..RuleDoc::default()
            },
        )]
        .into(),
        ..state::Doc::default()
    };
    state::save(&dir.join("data"), &doc, 0).unwrap();
    let env = Env::start(&dir, ANY, &format!(", \"rss\": {rss}"));
    let api = env.api();
    assert_eq!(api.rss().rules[0].episodes_seen, MAX_EPISODES);
    assert_eq!(api.poll_feed("a").unwrap().added, 1);
    {
        let g = api.0.rss.st.lock().unwrap();
        let st = &g.rule_sts["tv"];
        assert_eq!(st.doc.episodes.len(), MAX_EPISODES);
        assert_eq!(st.doc.episodes[0], "other\u{0}2");
        assert!(!st.eps.contains("other\u{0}1"));
    }
    drop(env);
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSSaveFails`: a state that cannot be saved is reported, and saved once it can be
/// again.
#[test]
fn rss_save_fails() {
    use std::os::unix::fs::PermissionsExt;
    let rss = r#"{"feeds": [{"name": "a", "url": "http://127.0.0.1:9/a", "enabled": false}]}"#;
    let (dir, env) = role("rss-save", rss, "");
    let api = env.api();
    let data = dir.join("data");
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o500)).unwrap();
    let writable = std::fs::write(data.join("probe"), "x").is_ok();
    api.set_feed_enabled("a", Some(false)).unwrap();
    let st = api.rss();
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();
    if !writable {
        assert!(
            !st.error.is_empty() && !st.feeds[0].enabled && st.feeds[0].toggled,
            "{st:?}"
        );
    }
    assert_eq!(api.set_rule_enabled("nope", None), Err(RssError::NoRule));
    api.set_feed_enabled("a", None).unwrap();
    assert_eq!(api.rss().error, "");
    drop(env);
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `TestRSSWithoutConfig`: a role without rss lists no items, polls no feed, toggles no
/// rule, starts no thread.
#[test]
fn rss_without_config() {
    let dir = tmp("rss-none");
    let env = Env::start(&dir, ANY, "");
    let api = env.api();
    assert_eq!(api.rss_items("", "", 0), Ok((Vec::new(), 0)));
    assert_eq!(api.poll_feed("x"), Err(RssError::NoFeed));
    assert_eq!(api.set_feed_enabled("x", None), Err(RssError::NoFeed));
    assert_eq!(api.set_rule_enabled("x", None), Err(RssError::NoRule));
    let st = api.rss();
    assert!(!st.configured && st.feeds.is_empty());
    // A poll of a feed the config lacks, as the loop would start it.
    let res = api.0.rss.poll("x");
    assert!(res.result == RESULT_ERROR && res.error == RssError::NoFeed.to_string());
    api.0.rss.start_due();
    assert!(api.0.rss.st.lock().unwrap().thread.is_none());
    drop(env);
    assert!(!dir.join("data/rss.json").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's `admin/btrss_test.go`: the Admin API's RSS endpoints, their refusals.
#[test]
fn rss_admin_api() {
    let fs = FeedServer::start();
    fs.feed("/a", feed_doc(&[item_xml("1", "one", "", "", 0)]), "");
    let rss = format!(
        r#"{{"feeds": [{{"name": "a", "url": "{}?passkey=s", "enabled": false}}], "rules": [{{"name": "r", "feeds": ["a"]}}]}}"#,
        fs.url("/a")
    );
    let (dir, env) = role("rss-admin", &rss, "");
    let server = admin_server(&env.roles);
    let call = |method: &str, path: &str, body: &str| {
        let (s, head, b) = http_req(
            server.addr(),
            method,
            path,
            &[("Content-Type", "application/json")],
            body.as_bytes(),
        );
        (s, head, String::from_utf8(b).unwrap())
    };
    let (s, _, b) = call("GET", "/bittorrent/rss", "");
    assert_eq!(s, 200, "{b}");
    assert!(
        b.contains(r#""configured":true"#) && b.contains(r#""interval":900000000000"#),
        "{b}"
    );
    assert!(!b.contains("passkey"), "{b}");
    let (s, _, b) = call("POST", "/bittorrent/rss/feeds/a/poll", "");
    assert!(
        s == 200 && b.contains(r#""result":"ok""#) && b.contains(r#""new":1"#),
        "{b}"
    );
    let (s, _, b) = call(
        "GET",
        "/bittorrent/rss/items?feed=a&outcome=no_source&limit=5",
        "",
    );
    assert!(
        s == 200 && b.contains(r#""total":1"#) && b.contains(r#""feed":"a""#),
        "{b}"
    );
    for (path, want) in [
        ("/bittorrent/rss/items?outcome=nope", "outcome is one of"),
        ("/bittorrent/rss/items?limit=0", "limit is 1 to 1000"),
        ("/bittorrent/rss/items?limit=1001", "limit is 1 to 1000"),
    ] {
        let (s, _, b) = call("GET", path, "");
        assert!(s == 400 && b.contains(want), "{path}: {s} {b}");
    }
    let (s, _, b) = call("GET", "/bittorrent/rss/items?feed=nope", "");
    assert!(s == 404 && b.contains("no such feed"), "{b}");
    let (s, _, _) = call("POST", "/bittorrent/rss/feeds/nope/poll", "");
    assert_eq!(s, 404);
    let (s, _, b) = call("PUT", "/bittorrent/rss/feeds/a", r#"{"enabled": true}"#);
    assert!(
        s == 200 && b.contains(r#""enabled":true"#) && b.contains(r#""toggled":true"#),
        "{b}"
    );
    let (s, _, b) = call("PUT", "/bittorrent/rss/rules/r", r#"{"enabled": null}"#);
    assert!(
        s == 200 && b.contains(r#""name":"r""#) && !b.contains("toggled"),
        "{b}"
    );
    for (body, want) in [
        (r#"{"enabled": 1}"#, "enabled is true, false or null"),
        (r#"{"on": true}"#, "the body is"),
        (r#"{"enabled": true, "x": 1}"#, "the body is"),
        ("", "the body is"),
    ] {
        let (s, _, b) = call("PUT", "/bittorrent/rss/feeds/a", body);
        assert!(s == 400 && b.contains(want), "{body}: {s} {b}");
    }
    let (s, _, _) = call("PUT", "/bittorrent/rss/rules/nope", r#"{"enabled": false}"#);
    assert_eq!(s, 404);
    let (s, _, _) = call("GET", "/bittorrent/rss/feeds/a/poll", "");
    assert_eq!(s, 405);
    server.shutdown();
    drop(env);
    let _ = std::fs::remove_dir_all(&dir);
}

//! Reading a feed (I159, fit's `rss_parse.go`): RSS 2.0, RSS 1.0 (RDF) and Atom, with the
//! reader of [`super::xml`], from a body already bounded by `max_feed_bytes`. Each item gives an
//! ID (its guid or id, else its link), a title, a size and a source: a magnet link, the URL of a
//! .torrent file, or an info hash made into a magnet link. The items read are bounded by
//! `max_items`, and every string by a bound of its own: a title is cut, a URL or magnet link
//! past its bound is left out.

use akit_config::bittorrent::parse_http_url;

use super::xml::{Event, Reader, decode};

/// The longest title, cut past it.
pub(crate) const MAX_TITLE: usize = 1 << 10;
/// The longest ID, hashed past it.
pub(crate) const MAX_KEY: usize = 1 << 10;
/// The longest URL kept, fit's `maxURLBytes`.
pub(crate) const MAX_URL: usize = 8 << 10;
/// The longest magnet link kept, fit's `MaxMagnetBytes`.
pub(crate) const MAX_MAGNET: usize = 64 << 10;

/// An item of a feed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FeedItem {
    /// Tells the item from the others of its feed, across polls.
    pub(crate) key: String,
    pub(crate) title: String,
    /// Its magnet link, the URL of its .torrent file, its page; the source is the magnet link,
    /// else the .torrent's URL, else the page.
    pub(crate) magnet: String,
    pub(crate) torrent_url: String,
    pub(crate) link: String,
    /// Its content's size, 0 when the feed does not say.
    pub(crate) size: i64,
    /// When it was published, in seconds since 1970, if the feed says.
    pub(crate) published: Option<i64>,
}

/// How an item's torrent is added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ItemSource<'a> {
    Magnet(&'a str),
    Url(&'a str),
}

impl FeedItem {
    /// How the item's torrent is added: its magnet link or an http(s) URL, if it has one.
    pub(crate) fn source(&self) -> Option<ItemSource<'_>> {
        if !self.magnet.is_empty() {
            Some(ItemSource::Magnet(&self.magnet))
        } else if !self.torrent_url.is_empty() {
            Some(ItemSource::Url(&self.torrent_url))
        } else if !self.link.is_empty() {
            Some(ItemSource::Url(&self.link))
        } else {
            None
        }
    }
}

/// A feed read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ParsedFeed {
    pub(crate) title: String,
    pub(crate) items: Vec<FeedItem>,
    /// Items past the most read were left out.
    pub(crate) truncated: bool,
}

/// An `<a>`'s link or enclosure, as fit's `xmlLink`.
#[derive(Debug, Default)]
struct Link {
    rel: String,
    href: String,
    length: String,
    text: String,
}

/// An item's elements, by their local names in any namespace, as fit's `xmlItem` takes them: the
/// last of an element written twice wins, as Go's decoder has it.
#[derive(Debug, Default)]
struct RawItem {
    title: String,
    guid: String,
    id: String,
    links: Vec<Link>,
    /// Enclosures: (url, length).
    enclosures: Vec<(String, String)>,
    dates: [String; 4],
    // The torrent namespace (ezRSS), nested and flat, and a site's own.
    t_magnet: String,
    t_length: String,
    t_hash: String,
    magnet: String,
    length: String,
    hash: String,
    size: String,
}

/// The most links and enclosures of an item kept.
const MAX_LINKS: usize = 64;

/// Why a feed does not read.
pub(crate) fn feed_error(msg: impl std::fmt::Display) -> String {
    format!("bittorrent: the feed could not be read: {msg}")
}

/// Reads `body`, keeping at most `max` items.
pub(crate) fn parse_feed(body: &[u8], max: usize) -> Result<ParsedFeed, String> {
    let text = decode(body).map_err(feed_error)?;
    let mut r = Reader::new(&text);
    let mut out = ParsedFeed::default();
    let mut stack: Vec<&str> = Vec::new();
    let mut root: Option<&str> = None;
    while let Some(ev) = r.next().map_err(feed_error)? {
        match ev {
            Event::Start(name, _) => {
                let root = match root {
                    Some(root) => root,
                    None if matches!(name, "rss" | "RDF" | "feed") => *root.insert(name),
                    None => return Err(feed_error(format!("<{name}> is not RSS or Atom"))),
                };
                let parent = stack.last().copied().unwrap_or("");
                let atom = root == "feed";
                if (name == "item" && !atom) || (name == "entry" && atom) {
                    if out.items.len() >= max {
                        out.truncated = true;
                        r.skip().map_err(feed_error)?;
                        continue;
                    }
                    let n = out.items.len().saturating_add(1);
                    let x = read_item(&mut r).map_err(|e| feed_error(format!("item {n}: {e}")))?;
                    if let Some(it) = x.item(atom) {
                        out.items.push(it);
                    }
                    continue;
                }
                if name == "title"
                    && out.title.is_empty()
                    && (parent == "channel" || parent == "feed")
                {
                    let s = r.text_of().map_err(feed_error)?;
                    out.title = clip(s.trim(), MAX_TITLE).to_owned();
                    continue;
                }
                stack.push(name);
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::Text(_) => {}
        }
    }
    if root.is_none() {
        return Err(feed_error("no document"));
    }
    Ok(out)
}

/// The value of attribute `name` of `attrs`, the last if it is written twice.
fn attr(attrs: &[(&str, String)], name: &str) -> String {
    attrs
        .iter()
        .rev()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

/// Reads the item just started, to its end.
fn read_item(r: &mut Reader<'_>) -> Result<RawItem, super::xml::Error> {
    let mut x = RawItem::default();
    loop {
        let Some(ev) = r.next()? else {
            return Err(super::xml::Error("unexpected EOF".into()));
        };
        let (name, attrs) = match ev {
            Event::End(_) => return Ok(x),
            Event::Text(_) => continue,
            Event::Start(name, attrs) => (name, attrs),
        };
        match name {
            "title" => x.title = r.text_of()?,
            "guid" => x.guid = r.text_of()?,
            "id" => x.id = r.text_of()?,
            "pubDate" => x.dates[0] = r.text_of()?,
            "published" => x.dates[1] = r.text_of()?,
            "updated" => x.dates[2] = r.text_of()?,
            "date" => x.dates[3] = r.text_of()?,
            "magnetURI" => x.magnet = r.text_of()?,
            "contentLength" => x.length = r.text_of()?,
            "infoHash" => x.hash = r.text_of()?,
            "size" => x.size = r.text_of()?,
            "link" => {
                let text = r.text_of()?;
                if x.links.len() < MAX_LINKS {
                    x.links.push(Link {
                        rel: attr(&attrs, "rel"),
                        href: attr(&attrs, "href"),
                        length: attr(&attrs, "length"),
                        text,
                    });
                }
            }
            "enclosure" => {
                r.skip()?;
                if x.enclosures.len() < MAX_LINKS {
                    x.enclosures
                        .push((attr(&attrs, "url"), attr(&attrs, "length")));
                }
            }
            "torrent" => read_torrent(r, &mut x)?,
            _ => r.skip()?,
        }
    }
}

/// Reads a `<torrent>` of the torrent namespace, nested: its fields over those before.
fn read_torrent(r: &mut Reader<'_>, x: &mut RawItem) -> Result<(), super::xml::Error> {
    loop {
        let Some(ev) = r.next()? else {
            return Err(super::xml::Error("unexpected EOF".into()));
        };
        match ev {
            Event::End(_) => return Ok(()),
            Event::Text(_) => {}
            Event::Start("magnetURI", _) => x.t_magnet = r.text_of()?,
            Event::Start("contentLength", _) => x.t_length = r.text_of()?,
            Event::Start("infoHash", _) => x.t_hash = r.text_of()?,
            Event::Start(..) => r.skip()?,
        }
    }
}

impl RawItem {
    /// The item, or `None` when it has nothing to tell it by.
    fn item(mut self, atom: bool) -> Option<FeedItem> {
        let mut it = FeedItem {
            title: clip(self.title.trim(), MAX_TITLE).to_owned(),
            ..FeedItem::default()
        };
        let mut magnet = first_of(&[&self.t_magnet, &self.magnet]).to_owned();
        let mut page = String::new();
        let mut enc_len = 0i64;
        for l in &self.links {
            let mut href = l.href.trim();
            if !atom && href.is_empty() {
                href = l.text.trim();
            }
            match l.rel.to_lowercase().as_str() {
                "enclosure" => {
                    if self.enclosures.len() < MAX_LINKS.saturating_mul(2) {
                        self.enclosures.push((href.to_owned(), l.length.clone()));
                    }
                }
                "" | "alternate" if page.is_empty() => href.clone_into(&mut page),
                _ => {}
            }
        }
        for (url, length) in &self.enclosures {
            let u = url.trim();
            if is_magnet(u) {
                if magnet.is_empty() {
                    u.clone_into(&mut magnet);
                }
            } else if is_http(u) && it.torrent_url.is_empty() {
                u.clone_into(&mut it.torrent_url);
                enc_len = length.trim().parse::<i64>().unwrap_or(0);
            }
        }
        if is_magnet(&page) {
            if magnet.is_empty() {
                magnet.clone_from(&page);
            }
        } else if is_http(&page) {
            it.link.clone_from(&page);
        }
        if magnet.is_empty() && it.torrent_url.is_empty() {
            // An info hash alone, made a magnet link, rather than a page.
            let h = first_of(&[&self.t_hash, &self.hash]);
            if is_info_hash(h) {
                magnet = format!("magnet:?xt=urn:btih:{}", h.to_ascii_lowercase());
                if !it.title.is_empty() {
                    magnet.push_str("&dn=");
                    magnet.push_str(&query_escape(&it.title));
                }
            }
        }
        if is_magnet(&magnet) && magnet.len() <= MAX_MAGNET {
            it.magnet = magnet;
        }
        if it.torrent_url.len() > MAX_URL {
            it.torrent_url.clear();
        }
        if it.link.len() > MAX_URL {
            it.link.clear();
        }
        // The content's size: the torrent namespace's, a site's own size, else the enclosure's
        // length.
        match first_of(&[&self.t_length, &self.length]).parse::<i64>() {
            Ok(n) if n > 0 => it.size = n,
            _ => {
                let n = parse_size(&self.size);
                if n > 0 {
                    it.size = n;
                } else if enc_len > 0 {
                    it.size = enc_len;
                }
            }
        }
        it.published = self.dates.iter().find_map(|s| parse_feed_time(s));
        let mut key = first_of(&[&self.guid, &self.id]).to_owned();
        if key.is_empty() {
            key = first_of(&[&page, &it.torrent_url, &it.magnet]).to_owned();
        }
        if key.is_empty() && !it.title.is_empty() {
            key = format!("title:{}", it.title);
        }
        if key.is_empty() {
            return None;
        }
        if key.len() > MAX_KEY {
            let sum = akio_crypto::hash::Sha256::digest(key.as_bytes());
            key = format!("sha256:{}", crate::client::hex(&sum));
        }
        it.key = key;
        Some(it)
    }
}

/// The first of `s` that is not empty once trimmed, trimmed.
fn first_of<'a>(s: &[&'a String]) -> &'a str {
    s.iter()
        .map(|v| v.trim())
        .find(|v| !v.is_empty())
        .unwrap_or("")
}

pub(crate) fn is_magnet(s: &str) -> bool {
    s.len() > 8
        && s.as_bytes()
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"magnet:?"))
}

pub(crate) fn is_http(s: &str) -> bool {
    parse_http_url(s).is_some()
}

fn is_info_hash(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// Go's `url.QueryEscape`.
pub(crate) fn query_escape(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(b));
            }
            b' ' => out.push('+'),
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// `s` cut to at most `n` bytes, on a character's boundary.
pub(crate) fn clip(s: &str, n: usize) -> &str {
    if s.len() <= n {
        return s;
    }
    let mut n = n;
    while n > 0 && !s.is_char_boundary(n) {
        n = n.saturating_sub(1);
    }
    s.get(..n).unwrap_or("")
}

/// A size as a site writes it: bytes, or a number and a unit, as "1.5 GiB" or "700 MB" (taken
/// as binary multiples alike); 0 for none.
pub(crate) fn parse_size(s: &str) -> i64 {
    let s = s.trim();
    if s.is_empty() {
        return 0;
    }
    let (num, unit) = match s.find(|c: char| !c.is_ascii_digit() && c != '.') {
        Some(i) => (
            s.get(..i).unwrap_or(""),
            s.get(i..).unwrap_or("").trim().to_lowercase(),
        ),
        None => (s, String::new()),
    };
    let Ok(v) = num.parse::<f64>() else { return 0 };
    if v.is_nan() || v <= 0.0 {
        return 0;
    }
    let u = unit.strip_suffix('b').unwrap_or(&unit);
    let u = u.strip_suffix('i').unwrap_or(u);
    let mult: f64 = match u {
        "" => 1.0,
        "k" => 1024.0,
        "m" => 1_048_576.0,
        "g" => 1_073_741_824.0,
        "t" => 1_099_511_627_776.0,
        _ => return 0,
    };
    let x = v * mult;
    #[allow(clippy::cast_precision_loss)]
    let top = (1u64 << 62) as f64;
    if !x.is_finite() || x > top {
        return 0;
    }
    #[allow(clippy::cast_possible_truncation)]
    let n = x as i64;
    n
}

/// Days since 1970-01-01 of a civil date.
#[allow(clippy::arithmetic_side_effects)]
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[allow(clippy::arithmetic_side_effects)]
fn leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in(m: i64, y: i64) -> i64 {
    match m {
        2 if leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Seconds since 1970 of a time, its parts checked as Go's `time.Parse` checks them.
#[allow(clippy::arithmetic_side_effects)]
fn unix(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64, offset: i64) -> Option<i64> {
    if !(1..=9999).contains(&y)
        || !(1..=12).contains(&mo)
        || d < 1
        || d > days_in(mo, y)
        || !(0..24).contains(&h)
        || !(0..60).contains(&mi)
        || !(0..60).contains(&s)
    {
        return None;
    }
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s - offset)
}

/// A number of exactly `n` ASCII digits.
fn digits(s: &str, n: usize) -> Option<i64> {
    (s.len() == n && s.bytes().all(|c| c.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// A time as RSS (RFC 822, loosely) and Atom (RFC 3339) write it, in seconds since 1970: fit's
/// `parseFeedTime`, its layouts read alike.
pub(crate) fn parse_feed_time(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    rfc3339(s).map(|(secs, _)| secs).or_else(|| rfc822(s))
}

/// An RFC 3339 time, as Go's JSON writes `time.Time`, in milliseconds since 1970.
pub(crate) fn rfc3339_ms(s: &str) -> Option<i64> {
    let (secs, ms) = rfc3339(s.trim())?;
    secs.checked_mul(1000)?.checked_add(ms)
}

/// Milliseconds since 1970 as RFC 3339 in UTC, its fraction without trailing zeros, as Go's
/// JSON writes a `time.Time`.
pub(crate) fn fmt_ms(ms: i64) -> String {
    let base = akit_roles::linktoken::rfc3339(ms.div_euclid(1000));
    let frac = ms.rem_euclid(1000);
    if frac == 0 {
        return base;
    }
    let f = format!("{frac:03}");
    format!(
        "{}.{}Z",
        base.strip_suffix('Z').unwrap_or(&base),
        f.trim_end_matches('0')
    )
}

/// `2006-01-02T15:04:05.999999999Z07:00`, `2006-01-02T15:04:05` and `2006-01-02`.
#[allow(clippy::arithmetic_side_effects)]
fn rfc3339(s: &str) -> Option<(i64, i64)> {
    let date = s.get(..10)?;
    let y = digits(date.get(..4)?, 4)?;
    let mo = digits(date.get(5..7)?, 2)?;
    let d = digits(date.get(8..10)?, 2)?;
    if date.get(4..5)? != "-" || date.get(7..8)? != "-" {
        return None;
    }
    let rest = s.get(10..)?;
    if rest.is_empty() {
        return unix(y, mo, d, 0, 0, 0, 0).map(|t| (t, 0));
    }
    let rest = rest.strip_prefix('T')?;
    let h = digits(rest.get(..2)?, 2)?;
    let mi = digits(rest.get(3..5)?, 2)?;
    let sec = digits(rest.get(6..8)?, 2)?;
    if rest.get(2..3)? != ":" || rest.get(5..6)? != ":" {
        return None;
    }
    let mut zone = rest.get(8..)?;
    let mut ms = 0;
    if let Some(f) = zone.strip_prefix('.') {
        let n = f.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return None;
        }
        ms = f
            .bytes()
            .take(3)
            .take_while(u8::is_ascii_digit)
            .chain(std::iter::repeat(b'0'))
            .take(3)
            .fold(0i64, |a, c| a * 10 + i64::from(c - b'0'));
        zone = f.get(n..)?;
    }
    let offset = match zone {
        "" => 0,
        "Z" => 0,
        z => {
            let sign = match z.get(..1)? {
                "+" => 1,
                "-" => -1,
                _ => return None,
            };
            let oh = digits(z.get(1..3)?, 2)?;
            let om = digits(z.get(4..6)?, 2)?;
            if z.len() != 6 || z.get(3..4)? != ":" || oh > 23 || om > 59 {
                return None;
            }
            sign * (oh * 3600 + om * 60)
        }
    };
    unix(y, mo, d, h, mi, sec, offset).map(|t| (t, ms))
}

/// RFC 822 and 1123 as fit's layouts read them: `Mon, 02 Jan 2006 15:04:05 -0700` (the day's
/// name left out or not, the day of one or two digits, the year of two or four, the seconds left
/// out or not), the zone an offset or a name (a name not known is UTC, as Go has it).
#[allow(clippy::arithmetic_side_effects)]
fn rfc822(s: &str) -> Option<i64> {
    let mut parts: Vec<&str> = s.split_whitespace().collect();
    if let Some(first) = parts.first() {
        if let Some(day) = first.strip_suffix(',') {
            if !DAYS.iter().any(|d| d.eq_ignore_ascii_case(day)) {
                return None;
            }
            parts.remove(0);
        }
    }
    let [day, month, year, clock, zone] = parts.as_slice() else {
        return None;
    };
    let d = match day.len() {
        1 | 2 if day.bytes().all(|c| c.is_ascii_digit()) => day.parse().ok()?,
        _ => return None,
    };
    let mo = MONTHS
        .iter()
        .position(|m| m.eq_ignore_ascii_case(month))
        .and_then(|i| i64::try_from(i).ok())?
        .saturating_add(1);
    let y = match year.len() {
        4 => digits(year, 4)?,
        2 => {
            let yy = digits(year, 2)?;
            if yy >= 69 { 1900 + yy } else { 2000 + yy }
        }
        _ => return None,
    };
    let c: Vec<&str> = clock.split(':').collect();
    let (h, mi, sec) = match c.as_slice() {
        [h, m] => (digits(h, 2)?, digits(m, 2)?, 0),
        [h, m, s] => (digits(h, 2)?, digits(m, 2)?, digits(s, 2)?),
        _ => return None,
    };
    let offset = match zone.get(..1) {
        Some(sign @ ("+" | "-")) if zone.len() == 5 => {
            let oh = digits(zone.get(1..3)?, 2)?;
            let om = digits(zone.get(3..5)?, 2)?;
            let v = oh * 3600 + om * 60;
            if sign == "-" { -v } else { v }
        }
        _ if !zone.is_empty()
            && zone.len() <= 5
            && zone.bytes().all(|c| c.is_ascii_uppercase()) =>
        {
            0
        }
        _ => return None,
    };
    unix(y, mo, d, h, mi, sec, offset)
}

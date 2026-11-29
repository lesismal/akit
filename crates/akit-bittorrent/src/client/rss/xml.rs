//! A small XML reader for feeds (I159), what fit's `rss_parse.go` reads with Go's
//! `encoding/xml` in its non-strict mode (`Strict = false`, `Entity = xml.HTMLEntity`, its own
//! `CharsetReader`), without a dependency: a pull reader of start tags with their attributes,
//! end tags and text, elements and attributes known by their local names (a namespace prefix
//! dropped).
//!
//! - Text and CDATA sections are text; comments, processing instructions and the doctype are
//!   skipped. Line ends are `\n`, as Go makes them.
//! - XML's five entities, numeric character references and HTML 4's named entities (Go's
//!   `xml.HTMLEntity`) are expanded; an unknown entity or a bare `&` is kept as written, as Go's
//!   non-strict mode keeps it.
//! - The document is UTF-8 (or US-ASCII), or ISO-8859-1 when its declaration says so, as fit's
//!   `charsetReader` reads them; any other charset, invalid UTF-8 or a character XML does not
//!   allow fails, as in Go.
//! - Non-strict as Go's: an attribute without a value, or with one not quoted, is taken; an end
//!   tag closes the elements open inside the one it names; one that names none open fails.
//! - Bounded: the document is the feed's body, bounded by `max_feed_bytes`; elements nest at
//!   most [`MAX_DEPTH`] deep, an element has at most [`MAX_ATTRS`] attributes. Nothing indexes or
//!   adds past what it checked: a feed is peer input.

use std::borrow::Cow;

/// The deepest elements nest.
pub(crate) const MAX_DEPTH: usize = 256;
/// The most attributes of an element.
pub(crate) const MAX_ATTRS: usize = 256;
/// The longest entity name looked up (HTML's longest is 8).
const MAX_ENTITY: usize = 32;

/// Why a document does not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Error(pub(crate) String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What the reader read next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Event<'a> {
    /// A start tag: the element's local name and its attributes' (local name, value).
    Start(&'a str, Vec<(&'a str, String)>),
    /// An end tag, or the end of an empty element: its local name.
    End(&'a str),
    /// Text or a CDATA section.
    Text(Cow<'a, str>),
}

/// The document `body` as text: UTF-8, or ISO-8859-1 decoded, as its declaration says.
pub(crate) fn decode(body: &[u8]) -> Result<Cow<'_, str>, Error> {
    let b = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
    let charset = declared_charset(b);
    match charset.to_ascii_lowercase().trim() {
        "" | "utf-8" | "utf8" | "us-ascii" | "ascii" => std::str::from_utf8(b)
            .map(Cow::Borrowed)
            .map_err(|e| Error(format!("invalid UTF-8 at byte {}", e.valid_up_to()))),
        "iso-8859-1" | "iso8859-1" | "latin1" | "latin-1" | "l1" => {
            Ok(Cow::Owned(b.iter().map(|&c| char::from(c)).collect()))
        }
        _ => Err(Error(format!(
            "the charset {:?} is not read: UTF-8 and ISO-8859-1 are",
            charset.trim()
        ))),
    }
}

/// The `encoding` of the document's XML declaration, `""` for none.
fn declared_charset(b: &[u8]) -> String {
    let start = b
        .iter()
        .position(|c| !c.is_ascii_whitespace())
        .unwrap_or(b.len());
    let Some(rest) = b.get(start..).filter(|r| r.starts_with(b"<?xml")) else {
        return String::new();
    };
    let end = rest
        .windows(2)
        .position(|w| w == b"?>")
        .unwrap_or(rest.len());
    let decl = String::from_utf8_lossy(rest.get(5..end).unwrap_or_default());
    let mut s = decl.as_ref();
    while let Some(i) = s.find("encoding") {
        let after = s.get(i.saturating_add(8)..).unwrap_or("").trim_start();
        if let Some(v) = after.strip_prefix('=') {
            let v = v.trim_start();
            if let Some(q) = v.chars().next().filter(|q| *q == '"' || *q == '\'') {
                let inner = v.get(1..).unwrap_or("");
                return inner.split(q).next().unwrap_or("").to_owned();
            }
        }
        s = after;
    }
    String::new()
}

/// Whether XML allows `c` in a document (Go's `isInCharacterRange`).
fn allowed(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

fn name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == ':' || !c.is_ascii()
}

fn name_char(c: char) -> bool {
    name_start(c) || c.is_ascii_digit() || c == '-' || c == '.'
}

/// The local name of `qname`: after its prefix, if it has one.
fn local(qname: &str) -> &str {
    match qname.split_once(':') {
        Some((p, l)) if !p.is_empty() && !l.is_empty() => l,
        _ => qname,
    }
}

/// A pull reader of a document's events.
#[derive(Debug)]
pub(crate) struct Reader<'a> {
    src: &'a str,
    pos: usize,
    /// The qualified names of the elements open.
    stack: Vec<&'a str>,
    /// End events owed: an empty element's, or those an end tag closes implicitly.
    owed: Vec<&'a str>,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(src: &'a str) -> Reader<'a> {
        Reader {
            src,
            pos: 0,
            stack: Vec::new(),
            owed: Vec::new(),
        }
    }

    fn rest(&self) -> &'a str {
        self.src.get(self.pos..).unwrap_or("")
    }

    fn err(&self, msg: impl std::fmt::Display) -> Error {
        let line = self
            .src
            .get(..self.pos)
            .map_or(0, |s| s.bytes().filter(|&b| b == b'\n').count())
            .saturating_add(1);
        Error(format!("XML syntax error on line {line}: {msg}"))
    }

    fn eof(&self) -> Error {
        self.err("unexpected EOF")
    }

    fn advance(&mut self, n: usize) {
        self.pos = self.pos.saturating_add(n).min(self.src.len());
    }

    fn skip_space(&mut self) {
        let r = self.rest();
        let n = r
            .len()
            .saturating_sub(r.trim_start_matches([' ', '\t', '\r', '\n']).len());
        self.advance(n);
    }

    /// A name at the reader's place, or `None` when none starts there.
    fn name(&mut self) -> Option<&'a str> {
        let r = self.rest();
        let mut it = r.char_indices();
        let (_, c) = it.next()?;
        if !name_start(c) {
            return None;
        }
        let end = it.find(|(_, c)| !name_char(*c)).map_or(r.len(), |(i, _)| i);
        self.advance(end);
        r.get(..end)
    }

    /// The next event, `None` at the document's end.
    ///
    /// # Errors
    ///
    /// A document that does not read, or one cut short.
    pub(crate) fn next(&mut self) -> Result<Option<Event<'a>>, Error> {
        if let Some(q) = self.owed.pop() {
            return Ok(Some(Event::End(local(q))));
        }
        loop {
            let r = self.rest();
            if r.is_empty() {
                return if self.stack.is_empty() {
                    Ok(None)
                } else {
                    Err(self.eof())
                };
            }
            if !r.starts_with('<') {
                let end = r.find('<').unwrap_or(r.len());
                let raw = r.get(..end).unwrap_or("");
                let t = self.text(raw)?;
                self.advance(end);
                return Ok(Some(Event::Text(t)));
            }
            if let Some(after) = r.strip_prefix("<!--") {
                let end = after.find("-->").ok_or_else(|| self.eof())?;
                self.advance(end.saturating_add(7));
                continue;
            }
            if let Some(after) = r.strip_prefix("<![CDATA[") {
                let end = after.find("]]>").ok_or_else(|| self.eof())?;
                let raw = after.get(..end).unwrap_or("");
                self.check_chars(raw)?;
                self.advance(end.saturating_add(12));
                return Ok(Some(Event::Text(crlf(Cow::Borrowed(raw)))));
            }
            if r.starts_with("<!") {
                self.skip_decl()?;
                continue;
            }
            if let Some(after) = r.strip_prefix("<?") {
                let end = after.find("?>").ok_or_else(|| self.eof())?;
                self.advance(end.saturating_add(4));
                continue;
            }
            if r.starts_with("</") {
                self.advance(2);
                let Some(name) = self.name() else {
                    return Err(self.err("expected element name after </"));
                };
                self.skip_space();
                if !self.rest().starts_with('>') {
                    return Err(self.err(format!("invalid characters between </{name} and >")));
                }
                self.advance(1);
                return self.close(name).map(Some);
            }
            self.advance(1);
            return self.start().map(Some);
        }
    }

    /// The end of element `name`: it, or the elements open inside it first (non-strict).
    fn close(&mut self, name: &'a str) -> Result<Event<'a>, Error> {
        let Some(i) = self.stack.iter().rposition(|q| *q == name) else {
            return Err(self.err(format!("unexpected end element </{name}>")));
        };
        let mut closed = self.stack.split_off(i);
        // The innermost ends first, then those around it: owed are popped from the end.
        let inner = closed.pop().unwrap_or(name);
        self.owed.extend(closed);
        Ok(Event::End(local(inner)))
    }

    /// A start tag, after its `<`.
    fn start(&mut self) -> Result<Event<'a>, Error> {
        let Some(name) = self.name() else {
            return Err(self.err("expected element name after <"));
        };
        let mut attrs = Vec::new();
        loop {
            self.skip_space();
            let r = self.rest();
            if r.is_empty() {
                return Err(self.eof());
            }
            if r.starts_with("/>") {
                self.advance(2);
                self.open(name)?;
                self.stack.pop();
                self.owed.push(name);
                return Ok(Event::Start(local(name), attrs));
            }
            if r.starts_with('>') {
                self.advance(1);
                self.open(name)?;
                return Ok(Event::Start(local(name), attrs));
            }
            let Some(an) = self.name() else {
                return Err(self.err("expected attribute name in element"));
            };
            if attrs.len() >= MAX_ATTRS {
                return Err(self.err(format!("more than {MAX_ATTRS} attributes")));
            }
            self.skip_space();
            if !self.rest().starts_with('=') {
                // Non-strict: an attribute without a value is its own name.
                attrs.push((local(an), an.to_owned()));
                continue;
            }
            self.advance(1);
            self.skip_space();
            let r = self.rest();
            let v = match r.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let inner = r.get(1..).unwrap_or("");
                    let end = inner.find(q).ok_or_else(|| self.eof())?;
                    let raw = inner.get(..end).unwrap_or("");
                    if raw.contains('<') {
                        return Err(self.err("unescaped < inside quoted string"));
                    }
                    let v = self.text(raw)?.into_owned();
                    self.advance(end.saturating_add(2));
                    v
                }
                Some(_) => {
                    // Non-strict: a value not quoted runs to a space or the tag's end.
                    let end = r
                        .find(|c: char| c.is_ascii_whitespace() || c == '>')
                        .unwrap_or(r.len());
                    let end = if r.get(..end).is_some_and(|v| v.ends_with('/'))
                        && r.get(end..).is_some_and(|t| t.starts_with('>'))
                    {
                        end.saturating_sub(1)
                    } else {
                        end
                    };
                    let raw = r.get(..end).unwrap_or("");
                    if raw.is_empty() || raw.contains('<') {
                        return Err(self.err("unquoted or missing attribute value in element"));
                    }
                    let v = self.text(raw)?.into_owned();
                    self.advance(end);
                    v
                }
                None => return Err(self.eof()),
            };
            attrs.push((local(an), v));
        }
    }

    fn open(&mut self, name: &'a str) -> Result<(), Error> {
        if self.stack.len() >= MAX_DEPTH {
            return Err(self.err(format!("elements nested more than {MAX_DEPTH} deep")));
        }
        self.stack.push(name);
        Ok(())
    }

    /// Skips a `<!...>` declaration (the doctype), its internal subset and quotes included.
    fn skip_decl(&mut self) -> Result<(), Error> {
        let r = self.rest();
        let mut depth = 0usize;
        let mut quote = None;
        for (i, c) in r.char_indices().skip(2) {
            match (quote, c) {
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '[') => depth = depth.saturating_add(1),
                (None, ']') => depth = depth.saturating_sub(1),
                (None, '<') => depth = depth.saturating_add(1),
                (None, '>') if depth > 0 => depth = depth.saturating_sub(1),
                (None, '>') => {
                    self.advance(i.saturating_add(1));
                    return Ok(());
                }
                _ => {}
            }
        }
        Err(self.eof())
    }

    fn check_chars(&self, s: &str) -> Result<(), Error> {
        match s.chars().find(|c| !allowed(*c)) {
            Some(c) => Err(self.err(format!("illegal character code U+{:04X}", u32::from(c)))),
            None => Ok(()),
        }
    }

    /// `raw` with its entities expanded and its line ends made `\n`.
    fn text(&self, raw: &'a str) -> Result<Cow<'a, str>, Error> {
        self.check_chars(raw)?;
        if !raw.contains('&') {
            return Ok(crlf(Cow::Borrowed(raw)));
        }
        let mut out = String::with_capacity(raw.len());
        let mut rest = raw;
        while let Some(i) = rest.find('&') {
            out.push_str(rest.get(..i).unwrap_or(""));
            let after = rest.get(i.saturating_add(1)..).unwrap_or("");
            match entity(after) {
                Some((c, used)) => {
                    out.push(c);
                    rest = after.get(used..).unwrap_or("");
                }
                None => {
                    // Non-strict: kept as written.
                    out.push('&');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        Ok(crlf(Cow::Owned(out)))
    }

    /// Reads to the end of the element just started, leaving out what it holds.
    ///
    /// # Errors
    ///
    /// As [`next`](Self::next); a document that ends inside it.
    pub(crate) fn skip(&mut self) -> Result<(), Error> {
        let mut depth = 1usize;
        while depth > 0 {
            match self.next()? {
                Some(Event::Start(..)) => depth = depth.saturating_add(1),
                Some(Event::End(_)) => depth = depth.saturating_sub(1),
                Some(Event::Text(_)) => {}
                None => return Err(self.eof()),
            }
        }
        Ok(())
    }

    /// The text directly inside the element just started, to its end, as Go decodes an element
    /// into a string: the text of the elements inside it is left out.
    ///
    /// # Errors
    ///
    /// As [`skip`](Self::skip).
    pub(crate) fn text_of(&mut self) -> Result<String, Error> {
        let mut out = String::new();
        loop {
            match self.next()? {
                Some(Event::Text(t)) => out.push_str(&t),
                Some(Event::Start(..)) => self.skip()?,
                Some(Event::End(_)) => return Ok(out),
                None => return Err(self.eof()),
            }
        }
    }
}

/// `s` with `\r\n` and a lone `\r` made `\n`, as Go's reader makes them.
fn crlf(s: Cow<'_, str>) -> Cow<'_, str> {
    if s.contains('\r') {
        Cow::Owned(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        s
    }
}

/// The character the entity at the start of `s` (after its `&`) names, and the bytes it takes
/// with its `;`; `None` when there is none.
fn entity(s: &str) -> Option<(char, usize)> {
    let end = s
        .char_indices()
        .take(MAX_ENTITY.saturating_add(2))
        .find(|(_, c)| *c == ';')
        .map(|(i, _)| i)?;
    let name = s.get(..end)?;
    let c = if let Some(num) = name.strip_prefix('#') {
        let (digits, radix) = match num.strip_prefix('x') {
            Some(h) => (h, 16),
            None => (num, 10),
        };
        if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
            return None;
        }
        char::from_u32(u32::from_str_radix(digits, radix).ok()?)?
    } else {
        match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "apos" => '\'',
            "quot" => '"',
            _ => HTML_ENTITIES
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, c)| *c)?,
        }
    };
    Some((c, end.saturating_add(1)))
}

/// HTML 4's named entities, Go's `xml.HTMLEntity`: Latin-1, the symbols and Greek letters, and
/// the special characters.
pub(crate) const HTML_ENTITIES: &[(&str, char)] = &[
    // Latin-1, U+00A0 to U+00FF in order.
    ("nbsp", '\u{a0}'),
    ("iexcl", '\u{a1}'),
    ("cent", '\u{a2}'),
    ("pound", '\u{a3}'),
    ("curren", '\u{a4}'),
    ("yen", '\u{a5}'),
    ("brvbar", '\u{a6}'),
    ("sect", '\u{a7}'),
    ("uml", '\u{a8}'),
    ("copy", '\u{a9}'),
    ("ordf", '\u{aa}'),
    ("laquo", '\u{ab}'),
    ("not", '\u{ac}'),
    ("shy", '\u{ad}'),
    ("reg", '\u{ae}'),
    ("macr", '\u{af}'),
    ("deg", '\u{b0}'),
    ("plusmn", '\u{b1}'),
    ("sup2", '\u{b2}'),
    ("sup3", '\u{b3}'),
    ("acute", '\u{b4}'),
    ("micro", '\u{b5}'),
    ("para", '\u{b6}'),
    ("middot", '\u{b7}'),
    ("cedil", '\u{b8}'),
    ("sup1", '\u{b9}'),
    ("ordm", '\u{ba}'),
    ("raquo", '\u{bb}'),
    ("frac14", '\u{bc}'),
    ("frac12", '\u{bd}'),
    ("frac34", '\u{be}'),
    ("iquest", '\u{bf}'),
    ("Agrave", '\u{c0}'),
    ("Aacute", '\u{c1}'),
    ("Acirc", '\u{c2}'),
    ("Atilde", '\u{c3}'),
    ("Auml", '\u{c4}'),
    ("Aring", '\u{c5}'),
    ("AElig", '\u{c6}'),
    ("Ccedil", '\u{c7}'),
    ("Egrave", '\u{c8}'),
    ("Eacute", '\u{c9}'),
    ("Ecirc", '\u{ca}'),
    ("Euml", '\u{cb}'),
    ("Igrave", '\u{cc}'),
    ("Iacute", '\u{cd}'),
    ("Icirc", '\u{ce}'),
    ("Iuml", '\u{cf}'),
    ("ETH", '\u{d0}'),
    ("Ntilde", '\u{d1}'),
    ("Ograve", '\u{d2}'),
    ("Oacute", '\u{d3}'),
    ("Ocirc", '\u{d4}'),
    ("Otilde", '\u{d5}'),
    ("Ouml", '\u{d6}'),
    ("times", '\u{d7}'),
    ("Oslash", '\u{d8}'),
    ("Ugrave", '\u{d9}'),
    ("Uacute", '\u{da}'),
    ("Ucirc", '\u{db}'),
    ("Uuml", '\u{dc}'),
    ("Yacute", '\u{dd}'),
    ("THORN", '\u{de}'),
    ("szlig", '\u{df}'),
    ("agrave", '\u{e0}'),
    ("aacute", '\u{e1}'),
    ("acirc", '\u{e2}'),
    ("atilde", '\u{e3}'),
    ("auml", '\u{e4}'),
    ("aring", '\u{e5}'),
    ("aelig", '\u{e6}'),
    ("ccedil", '\u{e7}'),
    ("egrave", '\u{e8}'),
    ("eacute", '\u{e9}'),
    ("ecirc", '\u{ea}'),
    ("euml", '\u{eb}'),
    ("igrave", '\u{ec}'),
    ("iacute", '\u{ed}'),
    ("icirc", '\u{ee}'),
    ("iuml", '\u{ef}'),
    ("eth", '\u{f0}'),
    ("ntilde", '\u{f1}'),
    ("ograve", '\u{f2}'),
    ("oacute", '\u{f3}'),
    ("ocirc", '\u{f4}'),
    ("otilde", '\u{f5}'),
    ("ouml", '\u{f6}'),
    ("divide", '\u{f7}'),
    ("oslash", '\u{f8}'),
    ("ugrave", '\u{f9}'),
    ("uacute", '\u{fa}'),
    ("ucirc", '\u{fb}'),
    ("uuml", '\u{fc}'),
    ("yacute", '\u{fd}'),
    ("thorn", '\u{fe}'),
    ("yuml", '\u{ff}'),
    // Symbols and Greek letters.
    ("fnof", '\u{192}'),
    ("Alpha", '\u{391}'),
    ("Beta", '\u{392}'),
    ("Gamma", '\u{393}'),
    ("Delta", '\u{394}'),
    ("Epsilon", '\u{395}'),
    ("Zeta", '\u{396}'),
    ("Eta", '\u{397}'),
    ("Theta", '\u{398}'),
    ("Iota", '\u{399}'),
    ("Kappa", '\u{39a}'),
    ("Lambda", '\u{39b}'),
    ("Mu", '\u{39c}'),
    ("Nu", '\u{39d}'),
    ("Xi", '\u{39e}'),
    ("Omicron", '\u{39f}'),
    ("Pi", '\u{3a0}'),
    ("Rho", '\u{3a1}'),
    ("Sigma", '\u{3a3}'),
    ("Tau", '\u{3a4}'),
    ("Upsilon", '\u{3a5}'),
    ("Phi", '\u{3a6}'),
    ("Chi", '\u{3a7}'),
    ("Psi", '\u{3a8}'),
    ("Omega", '\u{3a9}'),
    ("alpha", '\u{3b1}'),
    ("beta", '\u{3b2}'),
    ("gamma", '\u{3b3}'),
    ("delta", '\u{3b4}'),
    ("epsilon", '\u{3b5}'),
    ("zeta", '\u{3b6}'),
    ("eta", '\u{3b7}'),
    ("theta", '\u{3b8}'),
    ("iota", '\u{3b9}'),
    ("kappa", '\u{3ba}'),
    ("lambda", '\u{3bb}'),
    ("mu", '\u{3bc}'),
    ("nu", '\u{3bd}'),
    ("xi", '\u{3be}'),
    ("omicron", '\u{3bf}'),
    ("pi", '\u{3c0}'),
    ("rho", '\u{3c1}'),
    ("sigmaf", '\u{3c2}'),
    ("sigma", '\u{3c3}'),
    ("tau", '\u{3c4}'),
    ("upsilon", '\u{3c5}'),
    ("phi", '\u{3c6}'),
    ("chi", '\u{3c7}'),
    ("psi", '\u{3c8}'),
    ("omega", '\u{3c9}'),
    ("thetasym", '\u{3d1}'),
    ("upsih", '\u{3d2}'),
    ("piv", '\u{3d6}'),
    ("bull", '\u{2022}'),
    ("hellip", '\u{2026}'),
    ("prime", '\u{2032}'),
    ("Prime", '\u{2033}'),
    ("oline", '\u{203e}'),
    ("frasl", '\u{2044}'),
    ("weierp", '\u{2118}'),
    ("image", '\u{2111}'),
    ("real", '\u{211c}'),
    ("trade", '\u{2122}'),
    ("alefsym", '\u{2135}'),
    ("larr", '\u{2190}'),
    ("uarr", '\u{2191}'),
    ("rarr", '\u{2192}'),
    ("darr", '\u{2193}'),
    ("harr", '\u{2194}'),
    ("crarr", '\u{21b5}'),
    ("lArr", '\u{21d0}'),
    ("uArr", '\u{21d1}'),
    ("rArr", '\u{21d2}'),
    ("dArr", '\u{21d3}'),
    ("hArr", '\u{21d4}'),
    ("forall", '\u{2200}'),
    ("part", '\u{2202}'),
    ("exist", '\u{2203}'),
    ("empty", '\u{2205}'),
    ("nabla", '\u{2207}'),
    ("isin", '\u{2208}'),
    ("notin", '\u{2209}'),
    ("ni", '\u{220b}'),
    ("prod", '\u{220f}'),
    ("sum", '\u{2211}'),
    ("minus", '\u{2212}'),
    ("lowast", '\u{2217}'),
    ("radic", '\u{221a}'),
    ("prop", '\u{221d}'),
    ("infin", '\u{221e}'),
    ("ang", '\u{2220}'),
    ("and", '\u{2227}'),
    ("or", '\u{2228}'),
    ("cap", '\u{2229}'),
    ("cup", '\u{222a}'),
    ("int", '\u{222b}'),
    ("there4", '\u{2234}'),
    ("sim", '\u{223c}'),
    ("cong", '\u{2245}'),
    ("asymp", '\u{2248}'),
    ("ne", '\u{2260}'),
    ("equiv", '\u{2261}'),
    ("le", '\u{2264}'),
    ("ge", '\u{2265}'),
    ("sub", '\u{2282}'),
    ("sup", '\u{2283}'),
    ("nsub", '\u{2284}'),
    ("sube", '\u{2286}'),
    ("supe", '\u{2287}'),
    ("oplus", '\u{2295}'),
    ("otimes", '\u{2297}'),
    ("perp", '\u{22a5}'),
    ("sdot", '\u{22c5}'),
    ("lceil", '\u{2308}'),
    ("rceil", '\u{2309}'),
    ("lfloor", '\u{230a}'),
    ("rfloor", '\u{230b}'),
    ("lang", '\u{2329}'),
    ("rang", '\u{232a}'),
    ("loz", '\u{25ca}'),
    ("spades", '\u{2660}'),
    ("clubs", '\u{2663}'),
    ("hearts", '\u{2665}'),
    ("diams", '\u{2666}'),
    // Special characters.
    ("OElig", '\u{152}'),
    ("oelig", '\u{153}'),
    ("Scaron", '\u{160}'),
    ("scaron", '\u{161}'),
    ("Yuml", '\u{178}'),
    ("circ", '\u{2c6}'),
    ("tilde", '\u{2dc}'),
    ("ensp", '\u{2002}'),
    ("emsp", '\u{2003}'),
    ("thinsp", '\u{2009}'),
    ("zwnj", '\u{200c}'),
    ("zwj", '\u{200d}'),
    ("lrm", '\u{200e}'),
    ("rlm", '\u{200f}'),
    ("ndash", '\u{2013}'),
    ("mdash", '\u{2014}'),
    ("lsquo", '\u{2018}'),
    ("rsquo", '\u{2019}'),
    ("sbquo", '\u{201a}'),
    ("ldquo", '\u{201c}'),
    ("rdquo", '\u{201d}'),
    ("bdquo", '\u{201e}'),
    ("dagger", '\u{2020}'),
    ("Dagger", '\u{2021}'),
    ("permil", '\u{2030}'),
    ("lsaquo", '\u{2039}'),
    ("rsaquo", '\u{203a}'),
    ("euro", '\u{20ac}'),
];

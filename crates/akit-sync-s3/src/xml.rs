//! A small XML reader for S3's answers (a listing, an error), what fit reads with Go's
//! `encoding/xml`: elements known by their local names (a namespace prefix dropped), their text
//! with XML's five entities and numeric references expanded, CDATA as text; the declaration,
//! comments, processing instructions and a doctype skipped; attributes read past. A document
//! that is not well formed (a tag not closed, an end tag that does not match) fails.
//!
//! Bounded: the document is an answer's body, bounded by the client; elements nest at most
//! [`MAX_DEPTH`] deep. Nothing indexes or adds past what it checked: an answer is peer input.

/// The deepest elements nest.
pub(crate) const MAX_DEPTH: usize = 64;

/// An element: its local name, its text (its own, not its children's) and its children.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Element {
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) children: Vec<Element>,
}

impl Element {
    /// The first child named `name`.
    pub(crate) fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    /// The text of the first child named `name`; empty when there is none.
    pub(crate) fn text_of(&self, name: &str) -> &str {
        self.child(name).map_or("", |c| c.text.as_str())
    }

    /// The children named `name`.
    pub(crate) fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> {
        self.children.iter().filter(move |c| c.name == name)
    }
}

fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, l)| l)
}

/// Appends `s` to `out` with its entities and character references expanded.
fn unescape(s: &str, out: &mut String) -> Result<(), String> {
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(rest.get(..i).unwrap_or_default());
        let after = rest.get(i.saturating_add(1)..).unwrap_or_default();
        let Some(j) = after.find(';').filter(|j| *j <= 16) else {
            return Err("an & with no entity".into());
        };
        let ent = after.get(..j).unwrap_or_default();
        let c = match ent {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let n = if let Some(h) = ent.strip_prefix("#x").or(ent.strip_prefix("#X")) {
                    u32::from_str_radix(h, 16).ok()
                } else if let Some(d) = ent.strip_prefix('#') {
                    d.parse().ok()
                } else {
                    None
                };
                n.and_then(char::from_u32)
                    .ok_or_else(|| format!("the entity &{ent}; is not one of XML's"))?
            }
        };
        out.push(c);
        rest = after.get(j.saturating_add(1)..).unwrap_or_default();
    }
    out.push_str(rest);
    Ok(())
}

/// Reads the document's root element.
///
/// # Errors
///
/// What makes `doc` not well formed, or not UTF-8.
pub(crate) fn parse(doc: &[u8]) -> Result<Element, String> {
    let doc = std::str::from_utf8(doc)
        .map_err(|e| format!("invalid UTF-8 at byte {}", e.valid_up_to()))?;
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    let mut rest = doc;
    loop {
        let Some(i) = rest.find('<') else {
            if !rest.trim().is_empty() && stack.is_empty() {
                return Err("text outside the root element".into());
            }
            if let Some(top) = stack.last_mut() {
                unescape(rest, &mut top.text)?;
            }
            break;
        };
        let text = rest.get(..i).unwrap_or_default();
        match stack.last_mut() {
            Some(top) => unescape(text, &mut top.text)?,
            None if !text.trim().is_empty() => return Err("text outside the root element".into()),
            None => {}
        }
        let tag = rest.get(i..).unwrap_or_default();
        if let Some(r) = tag.strip_prefix("<!--") {
            let j = r.find("-->").ok_or("a comment not closed")?;
            rest = r.get(j.saturating_add(3)..).unwrap_or_default();
            continue;
        }
        if let Some(r) = tag.strip_prefix("<![CDATA[") {
            let j = r.find("]]>").ok_or("a CDATA section not closed")?;
            let top = stack.last_mut().ok_or("text outside the root element")?;
            top.text.push_str(r.get(..j).unwrap_or_default());
            rest = r.get(j.saturating_add(3)..).unwrap_or_default();
            continue;
        }
        if let Some(r) = tag.strip_prefix("<?") {
            let j = r.find("?>").ok_or("a processing instruction not closed")?;
            rest = r.get(j.saturating_add(2)..).unwrap_or_default();
            continue;
        }
        if let Some(r) = tag.strip_prefix("<!") {
            let j = r.find('>').ok_or("a declaration not closed")?;
            rest = r.get(j.saturating_add(1)..).unwrap_or_default();
            continue;
        }
        let r = tag.get(1..).unwrap_or_default();
        let j = end_of_tag(r).ok_or("a tag not closed")?;
        let inner = r.get(..j).unwrap_or_default();
        rest = r.get(j.saturating_add(1)..).unwrap_or_default();
        if let Some(name) = inner.strip_prefix('/') {
            let name = local(name.trim());
            let el = stack.pop().ok_or("an end tag with no element open")?;
            if el.name != name {
                return Err(format!("</{name}> closes <{}>", el.name));
            }
            close(&mut stack, &mut root, el)?;
            continue;
        }
        let empty = inner.ends_with('/');
        let inner = inner.strip_suffix('/').unwrap_or(inner);
        let name = inner
            .split(|c: char| c.is_whitespace())
            .next()
            .unwrap_or_default();
        if name.is_empty() {
            return Err("a tag with no name".into());
        }
        if root.is_some() {
            return Err("more than one root element".into());
        }
        if stack.len() >= MAX_DEPTH {
            return Err(format!("elements nest past {MAX_DEPTH}"));
        }
        let el = Element {
            name: local(name).to_owned(),
            ..Element::default()
        };
        if empty {
            close(&mut stack, &mut root, el)?;
        } else {
            stack.push(el);
        }
    }
    if !stack.is_empty() {
        return Err("unexpected EOF".into());
    }
    root.ok_or_else(|| "no root element".into())
}

/// Where a tag's `>` is, past quoted attribute values.
fn end_of_tag(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if q == c => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

fn close(stack: &mut [Element], root: &mut Option<Element>, el: Element) -> Result<(), String> {
    match stack.last_mut() {
        Some(parent) => parent.children.push(el),
        None if root.is_none() => *root = Some(el),
        None => return Err("more than one root element".into()),
    }
    Ok(())
}

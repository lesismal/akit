//! The config's reference as resources (fit's `assistant/mcp/docs.go`): `akit://docs/reference`,
//! the whole, and `akit://docs/reference/<chapter>`, a `## ` chapter by the anchor of its title,
//! from the reference built into akit.

use std::sync::OnceLock;

use crate::external::{MAX_RESOURCE_BYTES, NO_RESOURCE};

/// The config's reference; a chapter is under it, by the anchor of its title.
pub const DOCS_URI: &str = "akit://docs/reference";

/// The reference as akit's docs keep it.
const REFERENCE: &str = include_str!("../../../../docs/reference/config.md");

/// A part of the reference under a title of its own: the whole, then the `## ` chapters.
#[derive(Debug, Clone, Default)]
pub struct Chapter {
    /// The anchor of its title; empty for the whole.
    pub slug: String,
    /// Its title.
    pub title: String,
    /// Its text.
    pub text: String,
}

/// The reference, whole and by chapter, made once.
pub fn chapters() -> &'static [Chapter] {
    static DOCS: OnceLock<Vec<Chapter>> = OnceLock::new();
    DOCS.get_or_init(|| split(REFERENCE))
}

/// `md` whole, and its `## ` sections, each with the anchor of its title; a line in a fence is
/// never a title.
#[must_use]
pub fn split(md: &str) -> Vec<Chapter> {
    let mut out = vec![Chapter {
        title: "The config's reference".to_owned(),
        text: md.to_owned(),
        ..Chapter::default()
    }];
    let mut fence = false;
    let mut cur = false;
    for l in md.split_inclusive('\n') {
        if l.starts_with("```") {
            fence = !fence;
        }
        if !fence {
            if let Some(t) = l.strip_prefix("## ") {
                let title = t.trim().to_owned();
                out.push(Chapter {
                    slug: anchor(&title),
                    title,
                    text: String::new(),
                });
                cur = true;
            }
        }
        if cur {
            if let Some(c) = out.last_mut() {
                c.text.push_str(l);
            }
        }
    }
    out
}

/// A title's anchor as GitHub makes it: lower case, spaces as `-`, and only letters, digits, `-`
/// and `_` kept.
#[must_use]
pub fn anchor(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' | 'a'..='z' | '0'..='9' => Some(c),
            _ => None,
        })
        .collect()
}

/// The reference, or a chapter of it, `uri` naming which.
///
/// # Errors
///
/// [`NO_RESOURCE`]: `uri` names no chapter.
pub fn read(uri: &str) -> Result<String, String> {
    let docs = chapters();
    if uri == DOCS_URI {
        return docs
            .first()
            .map(|c| clip(&c.text))
            .ok_or_else(|| NO_RESOURCE.to_owned());
    }
    uri.strip_prefix(DOCS_URI)
        .and_then(|r| r.strip_prefix('/'))
        .and_then(|slug| docs.iter().skip(1).find(|c| c.slug == slug))
        .map(|c| clip(&c.text))
        .ok_or_else(|| NO_RESOURCE.to_owned())
}

/// `text` cut to [`MAX_RESOURCE_BYTES`], saying so.
fn clip(text: &str) -> String {
    if text.len() <= MAX_RESOURCE_BYTES {
        return text.to_owned();
    }
    let mut n = MAX_RESOURCE_BYTES;
    while n > 0 && !text.is_char_boundary(n) {
        n = n.saturating_sub(1);
    }
    format!(
        "{}\n[cut: the rest is past the resource's bound; read a chapter instead]",
        text.get(..n).unwrap_or("")
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn chapters_by_anchor() {
        let md = "# T\n\nintro\n\n## Listeners\n\nx\n\n```\n## not a title\n```\n\n## akit's extensions\n\ny\n";
        let c = split(md);
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].text, md);
        assert_eq!(c[1].slug, "listeners");
        assert!(c[1].text.starts_with("## Listeners\n") && c[1].text.contains("## not a title"));
        assert_eq!(c[2].slug, "akits-extensions");
        assert_eq!(c[2].text, "## akit's extensions\n\ny\n");
        // The reference built in has its chapters, as the docs' contents name them.
        let docs = chapters();
        assert!(docs.iter().any(|c| c.slug == "routes"));
        assert!(
            read(&format!("{DOCS_URI}/routes"))
                .unwrap()
                .starts_with("## Routes")
        );
        assert!(read(&format!("{DOCS_URI}/nope")).is_err());
        assert!(
            read(DOCS_URI).unwrap().ends_with("read a chapter instead]")
                || docs[0].text.len() <= MAX_RESOURCE_BYTES
        );
    }
}

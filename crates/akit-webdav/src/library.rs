//! `library` (I221, fit's `handler/webdav/library.go`): a media library served read-only over
//! WebDAV, in `root`'s place, for Infuse, Kodi, VLC and the like: the files of the items that can
//! be served (renditions, audio, subtitles, posters; not sidecars) at their paths under their
//! roots, the roots merged into one tree (a path two roots hold is the first root's).
//!
//! The tree is built from the library's catalog, once a catalog, and kept until a scan makes
//! another: Stat, listings and PROPFIND touch no disk. A file is opened through the library's
//! checks (`Library::open_file`): one changed since the scan is 404, one whose path now leads out
//! of its root 403; it is sent from the open file.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use akio_webdav::{Content, DavPath, FileSystem, Metadata};
use akit_media::library::{self, Library, catalog::Catalog, catalog::File};

/// A node of the tree.
enum Node {
    /// A directory: its members' names, and its newest member's time.
    Dir(BTreeSet<String>, Option<SystemTime>),
    /// A file of the catalog.
    File(File),
}

/// The tree of one catalog, by path (`/a/b`, the root `/`).
struct Tree {
    of: Arc<Catalog>,
    nodes: BTreeMap<String, Node>,
}

impl Tree {
    fn build(cat: &Arc<Catalog>) -> Tree {
        let mut nodes = BTreeMap::new();
        nodes.insert("/".to_owned(), Node::Dir(BTreeSet::new(), cat.scanned));
        let mut add = |f: &File| {
            let rel = f.path.trim_matches('/');
            if rel.is_empty()
                || rel
                    .split('/')
                    .any(|s| s.is_empty() || s == "." || s == "..")
            {
                return;
            }
            let full = format!("/{rel}");
            // The first root's file keeps a path two roots hold.
            if nodes.contains_key(&full) {
                return;
            }
            let mut parent = "/".to_owned();
            let segs: Vec<&str> = rel.split('/').collect();
            for (i, seg) in segs.iter().enumerate() {
                let path = if parent == "/" {
                    format!("/{seg}")
                } else {
                    format!("{parent}/{seg}")
                };
                if let Some(Node::Dir(members, newest)) = nodes.get_mut(&parent) {
                    members.insert((*seg).to_owned());
                    if newest.is_none_or(|t| t < f.modified) {
                        *newest = Some(f.modified);
                    }
                }
                if i.saturating_add(1) == segs.len() {
                    nodes.entry(path).or_insert_with(|| Node::File(f.clone()));
                    return;
                }
                if matches!(nodes.get(&path), Some(Node::File(_))) {
                    // A file where another root has a directory: the file stays.
                    return;
                }
                nodes
                    .entry(path.clone())
                    .or_insert_with(|| Node::Dir(BTreeSet::new(), None));
                parent = path;
            }
        };
        for it in cat.items.iter().filter(|it| it.error.is_empty()) {
            for r in it.renditions.iter().chain(&it.audio) {
                add(&r.file);
            }
            for s in &it.subtitles {
                add(&s.file);
            }
            if let Some(p) = &it.poster {
                add(p);
            }
        }
        Tree {
            of: Arc::clone(cat),
            nodes,
        }
    }
}

/// The library's tree as a file system.
pub(crate) struct LibraryFs {
    /// The engine's key in the libraries' registry, once the engine is set.
    pub(crate) key: Arc<OnceLock<usize>>,
    pub(crate) name: String,
    tree: Mutex<Option<Arc<Tree>>>,
}

fn not_found() -> io::Error {
    io::Error::from(io::ErrorKind::NotFound)
}

fn read_only() -> io::Error {
    io::Error::from(io::ErrorKind::PermissionDenied)
}

impl LibraryFs {
    pub(crate) fn new(key: Arc<OnceLock<usize>>, name: String) -> LibraryFs {
        LibraryFs {
            key,
            name,
            tree: Mutex::new(None),
        }
    }

    /// The library, when the running config loads it.
    pub(crate) fn library(&self) -> Option<Arc<Library>> {
        library::lookup(*self.key.get()?, &self.name)
    }

    /// Whether the library is loaded and its first scan ended.
    pub(crate) fn ready(&self) -> bool {
        self.library()
            .is_some_and(|l| l.with_catalog(|c| c.scanned.is_some()))
    }

    /// The tree of the library's current catalog, built once a catalog.
    fn tree(&self) -> io::Result<Arc<Tree>> {
        let l = self.library().ok_or_else(not_found)?;
        let cat = l.catalog();
        let mut t = self.tree.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tree) = t.as_ref().filter(|tr| Arc::ptr_eq(&tr.of, &cat)) {
            return Ok(Arc::clone(tree));
        }
        let tree = Arc::new(Tree::build(&cat));
        *t = Some(Arc::clone(&tree));
        Ok(tree)
    }
}

/// A file's metadata as the catalog has it, its ETag from its size and time, as PROPFIND gives.
fn file_meta(f: &File) -> Metadata {
    Metadata::file(f.size, Some(f.modified))
}

impl FileSystem for LibraryFs {
    fn metadata(&self, path: &DavPath) -> io::Result<Metadata> {
        let tree = self.tree()?;
        match tree.nodes.get(path.as_str()) {
            Some(Node::Dir(_, newest)) => Ok(Metadata::dir(*newest)),
            Some(Node::File(f)) => Ok(file_meta(f)),
            None => Err(not_found()),
        }
    }

    fn read_dir(&self, path: &DavPath) -> io::Result<Vec<String>> {
        let tree = self.tree()?;
        match tree.nodes.get(path.as_str()) {
            Some(Node::Dir(members, _)) => Ok(members.iter().cloned().collect()),
            Some(Node::File(_)) => Err(io::Error::from(io::ErrorKind::NotADirectory)),
            None => Err(not_found()),
        }
    }

    fn read(&self, path: &DavPath) -> io::Result<Content> {
        let tree = self.tree()?;
        let Some(Node::File(f)) = tree.nodes.get(path.as_str()) else {
            return Err(not_found());
        };
        let l = self.library().ok_or_else(not_found)?;
        match l.open_file(f) {
            Ok(h) => {
                let len = h.size;
                Ok(Content::File {
                    file: h.into_file(),
                    len,
                })
            }
            Err(library::Error::Changed) => Err(not_found()),
            Err(library::Error::Outside) => Err(read_only()),
            Err(e) => Err(io::Error::other(format!("{e:?}"))),
        }
    }

    fn write(&self, _: &DavPath, _: &[u8]) -> io::Result<()> {
        Err(read_only())
    }

    fn create_dir(&self, _: &DavPath) -> io::Result<()> {
        Err(read_only())
    }

    fn remove_file(&self, _: &DavPath) -> io::Result<()> {
        Err(read_only())
    }

    fn remove_dir(&self, _: &DavPath) -> io::Result<()> {
        Err(read_only())
    }

    fn rename(&self, _: &DavPath, _: &DavPath) -> io::Result<()> {
        Err(read_only())
    }
}

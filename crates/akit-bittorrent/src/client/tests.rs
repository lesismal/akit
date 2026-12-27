//! fit's `bittorrent/role_test.go`, `role_edges_test.go` and `state_test.go`, ported (I152): a
//! download between two roles on loopback, a restart resuming without a check, a magnet link's
//! .torrent kept, reloads in place and by a new client, a port taken, the state's refusals, a
//! broken torrent kept listed, the API's refusals, fit's own state file read and written back.
//! The DHT and LSD are off: nothing leaves the loopback.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use akio_bittorrent::metainfo::{Builder, MetaInfo};
use akit_roles::host::Manager;

use super::{AddRequest, ApiError, CLIENT, ClientApi, Source};

pub(crate) fn data(n: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x.to_le_bytes()[0]
        })
        .collect()
}

/// JSON without its whitespace.
pub(crate) fn compact(s: &str) -> String {
    s.split_whitespace().collect()
}

/// A directory of the test's own under the system's temporary one, removed when it is dropped,
/// a failed test's too.
#[derive(Debug)]
pub(crate) struct TempDir(PathBuf);

impl std::ops::Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn tmp(name: &str) -> TempDir {
    let d = std::env::temp_dir().join(format!("akit-bt-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    TempDir(d)
}

/// The client listening on port 0: where it listens is asked (`ClientApi::listen_addr`).
pub(crate) const ANY: &str = "127.0.0.1:0";

/// The role on an engine of the test's own, which the client joins (akio's A283) as it joins the
/// listeners' engine under `akit run`: UDP threads for its socket, client threads for URLs.
pub(crate) struct Env {
    pub(crate) engine: Arc<akio::Engine>,
    pub(crate) roles: Manager,
    dir: PathBuf,
    /// The directory the role was started in when it owns it ([`Env::start_in`]): removed after
    /// the role and its engine have stopped.
    tmp: Option<TempDir>,
}

impl Drop for Env {
    fn drop(&mut self) {
        self.roles.stop(Duration::ZERO);
        self.engine.shutdown();
        self.engine.wait();
    }
}

fn member(dir: &Path, listen: &str, extra: &str) -> String {
    format!(
        r#"{{"bittorrent": {{"client": {{"listen": "{listen}", "data_dir": {:?}, "dht": false, "save_interval": "100ms"{extra}}}}}}}"#,
        dir.join("data").to_str().unwrap()
    )
}

/// A started engine as `akit run`'s listeners' engine is without listeners: client threads and
/// UDP threads.
pub(crate) fn engine() -> Arc<akio::Engine> {
    let engine = akio::Engine::builder()
        .client_threads(1)
        .udp_client_threads(1)
        .build()
        .unwrap();
    engine.start().unwrap();
    Arc::new(engine)
}

impl Env {
    pub(crate) fn start(dir: &Path, listen: &str, extra: &str) -> Env {
        // Client threads for .torrent URLs, UDP threads for the client's socket.
        let engine = engine();
        let mut env = Env {
            roles: Manager::new(&[CLIENT], Arc::clone(&engine), None),
            engine,
            dir: dir.to_path_buf(),
            tmp: None,
        };
        env.apply(listen, extra).unwrap();
        env
    }

    /// [`Env::start`] in `dir`, which the role keeps and removes when it is dropped.
    pub(crate) fn start_in(dir: TempDir, listen: &str, extra: &str) -> Env {
        let mut env = Env::start(&dir, listen, extra);
        env.tmp = Some(dir);
        env
    }

    pub(crate) fn apply(&mut self, listen: &str, extra: &str) -> Result<(), String> {
        let doc = member(&self.dir, listen, extra);
        let config = akit_config::from_json(&doc, None).unwrap_or_else(|e| panic!("{doc}\n{e}"));
        let errs = self.roles.apply(&config);
        if errs.is_empty() {
            Ok(())
        } else {
            Err(errs.join("; "))
        }
    }

    pub(crate) fn api(&self) -> ClientApi {
        ClientApi::of(&self.roles.api(super::ID).unwrap()).unwrap()
    }

    pub(crate) fn downloads(&self) -> PathBuf {
        self.dir.join("data").join("downloads")
    }
}

pub(crate) fn wait_for(what: &str, secs: u64, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn torrent(payload: &[u8]) -> MetaInfo {
    let mi = Builder::new("t.bin")
        .piece_length(64 * 1024)
        .build_bytes(payload)
        .unwrap();
    MetaInfo::parse(&mi.to_bytes()).unwrap()
}

/// A seeder role holding `payload` as `t.bin`, its torrent added, seeding.
fn seeder(name: &str, payload: &[u8]) -> (Env, MetaInfo, String) {
    let env = Env::start_in(tmp(name), ANY, "");
    std::fs::write(env.downloads().join("t.bin"), payload).unwrap();
    let mi = torrent(payload);
    let s = env
        .api()
        .add(Source::Torrent(mi.to_bytes()), AddRequest::default())
        .unwrap();
    let id = s.id.clone();
    let api = env.api();
    wait_for("the seeder's check", 20, || {
        api.get(&id).is_ok_and(|s| s.state == "seeding")
    });
    (env, mi, id)
}

/// fit's `TestDownload`, `TestRestartResumes`: a download between two roles, the leecher
/// restarted resuming without reading its data, the list kept with the torrent complete.
#[test]
fn download_and_restart_without_a_check() {
    let payload = data(2 << 20, 5);
    let (seed, mi, id) = seeder("dl-seed", &payload);
    let seed_addr = seed.api().listen_addr().unwrap();
    let dir = tmp("dl-leech");
    let mut leech = Env::start(&dir, ANY, "");
    let req = AddRequest {
        peers: vec![seed_addr],
        ..AddRequest::default()
    };
    leech
        .api()
        .add(Source::Torrent(mi.to_bytes()), req)
        .unwrap();
    let api = leech.api();
    wait_for("the download", 60, || {
        api.get(&id).is_ok_and(|s| s.complete)
    });
    assert!(std::fs::read(leech.downloads().join("t.bin")).unwrap() == payload);
    // The saver notes the completion.
    wait_for("the completion saved", 10, || {
        std::fs::read_to_string(dir.join("data/torrents.json"))
            .is_ok_and(|s| compact(&s).contains("\"completed\":true"))
    });
    assert!(
        dir.join("data/torrents")
            .join(format!("{id}.torrent"))
            .exists()
    );
    leech.roles.stop(Duration::ZERO);
    assert!(
        dir.join("data/resume")
            .join(format!("{id}.resume"))
            .exists()
    );
    drop(leech);
    let leech = Env::start(&dir, ANY, "");
    let api = leech.api();
    wait_for("the restart", 20, || {
        api.get(&id).is_ok_and(|s| s.state == "seeding")
    });
    let s = api.get(&id).unwrap();
    assert_eq!(s.pieces_checked, 0, "a restart read the data again: {s:?}");
    assert!(s.complete);
    assert!(s.added.ends_with('Z'), "{}", s.added);
}

/// fit's `TestMagnetSaved`: a torrent added by magnet link gets its metadata from a peer, its
/// .torrent is saved, and a restart restores it from the file.
#[test]
fn a_magnet_links_torrent_is_kept() {
    let payload = data(1 << 20, 9);
    let (seed, mi, id) = seeder("mag-seed", &payload);
    let dir = tmp("mag-leech");
    let leech = Env::start(&dir, ANY, "");
    let req = AddRequest {
        peers: vec![seed.api().listen_addr().unwrap()],
        ..AddRequest::default()
    };
    let s = leech
        .api()
        .add(Source::Magnet(mi.magnet().to_string()), req)
        .unwrap();
    assert_eq!(s.id, id);
    let api = leech.api();
    wait_for("the magnet's download", 60, || {
        api.get(&id).is_ok_and(|s| s.complete)
    });
    let path = dir.join("data/torrents").join(format!("{id}.torrent"));
    wait_for("its .torrent saved", 10, || path.exists());
    assert_eq!(
        MetaInfo::parse(&std::fs::read(&path).unwrap())
            .unwrap()
            .info_hash,
        mi.info_hash
    );
    drop(leech);
    let leech = Env::start(&dir, ANY, "");
    let s = leech.api().get(&id).unwrap();
    assert_eq!(s.name, "t.bin");
    assert!(s.state != "error", "{s:?}");
}

/// fit's `TestReloadLimits` and `TestListenChange`: new rates, connections per torrent and upload
/// slots keep the client and change in place (akio's A284); a port taken
/// brings the old client back; a new `listen` makes a new client that keeps the torrents.
#[test]
fn reloads_in_place_and_by_a_new_client() {
    let payload = data(512 << 10, 3);
    let (mut seed, _mi, id) = seeder("reload", &payload);
    let api = seed.api();
    let addr = api.listen_addr().unwrap();
    seed.apply(
        ANY,
        r#", "limits": {"upload_rate": 1048576, "seed_ratio": 5, "max_conns_per_torrent": 7, "upload_slots": 2}"#,
    )
    .unwrap();
    assert_eq!(
        api.listen_addr(),
        Some(addr),
        "a reload of limits made a new client"
    );
    let l = api.client_limits().unwrap();
    assert_eq!((l.max_peers_per_torrent, l.upload_slots), (7, 2));
    assert_eq!(l.rate_limits.upload, Some(1_048_576));
    assert_eq!(api.get(&id).unwrap().state, "seeding");
    // A port taken: the reload fails, the old client back.
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let tp = taken.local_addr().unwrap().port();
    let e = seed.apply(&format!("127.0.0.1:{tp}"), "").unwrap_err();
    assert!(e.contains("listen on"), "{e}");
    // Back on its own `listen`: port 0 again, wherever that binds now, not the port taken.
    assert_ne!(api.listen_addr().unwrap().port(), tp);
    wait_for("the torrent back", 20, || {
        api.get(&id).is_ok_and(|s| s.state == "seeding")
    });
    // A new port (another `listen`, localhost's, on port 0): a new client with the torrent,
    // resumed without a check.
    seed.apply("localhost:0", "").unwrap();
    // The old client closes before the new one binds: port 0 may hand it any port, the old
    // one's too. It listens.
    assert!(api.listen_addr().is_some());
    wait_for("the torrent moved", 20, || {
        api.get(&id).is_ok_and(|s| s.state == "seeding")
    });
    assert_eq!(api.get(&id).unwrap().pieces_checked, 0);
}

/// fit's `TestBadState`: a state file that does not read keeps the role from starting, rather
/// than be overwritten; temporary files a crash left are removed.
#[test]
fn a_bad_state_keeps_the_role_from_starting() {
    let h = "ab".repeat(20);
    for (doc, want) in [
        ("{nope".to_owned(), "the state cannot be read"),
        (
            r#"{"version": 2, "torrents": []}"#.to_owned(),
            "of version 2",
        ),
        (
            format!(
                r#"{{"version": 1, "torrents": [{{"id": "{h}", "dir": "/x"}}, {{"id": "{h}", "dir": "/x"}}]}}"#
            ),
            "twice",
        ),
        (
            format!(r#"{{"version": 1, "torrents": [{{"id": "{h}", "dir": "rel"}}]}}"#),
            "not absolute",
        ),
        (
            r#"{"version": 1, "torrents": [{"id": "XYZ", "dir": "/x"}]}"#.to_owned(),
            "40 lowercase hex digits",
        ),
    ] {
        let dir = tmp("bad");
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/torrents.json"), &doc).unwrap();
        std::fs::write(dir.join("data/.torrents.json.tmp-1"), "x").unwrap();
        let engine = engine();
        let mut roles = Manager::new(&[CLIENT], Arc::clone(&engine), None);
        let config = akit_config::from_json(&member(&dir, ANY, ""), None).unwrap();
        let errs = roles.apply(&config);
        assert!(errs.iter().any(|e| e.contains(want)), "{doc}: {errs:?}");
        assert!(roles.running().is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.join("data/torrents.json")).unwrap(),
            doc
        );
        assert!(!dir.join("data/.torrents.json.tmp-1").exists());
        engine.shutdown();
        engine.wait();
    }
}

/// fit's `TestBrokenTorrentKept` and its state file read and written back: a torrent whose
/// .torrent is gone and that has no magnet link stays listed with its error; members akit does
/// not read (a category, own limits, `alt_speed`) are written back as fit wrote them.
#[test]
fn fits_state_file_and_a_broken_torrent() {
    let dir = tmp("fitstate");
    let h = "cd".repeat(20);
    let dl = dir.join("dl");
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(
        dir.join("data/torrents.json"),
        format!(
            r#"{{"version": 1, "saved": "2026-11-09T00:00:00Z", "alt_speed": "on", "torrents": [{{"id": "{h}", "name": "gone", "dir": {:?}, "added": "2026-11-09T00:00:00Z", "category": "films", "limits": {{"upload_rate": 5}}, "priorities": [1, 0]}}]}}"#,
            dl.to_str().unwrap()
        ),
    )
    .unwrap();
    let env = Env::start(&dir, ANY, "");
    let s = env.api().get(&h).unwrap();
    assert_eq!(s.state, "error");
    assert!(
        s.error
            .contains("neither its .torrent file nor a magnet link"),
        "{}",
        s.error
    );
    // A change of the list writes the file back with what akit does not read.
    let payload = data(64 << 10, 1);
    env.api()
        .add(
            Source::Torrent(torrent(&payload).to_bytes()),
            AddRequest {
                paused: true,
                ..AddRequest::default()
            },
        )
        .unwrap();
    let text = compact(&std::fs::read_to_string(dir.join("data/torrents.json")).unwrap());
    for want in [
        r#""alt_speed":"on""#,
        r#""category":"films""#,
        r#""limits":{"upload_rate":5}"#,
        r#""priorities":[1,0]"#,
        r#""name":"gone""#,
        r#""paused":true"#,
        r#""version":1"#,
    ] {
        assert!(text.contains(want), "{want} not in {text}");
    }
}

/// fit's `TestAPIRefusals`: bad input, max_torrents, no such torrent; pause, resume, the
/// console's routes and removal with the data.
#[test]
fn the_apis_refusals_and_removal() {
    let dir = tmp("api");
    let env = Env::start(&dir, ANY, r#", "limits": {"max_torrents": 1}"#);
    let api = env.api();
    assert!(matches!(
        api.add(Source::Torrent(b"nope".to_vec()), AddRequest::default()),
        Err(ApiError::BadRequest(_))
    ));
    assert!(matches!(
        api.add(Source::Magnet("magnet:?nope".into()), AddRequest::default()),
        Err(ApiError::BadRequest(_))
    ));
    let payload = data(128 << 10, 2);
    std::fs::write(env.downloads().join("t.bin"), &payload).unwrap();
    let mi = torrent(&payload);
    let s = api
        .add(Source::Torrent(mi.to_bytes()), AddRequest::default())
        .unwrap();
    let other = torrent(&data(1000, 4));
    assert!(matches!(
        api.add(Source::Torrent(other.to_bytes()), AddRequest::default()),
        Err(ApiError::TooMany)
    ));
    assert_eq!(api.get(&"00".repeat(20)), Err(ApiError::NotFound));
    assert_eq!(api.remove(&"00".repeat(20), false), Err(ApiError::NotFound));
    wait_for("seeding", 20, || {
        api.get(&s.id).is_ok_and(|s| s.state == "seeding")
    });
    assert!(api.set_paused(&s.id, true).unwrap().paused);
    wait_for("paused", 10, || {
        api.get(&s.id).is_ok_and(|s| s.state == "paused")
    });
    api.set_paused(&s.id, false).unwrap();
    wait_for("resumed", 10, || {
        api.get(&s.id).is_ok_and(|s| s.state == "seeding")
    });
    // The pages.
    let pages = super::pages::Pages::new(api.clone());
    let r = pages.answer("/api/torrents");
    let body = String::from_utf8(r.body).unwrap();
    assert!(
        body.contains(&format!(r#""id":"{}""#, s.id)) && body.contains(r#""total":1"#),
        "{body}"
    );
    assert_eq!(pages.answer(&format!("/api/torrents/{}", s.id)).status, 200);
    assert_eq!(pages.answer("/api/torrents/nope").status, 404);
    // Removed with its data.
    api.remove(&s.id, true).unwrap();
    assert!(!env.downloads().join("t.bin").exists());
    assert!(api.list().unwrap().is_empty());
    assert!(
        !dir.join("data/torrents")
            .join(format!("{}.torrent", s.id))
            .exists()
    );
}

fn named(name: &str, payload: &[u8]) -> MetaInfo {
    let mi = Builder::new(name)
        .piece_length(64 * 1024)
        .build_bytes(payload)
        .unwrap();
    MetaInfo::parse(&mi.to_bytes()).unwrap()
}

/// fit's `TestCategories` (I153): a torrent added in a category downloads into its directory,
/// a magnet link's too, its storage made there once its info came (akio's A286); an unknown one is
/// refused; the category is kept across a restart.
#[test]
fn categories_and_a_magnet_links_directory() {
    let payload = data(1 << 20, 41);
    let (seed, mi, id) = seeder("cat-seed", &payload);
    let peer = seed.api().listen_addr().unwrap();
    let dir = tmp("cat-leech");
    let cats = r#", "categories": [{"name": "films", "dir": "f"}, {"name": "iso"}]"#;
    let leech = Env::start(&dir, ANY, cats);
    let api = leech.api();
    assert!(matches!(
        api.add(
            Source::Torrent(mi.to_bytes()),
            AddRequest {
                category: "nope".into(),
                ..AddRequest::default()
            }
        ),
        Err(ApiError::BadRequest(_))
    ));
    let s = api
        .add(
            Source::Magnet(mi.magnet().to_string()),
            AddRequest {
                peers: vec![peer],
                category: "films".into(),
                ..AddRequest::default()
            },
        )
        .unwrap();
    assert_eq!(s.category, "films");
    assert!(s.dir.ends_with("downloads/f"), "{}", s.dir);
    wait_for("the magnet's download", 60, || {
        api.get(&id).is_ok_and(|s| s.complete)
    });
    let f = leech.downloads().join("f/t.bin");
    assert!(std::fs::read(&f).unwrap() == payload);
    assert!(
        !leech.downloads().join("t.bin").exists(),
        "left in download_dir"
    );
    // A .torrent in the other category.
    let p2 = data(256 << 10, 42);
    let mi2 = named("two.bin", &p2);
    std::fs::create_dir_all(leech.downloads().join("iso")).unwrap();
    std::fs::write(leech.downloads().join("iso/two.bin"), &p2).unwrap();
    let s2 = api
        .add(
            Source::Torrent(mi2.to_bytes()),
            AddRequest {
                category: "iso".into(),
                ..AddRequest::default()
            },
        )
        .unwrap();
    wait_for("the second's check", 20, || {
        api.get(&s2.id).is_ok_and(|s| s.state == "seeding")
    });
    drop(leech);
    let leech = Env::start(&dir, ANY, cats);
    assert_eq!(leech.api().get(&id).unwrap().category, "films");
    assert_eq!(leech.api().get(&s2.id).unwrap().category, "iso");
}

/// fit's `TestQueue` (I153): past max_active_downloads a torrent is queued, and starts when
/// the one ahead is removed; a queue position moves one ahead; past max_active_seeds a seed is
/// queued, and starts when the one ahead is paused.
#[test]
fn the_queue() {
    let dir = tmp("queue");
    let env = Env::start(
        &dir,
        ANY,
        r#", "limits": {"max_active_downloads": 1, "max_active_seeds": 1}"#,
    );
    let api = env.api();
    // Two downloads with no peer: they download for ever.
    let a = api
        .add(
            Source::Torrent(named("a.bin", &data(100_000, 1)).to_bytes()),
            AddRequest::default(),
        )
        .unwrap();
    let b = api
        .add(
            Source::Torrent(named("b.bin", &data(100_000, 2)).to_bytes()),
            AddRequest::default(),
        )
        .unwrap();
    wait_for("a downloading", 10, || {
        api.get(&a.id).is_ok_and(|s| s.state == "downloading")
    });
    let st = api.get(&b.id).unwrap();
    assert_eq!(
        (st.state.as_str(), st.held.as_str(), st.queue_position),
        ("queued", "queued", 1)
    );
    // b moved ahead: a is queued.
    api.set_queue_position(&b.id, 0).unwrap();
    wait_for("b downloading", 10, || {
        api.get(&b.id).is_ok_and(|s| s.state == "downloading")
    });
    assert_eq!(api.get(&a.id).unwrap().held, "queued");
    // b removed: a starts.
    api.remove(&b.id, false).unwrap();
    wait_for("a downloading again", 10, || {
        api.get(&a.id).is_ok_and(|s| s.state == "downloading")
    });
    // Seeds: two complete torrents, one seeding at once.
    for (n, seed) in [("s1.bin", 3), ("s2.bin", 4)] {
        std::fs::write(env.downloads().join(n), data(80_000, seed)).unwrap();
    }
    let s1 = api
        .add(
            Source::Torrent(named("s1.bin", &data(80_000, 3)).to_bytes()),
            AddRequest::default(),
        )
        .unwrap();
    let s2 = api
        .add(
            Source::Torrent(named("s2.bin", &data(80_000, 4)).to_bytes()),
            AddRequest::default(),
        )
        .unwrap();
    // A seed first checks its data, paused or not: then the queue holds the second.
    wait_for("s1 seeding", 20, || {
        api.get(&s1.id).is_ok_and(|s| s.state == "seeding")
    });
    wait_for("s2 queued", 20, || {
        api.get(&s2.id)
            .is_ok_and(|s| s.state == "queued" && s.complete)
    });
    api.set_paused(&s1.id, true).unwrap();
    wait_for("s2 seeding", 20, || {
        api.get(&s2.id).is_ok_and(|s| s.state == "seeding")
    });
}

/// fit's `TestDiskFree` (I153): a download is not started short of min_free_bytes, and starts
/// once a reload asks for less; one running is held when a reload asks for more than is free.
#[test]
fn the_disk_check() {
    let dir = tmp("disk");
    let huge = r#", "limits": {"min_free_bytes": 9000000000000000000}"#;
    let mut env = Env::start(&dir, ANY, huge);
    let api = env.api();
    let s = api
        .add(
            Source::Torrent(named("d.bin", &data(100_000, 5)).to_bytes()),
            AddRequest::default(),
        )
        .unwrap();
    let st = api.get(&s.id).unwrap();
    assert_eq!(st.held, "disk", "{st:?}");
    assert!(st.error.contains("min_free_bytes"), "{}", st.error);
    env.apply(ANY, r#", "limits": {"min_free_bytes": 1}"#)
        .unwrap();
    wait_for("started", 10, || {
        api.get(&s.id).is_ok_and(|s| s.state == "downloading")
    });
    env.apply(ANY, huge).unwrap();
    wait_for("held for the disk", 10, || {
        api.get(&s.id)
            .is_ok_and(|s| s.held == "disk" && s.state == "paused")
    });
}

/// fit's `TestWatchDir` (I153): .torrent and .magnet files taken once settled, a category's
/// subdirectory, bad and empty files set aside with why, hidden and other files left alone, one
/// already held counted as done.
#[test]
fn watch_dir() {
    let dir = tmp("watch");
    let w = dir.join("w");
    std::fs::create_dir_all(w.join("films")).unwrap();
    let env = Env::start(
        &dir,
        ANY,
        &format!(
            r#", "watch_dir": {:?}, "watch_interval": "100ms", "categories": [{{"name": "films"}}]"#,
            w.to_str().unwrap()
        ),
    );
    let api = env.api();
    let one = named("one.bin", &data(50_000, 6));
    let two = named("two.bin", &data(50_000, 7));
    std::fs::write(w.join("one.torrent"), one.to_bytes()).unwrap();
    std::fs::write(
        w.join("films/two.magnet"),
        format!("\n  {}\n", two.magnet()),
    )
    .unwrap();
    std::fs::write(w.join("bad.torrent"), b"nope").unwrap();
    std::fs::write(w.join("empty.magnet"), b"\n\n").unwrap();
    std::fs::write(w.join(".hidden.torrent"), one.to_bytes()).unwrap();
    std::fs::write(w.join("other.txt"), b"x").unwrap();
    wait_for("both added", 20, || api.list().is_ok_and(|l| l.len() == 2));
    let l = api.list().unwrap();
    assert!(
        l.iter()
            .any(|s| s.name == "one.bin" && s.category.is_empty())
    );
    assert!(
        l.iter()
            .any(|s| s.id == two.info_hash.to_hex() && s.category == "films")
    );
    wait_for("set aside", 10, || {
        w.join(".failed/bad.torrent").exists() && w.join(".failed/empty.magnet").exists()
    });
    assert!(w.join(".done/one.torrent").exists() && w.join("films/.done/two.magnet").exists());
    assert!(
        std::fs::read_to_string(w.join(".failed/bad.torrent.error"))
            .unwrap()
            .contains("bad request")
            || std::fs::read_to_string(w.join(".failed/bad.torrent.error"))
                .unwrap()
                .len()
                > 1
    );
    assert!(w.join(".hidden.torrent").exists() && w.join("other.txt").exists());
    // One already held: done.
    std::fs::write(w.join("again.torrent"), one.to_bytes()).unwrap();
    wait_for("the duplicate done", 10, || {
        w.join(".done/again.torrent").exists()
    });
    assert_eq!(api.list().unwrap().len(), 2);
}

/// A server of the test's own: each request's path answered by `routes`, the connection closed.
fn http_server(routes: Vec<(&'static str, Vec<u8>)>) -> std::net::SocketAddr {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { break };
            let routes = routes.clone();
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut b = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut b) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&b[..n]),
                    }
                }
                let text = String::from_utf8_lossy(&head);
                let path = text.split(' ').nth(1).unwrap_or("").to_owned();
                if let Some((_, resp)) = routes.iter().find(|(p, _)| *p == path) {
                    if resp.is_empty() {
                        // Never answers.
                        std::thread::sleep(Duration::from_secs(5));
                        return;
                    }
                    let _ = s.write_all(resp);
                } else {
                    let _ = s.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
            });
        }
    });
    addr
}

/// fit's `TestAddURL` (I153): a .torrent by URL, through a redirect, a redirect to a magnet
/// link; a bad scheme, a 404, a redirect loop, a server that never answers within url_timeout,
/// a body past the bound.
#[test]
fn add_by_url() {
    let dir = tmp("url");
    let env = Env::start(&dir, ANY, r#", "url_timeout": "500ms""#);
    let api = env.api();
    let a = named("a.bin", &data(50_000, 8));
    let b = named("b.bin", &data(50_000, 9));
    let ok = |body: &[u8]| {
        let mut r = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-bittorrent\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        r.extend_from_slice(body);
        r
    };
    let redirect = |to: &str| {
        format!(
            "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .into_bytes()
    };
    let big =
        b"HTTP/1.1 200 OK\r\nContent-Length: 40000000\r\nConnection: close\r\n\r\nxxxx".to_vec();
    let addr = http_server(vec![
        ("/a.torrent", ok(&a.to_bytes())),
        ("/go", redirect("/a.torrent")),
        ("/mag", redirect(&b.magnet().to_string())),
        ("/loop", redirect("/loop")),
        ("/slow", Vec::new()),
        ("/big", big),
    ]);
    let url = |p: &str| format!("http://{addr}{p}");
    let s = api
        .add_url(&url("/a.torrent"), AddRequest::default())
        .unwrap();
    assert_eq!(s.name, "a.bin");
    api.remove(&s.id, false).unwrap();
    assert_eq!(
        api.add_url(&url("/go"), AddRequest::default())
            .unwrap()
            .name,
        "a.bin"
    );
    assert_eq!(
        api.add_url(&url("/mag"), AddRequest::default()).unwrap().id,
        b.info_hash.to_hex()
    );
    assert!(matches!(
        api.add_url("ftp://x/y", AddRequest::default()),
        Err(ApiError::BadRequest(_))
    ));
    for (p, want) in [
        ("/nope", "HTTP 404"),
        ("/loop", "redirects"),
        ("/slow", "timed out"),
        ("/big", ""),
    ] {
        match api.add_url(&url(p), AddRequest::default()) {
            Err(ApiError::Fetch(why)) => assert!(why.contains(want), "{p}: {why}"),
            r => panic!("{p}: {r:?}"),
        }
    }
}

/// fit's `TestTorrentLimits` and `TestAltSpeed` (I154): a category's limits on its torrents, a
/// torrent's own over them, kept across a restart; the alternative rates turned on and off by
/// the API, following a schedule that holds all day, the choice kept across a restart, and a
/// reload without `alt_speed` going back to the client's rates.
#[test]
fn limits_and_alt_speed() {
    use akit_config::bittorrent::BitTorrentTorrentLimits;
    let dir = tmp("limits");
    let cfg = r#", "limits": {"upload_rate": 1000, "download_rate": 2000}, "categories": [{"name": "c", "limits": {"upload_rate": 300, "download_rate": -1}}], "alt_speed": {"upload_rate": 10, "download_rate": 20, "schedules": [{"from": "00:00", "to": "24:00"}], "time_zone": "utc"}"#;
    let mut env = Env::start(&dir, ANY, cfg);
    let api = env.api();
    // The schedule holds all day: the alternative rates hold.
    assert_eq!(api.alt_speed().unwrap(), ("auto".to_owned(), true));
    assert_eq!(api.client_rates(), Some((Some(10), Some(20))));
    assert_eq!(api.set_alt_speed("off").unwrap(), ("off".to_owned(), false));
    assert_eq!(api.client_rates(), Some((Some(1000), Some(2000))));
    assert!(matches!(
        api.set_alt_speed("nope"),
        Err(ApiError::BadRequest(_))
    ));
    let s = api
        .add(
            Source::Torrent(named("l.bin", &data(50_000, 11)).to_bytes()),
            AddRequest {
                category: "c".into(),
                ..AddRequest::default()
            },
        )
        .unwrap();
    assert_eq!(api.torrent_rates(&s.id), Some((Some(300), None)));
    let own = BitTorrentTorrentLimits {
        download_rate: 77,
        ..BitTorrentTorrentLimits::default()
    };
    api.set_torrent_limits(&s.id, own).unwrap();
    assert_eq!(api.torrent_rates(&s.id), Some((Some(300), Some(77))));
    drop(env);
    env = Env::start(&dir, ANY, cfg);
    let api = env.api();
    assert_eq!(
        api.alt_speed().unwrap(),
        ("off".to_owned(), false),
        "the choice kept"
    );
    assert_eq!(
        api.torrent_rates(&s.id),
        Some((Some(300), Some(77))),
        "the limits kept"
    );
    assert_eq!(api.get(&s.id).unwrap().category, "c");
    api.set_alt_speed("on").unwrap();
    assert_eq!(api.client_rates(), Some((Some(10), Some(20))));
    // A reload without alt_speed: the client's rates, whatever the choice.
    env.apply(ANY, r#", "limits": {"upload_rate": 1000, "download_rate": 2000}, "categories": [{"name": "c"}]"#)
        .unwrap();
    assert_eq!(api.client_rates(), Some((Some(1000), Some(2000))));
    assert_eq!(api.torrent_rates(&s.id), Some((None, Some(77))));
    // A zone that does not load refuses the reload.
    let e = env
        .apply(ANY, r#", "alt_speed": {"time_zone": "Nowhere/Nothing"}"#)
        .unwrap_err();
    assert!(e.contains("time_zone"), "{e}");
}

/// What follows an event does not wait for the manager's tick (the no-timer rule): with a
/// manager that never ticks, past max_active_downloads the second torrent is queued, and starts
/// and completes once the first completes, on the completion's event alone.
#[test]
fn the_queue_moves_on_the_completion_not_the_tick() {
    let p1 = data(512 << 10, 51);
    let p2 = data(512 << 10, 52);
    let (seed, mi1, id1) = seeder("evq-seed", &p1);
    std::fs::write(seed.downloads().join("two.bin"), &p2).unwrap();
    let mi2 = named("two.bin", &p2);
    let id2 = seed
        .api()
        .add(Source::Torrent(mi2.to_bytes()), AddRequest::default())
        .unwrap()
        .id;
    let sapi = seed.api();
    wait_for("the second seed", 20, || {
        sapi.get(&id2).is_ok_and(|s| s.state == "seeding")
    });
    let peer = sapi.listen_addr().unwrap();
    let dir = tmp("evq-leech");
    let engine = engine();
    let mut roles = Manager::new(&[super::CLIENT_NO_TICK], Arc::clone(&engine), None);
    let doc = member(
        &dir,
        ANY,
        r#", "limits": {"max_active_downloads": 1, "min_free_bytes": 1}"#,
    );
    assert!(
        roles
            .apply(&akit_config::from_json(&doc, None).unwrap())
            .is_empty()
    );
    let api = ClientApi::of(&roles.api(super::ID).unwrap()).unwrap();
    let req = || AddRequest {
        peers: vec![peer],
        ..AddRequest::default()
    };
    // The first paced (128 KiB a second for 512 KiB), so that it is still downloading when the
    // second is added and queued behind it.
    let paced = AddRequest {
        limits: akit_config::bittorrent::BitTorrentTorrentLimits {
            download_rate: 128 << 10,
            ..Default::default()
        },
        ..req()
    };
    api.add(Source::Torrent(mi1.to_bytes()), paced).unwrap();
    api.add(Source::Torrent(mi2.to_bytes()), req()).unwrap();
    let held = api.get(&id2).unwrap();
    assert!(
        !api.get(&id1).unwrap().complete,
        "the first completed before the second came"
    );
    assert_eq!(held.held, "queued", "{held:?}");
    wait_for("the first, then the second on its completion", 60, || {
        api.get(&id1).is_ok_and(|s| s.complete) && api.get(&id2).is_ok_and(|s| s.complete)
    });
    roles.stop(Duration::ZERO);
    engine.shutdown();
    engine.wait();
}

/// A GET (or `method`) of `target` at `addr`: the status and body.
fn http_get(addr: std::net::SocketAddr, method: &str, target: &str) -> (u16, Vec<u8>) {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(
        s,
        "{method} {target} HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    let status = String::from_utf8_lossy(&out[9..12]).parse().unwrap();
    let at = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    (status, out[at..].to_vec())
}

/// fit's `TestPublish` (I156): each file of a directory published as a torrent once settled,
/// dotfiles and symbolic links left out, downloaded by another role from the publisher alone;
/// `bt_publish`'s index, .torrent and magnet link; a changed file getting a new torrent and the
/// old one stopping; a restart building nothing; whole_dir; an entry removed taking its state.
#[test]
fn publishing() {
    let dir = tmp("pub");
    let src = dir.join("src");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    let (a, b) = (data(300_000, 61), data(200_000, 62));
    std::fs::write(src.join("a.bin"), &a).unwrap();
    std::fs::write(src.join("sub/b.bin"), &b).unwrap();
    std::fs::write(src.join(".hidden"), b"x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(src.join("a.bin"), src.join("link.bin")).unwrap();
    let entry = |extra: &str| {
        let ws = if extra.contains("web_seed") {
            ""
        } else {
            r#", "web_seed": "http://127.0.0.1:1/rel/""#
        };
        format!(
            r#", "publish": [{{"name": "rel", "dir": {:?}, "check_interval": "100ms"{ws}{extra}}}]"#,
            src.to_str().unwrap()
        )
    };
    let mut env = Env::start(&dir, ANY, &entry(""));
    // The publish handler on port 0: its address as it bound it.
    let id = env
        .engine
        .add_listener(
            akio::Listener::tcp(std::net::SocketAddr::from(([127, 0, 0, 1], 0))).serve(
                akio_http::serve(super::publish_handler::service(
                    akit_runtime::upstream::EngineSlot::with(Arc::clone(&env.engine)),
                    Vec::new(),
                )),
            ),
        )
        .unwrap();
    let http = env
        .engine
        .listeners()
        .into_iter()
        .find(|l| l.id == id)
        .unwrap()
        .local_addr;
    let index = || {
        let (code, body) = http_get(http, "GET", "/rel/");
        assert_eq!(code, 200);
        String::from_utf8(body).unwrap()
    };
    wait_for("both published", 20, || {
        index().matches("\"state\":\"seeding\"").count() == 2
    });
    let idx = index();
    assert!(
        idx.contains("\"path\":\"a.bin\"") && idx.contains("\"path\":\"sub/b.bin\""),
        "{idx}"
    );
    assert!(
        !idx.contains("hidden") && !idx.contains("link.bin"),
        "{idx}"
    );
    assert!(
        idx.contains("\"web_seed\":\"http://127.0.0.1:1/rel/\""),
        "{idx}"
    );
    let id_of = |idx: &str, path: &str| {
        let at = idx.find(&format!("\"path\":\"{path}\"")).unwrap();
        let before = &idx[..at];
        let k = before.rfind("\"id\":\"").unwrap() + 6;
        before[k..k + 40].to_owned()
    };
    let ida = id_of(&idx, "a.bin");
    let (code, tb) = http_get(http, "GET", &format!("/rel/{ida}.torrent"));
    assert_eq!(code, 200);
    let mi = MetaInfo::parse(&tb).unwrap();
    assert_eq!(mi.info.name, "a.bin");
    assert!(mi.info_hash_v2.is_some(), "hybrid");
    assert_eq!(mi.url_list, vec!["http://127.0.0.1:1/rel/a.bin".to_owned()]);
    let (code, mag) = http_get(http, "GET", &format!("/rel/{ida}.magnet"));
    assert!(code == 200 && String::from_utf8_lossy(&mag).starts_with("magnet:?"));
    assert_eq!(http_get(http, "GET", "/rel/nope.torrent").0, 404);
    assert_eq!(http_get(http, "POST", "/rel/").0, 405);
    // Another role downloads a.bin from the publisher alone.
    let leech = Env::start_in(tmp("pub-leech"), ANY, "");
    let lapi = leech.api();
    let req = AddRequest {
        peers: vec![env.api().listen_addr().unwrap()],
        ..AddRequest::default()
    };
    lapi.add(Source::Torrent(tb.clone()), req).unwrap();
    wait_for("the download from the publisher", 60, || {
        lapi.get(&ida).is_ok_and(|s| s.complete)
    });
    assert!(std::fs::read(leech.downloads().join("a.bin")).unwrap() == a);
    // The published torrents are not the role's list.
    assert!(env.api().list().unwrap().is_empty());
    // b changed: a new torrent, the old one gone.
    let idb = id_of(&idx, "sub/b.bin");
    // Another seed: data() takes `seed | 1`, so 62 and 63 would make the same bytes.
    std::fs::write(src.join("sub/b.bin"), data(200_000, 65)).unwrap();
    wait_for("b replaced", 20, || {
        let i = index();
        i.contains("\"path\":\"sub/b.bin\"")
            && !i.contains(&idb)
            && i.matches("\"state\":\"seeding\"").count() == 2
    });
    assert_eq!(http_get(http, "GET", &format!("/rel/{idb}.torrent")).0, 404);
    // A restart builds nothing: a.bin's torrent kept, its build time the same.
    let built = |i: &str| {
        let at = i.find(&format!("\"id\":\"{ida}\"")).unwrap();
        let k = i[at..].find("\"built\":\"").unwrap() + at + 9;
        i[k..k + 20].to_owned()
    };
    let before = built(&index());
    env.roles.stop(Duration::ZERO);
    assert_eq!(http_get(http, "GET", "/rel/").0, 503);
    env.roles = Manager::new(&[CLIENT], Arc::clone(&env.engine), None);
    env.apply(ANY, &entry("")).unwrap();
    wait_for("restored", 20, || {
        let i = index();
        i.contains(&ida) && i.matches("\"state\":\"seeding\"").count() == 2
    });
    assert_eq!(built(&index()), before, "a restart built a.bin again");
    // whole_dir: the directory's files, its dotfiles and symbolic links left out (akio's
    // A288, `Builder::build_path_files`).
    env.apply(
        ANY,
        &entry(r#", "mode": "whole_dir", "web_seed": "http://127.0.0.1:1/x/src""#),
    )
    .unwrap();
    wait_for("whole_dir published", 20, || {
        let i = index();
        i.contains("\"path\":\"\"")
            && i.contains("\"files\":2")
            && i.contains("\"state\":\"seeding\"")
    });
    let i = index();
    let idw = id_of(&i, "");
    let (code, tb) = http_get(http, "GET", &format!("/rel/{idw}.torrent"));
    assert_eq!(code, 200);
    let names: Vec<String> = MetaInfo::parse(&tb)
        .unwrap()
        .info
        .files
        .iter()
        .filter(|f| !f.padding)
        .map(|f| f.path.join("/"))
        .collect();
    assert_eq!(names, ["a.bin", "sub/b.bin"]);
    // The entry removed: its state gone, its files kept.
    env.apply(ANY, "").unwrap();
    assert!(!dir.join("data/publish/rel").exists());
    assert!(src.join("a.bin").exists());
}

/// The Admin API's backend, as `AKIO_TEST_BACKEND` names it (epoll by default, `uring`).
fn admin_backend() -> akio::Backend {
    match std::env::var("AKIO_TEST_BACKEND").as_deref() {
        Ok("uring") => akio::Backend::IoUring({
            let mut v = akio::UringConfig::default();
            v.strict = true;
            v
        }),
        _ => akio::Backend::Epoll,
    }
}

/// An Admin API serving the BitTorrent endpoints of `roles`' roles.
pub(crate) fn admin_server(roles: &Manager) -> akit_admin::Server {
    let settings = akit_config::Admin {
        address: "127.0.0.1:0".into(),
        ..akit_config::Admin::default()
    };
    let configs = akit_admin::Configs::new("{}".into(), akit_admin::SOURCE_FILE, settings.history);
    let mut opts = akit_admin::Options::default();
    opts.backend = Some(admin_backend());
    opts.endpoints.push(crate::admin::endpoint(roles.apis()));
    opts.streamed.push(crate::admin::PREFIX);
    akit_admin::Server::start(&settings, configs, Box::new(|_| Ok(())), &opts).unwrap()
}

/// A request to `addr`: its status, head and body.
pub(crate) fn http_req(
    addr: std::net::SocketAddr,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> (u16, String, Vec<u8>) {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut head = format!(
        "{method} {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    // Head and body in one write: written apart, Nagle holds the body until
    // the server's delayed ACK of the head, 40 ms on Linux.
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    s.write_all(&out).unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    let status = String::from_utf8_lossy(&out[9..12]).parse().unwrap();
    let at = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let head = String::from_utf8_lossy(&out[..at]).into_owned();
    let mut body = out[at..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = dechunk(&body);
    }
    (status, head, body)
}

fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let Some(nl) = b.windows(2).position(|w| w == b"\r\n") else {
            return out;
        };
        let n = usize::from_str_radix(String::from_utf8_lossy(&b[..nl]).trim(), 16).unwrap_or(0);
        if n == 0 {
            return out;
        }
        out.extend_from_slice(&b[nl + 2..nl + 2 + n]);
        b = &b[nl + 2 + n + 2..];
    }
}

/// A server-sent event stream of the Admin API, read as it comes.
struct Sse {
    s: std::net::TcpStream,
    seen: String,
}

impl Sse {
    fn open(addr: std::net::SocketAddr, last: Option<&str>) -> (u16, Sse) {
        use std::io::Write;
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        let mut head =
            "GET /bittorrent/events HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept: text/event-stream\r\n"
                .to_owned();
        if let Some(l) = last {
            head.push_str(&format!("Last-Event-ID: {l}\r\n"));
        }
        head.push_str("\r\n");
        s.write_all(head.as_bytes()).unwrap();
        let mut sse = Sse {
            s,
            seen: String::new(),
        };
        sse.until("\r\n\r\n", 10);
        let status = sse.seen[9..12].parse().unwrap();
        (status, sse)
    }

    /// Reads until `what` has come, `secs` at most.
    fn until(&mut self, what: &str, secs: u64) -> bool {
        use std::io::Read;
        let deadline = Instant::now() + Duration::from_secs(secs);
        let mut buf = [0u8; 4096];
        while !self.seen.contains(what) {
            if Instant::now() > deadline {
                return false;
            }
            match self.s.read(&mut buf) {
                Ok(0) => return self.seen.contains(what),
                Ok(n) => self.seen.push_str(&String::from_utf8_lossy(&buf[..n])),
                Err(_) => {}
            }
        }
        true
    }
}

/// fit's `admin/bittorrent_test.go` (I157): the torrents listed, filtered and paged; added as a
/// .torrent file, as JSON and as a form; one read with its files; paused, resumed, rechecked,
/// its limits, category and place changed; its peers and trackers; the alternative rates; the
/// publish entries; removed with its files; the event stream with its replay and its reset; the
/// metrics; what akio cannot do yet refused by name; the methods and paths refused; the roles
/// that do not run.
#[test]
fn the_admin_api() {
    let dir = tmp("admin");
    let pubdir = dir.join("pub");
    std::fs::create_dir_all(&pubdir).unwrap();
    std::fs::write(pubdir.join("p.bin"), data(70_000, 81)).unwrap();
    let extra = format!(
        r#", "categories": [{{"name": "tv"}}], "alt_speed": {{"upload_rate": 1000}}, "publish": [{{"name": "share", "dir": {:?}, "check_interval": "100ms"}}]"#,
        pubdir.to_str().unwrap()
    );
    let env = Env::start(&dir, ANY, &extra);
    let payload = data(300_000, 71);
    std::fs::create_dir_all(env.downloads().join("tv")).unwrap();
    std::fs::write(env.downloads().join("tv").join("t.bin"), &payload).unwrap();
    let mi = torrent(&payload);
    let api_server = admin_server(&env.roles);
    let a = api_server.addr();
    let get = |t: &str| {
        let (s, _, b) = http_req(a, "GET", t, &[], b"");
        (s, String::from_utf8_lossy(&b).into_owned())
    };
    let send = |m: &str, t: &str, ty: &str, body: &[u8]| {
        let (s, h, b) = http_req(a, m, t, &[("Content-Type", ty)], body);
        (s, h, String::from_utf8_lossy(&b).into_owned())
    };
    let json = "application/json";

    let (s, b) = get("/bittorrent/torrents");
    assert_eq!(
        (s, compact(&b)),
        (200, r#"{"torrents":[],"total":0,"offset":0}"#.into())
    );

    // The event stream, before anything happens.
    let (s, mut sse) = Sse::open(a, None);
    assert_eq!(s, 200, "{}", sse.seen);
    assert!(sse.seen.contains("text/event-stream"), "{}", sse.seen);

    // A .torrent file, its options in the query.
    let (s, h, b) = send(
        "POST",
        "/bittorrent/torrents?category=tv&paused=0",
        "application/x-bittorrent",
        &mi.to_bytes(),
    );
    assert_eq!(s, 201, "{b}");
    let id = super::hex(&mi.info_hash.0);
    assert!(h.contains(&format!("/bittorrent/torrents/{id}")), "{h}");
    assert!(b.contains(r#""category":"tv""#), "{b}");
    assert!(sse.until("event: added", 10), "{}", sse.seen);
    assert!(
        sse.seen.contains(&format!(r#""torrent":"{id}""#)),
        "{}",
        sse.seen
    );
    let api = env.api();
    wait_for("the check", 20, || {
        api.get(&id).is_ok_and(|s| s.state == "seeding")
    });

    // Listed, filtered, paged.
    let (_, b) = get("/bittorrent/torrents?state=seeding,paused&q=T.B&category=tv");
    assert!(b.contains(r#""total":1"#), "{b}");
    let (_, b) = get("/bittorrent/torrents?category=");
    assert!(b.contains(r#""total":0"#), "{b}");
    let (_, b) = get("/bittorrent/torrents?offset=1");
    assert!(b.contains(r#""torrents":[],"total":1,"offset":1"#), "{b}");
    assert_eq!(get("/bittorrent/torrents?state=done").0, 400);
    assert_eq!(get("/bittorrent/torrents?limit=0").0, 400);

    // One, with its files; by its v1 hash, or 64 hex digits of a v2 one.
    let (s, b) = get(&format!("/bittorrent/torrents/{id}"));
    assert_eq!(s, 200, "{b}");
    assert!(
        compact(&b).contains(r#""files":[{"index":0,"path":"t.bin","length":300000,"completed":300000,"priority":4}]"#),
        "{b}"
    );
    assert!(
        b.contains(r#""state":"seeding""#) && b.contains(r#""wanted":300000"#),
        "{b}"
    );
    assert_eq!(
        get(&format!("/bittorrent/torrents/{id}{}", "0".repeat(24))).0,
        200
    );
    assert_eq!(get("/bittorrent/torrents/xyz").0, 404);
    assert_eq!(
        get(&format!("/bittorrent/torrents/{}", "1".repeat(40))).0,
        404
    );
    let (_, b) = get(&format!("/bittorrent/torrents/{id}/files"));
    assert!(b.starts_with(r#"{"files":[{"index":0"#), "{b}");
    let (s, b) = get(&format!("/bittorrent/torrents/{id}/peers"));
    assert_eq!((s, compact(&b)), (200, r#"{"peers":[]}"#.into()));
    let (s, b) = get(&format!("/bittorrent/torrents/{id}/trackers"));
    let b = compact(&b);
    assert_eq!(s, 200, "{b}");
    assert!(b.starts_with(r#"{"trackers":[],"sources":[{"source":"tracker","enabled":false,"candidates":0,"connected":0},{"source":"dht","enabled":false"#), "{b}");
    assert!(b.ends_with(r#"],"web_seeds":[]}"#), "{b}");

    // Paused and resumed, each an event.
    let path = format!("/bittorrent/torrents/{id}");
    let (s, _, b) = send("POST", &path, json, br#"{"action": "pause"}"#);
    assert_eq!(s, 200, "{b}");
    assert!(b.contains(r#""state":"paused""#), "{b}");
    assert!(
        sse.until(r#""state":"paused","previous":"seeding""#, 10),
        "{}",
        sse.seen
    );
    let (s, _, b) = send("POST", &path, json, br#"{"action": "resume"}"#);
    assert_eq!(s, 200, "{b}");
    assert_eq!(send("POST", &path, json, br#"{"action": "stop"}"#).0, 400);
    assert_eq!(send("POST", &path, "text/plain", b"pause").0, 415);

    // Changed: its limits (a bad one changes nothing), category and place.
    let (s, _, b) = send(
        "PATCH",
        &path,
        json,
        br#"{"limits": {"upload_rate": 2048, "seed_time": "12h"}, "category": "", "queue_position": 0}"#,
    );
    assert_eq!(s, 200, "{b}");
    assert!(b.contains(r#""limits":{"upload_rate":2048,"download_rate":0,"max_conns":0,"upload_slots":0,"seed_ratio":0,"seed_time":43200000000000}"#), "{b}");
    assert!(!b.contains(r#""category""#), "{b}");
    // Its connections and upload slots (I154b, akio's A284).
    let (s, _, b) = send(
        "PATCH",
        &path,
        json,
        br#"{"limits": {"max_conns": 3, "upload_slots": -1}}"#,
    );
    assert_eq!(s, 200, "{b}");
    assert!(b.contains(r#""max_conns":3,"upload_slots":-1"#), "{b}");
    assert_eq!(api.torrent_bounds(&id), Some((Some(3), Some(200))));
    // In order (akio's A320), kept in torrents.json as fit's `sequential`.
    let (s, _, b) = send("PATCH", &path, json, br#"{"sequential": true}"#);
    assert_eq!(s, 200, "{b}");
    assert!(b.contains(r#""sequential":true"#), "{b}");
    assert!(api.get(&id).unwrap().sequential);
    let saved = std::fs::read_to_string(dir.join("data/torrents.json")).unwrap();
    assert!(compact(&saved).contains(r#""sequential":true"#), "{saved}");
    let (s, _, b) = send("PATCH", &path, json, br#"{"sequential": false}"#);
    assert_eq!(s, 200, "{b}");
    assert!(b.contains(r#""sequential":false"#), "{b}");
    assert_eq!(send("PATCH", &path, json, br#"{"sequential": 1}"#).0, 400);
    // A file's priority (akio's A287), fib's 0 to 7, kept in torrents.json.
    let (s, _, b) = send(
        "PATCH",
        &path,
        json,
        br#"{"priorities": [{"index": 0, "priority": 7}]}"#,
    );
    assert_eq!(s, 200, "{b}");
    let (_, b) = get(&format!("/bittorrent/torrents/{id}/files"));
    assert!(compact(&b).contains(r#""priority":7"#), "{b}");
    for bad in [
        br#"{"priorities": [{"index": 1, "priority": 1}]}"#.as_slice(),
        br#"{"priorities": [{"index": 0, "priority": 8}]}"#,
        br#"{"priorities": [{"index": 0}]}"#,
    ] {
        assert_eq!(send("PATCH", &path, json, bad).0, 400);
    }
    let (s, _, b) = send(
        "PATCH",
        &path,
        json,
        br#"{"priorities": [{"index": 0, "priority": 4}]}"#,
    );
    assert_eq!(s, 200, "{b}");
    assert_eq!(
        send("PATCH", &path, json, br#"{"category": "films"}"#).0,
        400
    );
    assert_eq!(
        send(
            "PATCH",
            &path,
            json,
            br#"{"limits": {"seed_time": "soon"}}"#
        )
        .0,
        400
    );
    let (_, _, b) = send("PATCH", &path, json, br#"{"limits": null}"#);
    assert!(!b.contains(r#""limits""#), "{b}");

    // A recheck reads every piece again, in place (akio's A288): the pieces checked go up by
    // every piece.
    let checked = api.get(&id).unwrap().pieces_checked;
    let (s, _, b) = send("POST", &path, json, br#"{"action": "recheck"}"#);
    assert_eq!(s, 200, "{b}");
    wait_for("the recheck", 20, || {
        api.get(&id)
            .is_ok_and(|s| s.state == "seeding" && s.pieces_checked == checked + s.pieces as u64)
    });

    // The alternative rates.
    let (s, b) = get("/bittorrent/alt_speed");
    assert_eq!(
        (s, compact(&b)),
        (
            200,
            r#"{"mode":"auto","configured":true,"active":false,"upload_rate":1000,"download_rate":0}"#
                .into()
        )
    );
    let (s, _, b) = send("PUT", "/bittorrent/alt_speed", json, br#"{"mode": "on"}"#);
    assert_eq!(s, 200, "{b}");
    assert!(
        b.contains(r#""mode":"on","configured":true,"active":true"#),
        "{b}"
    );
    assert!(
        sse.until(r#""type":"alt_speed","state":"on""#, 10),
        "{}",
        sse.seen
    );
    assert_eq!(
        send("PUT", "/bittorrent/alt_speed", json, br#"{"mode": "fast"}"#).0,
        400
    );

    // The publish entries.
    wait_for("the published file", 20, || {
        api.publishing()
            .first()
            .is_some_and(|e| e.torrents.len() == 1)
    });
    let (s, b) = get("/bittorrent/publish");
    assert_eq!(s, 200, "{b}");
    assert!(
        b.starts_with(r#"{"entries":[{"name":"share""#) && !b.contains("torrent_url"),
        "{b}"
    );
    let (s, b) = get("/bittorrent/publish/share");
    assert!(s == 200 && b.contains(r#""path":"p.bin""#), "{b}");
    assert_eq!(get("/bittorrent/publish/other").0, 404);
    let pid = api.publishing()[0].torrents[0].id.clone();
    let (s, h, raw) = http_req(
        a,
        "GET",
        &format!("/bittorrent/publish/share/torrents/{pid}"),
        &[],
        b"",
    );
    assert_eq!(s, 200);
    assert!(
        h.contains("application/x-bittorrent") && h.contains("p.bin.torrent"),
        "{h}"
    );
    assert_eq!(super::hex(&MetaInfo::parse(&raw).unwrap().info_hash.0), pid);

    // Added as JSON and as a form; what is refused.
    let other = torrent(&data(100_000, 72));
    let mut body = String::from(r#"{"paused": true, "torrent": ""#);
    body.push_str(&akio_crypto::base64::STANDARD.encode(other.to_bytes()));
    body.push_str(
        r#"", "peers": ["127.0.0.1:1"], "limits": {"download_rate": 100}, "sequential": true}"#,
    );
    let (s, _, b) = send("POST", "/bittorrent/torrents", json, body.as_bytes());
    assert_eq!(s, 201, "{b}");
    assert!(
        b.contains(r#""paused":true"#)
            && b.contains(r#""download_rate":100"#)
            && b.contains(r#""sequential":true"#),
        "{b}"
    );
    let (s, _, b) = send("POST", "/bittorrent/torrents", json, body.as_bytes());
    assert_eq!(s, 409, "{b}");
    let (s, _, b) = send(
        "POST",
        "/bittorrent/torrents",
        json,
        br#"{"magnet": "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567", "url": "http://127.0.0.1:1/x.torrent"}"#,
    );
    assert_eq!(s, 400, "{b}");
    assert_eq!(
        send("POST", "/bittorrent/torrents", "text/plain", b"x").0,
        415
    );
    let third = torrent(&data(50_000, 73));
    let mut form = Vec::new();
    form.extend_from_slice(
        b"--XyZ\r\nContent-Disposition: form-data; name=\"category\"\r\n\r\ntv\r\n",
    );
    form.extend_from_slice(
        b"--XyZ\r\nContent-Disposition: form-data; name=\"paused\"\r\n\r\n1\r\n",
    );
    form.extend_from_slice(
        b"--XyZ\r\nContent-Disposition: form-data; name=\"torrent\"; filename=\"t.torrent\"\r\nContent-Type: application/x-bittorrent\r\n\r\n",
    );
    form.extend_from_slice(&third.to_bytes());
    form.extend_from_slice(b"\r\n--XyZ--\r\n");
    let (s, _, b) = send(
        "POST",
        "/bittorrent/torrents",
        "multipart/form-data; boundary=XyZ",
        &form,
    );
    assert_eq!(s, 201, "{b}");
    assert!(
        b.contains(r#""category":"tv""#) && b.contains(r#""paused":true"#),
        "{b}"
    );

    // The metrics.
    api.save_now();
    let mut out = Vec::new();
    akit_roles::host::write_meters(&env.roles.meters(), &mut out);
    let m = String::from_utf8(out).unwrap();
    for want in [
        "akit_bittorrent_client_running 1",
        r#"akit_bittorrent_torrents{category="",state="seeding"} 1"#,
        r#"akit_bittorrent_torrents{category="",state="paused"} 1"#,
        r#"akit_bittorrent_torrents{category="tv",state="paused"} 1"#,
        "akit_bittorrent_alt_speed_active 1",
        "akit_bittorrent_event_subscribers 1",
        r#"akit_bittorrent_published_torrents{entry="share"} 1"#,
    ] {
        assert!(m.contains(want), "{want} in\n{m}");
    }

    // Removed with its files.
    let (s, _, b) = send("DELETE", &format!("{path}?delete_data=1"), json, b"");
    assert_eq!(s, 200, "{b}");
    assert_eq!(
        compact(&b),
        format!(r#"{{"removed":"{id}","data_deleted":true}}"#)
    );
    assert!(!env.downloads().join("tv").join("t.bin").exists());
    assert!(sse.until(r#""type":"removed""#, 10), "{}", sse.seen);
    assert_eq!(get(&path).0, 404);

    // A stream that comes back after the event 2 gets those after it; one past the last
    // (akit started again) a reset.
    let (_, mut again) = Sse::open(a, Some("2"));
    assert!(again.until("id: 3\n", 10), "{}", again.seen);
    assert!(!again.seen.contains("event: reset"), "{}", again.seen);
    let (_, mut past) = Sse::open(a, Some("100000"));
    assert!(past.until("event: reset", 10), "{}", past.seen);

    // Paths and methods refused; the tracker, which does not run.
    assert_eq!(get("/bittorrent/nothing").0, 404);
    let (s, h, _) = http_req(a, "PUT", "/bittorrent/torrents", &[], b"");
    assert_eq!(s, 405);
    assert!(h.contains("Allow: GET, HEAD, POST"), "{h}");
    let (s, b) = get("/bittorrent/tracker/stats");
    assert!(
        s == 404 && b.contains("bittorrent.tracker role does not run"),
        "{b}"
    );

    // The role stopped: the streams end; the endpoints say it does not run.
    drop(env);
    assert!(sse.until("event: end", 10), "{}", sse.seen);
    let (s, b) = get("/bittorrent/torrents");
    assert!(
        s == 404 && b.contains("bittorrent.client role does not run"),
        "{b}"
    );
    api_server.shutdown();
}

/// A torrent of two files, `two/a.bin` and `two/b.bin`, and their bytes.
fn two_files(seed: u32) -> (MetaInfo, Vec<u8>, Vec<u8>) {
    let (a, b) = (data(150_000, seed), data(150_000, seed + 1));
    let mi = Builder::new("two")
        .piece_length(16 * 1024)
        .build_files(&[
            (vec!["a.bin".to_owned()], a.clone()),
            (vec!["b.bin".to_owned()], b.clone()),
        ])
        .unwrap();
    (MetaInfo::parse(&mi.to_bytes()).unwrap(), a, b)
}

/// fit's `TestFilePrioritiesBeforeInfo` and the priorities of its `TestTemporary` and
/// `TestAddRefusals` (akio's A287): a magnet link's refused before its info; too many, or one
/// past 7, refused; one given of two files leaves the other normal; a file skipped is not
/// downloaded and the torrent completes once it has the other, its priorities kept in
/// `torrents.json`.
#[test]
fn file_priorities() {
    let (mi, a, b) = two_files(91);
    // The seeder of both files.
    let sdir = tmp("prio-seed");
    let seed = Env::start(&sdir, ANY, "");
    let root = seed.downloads().join("two");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.bin"), &a).unwrap();
    std::fs::write(root.join("b.bin"), &b).unwrap();
    let sapi = seed.api();
    let id = sapi
        .add(Source::Torrent(mi.to_bytes()), AddRequest::default())
        .unwrap()
        .id;
    wait_for("the seeder's check", 20, || {
        sapi.get(&id).is_ok_and(|s| s.state == "seeding")
    });
    let peer = sapi.listen_addr().unwrap();

    let dir = tmp("prio-leech");
    let env = Env::start(&dir, ANY, "");
    let api = env.api();
    // A magnet link's: not before its info.
    let m = api
        .add(
            Source::Magnet(format!("magnet:?xt=urn:btih:{}", "cd".repeat(20))),
            AddRequest {
                paused: true,
                ..AddRequest::default()
            },
        )
        .unwrap();
    for e in [
        api.set_file_priority(&m.id, 0, 7).unwrap_err(),
        api.set_file_priorities(&m.id, &[1]).unwrap_err(),
    ] {
        assert!(
            matches!(&e, ApiError::BadRequest(w) if w.contains("not known yet")),
            "{e}"
        );
    }
    let one = torrent(&data(64 << 10, 92));
    let e = api
        .add(
            Source::Torrent(one.to_bytes()),
            AddRequest {
                priorities: vec![1, 1],
                ..AddRequest::default()
            },
        )
        .unwrap_err();
    assert!(
        matches!(&e, ApiError::BadRequest(w) if w.contains("2 priorities for 1 files")),
        "{e}"
    );
    let e = api
        .add(
            Source::Torrent(one.to_bytes()),
            AddRequest {
                priorities: vec![9],
                ..AddRequest::default()
            },
        )
        .unwrap_err();
    assert!(
        matches!(&e, ApiError::BadRequest(w) if w.contains("0 to 7")),
        "{e}"
    );

    // The second file only: the first skipped (fib's 0).
    let last = mi.info.files.len() - 1;
    let first = mi.info.files.iter().position(|f| !f.padding).unwrap();
    let mut prios = vec![4i64; mi.info.files.len()];
    prios[first] = 0;
    let s = api
        .add(
            Source::Torrent(mi.to_bytes()),
            AddRequest {
                peers: vec![peer],
                priorities: prios.clone(),
                ..AddRequest::default()
            },
        )
        .unwrap();
    let files = api.files(&s.id).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!((files[0].priority, files[1].priority), (0, 4));
    assert_eq!(files[1].index, last);
    wait_for("the wanted file", 60, || {
        api.get(&s.id).is_ok_and(|s| s.complete)
    });
    assert_eq!(std::fs::read(env.downloads().join("two/b.bin")).unwrap(), b);
    let st = api.get(&s.id).unwrap();
    assert!(st.pieces_have < st.pieces, "{st:?}");
    // Kept: written in torrents.json as fit writes them, read back at a restart.
    api.save_now();
    let doc = std::fs::read_to_string(dir.join("data/torrents.json")).unwrap();
    assert!(compact(&doc).contains(r#""priorities":[0,4]"#), "{doc}");
    // Every file again; one of them first.
    api.set_file_priorities(&s.id, &vec![4; mi.info.files.len()])
        .unwrap();
    api.set_file_priority(&s.id, i64::try_from(last).unwrap(), 7)
        .unwrap();
    let files = api.files(&s.id).unwrap();
    assert_eq!((files[0].priority, files[1].priority), (4, 7));
    assert!(api.set_file_priority(&s.id, 99, 1).is_err());
    wait_for("every file", 60, || {
        api.get(&s.id)
            .is_ok_and(|s| s.complete && s.pieces_have == s.pieces)
    });
    assert_eq!(std::fs::read(env.downloads().join("two/a.bin")).unwrap(), a);
}

/// fit's `TestTrackersAndRecheck` (I210, akio's A288): a torrent's tracker with the state of its
/// announces (a tracker that does not answer: its failures and error), its peers by source, its
/// web seed's state; a recheck in place reads every piece again and keeps the client and the
/// torrent's peer.
#[test]
fn trackers_sources_web_seeds_and_a_recheck_in_place() {
    let payload = data(300 << 10, 97);
    let (seed, _mi, id) = seeder("insp-seed", &payload);
    let sapi = seed.api();
    let peer = sapi.listen_addr().unwrap();
    // The same torrent, with a tracker and a web seed that do not answer.
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = dead.local_addr().unwrap().port();
    drop(dead);
    let mi = Builder::new("t.bin")
        .piece_length(64 * 1024)
        .tracker(format!("http://127.0.0.1:{port}/announce"))
        .web_seed(format!("http://127.0.0.1:{port}/ws/"))
        .build_bytes(&payload)
        .unwrap();
    let mi = MetaInfo::parse(&mi.to_bytes()).unwrap();
    let dir = tmp("insp-leech");
    let env = Env::start(&dir, ANY, "");
    let api = env.api();
    let s = api
        .add(
            Source::Torrent(mi.to_bytes()),
            AddRequest {
                peers: vec![peer],
                ..AddRequest::default()
            },
        )
        .unwrap();
    assert_eq!(s.id, id);
    wait_for("the download", 60, || {
        api.get(&id).is_ok_and(|s| s.complete)
    });
    wait_for("the tracker's failure", 30, || {
        api.trackers(&id).is_ok_and(|t| {
            t.trackers
                .first()
                .is_some_and(|tr| tr.announces.fails > 0 && !tr.announces.error.is_empty())
        })
    });
    let t = api.trackers(&id).unwrap();
    assert_eq!(t.trackers.len(), 1);
    let tr = &t.trackers[0];
    assert_eq!(
        (tr.url.as_str(), tr.tier),
        (format!("http://127.0.0.1:{port}/announce").as_str(), 0)
    );
    assert!(tr.announces.last_announce.is_some() && tr.announces.next_announce.is_some());
    let names: Vec<_> = t.sources.iter().map(|s| s.source).collect();
    assert_eq!(names, ["tracker", "dht", "pex", "lsd", "manual", "other"]);
    let src = |name: &str| t.sources.iter().find(|s| s.source == name).unwrap().clone();
    assert!(src("tracker").enabled);
    assert!(!src("dht").enabled, "the DHT is off");
    assert_eq!(t.web_seeds.len(), 1);
    assert_eq!(t.web_seeds[0].url, format!("http://127.0.0.1:{port}/ws/"));
    // The seeder checks its data again, in place: the same client, every piece read.
    let before = sapi.get(&id).unwrap();
    let checked = before.pieces_checked;
    let st = sapi.recheck(&id).unwrap();
    assert!(
        matches!(st.state.as_str(), "checking" | "seeding"),
        "{st:?}"
    );
    wait_for("the recheck", 20, || {
        sapi.get(&id).is_ok_and(|s| {
            s.state == "seeding" && s.pieces_checked == checked + s.pieces as u64 && s.complete
        })
    });
    assert_eq!(sapi.listen_addr(), Some(peer));
    assert!(
        sapi.get(&id).unwrap().uploaded >= before.uploaded,
        "its counters kept"
    );
    // A magnet link with no info: nothing to check.
    let m = sapi
        .add(
            Source::Magnet(format!("magnet:?xt=urn:btih:{}", "ef".repeat(20))),
            AddRequest {
                paused: true,
                ..AddRequest::default()
            },
        )
        .unwrap();
    assert!(matches!(sapi.recheck(&m.id), Err(ApiError::BadRequest(_))));
}

/// fit's `TestAccessClosesPeers` and `TestP2PDenyFileClosesPeer` (I154b, akio's A284): a reload
/// whose access refuses the seeder closes its connection without a new client; a PeerGuardian
/// list file does too, and an `ipfilter.dat` line above level 127 refuses nothing, the download
/// then finishing.
#[test]
fn access_closes_peers() {
    let payload = data(2 << 20, 101);
    let (seed, _mi, id) = seeder("acc-seed", &payload);
    let peer = seed.api().listen_addr().unwrap();
    let dir = tmp("acc-leech");
    let slow = r#", "limits": {"download_rate": 65536}"#;
    let mut env = Env::start(&dir, ANY, slow);
    let api = env.api();
    api.add(
        Source::Torrent(torrent(&payload).to_bytes()),
        AddRequest {
            peers: vec![peer],
            ..AddRequest::default()
        },
    )
    .unwrap();
    wait_for("a peer", 20, || api.peers(&id).is_ok_and(|p| !p.is_empty()));
    let addr = api.listen_addr();
    env.apply(
        ANY,
        r#", "limits": {"download_rate": 65536}, "access": {"deny": ["127.0.0.1"]}"#,
    )
    .unwrap();
    assert_eq!(
        api.listen_addr(),
        addr,
        "a change of access made a new client"
    );
    wait_for("the denied peer closed", 20, || {
        api.peers(&id).is_ok_and(|p| p.is_empty())
    });
    // Let in again (a refused peer is not remembered: the torrent is added again with it),
    // then refused by a list file's line.
    env.apply(ANY, slow).unwrap();
    let again = || {
        api.remove(&id, false).unwrap();
        api.add(
            Source::Torrent(torrent(&payload).to_bytes()),
            AddRequest {
                peers: vec![peer],
                ..AddRequest::default()
            },
        )
        .unwrap();
    };
    again();
    wait_for("the peer again", 20, || {
        api.peers(&id).is_ok_and(|p| !p.is_empty())
    });
    let list = dir.join("level1.p2p");
    std::fs::write(&list, "# list\nLoopback, Inc:127.0.0.1-127.0.0.1\n").unwrap();
    env.apply(
        ANY,
        &format!(
            r#", "limits": {{"download_rate": 65536}}, "access": {{"deny_files": [{:?}]}}"#,
            list.to_str().unwrap()
        ),
    )
    .unwrap();
    wait_for("the listed peer closed", 20, || {
        api.peers(&id).is_ok_and(|p| p.is_empty())
    });
    // An `ipfilter.dat` line of a level above 127 does not deny: the download finishes.
    let dat = dir.join("ipfilter.dat");
    std::fs::write(
        &dat,
        "127.000.000.001 - 127.000.000.001 , 200 , not blocked\n",
    )
    .unwrap();
    env.apply(
        ANY,
        &format!(
            r#", "access": {{"deny_files": [{:?}]}}"#,
            dat.to_str().unwrap()
        ),
    )
    .unwrap();
    again();
    wait_for("the download", 60, || {
        api.get(&id).is_ok_and(|s| s.complete)
    });
}

/// fit's `TestCategoriesAndLimits`' connections and upload slots, and the client's connection
/// bounds (I154b, akio's A284): a torrent's `max_conns` over its category's; negative going by
/// the client's `max_conns`; cleared, the client's; the client's `max_conns`, `max_half_open`
/// and `disk_queue_bytes` set in place by a reload, keeping the client.
#[test]
fn connection_limits() {
    let dir = tmp("conn-limits");
    let cats = |films: &str| {
        format!(
            r#", "limits": {{"max_conns": 9, "max_half_open": 3}}, "disk_queue_bytes": 1048576, "categories": [{{"name": "films", "limits": {films}}}]"#
        )
    };
    let mut env = Env::start(&dir, ANY, &cats(r#"{"upload_slots": 2}"#));
    let api = env.api();
    let l = api.client_limits().unwrap();
    assert_eq!(
        (l.max_conns, l.max_half_open, l.disk_queue_bytes),
        (9, 3, 1 << 20)
    );
    let s = api
        .add(
            Source::Torrent(torrent(&data(64 << 10, 103)).to_bytes()),
            AddRequest {
                paused: true,
                category: "films".into(),
                limits: akit_config::bittorrent::BitTorrentTorrentLimits {
                    max_conns: 7,
                    ..Default::default()
                },
                ..AddRequest::default()
            },
        )
        .unwrap();
    assert_eq!(api.torrent_bounds(&s.id), Some((Some(7), Some(2))));
    // A reload: the category's in place, the client's bounds too, the same client.
    let addr = api.listen_addr();
    env.apply(ANY, &cats(r#"{"upload_slots": -1, "max_conns": 5}"#))
        .unwrap();
    assert_eq!(api.listen_addr(), addr);
    assert_eq!(api.torrent_bounds(&s.id), Some((Some(7), Some(9))));
    api.set_torrent_limits(
        &s.id,
        akit_config::bittorrent::BitTorrentTorrentLimits {
            max_conns: -1,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(api.torrent_bounds(&s.id), Some((Some(9), Some(9))));
    api.set_torrent_limits(&s.id, Default::default()).unwrap();
    assert_eq!(api.torrent_bounds(&s.id), Some((Some(5), Some(9))));
    api.set_category(&s.id, "").unwrap();
    assert_eq!(api.torrent_bounds(&s.id), Some((None, None)));
    env.apply(
        ANY,
        r#", "limits": {"max_conns": 4, "max_conns_per_torrent": 3, "max_half_open": 2}"#,
    )
    .unwrap();
    let l = api.client_limits().unwrap();
    assert_eq!(
        (
            l.max_conns,
            l.max_peers_per_torrent,
            l.max_half_open,
            l.disk_queue_bytes
        ),
        (4, 3, 2, 64 << 20)
    );
    assert_eq!(api.listen_addr(), addr);
    // Kept in torrents.json as fit writes them.
    api.set_torrent_limits(
        &s.id,
        akit_config::bittorrent::BitTorrentTorrentLimits {
            max_conns: 6,
            upload_slots: -1,
            ..Default::default()
        },
    )
    .unwrap();
    let doc = std::fs::read_to_string(dir.join("data/torrents.json")).unwrap();
    assert!(
        compact(&doc).contains(r#""limits":{"max_conns":6,"upload_slots":-1}"#),
        "{doc}"
    );
}

#[test]
fn media_library_rescan_on_completion() {
    let payload = data(256 * 1024, 9);
    let (seed, mi, id) = seeder("ml-seed", &payload);
    let seed_addr = seed.api().listen_addr().unwrap();
    let dir = tmp("ml-leech");
    let lib_root = dir.join("lib");
    std::fs::create_dir_all(&lib_root).unwrap();
    let leech = Env::start(&dir, ANY, "");
    let key = akit_media::library::key(&leech.engine);
    let lib_cfg = akit_config::from_json(
        &format!(
            r#"{{"media_library": [{{"name": "lib", "roots": [{:?}], "scan_interval": "1h"}}]}}"#,
            lib_root.to_string_lossy()
        ),
        None,
    )
    .unwrap();
    akit_media::library::apply(key, &lib_cfg.media_library).unwrap();
    let lib = akit_media::library::lookup(key, "lib").unwrap();
    let initial = lib
        .wait_status(Duration::from_secs(10), |s| s.scans >= 1)
        .expect("initial media_library scan")
        .scans;

    // Apply client config with category naming media_library "lib".
    let full_cfg = akit_config::from_json(
        &format!(
            r#"{{"media_library": [{{"name": "lib", "roots": [{:?}], "scan_interval": "1h"}}], "bittorrent": {{"client": {{"listen": {:?}, "data_dir": {:?}, "download_dir": {:?}, "dht": false, "pex": false, "utp": false, "categories": [{{"name": "tv", "dir": {:?}, "media_library": "lib"}}]}}}}}}"#,
            lib_root.to_string_lossy(),
            ANY,
            dir.join("data").to_string_lossy(),
            dir.join("downloads").to_string_lossy(),
            lib_root.to_string_lossy()
        ),
        None,
    )
    .unwrap();
    let mut leech = leech;
    assert!(leech.roles.apply(&full_cfg).is_empty());

    let req = AddRequest {
        peers: vec![seed_addr],
        category: "tv".into(),
        ..AddRequest::default()
    };
    leech
        .api()
        .add(Source::Torrent(mi.to_bytes()), req)
        .unwrap();
    let api = leech.api();
    wait_for("the download", 60, || {
        api.get(&id).is_ok_and(|s| s.complete)
    });
    let after = lib
        .wait_status(Duration::from_secs(15), |s| s.scans > initial)
        .expect("media_library rescan after torrent completion");
    assert!(after.scans > initial);
    akit_media::library::remove(key);
}

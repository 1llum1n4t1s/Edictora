//! 自動更新の通信・ダウンロード・検証・適用の起動のテスト。
//!
//! 本物の配信元（edictora.kagayoi.com）には繋がず、127.0.0.1 の偽 HTTP サーバー（平文）だけを相手にする。
//! インストール先は target/tmp の下に作った偽物（ダミーの Update.exe と sq.version）で、Update.exe は起動せず、
//! 起動の引数を記録するだけの偽の [`ApplyLauncher`] を使う。
//!
//! 構成は関数ごとのモジュール（`bytes_digests`・`verify_package`・`locate`・`ensure_package`・`run_update`）。
//! 1 テストは 1 つの例だけを呼ぶ。
// テスト名に SHA256・HTTP などの英大文字を含めるため
#![allow(non_snake_case)]
#![cfg(windows)]

mod common;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use common::Scratch;
use edictora::Error;
use edictora::cancel::CancelToken;
use edictora::update::apply::{ApplyLauncher, apply_args};
use edictora::update::download::{VerifyError, ensure_package, verify_package};
use edictora::update::feed::FeedAsset;
use edictora::update::hash::{bytes_digests, file_digests};
use edictora::update::locate::{Installation, LocateError, locate_from_exe, locate_from_root};
use edictora::update::lock::{
    LockFile, RUNNING_LOCK_FILE, UPDATE_LOCK_FILE, VELOPACK_LOCK_FILE, is_held_by_another,
};
use edictora::update::manifest::Manifest;
use edictora::update::source::UpdateSource;
use edictora::update::version::Version;
use edictora::update::{UpdateOutcome, run_update};
use sha2::{Digest, Sha256};

// ───────── 補助 ─────────

/// 実行ごとに別の作業フォルダー（前回の残りに影響されない。使い終えると `Scratch` が消す）
fn fresh_dir(name: &str) -> Scratch {
    Scratch::new(name)
}

fn v(s: &str) -> Version {
    Version::parse(s).unwrap_or_else(|| panic!("版として読めません: {s}"))
}

/// 偽サーバーの応答 1 つ
#[derive(Clone)]
struct Route {
    status: &'static str,
    body: Vec<u8>,
}

fn ok(body: impl Into<Vec<u8>>) -> Route {
    Route {
        status: "200 OK",
        body: body.into(),
    }
}

/// 何度でも応答する偽サーバー。受け取った要求行を記録する
struct FakeServer {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
}

impl FakeServer {
    fn start(routes: HashMap<String, Route>) -> FakeServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() {
                    continue;
                }
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line.trim_end().is_empty() {
                        break;
                    }
                }
                let request_line = request_line.trim_end().to_string();
                log.lock().unwrap().push(request_line.clone());
                let path = request_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("")
                    .split('?')
                    .next()
                    .unwrap_or("")
                    .to_string();
                let route = routes.get(&path).cloned().unwrap_or(Route {
                    status: "404 Not Found",
                    body: b"not found".to_vec(),
                });
                let mut head = format!(
                    "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    route.status,
                    route.body.len()
                );
                if route.status.starts_with('3') {
                    head.push_str("Location: http://127.0.0.1:1/elsewhere\r\n");
                }
                head.push_str("\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&route.body);
                let _ = stream.flush();
            }
        });
        FakeServer { port, requests }
    }

    fn source(&self) -> UpdateSource {
        UpdateSource::parse(&format!("http://127.0.0.1:{}/base/", self.port)).unwrap()
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

/// Update.exe の起動を記録するだけの偽物
#[derive(Default)]
struct RecordingLauncher {
    calls: RefCell<Vec<(PathBuf, Vec<OsString>)>>,
}

impl ApplyLauncher for RecordingLauncher {
    fn launch(&self, update_exe: &Path, args: &[OsString]) -> edictora::Result<()> {
        self.calls
            .borrow_mut()
            .push((update_exe.to_path_buf(), args.to_vec()));
        Ok(())
    }
}

fn sq_version_in(version: &str, channel: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://schemas.microsoft.com/packaging/2010/07/nuspec.xsd">
  <metadata>
    <id>Edictora</id>
    <version>{version}</version>
    <title>Edictora</title>
    <authors>Kagayoi</authors>
    <mainExe>edictora.exe</mainExe>
    <channel>{channel}</channel>
  </metadata>
</package>"#
    )
}

/// 偽のインストール先（`<dir>\Edictora` を根にする）
fn fake_install_in(dir: &Path, version: &str, channel: &str) -> Installation {
    let root = dir.join("Edictora");
    std::fs::create_dir_all(root.join("current")).unwrap();
    std::fs::create_dir_all(root.join("packages")).unwrap();
    std::fs::write(root.join("Update.exe"), b"dummy").unwrap();
    std::fs::write(root.join("current").join("edictora.exe"), b"dummy").unwrap();
    std::fs::write(
        root.join("current").join("sq.version"),
        sq_version_in(version, channel),
    )
    .unwrap();
    locate_from_exe(&root.join("current").join("edictora.exe")).unwrap()
}

fn fake_install(dir: &Path, version: &str) -> Installation {
    fake_install_in(dir, version, "win")
}

/// パッケージの中身（中身は何でもよい。zip である必要はない）と、それを指すフィード
fn package_and_feed(version: &str, body: &[u8], tweak: impl Fn(&mut FeedAsset)) -> String {
    let d = bytes_digests(body).unwrap();
    let mut asset = FeedAsset {
        package_id: "Edictora".to_string(),
        version: version.to_string(),
        kind: "Full".to_string(),
        file_name: format!("Edictora-{version}-full.nupkg"),
        sha1: d.sha1,
        sha256: d.sha256,
        size: body.len() as u64,
    };
    tweak(&mut asset);
    serde_json::json!({
        "Assets": [{
            "PackageId": asset.package_id,
            "Version": asset.version,
            "Type": asset.kind,
            "FileName": asset.file_name,
            "SHA1": asset.sha1,
            "SHA256": asset.sha256,
            "Size": asset.size,
            "NotesMarkdown": "",
            "NotesHtml": ""
        }]
    })
    .to_string()
}

fn package_body() -> Vec<u8> {
    // 読み取りの区切り（256 KiB）をまたぐ大きさにする
    (0..300_000u32).map(|i| (i % 251) as u8).collect()
}

fn routes(feed: String, package: Option<(&str, Vec<u8>)>) -> HashMap<String, Route> {
    let mut map = HashMap::new();
    map.insert("/base/releases.win.json".to_string(), ok(feed));
    if let Some((name, body)) = package {
        map.insert(format!("/base/{name}"), ok(body));
    }
    map
}

/// フィードだけが、指定の状態で応答する配信元
fn feed_only(status: &'static str, body: &str) -> HashMap<String, Route> {
    let mut map = HashMap::new();
    map.insert(
        "/base/releases.win.json".to_string(),
        Route {
            status,
            body: body.as_bytes().to_vec(),
        },
    );
    map
}

fn quiet(_: &str) {}

/// 実行中の edictora を知らせるロック。作業フォルダー（`Scratch`）の外に置く。
///
/// 適用まで進む更新は、このロックを排他でプロセスの終了まで手放さない（本番の仕様）。
/// ロックを作業フォルダーの中に置くと、`Scratch` の後始末が消せないまま 100 ms × 10 回待つため、
/// テスト 1 件が 1 秒ずつ遅くなっていた。外に置けば後始末は待たない。
/// 残った分は、次の実行が 1 時間より古いものとして片付ける（`Scratch::under` と同じ）。
fn running(dir: &Path) -> PathBuf {
    let holders = common::work_dir("update-running-locks");
    let hour = std::time::Duration::from_secs(3600);
    for old in std::fs::read_dir(&holders).into_iter().flatten().flatten() {
        let stale = old
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > hour);
        if stale {
            let _ = std::fs::remove_dir_all(old.path());
        }
    }
    // 作業フォルダーの末尾 2 要素（テスト名と実行ごとの名前）を、このロックの置き場の名前にする
    let names: Vec<_> = dir
        .components()
        .rev()
        .take(2)
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    holders
        .join(format!("{}-{}", names[1], names[0]))
        .join(RUNNING_LOCK_FILE)
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

const OLD_PACKAGE: &str = "Edictora-1.0.5-full.nupkg";
const NEW_PACKAGE: &str = "Edictora-1.0.6-full.nupkg";

/// 更新 1 回分の舞台（偽のインストール先・偽の配信元・偽の起動役・実行中ロックの場所）
struct Scenario {
    _dir: Scratch,
    inst: Installation,
    server: FakeServer,
    launcher: RecordingLauncher,
    running: PathBuf,
}

impl Scenario {
    fn new(name: &str, installed: &str, routes: HashMap<String, Route>) -> Scenario {
        let dir = fresh_dir(name);
        let inst = fake_install(&dir, installed);
        let server = FakeServer::start(routes);
        let running = running(&dir);
        Scenario {
            _dir: dir,
            inst,
            server,
            launcher: RecordingLauncher::default(),
            running,
        }
    }

    /// 1.0.5 が入っていて、配信元に 1.0.6 の完全パッケージがある
    fn with_new_package(name: &str, body: &[u8], tweak: impl Fn(&mut FeedAsset)) -> Scenario {
        Scenario::new(
            name,
            "1.0.5",
            routes(
                package_and_feed("1.0.6", body, tweak),
                Some((NEW_PACKAGE, body.to_vec())),
            ),
        )
    }

    /// ダウンロード前からある古いパッケージ（失敗しても消えないことを確かめるための目印）
    fn with_old_package(self) -> Scenario {
        std::fs::write(self.inst.packages_dir.join(OLD_PACKAGE), b"old").unwrap();
        self
    }

    fn run(&self) -> edictora::Result<UpdateOutcome> {
        self.run_with(&self.running, &CancelToken::new())
    }

    fn run_with(&self, running: &Path, cancel: &CancelToken) -> edictora::Result<UpdateOutcome> {
        run_update(
            &self.inst,
            &self.server.source(),
            &self.launcher,
            4242,
            running,
            &quiet,
            cancel,
        )
    }

    fn new_package(&self) -> PathBuf {
        self.inst.packages_dir.join(NEW_PACKAGE)
    }

    fn launched(&self) -> usize {
        self.launcher.calls.borrow().len()
    }

    /// 失敗の理由（Update エラーの文）。Update エラーでなければ panic
    fn failure(&self) -> String {
        match self.run() {
            Err(Error::Update(m)) => m,
            other => panic!("Update エラーを期待しました: {other:?}"),
        }
    }

    /// 失敗したとき、新しい版のファイルが残らず、古いパッケージは消えず、適用も起動しない
    fn assert_nothing_applied(&self) {
        assert_eq!(self.launched(), 0);
        let files = files_in(&self.inst.packages_dir);
        assert!(
            files.contains(&OLD_PACKAGE.to_string()),
            "古いパッケージが消えた: {files:?}"
        );
        assert!(
            !files.iter().any(|f| f.contains("1.0.6")),
            "新しい版のファイルが残っている: {files:?}"
        );
    }
}

fn feed_request(version: &str) -> String {
    format!("GET /base/releases.win.json?localVersion={version}&id=Edictora HTTP/1.1")
}

fn package_request() -> String {
    format!("GET /base/{NEW_PACKAGE} HTTP/1.1")
}

// ───────── ハッシュ ─────────

mod bytes_digests_of {
    use super::*;

    // SDK のテスト（misc.rs）と同じ「hello world」の値（大文字の 16 進）
    #[test]
    fn hello_worldのSHA1() {
        assert_eq!(
            bytes_digests(b"hello world").unwrap().sha1,
            "2AAE6C35C94FCFB415DBE95F408B9CE91EE846ED"
        );
    }

    #[test]
    fn hello_worldのSHA256() {
        assert_eq!(
            bytes_digests(b"hello world").unwrap().sha256,
            "B94D27B9934D3E08A52E52D7DA7DABFAC484EFE37A5380EE9088F7ACE2EFCDE9"
        );
    }

    #[test]
    fn 空のバイト列のSHA1() {
        assert_eq!(
            bytes_digests(b"").unwrap().sha1,
            "DA39A3EE5E6B4B0D3255BFEF95601890AFD80709"
        );
    }

    #[test]
    fn 読み取りの区切り_64KiB_をまたぐ入力はsha2と同じ() {
        let body = package_body();
        let expected: String = Sha256::digest(&body)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();
        assert_eq!(bytes_digests(&body).unwrap().sha256, expected);
    }
}

mod file_digests_of {
    use super::*;

    #[test]
    fn 既存のファイル() {
        let dir = fresh_dir("update-hash-file");
        let file = dir.join("data.bin");
        std::fs::write(&file, b"hello world").unwrap();
        assert_eq!(
            file_digests(&file).unwrap().sha1,
            "2AAE6C35C94FCFB415DBE95F408B9CE91EE846ED"
        );
    }
}

// ───────── 検証 ─────────

mod verify_package_of {
    use super::*;

    const BODY: &[u8] = b"package";

    /// 中身 `BODY` のファイルと、それに一致するフィードの項目（SHA256 は小文字）
    fn matching(name: &str) -> (Scratch, PathBuf, FeedAsset) {
        let dir = fresh_dir(name);
        let file = dir.join("p.nupkg");
        std::fs::write(&file, BODY).unwrap();
        let d = bytes_digests(BODY).unwrap();
        let asset = FeedAsset {
            size: BODY.len() as u64,
            sha1: d.sha1,
            sha256: d.sha256.to_lowercase(),
            ..FeedAsset::default()
        };
        (dir, file, asset)
    }

    #[test]
    fn 一致する項目は大文字小文字を区別しない() {
        let (_dir, file, asset) = matching("update-verify-ok");
        assert_eq!(verify_package(&file, &asset), Ok(()));
    }

    #[test]
    fn サイズが違う() {
        let (_dir, file, asset) = matching("update-verify-size");
        let asset = FeedAsset { size: 1, ..asset };
        assert_eq!(
            verify_package(&file, &asset),
            Err(VerifyError::Size {
                expected: 1,
                actual: 7
            })
        );
    }

    #[test]
    fn SHA256があればSHA1が合っていてもSHA256で判定する() {
        let (_dir, file, asset) = matching("update-verify-sha256");
        let asset = FeedAsset {
            sha256: "00".repeat(32),
            ..asset
        };
        assert_eq!(
            verify_package(&file, &asset),
            Err(VerifyError::Checksum {
                algorithm: "SHA256"
            })
        );
    }

    #[test]
    fn SHA256が無ければSHA1で判定して合う() {
        let (_dir, file, asset) = matching("update-verify-sha1-ok");
        let asset = FeedAsset {
            sha256: String::new(),
            ..asset
        };
        assert_eq!(verify_package(&file, &asset), Ok(()));
    }

    #[test]
    fn ハッシュが両方とも無ければSHA1の空文字と比べて失敗する() {
        let (_dir, file, asset) = matching("update-verify-none");
        let asset = FeedAsset {
            sha256: String::new(),
            sha1: String::new(),
            ..asset
        };
        assert_eq!(
            verify_package(&file, &asset),
            Err(VerifyError::Checksum { algorithm: "SHA1" })
        );
    }
}

// ───────── インストール先 ─────────

mod locate {
    use super::*;

    /// `<dir>\Edictora\current\edictora.exe` を作って返す（Update.exe とマニフェストは作らない）
    fn exe_in(dir: &Path) -> PathBuf {
        let exe = dir.join("Edictora").join("current").join("edictora.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"dummy").unwrap();
        exe
    }

    fn add_update_exe(dir: &Path) {
        std::fs::write(dir.join("Edictora").join("Update.exe"), b"dummy").unwrap();
    }

    #[test]
    fn Update_exeが無ければインストールされていない() {
        // cargo run と同じ状況
        let dir = fresh_dir("update-locate-no-updater");
        let exe = exe_in(&dir);
        assert_eq!(
            locate_from_exe(&exe),
            Err(LocateError::NotInstalled(
                "Velopack でインストールされた場所から起動されていません（Update.exe が見つかりません）"
                    .to_string()
            ))
        );
    }

    #[test]
    fn マニフェストが無ければインストールされていない() {
        let dir = fresh_dir("update-locate-no-manifest");
        let exe = exe_in(&dir);
        add_update_exe(&dir);
        let manifest = dir.join("Edictora").join("current").join("sq.version");
        assert_eq!(
            locate_from_exe(&exe),
            Err(LocateError::NotInstalled(format!(
                "マニフェストがありません（{}）",
                manifest.display()
            )))
        );
    }

    #[test]
    fn マニフェストが壊れていればInvalidManifest() {
        let dir = fresh_dir("update-locate-broken");
        let exe = exe_in(&dir);
        add_update_exe(&dir);
        std::fs::write(exe.with_file_name("sq.version"), "<package/>").unwrap();
        assert_eq!(
            locate_from_exe(&exe),
            Err(LocateError::InvalidManifest(
                "マニフェストに id がありません".to_string()
            ))
        );
    }

    #[test]
    fn 正しいインストール先() {
        let dir = fresh_dir("update-locate-ok");
        let inst = fake_install(&dir, "1.0.5");
        let root = dir.join("Edictora");
        assert_eq!(
            inst,
            Installation {
                root: root.clone(),
                update_exe: root.join("Update.exe"),
                packages_dir: root.join("packages"),
                current_dir: root.join("current"),
                manifest: Manifest {
                    id: "Edictora".to_string(),
                    version: v("1.0.5"),
                    channel: "win".to_string(),
                    main_exe: "edictora.exe".to_string(),
                },
            }
        );
    }

    #[test]
    fn currentの下の深い場所にあるexeからも根を見つける() {
        let dir = fresh_dir("update-locate-nested");
        let inst = fake_install(&dir, "1.0.5");
        let nested = inst.root.join("current").join("sub").join("x.exe");
        assert_eq!(locate_from_exe(&nested).unwrap().root, inst.root);
    }

    #[test]
    fn 根を指定しても同じ結果() {
        let dir = fresh_dir("update-locate-root");
        let inst = fake_install(&dir, "1.0.5");
        assert_eq!(locate_from_root(&inst.root).unwrap(), inst);
    }
}

// ───────── Portable 版の目印 ─────────

mod is_portable {
    use edictora::install::hooks::is_portable;

    use super::*;

    #[test]
    fn 根に_portableが無ければ通常版() {
        let dir = fresh_dir("update-portable-no");
        let inst = fake_install(&dir, "1.0.5");
        assert!(!is_portable(&inst.root));
    }

    #[test]
    fn 根に_portableがあればPortable版() {
        let dir = fresh_dir("update-portable-yes");
        let inst = fake_install(&dir, "1.0.5");
        std::fs::write(inst.root.join(".portable"), b"").unwrap();
        assert!(is_portable(&inst.root));
    }
}

// ───────── ロックファイル ─────────

mod lock_file {
    use super::*;

    #[test]
    fn 排他は同時に2つ取れない() {
        let dir = fresh_dir("update-lock-exclusive");
        let path = dir.join(UPDATE_LOCK_FILE);
        let _held = LockFile::try_acquire(&path).unwrap();
        let error = LockFile::try_acquire(&path).unwrap_err();
        assert!(is_held_by_another(&error), "{error:?}");
    }

    #[test]
    fn 共有同士は同時に取れる() {
        let dir = fresh_dir("update-lock-shared");
        let path = dir.join(RUNNING_LOCK_FILE);
        let _first = LockFile::try_acquire_shared(&path).unwrap();
        assert!(LockFile::try_acquire_shared(&path).is_ok());
    }

    #[test]
    fn 共有で持たれていれば排他は取れない() {
        let dir = fresh_dir("update-lock-shared-blocks");
        let path = dir.join(RUNNING_LOCK_FILE);
        let _shared = LockFile::try_acquire_shared(&path).unwrap();
        let error = LockFile::try_acquire(&path).unwrap_err();
        assert!(is_held_by_another(&error), "{error:?}");
    }

    #[test]
    fn 排他で持たれていれば共有も取れない() {
        let dir = fresh_dir("update-lock-exclusive-blocks");
        let path = dir.join(RUNNING_LOCK_FILE);
        let _exclusive = LockFile::try_acquire(&path).unwrap();
        let error = LockFile::try_acquire_shared(&path).unwrap_err();
        assert!(is_held_by_another(&error), "{error:?}");
    }
}

// ───────── パッケージの用意 ─────────

mod ensure_package_of {
    use super::*;

    fn asset() -> FeedAsset {
        FeedAsset {
            file_name: NEW_PACKAGE.to_string(),
            size: 1,
            ..FeedAsset::default()
        }
    }

    fn error_of(packages_dir: &Path) -> String {
        let source = UpdateSource::parse("http://127.0.0.1:9/base/").unwrap();
        match ensure_package(packages_dir, &source, &asset(), &quiet, &CancelToken::new()) {
            Err(Error::Update(m)) => m,
            other => panic!("Update エラーを期待しました: {other:?}"),
        }
    }

    #[test]
    fn パッケージの置き場を作れない() {
        let dir = fresh_dir("update-ensure-nodir");
        // フォルダーの場所にファイルがあると作れない
        let blocked = dir.join("packages");
        std::fs::write(&blocked, b"file").unwrap();
        let message = error_of(&blocked);
        assert!(
            message.starts_with(&format!(
                "パッケージの置き場を作れません（{}）: ",
                blocked.display()
            )),
            "{message}"
        );
    }

    #[test]
    fn 一致しない既存のパッケージを消せない() {
        let dir = fresh_dir("update-ensure-undeletable");
        let packages = dir.join("packages");
        // パッケージの場所にフォルダーがあると、検証に通らず、ファイルとしても消せない
        let blocked = packages.join(NEW_PACKAGE);
        std::fs::create_dir_all(&blocked).unwrap();

        let message = error_of(&packages);

        assert!(
            message.starts_with(&format!(
                "一致しないパッケージを消せません（{}）: ",
                blocked.display()
            )),
            "{message}"
        );
    }

    #[test]
    fn 別の処理がダウンロード中のロックを持っていれば使用中() {
        let dir = fresh_dir("update-ensure-busy");
        let packages = dir.join("packages");
        std::fs::create_dir_all(&packages).unwrap();
        let _held = LockFile::try_acquire(&packages.join(VELOPACK_LOCK_FILE)).unwrap();
        let message = error_of(&packages);
        assert!(
            message.starts_with(
                "パッケージの置き場が使用中です（別の更新処理が動いている可能性があります）: "
            ),
            "{message}"
        );
    }
}

// ───────── 更新の全体 ─────────

mod run_update_of {
    use super::*;

    #[test]
    fn 新しい版をダウンロードして検証し_Update_exeにapplyを任せる() {
        let body = package_body();
        let s = Scenario::with_new_package("update-apply", &body, |_| {});
        // ダウンロード前からある古いパッケージ・途中のファイル・差分は成功後に片付く
        std::fs::write(s.inst.packages_dir.join(OLD_PACKAGE), b"old").unwrap();
        std::fs::write(
            s.inst.packages_dir.join("Edictora-1.0.4-full.partial"),
            b"x",
        )
        .unwrap();
        std::fs::write(s.inst.packages_dir.join("Edictora-1.0.5-delta.nupkg"), b"d").unwrap();

        let outcome = s.run();

        assert_eq!(
            outcome,
            Ok(UpdateOutcome::ApplyStarted {
                from: v("1.0.5"),
                to: v("1.0.6"),
                package: s.new_package(),
            })
        );
        assert_eq!(std::fs::read(s.new_package()).unwrap(), body);
        // ロックファイルは残る（SDK と同じく消さない）。パッケージは新しいものだけ
        assert_eq!(
            files_in(&s.inst.packages_dir),
            vec![
                ".edictora-update.lock".to_string(),
                ".velopack_lock".to_string(),
                NEW_PACKAGE.to_string()
            ]
        );
        // フィードの問い合わせ文字列は版と id だけ（stagingId は送らない）
        assert_eq!(
            s.server.requests(),
            vec![feed_request("1.0.5"), package_request()]
        );
    }

    #[test]
    fn Update_exeの引数はSDKと同じ順() {
        let body = package_body();
        let s = Scenario::with_new_package("update-apply-args", &body, |_| {});

        s.run().unwrap();

        let package = s.new_package();
        let expected: Vec<OsString> = vec![
            "apply".into(),
            "--package".into(),
            package.clone().into_os_string(),
            "--waitPid".into(),
            "4242".into(),
            "--silent".into(),
            "--norestart".into(),
            "--root".into(),
            s.inst.root.clone().into_os_string(),
            "--packageDir".into(),
            s.inst.packages_dir.clone().into_os_string(),
        ];
        assert_eq!(
            *s.launcher.calls.borrow(),
            vec![(s.inst.update_exe.clone(), expected.clone())]
        );
        assert_eq!(apply_args(&s.inst, &package, 4242), expected);
    }

    #[test]
    fn 最新なら何もダウンロードせず適用もしない() {
        let s = Scenario::new(
            "update-uptodate",
            "1.0.6",
            routes(package_and_feed("1.0.6", b"x", |_| {}), None),
        );

        let outcome = s.run();

        assert_eq!(
            outcome,
            Ok(UpdateOutcome::UpToDate {
                current: v("1.0.6"),
                latest: v("1.0.6")
            })
        );
        assert_eq!(s.server.requests(), vec![feed_request("1.0.6")]);
        assert_eq!(s.launched(), 0);
    }

    #[test]
    fn 完全パッケージが無いフィードなら何もしない() {
        let s = Scenario::new(
            "update-empty-feed",
            "1.0.6",
            routes(r#"{"Assets":[]}"#.to_string(), None),
        );

        let outcome = s.run();

        assert_eq!(
            outcome,
            Ok(UpdateOutcome::RemoteIsEmpty {
                current: v("1.0.6")
            })
        );
        assert_eq!(s.launched(), 0);
    }

    #[test]
    fn ハッシュが合わなければ適用しない() {
        let body = package_body();
        let s = Scenario::with_new_package("update-badhash", &body, |a| a.sha256 = "AB".repeat(32))
            .with_old_package();

        assert_eq!(
            s.failure(),
            "ダウンロードしたパッケージの検証に失敗したため適用しません: SHA256 が一致しません"
        );
        s.assert_nothing_applied();
    }

    #[test]
    fn 宣言のサイズより大きい応答は打ち切って適用しない() {
        let body = package_body();
        let s = Scenario::with_new_package("update-oversize", &body, |a| a.size = 1000)
            .with_old_package();

        let message = s.failure();

        assert!(message.contains("1000"), "{message}");
        s.assert_nothing_applied();
    }

    #[test]
    fn パッケージが404ならエラーにする() {
        let s = Scenario::new(
            "update-package-404",
            "1.0.5",
            routes(package_and_feed("1.0.6", b"abc", |_| {}), None),
        )
        .with_old_package();

        assert_eq!(
            s.failure(),
            "パッケージを取得できませんでした（HTTP 404）: Edictora-1.0.6-full.nupkg"
        );
        s.assert_nothing_applied();
    }

    #[test]
    fn フィードが500ならエラーにする() {
        let s = Scenario::new(
            "update-feed-500",
            "1.0.5",
            feed_only("500 Internal Server Error", "oops"),
        )
        .with_old_package();

        assert_eq!(
            s.failure(),
            "フィード（releases.win.json）を取得できませんでした（HTTP 500）"
        );
        s.assert_nothing_applied();
    }

    #[test]
    fn フィードのリダイレクトは追わずエラーにする() {
        let s = Scenario::new("update-feed-302", "1.0.5", feed_only("302 Found", ""))
            .with_old_package();

        assert_eq!(
            s.failure(),
            "フィード（releases.win.json）を取得できませんでした（HTTP 302）"
        );
        assert_eq!(s.server.requests(), vec![feed_request("1.0.5")]);
        s.assert_nothing_applied();
    }

    #[test]
    fn フィードがJSONでなければエラーにする() {
        let s = Scenario::new(
            "update-feed-html",
            "1.0.5",
            routes("<html>".to_string(), None),
        )
        .with_old_package();

        let message = s.failure();

        assert!(
            message.starts_with("フィードが JSON として読めません: "),
            "{message}"
        );
        s.assert_nothing_applied();
    }

    #[test]
    fn フィードのファイル名が素のファイル名でなければパッケージを取らない() {
        let s = Scenario::new(
            "update-feed-evil-name",
            "1.0.5",
            routes(
                package_and_feed("1.0.6", b"abc", |a| {
                    a.file_name = "../evil.nupkg".to_string()
                }),
                None,
            ),
        )
        .with_old_package();

        assert_eq!(
            s.failure(),
            "フィードのファイル名が正しくありません: ../evil.nupkg"
        );
        assert_eq!(s.server.requests(), vec![feed_request("1.0.5")]);
        s.assert_nothing_applied();
    }

    #[test]
    fn ダウンロード済みで検証が通ればそれを使い_配信元から取らない() {
        let body = package_body();
        // パッケージの経路が無くても成功する
        let s = Scenario::new(
            "update-existing-ok",
            "1.0.5",
            routes(package_and_feed("1.0.6", &body, |_| {}), None),
        );
        std::fs::write(s.new_package(), &body).unwrap();

        let outcome = s.run();

        assert_eq!(
            outcome,
            Ok(UpdateOutcome::ApplyStarted {
                from: v("1.0.5"),
                to: v("1.0.6"),
                package: s.new_package(),
            })
        );
        assert_eq!(s.server.requests(), vec![feed_request("1.0.5")]);
    }

    #[test]
    fn ダウンロード済みが壊れていれば取り直す() {
        let body = package_body();
        let s = Scenario::with_new_package("update-existing-broken", &body, |_| {});
        std::fs::write(s.new_package(), b"broken").unwrap();

        let outcome = s.run();

        assert_eq!(
            outcome,
            Ok(UpdateOutcome::ApplyStarted {
                from: v("1.0.5"),
                to: v("1.0.6"),
                package: s.new_package(),
            })
        );
        assert_eq!(std::fs::read(s.new_package()).unwrap(), body);
        assert_eq!(
            s.server.requests(),
            vec![feed_request("1.0.5"), package_request()]
        );
    }

    #[test]
    fn 別の更新処理が動いていれば何もしない() {
        let s = Scenario::new(
            "update-busy",
            "1.0.5",
            routes(package_and_feed("1.0.6", b"x", |_| {}), None),
        );
        let _held = LockFile::try_acquire(&s.inst.packages_dir.join(UPDATE_LOCK_FILE)).unwrap();

        let outcome = s.run();

        assert_eq!(outcome, Ok(UpdateOutcome::Busy));
        assert_eq!(s.server.requests(), Vec::<String>::new());
        assert_eq!(s.launched(), 0);
    }

    #[test]
    fn 中断されていればCancelledで抜ける() {
        let s = Scenario::new(
            "update-cancel",
            "1.0.5",
            routes(package_and_feed("1.0.6", b"x", |_| {}), None),
        );
        let cancel = CancelToken::new();
        cancel.cancel();

        let result = s.run_with(&s.running, &cancel);

        assert_eq!(result, Err(Error::Cancelled));
        assert_eq!(s.launched(), 0);
    }

    #[test]
    fn ロックを開けない恒常的な失敗はBusyにせずエラーにする() {
        let s = Scenario::new(
            "update-lockfail",
            "1.0.5",
            routes(package_and_feed("1.0.6", b"x", |_| {}), None),
        );
        // ロックファイルの場所にフォルダーがあると開けない（共有違反ではない）
        let lock = s.inst.packages_dir.join(UPDATE_LOCK_FILE);
        std::fs::create_dir_all(&lock).unwrap();

        let message = s.failure();

        assert!(
            message.starts_with(&format!(
                "更新用のロックファイルを開けません（{}）: ",
                lock.display()
            )),
            "{message}"
        );
        assert_eq!(s.server.requests(), Vec::<String>::new());
        assert_eq!(s.launched(), 0);
    }

    #[test]
    fn 実行中のedictoraがあればダウンロードと検証まででapplyを起動しない() {
        let body = package_body();
        let s = Scenario::with_new_package("update-inuse", &body, |_| {});
        // pull などが実行中（共有で持っている）
        let _cli = LockFile::try_acquire_shared(&s.running).unwrap();

        let outcome = s.run();

        assert_eq!(
            outcome,
            Ok(UpdateOutcome::AppInUse {
                from: v("1.0.5"),
                to: v("1.0.6")
            })
        );
        assert_eq!(s.launched(), 0);
        // ダウンロードと検証は済んでいる
        assert_eq!(std::fs::read(s.new_package()).unwrap(), body);
    }

    #[test]
    fn 見送った更新は_実行中の処理が終われば取り直さずに適用する() {
        let body = package_body();
        let s = Scenario::with_new_package("update-inuse-then-apply", &body, |_| {});
        let cli = LockFile::try_acquire_shared(&s.running).unwrap();
        s.run().unwrap();
        drop(cli);

        let outcome = s.run();

        assert_eq!(
            outcome,
            Ok(UpdateOutcome::ApplyStarted {
                from: v("1.0.5"),
                to: v("1.0.6"),
                package: s.new_package(),
            })
        );
        assert_eq!(
            s.server.requests(),
            vec![
                feed_request("1.0.5"),
                package_request(),
                feed_request("1.0.5")
            ]
        );
    }

    #[test]
    fn 適用を任せた後は_プロセスが終わるまで実行中ロックを排他で持ち続ける() {
        let body = package_body();
        let s = Scenario::with_new_package("update-holds-running", &body, |_| {});
        s.run().unwrap();

        // 新しい CLI は始まれない
        let error = LockFile::try_acquire_shared(&s.running).unwrap_err();

        assert!(is_held_by_another(&error), "{error:?}");
    }
}

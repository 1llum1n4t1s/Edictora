//! C# の ChromeLauncher.test.cs の移植（起動引数の組み立てだけを確かめる。Chrome は起動しない）
//!
//! 起動引数は「含む・含まない」の部分確認ではなく、引数列全体を完全一致で比べる。
//! 1 つでも足し引き・並べ替えがあれば落ちるので、AGENTS.md の「起動引数は最小限」の契約
//! （変える場合は実画面で Google ログインを再検証する）を変更時に必ず意識させられる。

mod common;

use std::path::PathBuf;

use edictora::chrome::{ChromeLaunchOptions, build_args, seed_local_state};

/// テストの入力にするプロファイルのパス（実プロファイルではない架空の場所）
const PROFILE: &str = r"C:\profiles\edictora";
/// テストの入力にする起動時の URL
const START_URL: &str = "about:blank";

fn args(headless: bool) -> Vec<String> {
    build_args(&ChromeLaunchOptions {
        chrome_path: PathBuf::from("chrome.exe"),
        user_data_dir: PathBuf::from(PROFILE),
        start_url: START_URL.to_string(),
        headless,
    })
}

/// 表示・ヘッドレスに共通する引数（この順で並ぶ）。
/// - `--user-data-dir`: ログイン状態を保つ専用プロファイルを入力どおりに渡す
/// - `--remote-debugging-port=0`: ポートは Chrome に自動で割り当てさせる（固定ポートの衝突を避ける）
/// - `--no-first-run` / `--no-default-browser-check`: 初回案内や既定ブラウザ確認の画面を出さない
/// - 描画の間引き抑止 3 つと `CalculateNativeWinOcclusion` の無効化: Chrome を前面に出さず、
///   裏に回ったままでも描画とクリックが応答するようにする（2026-11-13 の実画面で確認）
fn common_args() -> Vec<String> {
    vec![
        format!("--user-data-dir={PROFILE}"),
        "--remote-debugging-port=0".to_string(),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--disable-backgrounding-occluded-windows".to_string(),
        "--disable-renderer-backgrounding".to_string(),
        "--disable-background-timer-throttling".to_string(),
        "--disable-features=CalculateNativeWinOcclusion".to_string(),
    ]
}

#[test]
fn build_args_表示時は最小限の引数だけを実装どおりの順で付ける() {
    // 守る契約:
    // - `--enable-automation` などの自動化フラグを付けない（navigator.webdriver が立ち、Google ログインを弾かれうる）
    // - 画面外配置（--window-position）を付けない（login では利用者が画面で操作する）
    // - 表示時は --headless / --window-size を付けない
    // 完全一致なので、上のどれかが紛れ込めば必ず落ちる
    let mut expected = common_args();
    expected.push(START_URL.to_string());
    assert_eq!(args(false), expected);
}

#[test]
fn build_args_ヘッドレス時だけheadlessと画面サイズを足す() {
    // 守る契約:
    // - ヘッドレスは `--headless=new`（同じプロファイルのログイン状態を使える方式）
    // - 既定の 800x600 では狭いので、ダッシュボードの通常表示に近い 1280x900 にする
    // - それ以外は表示時と同じで、自動化フラグなどは足さない
    let mut expected = common_args();
    expected.push("--headless=new".to_string());
    expected.push("--window-size=1280,900".to_string());
    expected.push(START_URL.to_string());
    assert_eq!(args(true), expected);
}

// ───────── Rust 版で足したもの ─────────

#[test]
fn find_chromeはパニックせず見つかれば実在するファイルを返す() {
    // レジストリと既知の場所を読むだけ（Chrome は起動しない）
    if let Some(path) = edictora::chrome::find_chrome() {
        eprintln!("find_chrome: {}", path.display());
        assert!(path.is_file(), "{}", path.display());
        assert!(
            path.to_string_lossy()
                .to_lowercase()
                .ends_with("chrome.exe")
        );
    }
}

// ───────── 起動と接続（Chrome は起動しない。偽の DevTools と、すぐ終わるスクリプトだけを使う） ─────────

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread::JoinHandle;

use edictora::Error;
use edictora::cancel::CancelToken;
use edictora::chrome::launch_or_attach;

/// `/json/version` に、指定のパスのブラウザ URL を 1 回返す偽の DevTools
fn serve_devtools(browser_path: &str) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let body = format!(r#"{{ "webSocketDebuggerUrl": "ws://127.0.0.1:{port}{browser_path}" }}"#);
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf).unwrap();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    (port, handle)
}

fn options(profile: &std::path::Path, chrome_path: PathBuf) -> ChromeLaunchOptions {
    ChromeLaunchOptions {
        chrome_path,
        user_data_dir: profile.to_path_buf(),
        start_url: START_URL.to_string(),
        headless: true,
    }
}

/// 起動できない chrome.exe の代わり（存在しないパス）
fn missing_chrome(dir: &std::path::Path) -> PathBuf {
    dir.join("no-such-chrome.exe")
}

/// 起動してすぐ終わる chrome.exe の代わり（引数は読まない）
fn exiting_chrome(dir: &std::path::Path) -> PathBuf {
    let script = dir.join("exits-at-once.cmd");
    std::fs::write(&script, "@exit /b 0\r\n").unwrap();
    script
}

#[test]
fn 同じプロファイルのchromeが開いていれば接続し起動しない() {
    let dir = fresh_profile("attach");
    let (port, server) = serve_devtools("/devtools/browser/abc-123");
    std::fs::write(
        dir.join("DevToolsActivePort"),
        format!("{port}\n/devtools/browser/abc-123\n"),
    )
    .unwrap();
    // 起動を試みれば失敗する chrome_path を渡す（接続できれば使われない）
    let chrome = launch_or_attach(&options(&dir, missing_chrome(&dir)), &CancelToken::new())
        .expect("既存の Chrome に接続できる");
    server.join().unwrap();
    assert_eq!(
        (chrome.browser_ws_url(), chrome.owned_by_tool()),
        (
            format!("ws://127.0.0.1:{port}/devtools/browser/abc-123").as_str(),
            false
        )
    );
}

#[test]
fn ポートファイルのパスが違えば別のchromeとみなして起動を試みる() {
    let dir = fresh_profile("other-chrome");
    let (port, server) = serve_devtools("/devtools/browser/abc-123");
    std::fs::write(
        dir.join("DevToolsActivePort"),
        format!("{port}\n/devtools/browser/other\n"),
    )
    .unwrap();
    let e = launch_or_attach(&options(&dir, missing_chrome(&dir)), &CancelToken::new())
        .err()
        .unwrap();
    server.join().unwrap();
    assert!(
        matches!(&e, Error::Io(m) if m.starts_with("Chrome の起動に失敗しました")),
        "{e:?}"
    );
}

#[test]
fn ポートファイルが読めなければ接続せず起動を試みる() {
    let dir = fresh_profile("bad-port-file");
    std::fs::write(dir.join("DevToolsActivePort"), "not a port\n").unwrap();
    let e = launch_or_attach(&options(&dir, missing_chrome(&dir)), &CancelToken::new())
        .err()
        .unwrap();
    assert!(
        matches!(&e, Error::Io(m) if m.starts_with("Chrome の起動に失敗しました")),
        "{e:?}"
    );
}

#[test]
fn 起動できなければ失敗し_プロファイルは残す() {
    let dir = fresh_profile("spawn-fails");
    let chrome_path = missing_chrome(&dir);
    let e = launch_or_attach(&options(&dir, chrome_path.clone()), &CancelToken::new())
        .err()
        .unwrap();
    assert!(
        matches!(&e, Error::Io(m) if m.starts_with(&format!(
            "Chrome の起動に失敗しました: {}（",
            chrome_path.display()
        ))),
        "{e:?}"
    );
    assert!(
        dir.join("Local State").is_file(),
        "起動前に Local State を準備する"
    );
}

#[test]
fn 起動直後に終了したら案内つきの失敗にする() {
    let dir = fresh_profile("exits");
    let e = launch_or_attach(&options(&dir, exiting_chrome(&dir)), &CancelToken::new())
        .err()
        .unwrap();
    assert_eq!(
        e,
        Error::Io(
            "Chrome が起動直後に終了しました。同じプロファイルの Chrome がデバッグポートなしで開いている可能性があります。そのウィンドウを閉じてから再実行してください。"
                .to_string()
        )
    );
}

#[test]
fn 起動した直後に書かれたポートファイルへ接続し_closeは終了を待つ() {
    let dir = fresh_profile("launch-ok");
    // 約 1 秒動き続ける chrome.exe の代わり（ping の間隔が時間になる）
    let chrome_path = dir.join("runs-a-second.cmd");
    std::fs::write(&chrome_path, "@ping -n 2 127.0.0.1 >nul\r\n").unwrap();
    let (port, server) = serve_devtools("/devtools/browser/launched-1");
    // 起動の後、少し遅れて Chrome がポートファイルを書く
    let profile = dir.to_path_buf();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        std::fs::write(
            profile.join("DevToolsActivePort"),
            format!("{port}\n/devtools/browser/launched-1\n"),
        )
        .unwrap();
    });

    let mut chrome = launch_or_attach(&options(&dir, chrome_path), &CancelToken::new())
        .expect("起動して接続できる");
    writer.join().unwrap();
    server.join().unwrap();

    assert_eq!(
        (chrome.browser_ws_url(), chrome.owned_by_tool()),
        (
            format!("ws://127.0.0.1:{port}/devtools/browser/launched-1").as_str(),
            true
        )
    );
    // 正常終了を待つ。2 回目の close は何もしない
    chrome.close(None);
    chrome.close(None);
}

#[test]
fn 中断されていれば起動後の待ちを抜けてcancelledを返す() {
    let dir = fresh_profile("cancelled");
    let cancel = CancelToken::new();
    cancel.cancel();
    let e = launch_or_attach(&options(&dir, exiting_chrome(&dir)), &cancel)
        .err()
        .unwrap();
    assert_eq!(e, Error::Cancelled);
}

// ───────── Local State のシード（Windows アカウントのロック防止） ─────────

/// テストごとに別の空ディレクトリを cargo のテスト用領域に作る（実プロファイルには触れない）
fn fresh_profile(name: &str) -> common::Scratch {
    common::Scratch::new(&format!("seed-{name}"))
}

fn read_local_state(dir: &std::path::Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(dir.join("Local State")).unwrap()).unwrap()
}

#[test]
fn seed_local_stateは新規プロファイルへ空パスワードではない印を書く() {
    // 守る契約: need_recheck が false になる値を書く（LogonUser を呼ばせない）。二度目は書かない（冪等）
    let dir = fresh_profile("new");
    assert!(seed_local_state(&dir).unwrap());
    let json = read_local_state(&dir);
    assert_eq!(json["password_manager"]["os_password_blank"], false);
    assert_eq!(
        json["password_manager"]["os_password_last_changed"],
        "9223372036854775000"
    );
    assert!(!seed_local_state(&dir).unwrap(), "同じ値なら書き換えない");
    assert!(
        !dir.join("Local State.edictora-tmp").exists(),
        "一時ファイルを残さない"
    );
}

#[test]
fn seed_local_stateは既存のキーを保つ() {
    // 守る契約: ログイン済みプロファイルの他の設定を消さない
    let dir = fresh_profile("merge");
    std::fs::write(
        dir.join("Local State"),
        r#"{"browser":{"enabled_labs_experiments":["x"]},"password_manager":{"other":1,"os_password_blank":true}}"#,
    )
    .unwrap();
    assert!(seed_local_state(&dir).unwrap());
    let json = read_local_state(&dir);
    assert_eq!(json["browser"]["enabled_labs_experiments"][0], "x");
    assert_eq!(json["password_manager"]["other"], 1);
    assert_eq!(json["password_manager"]["os_password_blank"], false);
    assert_eq!(
        json["password_manager"]["os_password_last_changed"],
        "9223372036854775000"
    );
}

#[test]
fn seed_local_stateは壊れたlocal_stateに触らない() {
    // 守る契約: JSON として読めないファイルは上書きしない（壊さない）
    let dir = fresh_profile("broken");
    std::fs::write(dir.join("Local State"), "{ not json").unwrap();
    assert!(!seed_local_state(&dir).unwrap());
    assert_eq!(
        std::fs::read_to_string(dir.join("Local State")).unwrap(),
        "{ not json"
    );
}

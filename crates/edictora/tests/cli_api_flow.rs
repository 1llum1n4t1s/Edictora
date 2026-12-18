//! `edictora api <action>` の実行（CliApp → cws_api → WinHTTP）の結合テスト。
//!
//! 相手は 127.0.0.1 の偽サーバーだけ（本物の CWS・Google には繋がない。認証情報も架空の値）。Chrome は開かない。
//! 守りたい契約:
//! - Authorization（アクセストークン）は API 側にだけ付き、refresh token・client secret は token 側にだけ送る
//! - 終了コード: 0 成功 / 1 確定した失敗 / 2 引数・環境変数の誤り（通信なし）/ 6 結果不明 / 130 送る前の中断
//! - upload が「完了」と確認できなければ publish に進まない。publish が失敗しても再アップロードを促さない
//! - 標準出力・標準エラー・ログのどこにも、秘密の値と publisherId が出ない（偽サーバーが値を本文に混ぜて返しても）
//! - 設定ファイル（config.json）が壊れていても動く

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::thread;

use common::{ITEM_A as ITEM, no_browser, test_paths, work_dir};
use edictora::cancel::CancelToken;
use edictora::cli::{BrowserOpener, CliApp};
use edictora::cws_api::{CwsApiSetup, CwsEndpoints, CwsEnv};
use serde_json::{Value, json};

// ───── 架空の認証情報（偽サーバーにだけ通じる値。出力に出てはいけない） ─────

const CLIENT_ID: &str = "client-id-FLOWTEST-111";
const CLIENT_SECRET: &str = "client-secret-FLOWTEST-222";
const REFRESH_TOKEN: &str = "1//refresh-token-FLOWTEST-333";
const PUBLISHER: &str = "publisher-FLOWTEST-444";
const ACCESS_TOKEN: &str = "ya29.access-token-FLOWTEST-555";
/// 出力に出てはいけない値（失敗メッセージには値でなく名前を出す）
const SECRETS: [(&str, &str); 5] = [
    ("client id", CLIENT_ID),
    ("client secret", CLIENT_SECRET),
    ("refresh token", REFRESH_TOKEN),
    ("publisherId", PUBLISHER),
    ("access token", ACCESS_TOKEN),
];

// ───── 偽サーバー ─────

/// 偽サーバーが受け取った要求
#[derive(Debug, Clone)]
struct Recorded {
    method: String,
    path: String,
    headers: Vec<String>,
    body: Vec<u8>,
}

impl Recorded {
    fn header(&self, name: &str) -> Option<String> {
        let prefix = format!("{}:", name.to_lowercase());
        self.headers
            .iter()
            .find(|h| h.to_lowercase().starts_with(&prefix))
            .map(|h| h[prefix.len()..].trim().to_string())
    }

    fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn is_token(&self) -> bool {
        self.path == "/token"
    }
}

/// 偽サーバーの返事
enum Reply {
    /// ステータスと本文を返す
    Respond(u16, String),
    /// 要求を読んだ後、応答せずに接続を切る（送った後の通信失敗）
    Drop,
}

fn ok(body: Value) -> Reply {
    Reply::Respond(200, body.to_string())
}

fn status_of(code: u16, body: Value) -> Reply {
    Reply::Respond(code, body.to_string())
}

struct Fake {
    port: u16,
    requests: Arc<Mutex<Vec<Recorded>>>,
    connections: Arc<AtomicUsize>,
}

impl Fake {
    /// `handler` は token 以外の要求への返事を決める（token は常に成功を返す。`token_reply` で差し替え可）
    fn start(handler: impl Fn(&Recorded) -> Reply + Send + Sync + 'static) -> Fake {
        Fake::start_with_token(
            |_| {
                ok(
                    json!({ "access_token": ACCESS_TOKEN, "expires_in": 3599, "token_type": "Bearer" }),
                )
            },
            handler,
        )
    }

    fn start_with_token(
        token_reply: impl Fn(&Recorded) -> Reply + Send + Sync + 'static,
        handler: impl Fn(&Recorded) -> Reply + Send + Sync + 'static,
    ) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let connections = Arc::new(AtomicUsize::new(0));
        let (reqs, conns) = (requests.clone(), connections.clone());
        let token_reply = Arc::new(token_reply);
        let handler = Arc::new(handler);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                conns.fetch_add(1, Ordering::SeqCst);
                let (reqs, token_reply, handler) =
                    (reqs.clone(), token_reply.clone(), handler.clone());
                thread::spawn(move || serve_connection(stream, &reqs, &*token_reply, &*handler));
            }
        });
        Fake {
            port,
            requests,
            connections,
        }
    }

    /// まだ何も受け取っていない（接続もない）偽サーバー
    fn idle() -> Fake {
        Fake::start(|_| ok(json!({})))
    }

    fn recorded(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }

    /// 要求の「メソッド パス」（クエリ除く）の一覧
    fn lines(&self) -> Vec<String> {
        self.recorded()
            .iter()
            .map(|r| format!("{} {}", r.method, r.path.split('?').next().unwrap()))
            .collect()
    }

    fn api_requests(&self) -> Vec<Recorded> {
        self.recorded()
            .into_iter()
            .filter(|r| !r.is_token())
            .collect()
    }
}

fn serve_connection(
    mut stream: TcpStream,
    requests: &Mutex<Vec<Recorded>>,
    token_reply: &(dyn Fn(&Recorded) -> Reply + Send + Sync),
    handler: &(dyn Fn(&Recorded) -> Reply + Send + Sync),
) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        reader.read_line(&mut h).unwrap();
        let h = h.trim_end().to_string();
        if h.is_empty() {
            break;
        }
        headers.push(h);
    }
    let length = headers
        .iter()
        .find(|h| h.to_lowercase().starts_with("content-length:"))
        .and_then(|h| h.split(':').nth(1)?.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).unwrap();
    let recorded = Recorded {
        method,
        path,
        headers,
        body,
    };
    requests.lock().unwrap().push(recorded.clone());

    let reply = if recorded.is_token() {
        token_reply(&recorded)
    } else {
        handler(&recorded)
    };
    match reply {
        Reply::Respond(code, body) => {
            let response = format!(
                "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
        Reply::Drop => {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

// ───── 実行の補助 ─────

fn env() -> CwsEnv {
    CwsEnv {
        client_id: Some(CLIENT_ID.into()),
        client_secret: Some(CLIENT_SECRET.into()),
        refresh_token: Some(REFRESH_TOKEN.into()),
        publisher_id: Some(PUBLISHER.into()),
    }
}

fn setup(port: u16) -> CwsApiSetup {
    CwsApiSetup {
        endpoints: CwsEndpoints::loopback(port),
        env: env(),
    }
}

/// ログを作業フォルダーへ出す（このテストのプロセスで 1 回だけ）。ログに秘密が出ないことの確認に使う
fn log_dir() -> PathBuf {
    static INIT: Once = Once::new();
    let dir = work_dir("cli-api-flow-logs");
    INIT.call_once(|| {
        let _ = std::fs::remove_dir_all(&dir);
        edictora::logging::init(&dir);
    });
    dir
}

/// 出力・ログに秘密の値と publisherId が無いことを確かめる（すべての実行で呼ぶ）
fn assert_clean(label: &str, out: &str, err: &str) {
    let mut logs = String::new();
    for entry in std::fs::read_dir(log_dir()).into_iter().flatten().flatten() {
        logs.push_str(&std::fs::read_to_string(entry.path()).unwrap_or_default());
    }
    for (name, secret) in SECRETS {
        assert!(
            !out.contains(secret),
            "{label}: 標準出力に {name} が出ている:\n{out}"
        );
        assert!(
            !err.contains(secret),
            "{label}: 標準エラーに {name} が出ている:\n{err}"
        );
        assert!(!logs.contains(secret), "{label}: ログに {name} が出ている");
    }
}

struct Run {
    code: i32,
    out: String,
    err: String,
}

fn run_with(dir: &str, setup: Option<&CwsApiSetup>, args: &[&str], cancel: &CancelToken) -> Run {
    log_dir();
    let dir = work_dir(dir);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let opener: &BrowserOpener = &no_browser;
    let code = {
        let app = CliApp::new(&mut out, &mut err, test_paths(&dir), opener);
        let mut app = match setup {
            Some(s) => app.with_cws_api(s),
            None => app,
        };
        app.run(args, cancel)
    };
    let (out, err) = (
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    );
    assert_clean(&args.join(" "), &out, &err);
    Run { code, out, err }
}

fn run(dir: &str, fake: &Fake, args: &[&str]) -> Run {
    run_with(dir, Some(&setup(fake.port)), args, &CancelToken::new())
}

fn item_path(tail: &str) -> String {
    format!("/v2/publishers/{PUBLISHER}/items/{ITEM}{tail}")
}

fn upload_path() -> String {
    format!("/upload/v2/publishers/{PUBLISHER}/items/{ITEM}:upload")
}

fn zip_file(name: &str) -> (String, Vec<u8>) {
    let bytes = b"PK\x03\x04flow-test-zip-bytes".to_vec();
    let path = work_dir("cli-api-flow-zip").join(name);
    std::fs::write(&path, &bytes).unwrap();
    (path.to_str().unwrap().to_string(), bytes)
}

// ───── 認証・秘密の行き先 ─────

mod authentication {
    use super::*;

    #[test]
    fn 状態を取得し_秘密の行き先を分ける() {
        let fake = Fake::start(|_| ok(json!({ "lastAsyncUploadState": "SUCCEEDED" })));

        let r = run("api-flow-status", &fake, &["api", "status", "--item", ITEM]);

        assert_eq!(r.code, 0, "{}", r.err);
        let requests = fake.recorded();
        assert_eq!(
            fake.lines(),
            [
                "POST /token".to_string(),
                format!("GET {}", item_path(":fetchStatus"))
            ]
        );
        // token 側: refresh token と client secret を本文で送り、Authorization は付けない
        let token = &requests[0];
        assert!(
            token.body_text().contains("grant_type=refresh_token"),
            "{}",
            token.body_text()
        );
        assert!(
            token
                .body_text()
                .contains(&format!("client_secret={CLIENT_SECRET}"))
        );
        assert!(
            token
                .body_text()
                .contains("refresh_token=1%2F%2Frefresh-token-FLOWTEST-333")
        );
        assert_eq!(token.header("authorization"), None);
        // API 側: Authorization だけ。秘密は URL にも本文にも出ない
        let api = &requests[1];
        assert_eq!(
            api.header("authorization"),
            Some(format!("Bearer {ACCESS_TOKEN}"))
        );
        for (name, secret) in [
            ("client secret", CLIENT_SECRET),
            ("refresh token", REFRESH_TOKEN),
            ("client id", CLIENT_ID),
        ] {
            assert!(
                !api.path.contains(secret) && !api.body_text().contains(secret),
                "API 側の URL・本文に {name} が出ている"
            );
            assert!(
                !api.headers.join("\n").contains(secret),
                "API 側のヘッダーに {name} が出ている"
            );
        }
    }

    #[test]
    fn 標準出力はcwsの生のjsonだけで要約は標準エラーに出る() {
        let body = json!({ "lastAsyncUploadState": "SUCCEEDED", "takenDown": false });
        let fake = Fake::start({
            let body = body.clone();
            move |_| ok(body.clone())
        });

        let r = run(
            "api-flow-status-output",
            &fake,
            &["api", "status", "--item", ITEM],
        );

        assert_eq!(
            serde_json::from_str::<Value>(r.out.trim()).unwrap(),
            body,
            "{}",
            r.out
        );
        assert!(
            r.err.contains("要約") && r.err.contains("SUCCEEDED"),
            "{}",
            r.err
        );
        assert!(r.err.contains("24 時間以内"), "{}", r.err);
    }

    #[test]
    fn トークンの取得に失敗したら通信せず終了コード1で秘密を出さない() {
        let fake = Fake::start_with_token(
            |_| {
                status_of(
                    400,
                    json!({ "error": "invalid_grant", "error_description": format!("Bad token {REFRESH_TOKEN}") }),
                )
            },
            |_| ok(json!({})),
        );

        let r = run(
            "api-flow-token-fail",
            &fake,
            &["api", "status", "--item", ITEM],
        );

        assert_eq!(r.code, 1, "{}", r.err);
        assert!(
            r.err.contains("invalid_grant") && r.err.contains("400"),
            "{}",
            r.err
        );
        assert_eq!(fake.lines(), ["POST /token"]);
        assert_eq!(r.out, "");
    }

    #[test]
    fn トークン応答の形が違えば本文を出さずに失敗する() {
        let fake = Fake::start_with_token(
            |_| ok(json!({ "access_token": ACCESS_TOKEN, "note": "no expires_in" })),
            |_| ok(json!({})),
        );

        let r = run(
            "api-flow-token-shape",
            &fake,
            &["api", "status", "--item", ITEM],
        );

        assert_eq!(r.code, 1);
        assert!(r.err.contains("想定外"), "{}", r.err);
        assert_eq!(fake.lines(), ["POST /token"]);
    }

    #[test]
    fn 環境変数が不足すれば通信せず終了コード2で名前だけを示す() {
        let fake = Fake::idle();
        let mut s = setup(fake.port);
        s.env.refresh_token = None;
        s.env.client_secret = Some("   ".into());

        let r = run_with(
            "api-flow-missing-env",
            Some(&s),
            &["api", "status", "--item", ITEM],
            &CancelToken::new(),
        );

        assert_eq!(r.code, 2);
        assert!(
            r.err.contains("CWS_REFRESH_TOKEN") && r.err.contains("CWS_CLIENT_SECRET"),
            "{}",
            r.err
        );
        assert!(
            !r.err.contains("CWS_CLIENT_ID") && !r.err.contains("CWS_PUBLISHER_ID"),
            "{}",
            r.err
        );
        assert_eq!(fake.connections.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn 発行者idが不正なら通信せず終了コード2で値を出さない() {
        let fake = Fake::idle();
        let mut s = setup(fake.port);
        s.env.publisher_id = Some("bad/../publisher?x".into());

        let r = run_with(
            "api-flow-bad-publisher",
            Some(&s),
            &["api", "status", "--item", ITEM],
            &CancelToken::new(),
        );

        assert_eq!(r.code, 2);
        assert!(
            r.err.contains("CWS_PUBLISHER_ID") && !r.err.contains("bad/"),
            "{}",
            r.err
        );
        assert_eq!(fake.connections.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn 注入が無ければ使えないと示して通信しない() {
        let r = run_with(
            "api-flow-no-setup",
            None,
            &["api", "status", "--item", ITEM],
            &CancelToken::new(),
        );

        assert_eq!((r.code, r.out.as_str()), (1, ""));
        assert!(r.err.contains("この環境では"), "{}", r.err);
    }

    #[test]
    fn 設定ファイルが壊れていても動く() {
        let fake = Fake::start(|_| ok(json!({ "state": "PUBLISHED" })));
        let dir = work_dir("api-flow-broken-config");
        let paths = test_paths(&dir);
        std::fs::create_dir_all(paths.default_config_path().parent().unwrap()).unwrap();
        std::fs::write(paths.default_config_path(), "{ this is not json").unwrap();

        let r = run(
            "api-flow-broken-config",
            &fake,
            &["api", "status", "--item", ITEM],
        );

        assert_eq!(r.code, 0, "{}", r.err);
    }

    #[test]
    fn 更新の適用中は終了コード1で通信しない() {
        let fake = Fake::idle();
        let dir = "api-flow-applying";
        let held = edictora::update::lock::LockFile::try_acquire(
            &test_paths(&work_dir(dir)).running_lock_path(),
        )
        .unwrap();

        let r = run(dir, &fake, &["api", "status", "--item", ITEM]);
        drop(held);

        assert_eq!(
            (r.code, r.out.as_str(), r.err.as_str()),
            (
                1,
                "",
                "エラー: edictora の更新を適用している最中です。少し待ってから実行し直してください。\n"
            )
        );
        assert!(fake.api_requests().is_empty());
    }

    #[test]
    fn 送る前に中断されていれば終了コード130で通信しない() {
        let fake = Fake::idle();
        let cancel = CancelToken::new();
        cancel.cancel();

        let r = run_with(
            "api-flow-cancelled",
            Some(&setup(fake.port)),
            &["api", "cancel-submission", "--item", ITEM, "--yes"],
            &cancel,
        );

        assert_eq!(r.code, 130, "{}", r.err);
        assert!(fake.api_requests().is_empty());
    }
}

// ───── HTTP の失敗・値の伏せ字 ─────

mod failures {
    use super::*;

    #[test]
    fn httpの失敗は終了コード1で助言を出し_本文に混じった秘密も伏せる() {
        let fake = Fake::start(|_| {
            status_of(
                403,
                json!({ "error": { "message": format!("denied for publishers/{PUBLISHER} token {ACCESS_TOKEN} {CLIENT_SECRET}") } }),
            )
        });

        let r = run("api-flow-403", &fake, &["api", "status", "--item", ITEM]);

        assert_eq!(r.code, 1, "{}", r.err);
        assert!(r.err.contains("403"), "{}", r.err);
        assert!(r.err.contains("CWS_REFRESH_TOKEN"), "助言が出る: {}", r.err);
        // 失敗の本文は標準出力に出るが、秘密と publisherId は伏せ字になる（assert_clean が全体を確認済み）
        assert!(
            r.out.contains("<secret>") && r.out.contains("publishers/<publisher>"),
            "{}",
            r.out
        );
    }

    #[test]
    fn 読み取りの通信失敗は終了コード1() {
        let fake = Fake::start(|_| Reply::Drop);

        let r = run(
            "api-flow-read-drop",
            &fake,
            &["api", "status", "--item", ITEM],
        );

        assert_eq!(r.code, 1, "{}", r.err);
    }

    #[test]
    fn 書き込みを送った後の通信失敗は終了コード6で再実行しない案内を出す() {
        for (name, args) in [
            (
                "api-flow-drop-publish",
                vec!["api", "publish", "--item", ITEM, "--yes"],
            ),
            (
                "api-flow-drop-cancel",
                vec!["api", "cancel-submission", "--item", ITEM, "--yes"],
            ),
            (
                "api-flow-drop-percent",
                vec![
                    "api",
                    "deploy-percentage",
                    "--item",
                    ITEM,
                    "--percent",
                    "50",
                    "--yes",
                ],
            ),
        ] {
            let fake = Fake::start(|_| Reply::Drop);

            let r = run(name, &fake, &args);

            assert_eq!(r.code, 6, "{name}: {}", r.err);
            assert!(
                r.err.contains("api status") && r.err.contains("再アップロードはしないでください"),
                "{name}: {}",
                r.err
            );
        }
    }
}

// ───── upload ─────

mod upload {
    use super::*;

    fn upload_reply(body: Value) -> impl Fn(&Recorded) -> Reply + Send + Sync + 'static {
        move |_| ok(body.clone())
    }

    #[test]
    fn 完了を確認できれば0でzipをそのまま送る() {
        let (zip, bytes) = zip_file("ok.zip");
        let fake = Fake::start(upload_reply(
            json!({ "uploadState": "SUCCEEDED", "crxVersion": "1.2.3" }),
        ));

        let r = run(
            "api-flow-upload-ok",
            &fake,
            &["api", "upload", "--item", ITEM, "--zip", &zip, "--yes"],
        );

        assert_eq!(r.code, 0, "{}", r.err);
        let api = fake.api_requests();
        assert_eq!(api.len(), 1);
        assert_eq!(
            (
                api[0].method.as_str(),
                api[0].path.split('?').next().unwrap()
            ),
            ("POST", upload_path().as_str())
        );
        assert_eq!(
            api[0].header("content-type").as_deref(),
            Some("application/zip")
        );
        assert_eq!(
            api[0].header("authorization"),
            Some(format!("Bearer {ACCESS_TOKEN}"))
        );
        assert_eq!(api[0].body, bytes);
        assert!(r.err.contains("api publish"), "{}", r.err);
    }

    #[test]
    fn 失敗が確定すれば1() {
        let (zip, _) = zip_file("fail.zip");
        for (name, status, body) in [
            ("failed", 200, json!({ "uploadState": "FAILED" })),
            ("not-found", 200, json!({ "uploadState": "NOT_FOUND" })),
            (
                "item-error",
                200,
                json!({ "uploadState": "SUCCEEDED", "itemError": [{ "error_code": "X" }] }),
            ),
            ("http-404", 404, json!({})),
        ] {
            let fake = Fake::start(move |_| status_of(status, body.clone()));

            let r = run(
                &format!("api-flow-upload-{name}"),
                &fake,
                &["api", "upload", "--item", ITEM, "--zip", &zip, "--yes"],
            );

            assert_eq!(r.code, 1, "{name}: {}", r.err);
        }
    }

    #[test]
    fn サーバーエラーは処理済みかもしれないので6() {
        let (zip, _) = zip_file("5xx.zip");
        for code in [500u16, 502, 503] {
            let fake = Fake::start(move |_| status_of(code, json!({ "error": "boom" })));

            let r = run(
                &format!("api-flow-upload-{code}"),
                &fake,
                &["api", "upload", "--item", ITEM, "--zip", &zip, "--yes"],
            );

            assert_eq!(r.code, 6, "{code}: {}", r.err);
            assert!(
                r.err.contains("もう一度アップロードしないでください"),
                "{}",
                r.err
            );
        }
    }

    #[test]
    fn 処理中や確認できない応答は結果不明の6で再アップロードを止める() {
        let (zip, _) = zip_file("unknown.zip");
        for (name, body) in [
            ("in-progress", json!({ "uploadState": "IN_PROGRESS" })),
            ("processing", json!({ "uploadState": "PROCESSING" })),
            ("no-state", json!({})),
            ("unknown-state", json!({ "uploadState": "NEW_STATE" })),
        ] {
            let fake = Fake::start(move |_| ok(body.clone()));

            let r = run(
                &format!("api-flow-upload-{name}"),
                &fake,
                &["api", "upload", "--item", ITEM, "--zip", &zip, "--yes"],
            );

            assert_eq!(r.code, 6, "{name}: {}", r.err);
            assert!(
                r.err.contains("もう一度アップロードしないでください"),
                "{name}: {}",
                r.err
            );
        }
    }

    #[test]
    fn 送った後に接続が切れたら6() {
        let (zip, _) = zip_file("drop.zip");
        let fake = Fake::start(|_| Reply::Drop);

        let r = run(
            "api-flow-upload-drop",
            &fake,
            &["api", "upload", "--item", ITEM, "--zip", &zip, "--yes"],
        );

        assert_eq!(r.code, 6, "{}", r.err);
    }

    #[test]
    fn zipの検査に通らなければ通信せず終了コード2() {
        let fake = Fake::idle();
        let missing = work_dir("cli-api-flow-zip").join("nope.zip");

        let r = run(
            "api-flow-upload-nozip",
            &fake,
            &[
                "api",
                "upload",
                "--item",
                ITEM,
                "--zip",
                missing.to_str().unwrap(),
                "--yes",
            ],
        );

        assert_eq!(r.code, 2);
        assert_eq!(fake.connections.load(Ordering::SeqCst), 0);
    }
}

// ───── publish などの書き込み ─────

mod writes {
    use super::*;

    #[test]
    fn 公開は本文なしならcontent_lengthが0で送る() {
        let fake = Fake::start(|_| ok(json!({})));

        let r = run(
            "api-flow-publish",
            &fake,
            &["api", "publish", "--item", ITEM, "--yes"],
        );

        assert_eq!(r.code, 0, "{}", r.err);
        let api = fake.api_requests();
        assert_eq!(api[0].path, item_path(":publish"));
        assert_eq!(api[0].header("content-length").as_deref(), Some("0"));
        assert_eq!(api[0].header("content-type"), None);
        assert!(r.err.contains("審査に提出"), "{}", r.err);
    }

    #[test]
    fn 公開のオプションは指定した値だけを本文に入れる() {
        let fake = Fake::start(|_| ok(json!({})));

        let r = run(
            "api-flow-publish-options",
            &fake,
            &[
                "api",
                "publish",
                "--item",
                ITEM,
                "--staged",
                "--deploy-percentage",
                "10",
                "--skip-review",
                "--block-on-warnings",
                "--yes",
            ],
        );

        assert_eq!(r.code, 0, "{}", r.err);
        let api = fake.api_requests();
        assert_eq!(
            api[0].header("content-type").as_deref(),
            Some("application/json")
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&api[0].body).unwrap(),
            json!({
                "publishType": "STAGED_PUBLISH",
                "deployInfos": [{ "deployPercentage": 10 }],
                "skipReview": true,
                "blockOnWarnings": true
            })
        );
    }

    #[test]
    fn 公開のhttp失敗は1() {
        let fake =
            Fake::start(|_| status_of(400, json!({ "error": { "message": "Item is in review" } })));

        let r = run(
            "api-flow-publish-400",
            &fake,
            &["api", "publish", "--item", ITEM, "--yes"],
        );

        assert_eq!(r.code, 1, "{}", r.err);
        assert!(
            r.err.contains("cancel-submission --yes") && r.err.contains("利用者が望む場合だけ"),
            "{}",
            r.err
        );
    }

    #[test]
    fn 書き込みの5xxは結果不明の6で4xxは1_検証だけのロールバックは1() {
        for args in [
            vec!["api", "publish", "--item", ITEM, "--yes"],
            vec!["api", "cancel-submission", "--item", ITEM, "--yes"],
            vec![
                "api",
                "deploy-percentage",
                "--item",
                ITEM,
                "--percent",
                "50",
                "--yes",
            ],
            vec![
                "api",
                "rollback",
                "--item",
                ITEM,
                "--new-version",
                "2.0.0",
                "--reason",
                "x",
                "--yes",
            ],
        ] {
            let fake = Fake::start(|_| status_of(503, json!({})));
            let r = run("api-flow-write-503", &fake, &args);
            assert_eq!(r.code, 6, "{args:?}: {}", r.err);
            assert!(r.err.contains("api status"), "{}", r.err);

            let fake = Fake::start(|_| status_of(400, json!({})));
            let r = run("api-flow-write-400", &fake, &args);
            assert_eq!(r.code, 1, "{args:?}: {}", r.err);
        }
        let fake = Fake::start(|_| status_of(503, json!({})));
        let r = run(
            "api-flow-rollback-dry-503",
            &fake,
            &[
                "api",
                "rollback",
                "--item",
                ITEM,
                "--new-version",
                "2.0.0",
                "--reason",
                "x",
                "--validate-only",
            ],
        );
        assert_eq!(r.code, 1, "{}", r.err);
    }

    #[test]
    fn 取り消しと割合の変更() {
        let fake = Fake::start(|_| ok(json!({})));
        let r = run(
            "api-flow-cancel",
            &fake,
            &["api", "cancel-submission", "--item", ITEM, "--yes"],
        );
        assert_eq!(r.code, 0, "{}", r.err);
        assert_eq!(fake.api_requests()[0].path, item_path(":cancelSubmission"));

        let fake = Fake::start(|_| ok(json!({})));
        let r = run(
            "api-flow-percent",
            &fake,
            &[
                "api",
                "deploy-percentage",
                "--item",
                ITEM,
                "--percent",
                "35",
                "--yes",
            ],
        );
        assert_eq!(r.code, 0, "{}", r.err);
        let api = fake.api_requests();
        assert_eq!(api[0].path, item_path(":setPublishedDeployPercentage"));
        assert_eq!(
            serde_json::from_slice::<Value>(&api[0].body).unwrap(),
            json!({ "deployPercentage": 35 })
        );
        assert!(r.err.contains("35%"), "{}", r.err);
    }

    #[test]
    fn ロールバックは空の成功本文でも検証と実行を文で区別する() {
        let fake = Fake::start(|_| Reply::Respond(200, String::new()));
        let r = run(
            "api-flow-rollback-dry",
            &fake,
            &[
                "api",
                "rollback",
                "--item",
                ITEM,
                "--new-version",
                "2.0.0",
                "--reason",
                "bad \"build\"",
                "--validate-only",
            ],
        );
        assert_eq!(r.code, 0, "{}", r.err);
        assert!(
            r.err.contains("ドライラン") && r.err.contains("実行していません"),
            "{}",
            r.err
        );
        let body: Value = serde_json::from_slice(&fake.api_requests()[0].body).unwrap();
        assert_eq!(
            body,
            json!({ "newVersion": "2.0.0", "rollbackReason": "bad \"build\"", "validateOnly": true })
        );
        assert_eq!(fake.api_requests()[0].path, item_path(":rollback"));

        let fake = Fake::start(|_| Reply::Respond(200, String::new()));
        let r = run(
            "api-flow-rollback-real",
            &fake,
            &[
                "api",
                "rollback",
                "--item",
                ITEM,
                "--new-version",
                "2.0.0",
                "--reason",
                "x",
                "--target-version",
                "1.0.0",
                "--yes",
            ],
        );
        assert_eq!(r.code, 0, "{}", r.err);
        assert!(r.err.contains("ロールバックを開始しました"), "{}", r.err);
        let body: Value = serde_json::from_slice(&fake.api_requests()[0].body).unwrap();
        assert_eq!(body["targetCrxVersion"], json!("1.0.0"));
        assert!(body.get("validateOnly").is_none());
    }

    #[test]
    fn 読み取りの3つは対応するパスとクエリで取得する() {
        let fake = Fake::start(|_| ok(json!({ "reviews": [] })));
        let r = run(
            "api-flow-reviews",
            &fake,
            &[
                "api",
                "reviews",
                "--item",
                ITEM,
                "--page-size",
                "5",
                "--order-by",
                "create_time desc",
            ],
        );
        assert_eq!(r.code, 0, "{}", r.err);
        let api = fake.api_requests();
        assert_eq!(api[0].method, "GET");
        assert!(
            api[0]
                .path
                .starts_with(&item_path(":fetchReviews?pageSize=5&orderBy=create_time")),
            "{}",
            api[0].path
        );

        let fake = Fake::start(|_| ok(json!({ "averageRating": 4.5 })));
        let r = run(
            "api-flow-rating",
            &fake,
            &["api", "rating-summary", "--item", ITEM],
        );
        assert_eq!(r.code, 0, "{}", r.err);
        assert_eq!(fake.api_requests()[0].path, item_path("/ratingSummary"));

        let fake = Fake::start(|_| ok(json!({ "rows": [] })));
        let r = run(
            "api-flow-metrics",
            &fake,
            &[
                "api",
                "metrics",
                "--item",
                ITEM,
                "--metric",
                "installs",
                "--metric",
                "users",
                "--first-date",
                "2026-01-02",
            ],
        );
        assert_eq!(r.code, 0, "{}", r.err);
        let path = &fake.api_requests()[0].path;
        assert!(
            path.starts_with(&item_path(":queryMetrics?metrics=installs&metrics=users")),
            "{path}"
        );
        assert!(
            path.contains(
                "timeSpec.firstDate.year=2026&timeSpec.firstDate.month=1&timeSpec.firstDate.day=2"
            ),
            "{path}"
        );
    }
}

// ───── upload-and-publish ─────

mod upload_and_publish {
    use super::*;

    /// 各段階の返事を決める偽サーバー。`upload`・`publish`・`status` はそれぞれ返事、`preflight` は最初の GET の返事
    struct Script {
        preflight: u16,
        upload: Option<Value>,
        publish: u16,
        status: u16,
    }

    fn script() -> Script {
        Script {
            preflight: 200,
            upload: Some(json!({ "uploadState": "SUCCEEDED" })),
            publish: 200,
            status: 200,
        }
    }

    fn start(s: Script) -> Fake {
        let first_get = Arc::new(AtomicUsize::new(0));
        Fake::start(move |req| {
            if req.path.starts_with("/upload/") {
                return match &s.upload {
                    Some(v) => ok(v.clone()),
                    None => Reply::Drop,
                };
            }
            if req.path.contains(":publish") {
                return status_of(
                    s.publish,
                    json!({ "itemId": ITEM, "state": "PENDING_REVIEW" }),
                );
            }
            // fetchStatus: 最初が preflight、次が最後の status
            let n = first_get.fetch_add(1, Ordering::SeqCst);
            let code = if n == 0 { s.preflight } else { s.status };
            status_of(
                code,
                json!({ "lastAsyncUploadState": "SUCCEEDED", "state": "OK" }),
            )
        })
    }

    fn run_release(name: &str, fake: &Fake, extra: &[&str]) -> Run {
        let (zip, _) = zip_file(&format!("{name}.zip"));
        let mut args = vec![
            "api",
            "upload-and-publish",
            "--item",
            ITEM,
            "--zip",
            &zip,
            "--yes",
        ];
        args.extend_from_slice(extra);
        run(name, fake, &args)
    }

    fn steps(r: &Run) -> Vec<(String, u64, bool)> {
        let v: Value =
            serde_json::from_str(r.out.trim()).unwrap_or_else(|e| panic!("{e}: {}", r.out));
        v["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    s["step"].as_str().unwrap().to_string(),
                    s["httpStatus"].as_u64().unwrap(),
                    s["ok"].as_bool().unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn 全段階が成功すれば順に呼んで0() {
        let fake = start(script());

        let r = run_release("api-flow-release-ok", &fake, &[]);

        assert_eq!(r.code, 0, "{}", r.err);
        assert_eq!(
            fake.lines(),
            [
                "POST /token".to_string(),
                format!("GET {}", item_path(":fetchStatus")),
                format!("POST {}", upload_path()),
                format!("POST {}", item_path(":publish")),
                format!("GET {}", item_path(":fetchStatus")),
            ]
        );
        assert_eq!(
            steps(&r),
            [
                ("preflight".to_string(), 200, true),
                ("upload".to_string(), 200, true),
                ("publish".to_string(), 200, true),
                ("status".to_string(), 200, true),
            ]
        );
        // 同じトークンを全段階で使い、token は 1 回だけ取る
        assert_eq!(fake.recorded().iter().filter(|q| q.is_token()).count(), 1);
        assert!(
            fake.api_requests()
                .iter()
                .all(|q| q.header("authorization") == Some(format!("Bearer {ACCESS_TOKEN}")))
        );
        assert!(
            r.err.contains("審査に提出") && r.err.contains("もう一度実行しないでください"),
            "{}",
            r.err
        );
    }

    #[test]
    fn 公開のオプションはpublishの本文に入る() {
        let fake = start(script());

        let r = run_release(
            "api-flow-release-options",
            &fake,
            &["--staged", "--deploy-percentage", "5"],
        );

        assert_eq!(r.code, 0, "{}", r.err);
        let publish = fake
            .api_requests()
            .into_iter()
            .find(|q| q.path.contains(":publish"))
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&publish.body).unwrap(),
            json!({ "publishType": "STAGED_PUBLISH", "deployInfos": [{ "deployPercentage": 5 }] })
        );
    }

    #[test]
    fn preflightが404ならアップロードせず1() {
        let fake = start(Script {
            preflight: 404,
            ..script()
        });

        let r = run_release("api-flow-release-404", &fake, &[]);

        assert_eq!(r.code, 1, "{}", r.err);
        assert_eq!(fake.lines().len(), 2, "{:?}", fake.lines());
        assert!(r.err.contains("何もアップロードしていません"), "{}", r.err);
        assert_eq!(steps(&r), [("preflight".to_string(), 404, false)]);
    }

    #[test]
    fn preflightが500なら記録して続ける() {
        let fake = start(Script {
            preflight: 500,
            ..script()
        });

        let r = run_release("api-flow-release-pre500", &fake, &[]);

        assert_eq!(r.code, 0, "{}", r.err);
        assert!(r.err.contains("アップロードを続けます"), "{}", r.err);
        assert_eq!(steps(&r)[0], ("preflight".to_string(), 500, false));
        assert!(fake.lines().contains(&format!("POST {}", upload_path())));
    }

    #[test]
    fn preflightを省けるのは明示したときだけ() {
        let fake = start(script());

        let r = run_release("api-flow-release-nopre", &fake, &["--no-preflight"]);

        assert_eq!(r.code, 0, "{}", r.err);
        assert_eq!(
            fake.lines(),
            [
                "POST /token".to_string(),
                format!("POST {}", upload_path()),
                format!("POST {}", item_path(":publish")),
                format!("GET {}", item_path(":fetchStatus")),
            ]
        );
        assert_eq!(steps(&r)[0].0, "upload");
    }

    #[test]
    fn アップロードが処理中なら公開せず6() {
        let fake = start(Script {
            upload: Some(json!({ "uploadState": "IN_PROGRESS" })),
            ..script()
        });

        let r = run_release("api-flow-release-processing", &fake, &[]);

        assert_eq!(r.code, 6, "{}", r.err);
        assert!(
            !fake.lines().iter().any(|l| l.contains(":publish")),
            "{:?}",
            fake.lines()
        );
        assert!(
            r.err.contains("まだ処理中") && r.err.contains("もう一度アップロードしないでください"),
            "{}",
            r.err
        );
    }

    #[test]
    fn アップロードの完了が確認できなければ公開せず6() {
        let fake = start(Script {
            upload: Some(json!({})),
            ..script()
        });

        let r = run_release("api-flow-release-unconfirmed", &fake, &[]);

        assert_eq!(r.code, 6, "{}", r.err);
        assert!(!fake.lines().iter().any(|l| l.contains(":publish")));
    }

    #[test]
    fn アップロードが失敗なら公開せず1() {
        let fake = start(Script {
            upload: Some(json!({ "uploadState": "FAILED" })),
            ..script()
        });

        let r = run_release("api-flow-release-failed", &fake, &[]);

        assert_eq!(r.code, 1, "{}", r.err);
        assert!(!fake.lines().iter().any(|l| l.contains(":publish")));
        assert!(
            r.err.contains("公開（publish）は実行していません"),
            "{}",
            r.err
        );
    }

    #[test]
    fn アップロードを送った後に切れたら公開せず6() {
        let fake = start(Script {
            upload: None,
            ..script()
        });

        let r = run_release("api-flow-release-upload-drop", &fake, &[]);

        assert_eq!(r.code, 6, "{}", r.err);
        assert!(!fake.lines().iter().any(|l| l.contains(":publish")));
    }

    #[test]
    fn 公開が失敗したら6でzipは下書きにあるので再アップロードさせない() {
        let fake = start(Script {
            publish: 500,
            ..script()
        });

        let r = run_release("api-flow-release-publish500", &fake, &[]);

        assert_eq!(r.code, 6, "{}", r.err);
        assert!(
            r.err.contains("もう一度アップロードせず") && r.err.contains("api publish"),
            "{}",
            r.err
        );
        assert_eq!(
            steps(&r)
                .iter()
                .map(|s| (s.0.as_str(), s.2))
                .collect::<Vec<_>>(),
            [("preflight", true), ("upload", true), ("publish", false)]
        );
        // 最後の status は呼ばない
        assert_eq!(
            fake.lines()
                .iter()
                .filter(|l| l.contains(":fetchStatus"))
                .count(),
            1
        );
    }

    #[test]
    fn アップロードの前後で中断されても公開せず6() {
        let (zip, _) = zip_file("cancel-between.zip");
        let cancel = CancelToken::new();
        let trigger = cancel.clone();
        let fake = Fake::start(move |req| {
            if req.path.starts_with("/upload/") {
                // upload の応答を返す直前に中断を要求する。応答待ちで気付いても、受け取った後の publish 前に気付いても 6
                // （publish 前の分岐そのものは cws_api::actions の単体テストが固定している）
                trigger.cancel();
                ok(json!({ "uploadState": "SUCCEEDED" }))
            } else {
                ok(json!({}))
            }
        });

        let r = run_with(
            "api-flow-release-cancel-between",
            Some(&setup(fake.port)),
            &[
                "api",
                "upload-and-publish",
                "--item",
                ITEM,
                "--zip",
                &zip,
                "--yes",
            ],
            &cancel,
        );

        assert_eq!(r.code, 6, "{}", r.err);
        assert!(
            !fake.lines().iter().any(|l| l.contains(":publish")),
            "{:?}",
            fake.lines()
        );
        assert!(r.err.contains("api status"), "{}", r.err);
    }

    #[test]
    fn 公開を送った後に切れたら6() {
        let fake = Fake::start(|req| {
            if req.path.starts_with("/upload/") {
                ok(json!({ "uploadState": "SUCCEEDED" }))
            } else if req.path.contains(":publish") {
                Reply::Drop
            } else {
                ok(json!({}))
            }
        });

        let r = run_release("api-flow-release-publish-drop", &fake, &[]);

        assert_eq!(r.code, 6, "{}", r.err);
        assert!(r.err.contains("api status"), "{}", r.err);
    }

    #[test]
    fn 最後のstatusが失敗しても公開は成功しているので0で警告する() {
        let fake = start(Script {
            status: 500,
            ..script()
        });

        let r = run_release("api-flow-release-status500", &fake, &[]);

        assert_eq!(r.code, 0, "{}", r.err);
        assert!(
            r.err.contains("最後の状態の取得に失敗しました"),
            "{}",
            r.err
        );
        // statusは 1 回だけで、待たない・繰り返さない
        assert_eq!(
            fake.lines()
                .iter()
                .filter(|l| l.contains(":fetchStatus"))
                .count(),
            2
        );
    }
}

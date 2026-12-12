//! `cws_api::actions::execute`（status と upload-and-publish の手順）を、`CwsClient` から直接動かして確かめる。
//!
//! 相手は 127.0.0.1 の偽サーバーだけ（本物の CWS・Google には繋がない。認証情報も架空の値）。
//! CLI を通す結合テスト（`cli_api_flow.rs`）が確かめている「終了コード・秘密の行き先」ではなく、
//! 手順の分岐ごとの出力（終了の種類・標準出力の合成 JSON・標準エラーの文の並び・段階の一覧）を、全体で比べる。
//! 通信の失敗・中断の分岐は、CLI の層からは起こしにくいのでここで固める。

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use common::{ITEM_A as ITEM, Scratch};
use edictora::cancel::CancelToken;
use edictora::cws_api::actions::{ApiAction, ApiExit, ApiOutput, execute};
use edictora::cws_api::query::PublishOptions;
use edictora::cws_api::{CwsClient, CwsEndpoints, CwsEnv};
use edictora::{tr, trs};
use serde_json::{Value, json};

// ───── 偽サーバー ─────

/// 偽サーバーが受け取った要求（メソッドとパス）
struct Recorded {
    method: String,
    path: String,
}

/// 偽サーバーの返事
enum Reply {
    /// ステータスと本文を返す
    Respond(u16, String),
    /// 要求を読んだ後、応答せずに接続を切る（通信の失敗）
    Drop,
}

fn reply(status: u16, body: Value) -> Reply {
    Reply::Respond(status, body.to_string())
}

fn reply_text(status: u16, body: &str) -> Reply {
    Reply::Respond(status, body.to_string())
}

struct Fake {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    /// `handler` は token 以外の要求への返事を決める（token は常に成功を返す）
    fn start(handler: impl Fn(&Recorded) -> Reply + Send + Sync + 'static) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = requests.clone();
        let handler = Arc::new(handler);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let (log, handler) = (log.clone(), handler.clone());
                thread::spawn(move || serve(stream, &log, &*handler));
            }
        });
        Fake { port, requests }
    }

    /// 要求の「メソッド パス」の一覧（受け取った順）
    fn lines(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

fn serve(
    mut stream: TcpStream,
    log: &Mutex<Vec<String>>,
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
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let header = header.trim_end().to_lowercase();
        if header.is_empty() {
            break;
        }
        if let Some(value) = header.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).unwrap();

    log.lock().unwrap().push(format!("{method} {path}"));
    let reply = if path == "/token" {
        reply(
            200,
            json!({ "access_token": "token-ACTIONS", "expires_in": 3599, "token_type": "Bearer" }),
        )
    } else {
        handler(&Recorded { method, path })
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
        client_id: Some("client-id-ACTIONS".into()),
        client_secret: Some("client-secret-ACTIONS".into()),
        refresh_token: Some("refresh-token-ACTIONS".into()),
        publisher_id: Some("publisher-ACTIONS-1".into()),
    }
}

/// 偽サーバーに繋いだクライアントで action を実行する
fn run(fake: &Fake, action: &ApiAction) -> ApiOutput {
    run_with(fake, &CancelToken::new(), action)
}

fn run_with(fake: &Fake, cancel: &CancelToken, action: &ApiAction) -> ApiOutput {
    let endpoints = CwsEndpoints::loopback(fake.port);
    let credentials = env().credentials().unwrap();
    let client = CwsClient::connect(&endpoints, &credentials, cancel).unwrap();
    execute(&client, ITEM, action)
}

fn item_path(tail: &str) -> String {
    format!("/v2/publishers/publisher-ACTIONS-1/items/{ITEM}{tail}")
}

fn upload_path() -> String {
    format!("/upload/v2/publishers/publisher-ACTIONS-1/items/{ITEM}:upload")
}

/// 先頭が ZIP の署名の小さなファイル
fn zip_in(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("release.zip");
    std::fs::write(&path, b"PK\x03\x04actions-test-zip").unwrap();
    path
}

const ISSUES_NONE: &str =
    "問題: 自動では抽出できませんでした。却下の理由などは生の応答で確かめてください";

// ───── status ─────

mod status {
    use super::*;

    fn fetch(fake: &Fake) -> ApiOutput {
        run(fake, &ApiAction::Status)
    }

    #[test]
    fn 要約できない本文は標準出力にそのまま出し_要約も注意も付けない() {
        let fake = Fake::start(|_| reply_text(200, "plain text"));

        let out = fetch(&fake);

        assert_eq!(
            out,
            ApiOutput {
                stdout: "plain text".to_string(),
                notes: vec![],
                exit: ApiExit::Success,
                stages: vec!["fetchStatus: HTTP 200".to_string()],
            }
        );
    }

    #[test]
    fn 最後のアップロードの状態があれば要約と注意を添える() {
        let fake = Fake::start(|_| reply(200, json!({ "lastAsyncUploadState": "SUCCEEDED" })));

        let out = fetch(&fake);

        assert_eq!(
            out.notes,
            vec![
                format!("── 要約 ──\n最後のアップロードの状態: SUCCEEDED\n{ISSUES_NONE}"),
                trs!("api.last_upload_state_caveat").to_string(),
            ]
        );
        assert_eq!(out.exit, ApiExit::Success);
    }

    #[test]
    fn 最後のアップロードの状態が無ければ要約だけで注意は付けない() {
        let fake = Fake::start(|_| reply(200, json!({ "takenDown": false })));

        let out = fetch(&fake);

        assert_eq!(
            out.notes,
            vec![format!("── 要約 ──\n削除済み: false\n{ISSUES_NONE}")]
        );
    }

    #[test]
    fn json以外の本文でも状態の語を含めば注意だけを添える() {
        // 注意は本文の文字列に語があるかで決める（要約は作れない）
        let fake = Fake::start(|_| reply_text(200, "lastAsyncUploadState: SUCCEEDED"));

        let out = fetch(&fake);

        assert_eq!(
            out.notes,
            vec![trs!("api.last_upload_state_caveat").to_string()]
        );
    }

    #[test]
    fn httpの失敗は要約せずステータスと助言を示して失敗() {
        let fake = Fake::start(|_| {
            reply(
                404,
                json!({ "lastAsyncUploadState": "SUCCEEDED", "message": "gone" }),
            )
        });

        let out = fetch(&fake);

        assert_eq!(out.exit, ApiExit::Failure);
        assert_eq!(
            out.notes,
            vec![
                tr!("api.http_error", status = 404),
                trs!("api.hint_item_not_found").to_string(),
            ]
        );
    }

    #[test]
    fn 通信が切れたら標準出力なしで失敗() {
        let fake = Fake::start(|_| Reply::Drop);

        let out = fetch(&fake);

        assert_eq!(
            (out.exit, out.stdout.as_str(), out.notes.len(), out.stages),
            (ApiExit::Failure, "", 1, Vec::<String>::new())
        );
    }
}

// ───── upload-and-publish ─────

mod upload_and_publish {
    use super::*;

    fn action(zip: &std::path::Path, preflight: bool) -> ApiAction {
        ApiAction::UploadAndPublish {
            zip: zip.to_path_buf(),
            publish: PublishOptions::default(),
            preflight,
        }
    }

    /// 段階の一覧の文（標準エラーの最後に付く）
    fn steps_note(lines: &[&str]) -> String {
        format!("{}\n{}", trs!("api.steps_title"), lines.join("\n"))
    }

    fn steps_of(out: &ApiOutput) -> Value {
        serde_json::from_str(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", out.stdout))
    }

    /// 段階ごとの返事を決める偽サーバー。最初の GET が preflight、次の GET が最後の status
    fn release(preflight: Reply, upload: Reply, publish: Reply, status: Reply) -> Fake {
        let replies = Mutex::new((Some(preflight), Some(upload), Some(publish), Some(status)));
        let gets = AtomicUsize::new(0);
        Fake::start(move |req| {
            let mut r = replies.lock().unwrap();
            if req.path.starts_with("/upload/") {
                return r.1.take().expect("upload は 1 回");
            }
            if req.method == "POST" {
                return r.2.take().expect("publish は 1 回");
            }
            if gets.fetch_add(1, Ordering::SeqCst) == 0 {
                r.0.take().expect("preflight は 1 回")
            } else {
                r.3.take().expect("status は 1 回")
            }
        })
    }

    fn succeeded() -> Reply {
        reply(200, json!({ "uploadState": "SUCCEEDED" }))
    }

    #[test]
    fn 全段階が成功すれば合成jsonと段階の一覧と案内を出す() {
        let dir = Scratch::new("cws-api-actions-ok");
        let fake = release(
            reply(200, json!({ "a": 1 })),
            succeeded(),
            reply(200, json!({ "b": 2 })),
            reply(200, json!({ "lastAsyncUploadState": "SUCCEEDED" })),
        );

        let out = run(&fake, &action(&zip_in(&dir), true));

        assert_eq!(out.exit, ApiExit::Success);
        assert_eq!(
            steps_of(&out),
            json!({ "steps": [
                { "step": "preflight", "httpStatus": 200, "ok": true, "response": { "a": 1 } },
                { "step": "upload", "httpStatus": 200, "ok": true,
                  "response": { "uploadState": "SUCCEEDED" } },
                { "step": "publish", "httpStatus": 200, "ok": true, "response": { "b": 2 } },
                { "step": "status", "httpStatus": 200, "ok": true,
                  "response": { "lastAsyncUploadState": "SUCCEEDED" } },
            ] })
        );
        assert_eq!(
            out.notes,
            vec![
                trs!("api.release_submitted").to_string(),
                format!("── 要約 ──\n最後のアップロードの状態: SUCCEEDED\n{ISSUES_NONE}"),
                trs!("api.last_upload_state_caveat").to_string(),
                trs!("api.do_not_rerun_upload_and_publish").to_string(),
                steps_note(&[
                    "  ✓ preflight (HTTP 200)",
                    "  ✓ upload (HTTP 200)",
                    "  ✓ publish (HTTP 200)",
                    "  ✓ status (HTTP 200)",
                ]),
            ]
        );
        assert_eq!(
            out.stages,
            vec![
                "preflight: HTTP 200",
                "upload: HTTP 200",
                "publish: HTTP 200",
                "status: HTTP 200",
            ]
        );
    }

    #[test]
    fn jsonでない応答は文字列のまま段階に入れ_preflightの失敗は案内して続ける() {
        let dir = Scratch::new("cws-api-actions-pre500");
        let fake = release(
            reply_text(500, "oops"),
            succeeded(),
            reply(200, json!({})),
            reply(200, json!({})),
        );

        let out = run(&fake, &action(&zip_in(&dir), true));

        assert_eq!(out.exit, ApiExit::Success);
        assert_eq!(
            steps_of(&out)["steps"][0],
            json!({ "step": "preflight", "httpStatus": 500, "ok": false, "response": "oops" })
        );
        assert_eq!(
            out.notes[0],
            tr!("api.preflight_failed_continuing", status = 500)
        );
    }

    #[test]
    fn preflightが400でもハンドラー無しの本文ならアイテムなしとして止める() {
        let dir = Scratch::new("cws-api-actions-handler");
        let fake = Fake::start(|_| reply_text(400, "Could not find handler for the request"));

        let out = run(&fake, &action(&zip_in(&dir), true));

        assert_eq!(out.exit, ApiExit::Failure);
        assert_eq!(
            out.notes,
            vec![
                tr!("api.preflight_item_not_found", status = 400),
                trs!("api.hint_item_id_malformed").to_string(),
                steps_note(&["  ✗ preflight (HTTP 400)"]),
            ]
        );
        assert_eq!(
            fake.lines(),
            vec![
                "POST /token".to_string(),
                format!("GET {}", item_path(":fetchStatus"))
            ]
        );
    }

    #[test]
    fn preflightの通信が切れたら段階なしで失敗しアップロードしない() {
        let dir = Scratch::new("cws-api-actions-pre-drop");
        let fake = Fake::start(|_| Reply::Drop);

        let out = run(&fake, &action(&zip_in(&dir), true));

        assert_eq!(out.exit, ApiExit::Failure);
        assert_eq!(steps_of(&out), json!({ "steps": [] }));
        assert_eq!(out.notes.len(), 1, "{:?}", out.notes);
        assert_eq!(out.stages, Vec::<String>::new());
        assert_eq!(
            fake.lines(),
            vec![
                "POST /token".to_string(),
                format!("GET {}", item_path(":fetchStatus"))
            ]
        );
    }

    #[test]
    fn preflightの前に中断されていれば130で何も送らない() {
        let dir = Scratch::new("cws-api-actions-pre-cancel");
        let fake = Fake::start(|_| reply(200, json!({})));
        let cancel = CancelToken::new();
        let endpoints = CwsEndpoints::loopback(fake.port);
        let client =
            CwsClient::connect(&endpoints, &env().credentials().unwrap(), &cancel).unwrap();
        cancel.cancel();

        let out = execute(&client, ITEM, &action(&zip_in(&dir), true));

        assert_eq!(out.exit, ApiExit::Cancelled);
        assert_eq!(out.notes, vec![edictora::Error::Cancelled.message()]);
        assert_eq!(fake.lines(), vec!["POST /token".to_string()]);
    }

    #[test]
    fn アップロードの前に中断されていれば130で下書きに触れない() {
        let dir = Scratch::new("cws-api-actions-up-cancel");
        let fake = Fake::start(|_| reply(200, json!({})));
        let cancel = CancelToken::new();
        let endpoints = CwsEndpoints::loopback(fake.port);
        let client =
            CwsClient::connect(&endpoints, &env().credentials().unwrap(), &cancel).unwrap();
        cancel.cancel();

        let out = execute(&client, ITEM, &action(&zip_in(&dir), false));

        assert_eq!(out.exit, ApiExit::Cancelled);
        assert_eq!(out.notes, vec![edictora::Error::Cancelled.message()]);
        assert_eq!(fake.lines(), vec!["POST /token".to_string()]);
    }

    #[test]
    fn zipの署名が正しくなければ通信せず失敗() {
        let dir = Scratch::new("cws-api-actions-bad-zip");
        let zip = dir.join("not-a-zip.zip");
        std::fs::write(&zip, b"not a zip").unwrap();
        let fake = Fake::start(|_| reply(200, json!({})));

        let out = run(&fake, &action(&zip, true));

        assert_eq!(out.exit, ApiExit::Failure);
        assert_eq!(
            out.notes,
            vec![tr!("api.zip_signature_is_not_valid", path = zip.display())]
        );
        assert_eq!(steps_of(&out), json!({ "steps": [] }));
        assert_eq!(fake.lines(), vec!["POST /token".to_string()]);
    }

    #[test]
    fn アップロードのhttp失敗は公開せず失敗して段階に残す() {
        let dir = Scratch::new("cws-api-actions-up400");
        let fake = release(
            reply(200, json!({})),
            reply(400, json!({ "error": "bad" })),
            reply(200, json!({})),
            reply(200, json!({})),
        );

        let out = run(&fake, &action(&zip_in(&dir), true));

        assert_eq!(out.exit, ApiExit::Failure);
        assert_eq!(
            out.notes,
            vec![
                tr!("api.http_error", status = 400),
                trs!("api.publish_not_attempted").to_string(),
                steps_note(&["  ✓ preflight (HTTP 200)", "  ✗ upload (HTTP 400)"]),
            ]
        );
        assert_eq!(
            fake.lines(),
            vec![
                "POST /token".to_string(),
                format!("GET {}", item_path(":fetchStatus")),
                format!("POST {}", upload_path()),
            ]
        );
    }

    #[test]
    fn 公開が拒否されたら助言を添えて結果不明で下書きだけの再公開を案内する() {
        let dir = Scratch::new("cws-api-actions-publish400");
        let fake = release(
            reply(200, json!({})),
            succeeded(),
            reply_text(400, "item is in review"),
            reply(200, json!({})),
        );

        let out = run(&fake, &action(&zip_in(&dir), true));

        assert_eq!(out.exit, ApiExit::OutcomeUnknown);
        assert_eq!(
            out.notes,
            vec![
                tr!("api.publish_failed_after_upload", status = 400),
                trs!("api.hint_in_review").to_string(),
                trs!("api.draft_uploaded_retry_publish_alone").to_string(),
                steps_note(&[
                    "  ✓ preflight (HTTP 200)",
                    "  ✓ upload (HTTP 200)",
                    "  ✗ publish (HTTP 400)",
                ]),
                trs!("api.outcome_unknown").to_string(),
            ]
        );
    }

    #[test]
    fn 最後のstatusの通信が切れても公開は成功として0で警告する() {
        let dir = Scratch::new("cws-api-actions-status-drop");
        let fake = release(
            reply(200, json!({})),
            succeeded(),
            reply(200, json!({})),
            Reply::Drop,
        );

        let out = run(&fake, &action(&zip_in(&dir), true));

        assert_eq!(out.exit, ApiExit::Success);
        assert_eq!(out.notes.len(), 4, "{:?}", out.notes);
        assert_eq!(out.notes[0], trs!("api.release_submitted"));
        assert!(
            out.notes[1].starts_with(
                "アップロードと公開は成功しましたが、最後の状態の取得に失敗しました: "
            ),
            "{}",
            out.notes[1]
        );
        assert_eq!(out.notes[2], trs!("api.do_not_rerun_upload_and_publish"));
        assert_eq!(
            out.notes[3],
            steps_note(&[
                "  ✓ preflight (HTTP 200)",
                "  ✓ upload (HTTP 200)",
                "  ✓ publish (HTTP 200)",
            ])
        );
    }
}

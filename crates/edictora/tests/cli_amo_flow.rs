//! `edictora amo <pull|diff|push|create>`（CliApp → amo::services・amo::create → amo_api → WinHTTP）の結合テスト。
//!
//! 相手は 127.0.0.1 の偽サーバーだけ（本物の AMO には繋がない。認証情報も架空の値）。Chrome は開かない。
//! 偽サーバーは、アドオンの状態を持ち、PATCH・POST・DELETE を状態へ反映する（書いた後の読み直しが一致するように）。
//! 守りたい契約:
//! - JWT は要求ごとに `Authorization: JWT <token>` で付く。画像の原本の取得には付かない
//! - 終了コード: 0 成功 / 1 確定した失敗（4xx・429・読み取りの失敗）/ 2 引数・設定・環境変数の誤り（通信なし）/
//!   3 差分あり / 4 書き込みの拒否 / 6 結果不明（5xx・切断・時間切れ・2 回目以降の書き込みの失敗・読み直しの失敗）
//! - push は `--item` がちょうど 1 件で `--yes` が要る。書き込みは自動で再試行しない
//! - PATCH 本文に許可リスト以外の欄が入らない
//! - 標準出力・標準エラー・ログのどこにも、秘密の値と JWT が出ない（偽サーバーが値を本文に混ぜて返しても）

mod common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::thread;
use std::time::Duration;

use common::{no_browser, png_bytes, test_paths, work_dir};
use edictora::amo_api::{AmoApiSetup, AmoEndpoints, AmoEnv};
use edictora::cancel::CancelToken;
use edictora::cli::{BrowserOpener, CliApp};
use serde_json::{Value, json};

// ───── 架空の認証情報（偽サーバーにだけ通じる値。出力に出てはいけない） ─────

const ISSUER: &str = "user:900001:FLOWTEST";
const SECRET: &str = "flowtest-secret-0123456789abcdef0123456789abcdef";

// ───── 偽サーバー ─────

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

    fn json_body(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    fn is_multipart(&self) -> bool {
        self.header("content-type")
            .is_some_and(|c| c.starts_with("multipart/form-data; boundary="))
    }
}

enum Reply {
    Respond(u16, Vec<u8>),
    /// 要求を読んだ後、応答せずに接続を切る
    Drop,
}

fn ok(body: Value) -> Reply {
    Reply::Respond(200, body.to_string().into_bytes())
}

fn status_of(code: u16, body: &str) -> Reply {
    Reply::Respond(code, body.as_bytes().to_vec())
}

struct Fake {
    port: u16,
    requests: Arc<Mutex<Vec<Recorded>>>,
    connections: Arc<AtomicUsize>,
}

impl Fake {
    fn start(handler: impl Fn(&Recorded) -> Reply + Send + Sync + 'static) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let connections = Arc::new(AtomicUsize::new(0));
        let (reqs, conns) = (requests.clone(), connections.clone());
        let handler = Arc::new(handler);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                conns.fetch_add(1, Ordering::SeqCst);
                let (reqs, handler) = (reqs.clone(), handler.clone());
                thread::spawn(move || serve_connection(stream, &reqs, &*handler));
            }
        });
        Fake {
            port,
            requests,
            connections,
        }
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

    /// 書き込み（GET 以外）の要求
    fn writes(&self) -> Vec<Recorded> {
        self.recorded()
            .into_iter()
            .filter(|r| r.method != "GET")
            .collect()
    }
}

fn serve_connection(
    mut stream: TcpStream,
    requests: &Mutex<Vec<Recorded>>,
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

    match handler(&recorded) {
        Reply::Respond(code, body) => {
            let content_type = if body.starts_with(b"\x89PNG") {
                "image/png"
            } else {
                "application/json"
            };
            let head = format!(
                "HTTP/1.1 {code} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
        Reply::Drop => {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

// ───── アドオンの状態（偽 AMO） ─────

/// 偽 AMO の状態
struct Store {
    addon: Value,
    policy: Value,
    /// パス → 画像のバイト列
    images: HashMap<String, Vec<u8>>,
    /// 次の multipart の PATCH（アイコン）で配信する画像
    icon_after: Vec<u8>,
    /// 次の POST previews で追加するプレビューの画像
    preview_after: Vec<u8>,
    next_preview_id: u64,
}

type Shared = Arc<Mutex<Store>>;

const ADDON: &str = "my-addon";

fn base_addon() -> Value {
    json!({
        "id": 4242,
        "slug": ADDON,
        "guid": "{00000000-0000-4000-8000-000000000001}",
        "type": "extension",
        "status": "public",
        "is_disabled": false,
        "default_locale": "en-US",
        "name": { "en-US": "Old Name" },
        "summary": { "en-US": "Does a thing." },
        "description": null,
        "homepage": null,
        "support_url": null,
        "support_email": null,
        "categories": ["bookmarks"],
        "tags": [],
        "icon_url": null,
        "icons": {},
        "previews": []
    })
}

fn store(addon: Value) -> Shared {
    Arc::new(Mutex::new(Store {
        addon,
        policy: json!({ "eula": null, "privacy_policy": null }),
        images: HashMap::new(),
        icon_after: Vec::new(),
        preview_after: Vec::new(),
        next_preview_id: 100,
    }))
}

/// 要求の `Host` から、このサーバー自身の URL の前半（`http://127.0.0.1:<port>`）
fn origin(r: &Recorded) -> String {
    format!("http://{}", r.header("host").unwrap_or_default())
}

/// 状態を実応答の形にして返す（画像の URL は、保存した相対パスに自分の origin を付ける）
fn render_addon(store: &Store, origin: &str) -> Value {
    let mut v = store.addon.clone();
    let abs = |value: &Value| value.as_str().map(|p| json!(format!("{origin}{p}")));
    if let Some(url) = v.get("icon_url").and_then(abs) {
        v["icon_url"] = url;
    }
    if let Some(icons) = v.get_mut("icons").and_then(Value::as_object_mut) {
        for (_, value) in icons.iter_mut() {
            if let Some(url) = abs(value) {
                *value = url;
            }
        }
    }
    if let Some(previews) = v.get_mut("previews").and_then(Value::as_array_mut) {
        for preview in previews {
            if let Some(url) = preview.get("image_url").and_then(abs) {
                preview["image_url"] = url;
            }
        }
    }
    v
}

/// Markdown の欄を実 AMO の読み出しの形にする。backslash のエスケープを外し、明示リンク `[URL](URL)` と
/// 裸の URL は外部リンクの中継を指す `<a>` にする（文字参照はそのまま残る）
fn amo_rendered(sent: &Value) -> Value {
    let mut plain = String::new();
    let mut chars = sent.as_str().unwrap().chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => plain.extend(chars.next()),
            '[' => {}
            // 明示リンクの `](行き先)` は表示に出ない
            ']' => {
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => {
                            chars.next();
                        }
                        ')' => break,
                        _ => {}
                    }
                }
            }
            _ => plain.push(c),
        }
    }
    let mut rendered = String::new();
    let mut rest = plain.as_str();
    while let Some(start) = rest.find("https://") {
        let end = rest[start..]
            .find(|c: char| c.is_whitespace() || c == '`')
            .map_or(rest.len(), |n| start + n);
        let url = &rest[start..end];
        rendered.push_str(&rest[..start]);
        rendered.push_str(&format!(
            r#"<a href="https://prod.outgoing.prod.webservices.mozgcp.net/v1/{}/{}" rel="nofollow">{url}</a>"#,
            "0".repeat(64),
            url.replace('%', "%25").replace(':', "%3A"),
        ));
        rest = &rest[end..];
    }
    rendered.push_str(rest);
    json!(rendered)
}

/// 偽 AMO の標準の振る舞い。`inject` が Some を返した要求は、状態を変えずにその返事にする
fn amo_handler(
    shared: Shared,
    inject: impl Fn(&Recorded) -> Option<Reply> + Send + Sync + 'static,
) -> impl Fn(&Recorded) -> Reply + Send + Sync + 'static {
    move |r: &Recorded| {
        if let Some(reply) = inject(r) {
            return reply;
        }
        let path = r.path.split('?').next().unwrap().to_string();
        let mut s = shared.lock().unwrap();
        let base = format!("/api/v5/addons/addon/{ADDON}/");
        if r.method == "GET"
            && let Some(bytes) = s.images.get(&path)
        {
            return Reply::Respond(200, bytes.clone());
        }
        match (r.method.as_str(), path.as_str()) {
            ("GET", p) if p == base => ok(render_addon(&s, &origin(r))),
            ("GET", p) if p == format!("{base}eula_policy/") => ok(s.policy.clone()),
            ("PATCH", p) if p == base && r.is_multipart() => {
                // アイコンの更新（128 を配信し直す）
                let bytes = s.icon_after.clone();
                s.images.insert("/icons/128.png".to_string(), bytes);
                s.addon["icon_url"] = json!("/icons/128.png");
                s.addon["icons"] = json!({ "128": "/icons/128.png" });
                ok(render_addon(&s, &origin(r)))
            }
            ("PATCH", p) if p == base => {
                let body = r.json_body();
                for (key, value) in body.as_object().cloned().unwrap_or_default() {
                    match key.as_str() {
                        "homepage" | "support_url" => {
                            // 実応答は {"url": {...}, "outgoing": {...}}
                            let mut current = s.addon[&key]["url"].clone();
                            if !current.is_object() {
                                current = json!({});
                            }
                            for (locale, text) in value.as_object().unwrap() {
                                current[locale] = text.clone();
                            }
                            s.addon[&key] = json!({ "url": current, "outgoing": current });
                        }
                        "categories" | "tags" => s.addon[&key] = value,
                        _ => {
                            let mut current = s.addon[&key].clone();
                            if !current.is_object() {
                                current = json!({});
                            }
                            for (locale, text) in value.as_object().unwrap() {
                                current[locale] = if key == "description" {
                                    amo_rendered(text)
                                } else {
                                    text.clone()
                                };
                            }
                            s.addon[&key] = current;
                        }
                    }
                }
                ok(render_addon(&s, &origin(r)))
            }
            ("PATCH", p) if p == format!("{base}eula_policy/") => {
                let body = r.json_body();
                let mut current = s.policy["privacy_policy"].clone();
                if !current.is_object() {
                    current = json!({});
                }
                for (locale, text) in body["privacy_policy"].as_object().unwrap() {
                    current[locale] = amo_rendered(text);
                }
                s.policy["privacy_policy"] = current;
                ok(s.policy.clone())
            }
            ("POST", p) if p == format!("{base}previews/") => {
                let id = s.next_preview_id;
                s.next_preview_id += 1;
                let image = format!("/previews/{id}.png");
                let bytes = s.preview_after.clone();
                s.images.insert(image.clone(), bytes);
                let position = s.addon["previews"].as_array().map_or(0, |a| a.len()) as i64 + 2;
                let preview = json!({
                    "id": id, "caption": null, "image_size": [8, 6],
                    "image_url": image, "position": position
                });
                s.addon["previews"]
                    .as_array_mut()
                    .unwrap()
                    .push(preview.clone());
                Reply::Respond(201, preview.to_string().into_bytes())
            }
            (method @ ("PATCH" | "DELETE"), p) if p.starts_with(&format!("{base}previews/")) => {
                let id: u64 = p
                    .trim_start_matches(&format!("{base}previews/"))
                    .trim_end_matches('/')
                    .parse()
                    .unwrap();
                let previews = s.addon["previews"].as_array_mut().unwrap();
                if method == "DELETE" {
                    previews.retain(|p| p["id"].as_u64() != Some(id));
                    return Reply::Respond(204, Vec::new());
                }
                let body = r.json_body();
                let target = previews.iter_mut().find(|p| p["id"].as_u64() == Some(id));
                let Some(target) = target else {
                    return status_of(404, "{}");
                };
                if let Some(position) = body.get("position") {
                    target["position"] = position.clone();
                }
                if let Some(caption) = body.get("caption") {
                    target["caption"] = caption.clone();
                }
                ok(target.clone())
            }
            _ => status_of(404, r#"{"detail":"not found"}"#),
        }
    }
}

fn no_inject(_: &Recorded) -> Option<Reply> {
    None
}

// ───── 実行の補助 ─────

fn env() -> AmoEnv {
    AmoEnv {
        jwt_issuer: Some(ISSUER.into()),
        jwt_secret: Some(SECRET.into()),
    }
}

fn setup(port: u16) -> AmoApiSetup {
    AmoApiSetup {
        endpoints: AmoEndpoints::loopback(port),
        env: env(),
    }
}

fn log_dir() -> PathBuf {
    static INIT: Once = Once::new();
    let dir = work_dir("cli-amo-flow-logs");
    INIT.call_once(|| {
        let _ = std::fs::remove_dir_all(&dir);
        edictora::logging::init(&dir);
    });
    dir
}

/// 出力・ログに秘密の値と JWT が無いことを確かめる（すべての実行で呼ぶ）
fn assert_clean(label: &str, out: &str, err: &str) {
    let mut logs = String::new();
    for entry in std::fs::read_dir(log_dir()).into_iter().flatten().flatten() {
        logs.push_str(&std::fs::read_to_string(entry.path()).unwrap_or_default());
    }
    for (name, text) in [("標準出力", out), ("標準エラー", err), ("ログ", &logs)] {
        // 失敗メッセージに出す変数名に secret を含めない（CodeQL が名前で秘密の値と判定するため）
        for (kind, secret) in [
            ("JWT issuer", ISSUER),
            ("JWT secret", SECRET),
            ("JWT の先頭 (eyJ)", "eyJ"),
        ] {
            assert!(
                !text.contains(secret),
                // 本文は秘密の値を含みうるので、失敗メッセージには出さない
                "{label}: {name}に {kind} が出ている"
            );
        }
    }
}

struct Run {
    code: i32,
    out: String,
    err: String,
}

fn run_with(dir: &str, setup: Option<&AmoApiSetup>, args: &[&str]) -> Run {
    log_dir();
    let dir = work_dir(dir);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let opener: &BrowserOpener = &no_browser;
    let code = {
        let app = CliApp::new(&mut out, &mut err, test_paths(&dir), opener);
        let mut app = match setup {
            Some(s) => app.with_amo_api(s),
            None => app,
        };
        app.run(args, &CancelToken::new())
    };
    let (out, err) = (
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    );
    assert_clean(&args.join(" "), &out, &err);
    Run { code, out, err }
}

/// 作業フォルダーを作って設定ファイルを書き、`amo <rest>` を `--config` つきで実行する
fn amo(name: &str, fake: &Fake, config: &Value, rest: &[&str]) -> Run {
    amo_with(name, &setup(fake.port), config, rest)
}

fn amo_with(name: &str, setup: &AmoApiSetup, config: &Value, rest: &[&str]) -> Run {
    let dir = work_dir(name);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    std::fs::write(&path, config.to_string()).unwrap();
    let path = path.to_str().unwrap().to_string();
    let mut args = vec!["amo"];
    args.extend_from_slice(rest);
    args.push("--config");
    args.push(&path);
    run_with(name, Some(setup), &args)
}

/// 名前だけを正本にした設定（`New Name` を書いたら差分になる）
fn name_config(name: &str) -> Value {
    json!({ "amoAddons": [{
        "addon": ADDON,
        "locales": { "en-US": { "name": name, "summary": "Does a thing." } }
    }] })
}

fn current_name(shared: &Shared) -> String {
    shared.lock().unwrap().addon["name"]["en-US"]
        .as_str()
        .unwrap()
        .to_string()
}

// ───── diff・pull ─────

mod diff_and_pull {
    use super::*;

    #[test]
    fn 一致なら0_差分があれば3で書き込まない() {
        let shared = store(base_addon());
        let fake = Fake::start(amo_handler(shared.clone(), no_inject));

        let same = amo(
            "amo-flow-diff-same",
            &fake,
            &name_config("Old Name"),
            &["diff"],
        );
        let differ = amo(
            "amo-flow-diff-differ",
            &fake,
            &name_config("New Name"),
            &["diff"],
        );

        assert_eq!(same.code, 0, "{}", same.err);
        assert_eq!(differ.code, 3, "{}", differ.err);
        assert!(differ.out.contains("[en-US] name"), "{}", differ.out);
        assert!(differ.out.contains("- Old Name") && differ.out.contains("+ New Name"));
        assert!(fake.writes().is_empty());
        assert_eq!(current_name(&shared), "Old Name");
    }

    #[test]
    fn jwtは要求ごとに付き_毎回違う() {
        let shared = store(base_addon());
        let fake = Fake::start(amo_handler(shared, no_inject));

        let r = amo("amo-flow-jwt", &fake, &name_config("Old Name"), &["diff"]);

        assert_eq!(r.code, 0, "{}", r.err);
        let tokens: Vec<String> = fake
            .recorded()
            .iter()
            .map(|q| q.header("authorization").unwrap_or_default())
            .collect();
        assert!(!tokens.is_empty());
        for t in &tokens {
            let token = t.strip_prefix("JWT ").expect("JWT スキーム");
            assert_eq!(token.split('.').count(), 3, "{t}");
        }
        // jti が毎回違うので、同じ要求が 2 回あっても同じ値にならない
        let mut unique = tokens.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), tokens.len());
    }

    #[test]
    fn pullは現在値を表示し書き込まない() {
        let shared = store(base_addon());
        let fake = Fake::start(amo_handler(shared, no_inject));

        let r = amo("amo-flow-pull", &fake, &name_config("Old Name"), &["pull"]);

        assert_eq!(r.code, 0, "{}", r.err);
        assert!(r.out.contains("-- [en-US] name") && r.out.contains("Old Name"));
        assert!(fake.writes().is_empty());
    }

    #[test]
    fn 更新の適用中は終了コード1で通信しない() {
        let fake = Fake::start(|_| status_of(500, "{}"));
        let dir = "amo-flow-applying";
        let held = edictora::update::lock::LockFile::try_acquire(
            &test_paths(&work_dir(dir)).running_lock_path(),
        )
        .unwrap();

        let r = amo(dir, &fake, &name_config("x y"), &["diff"]);
        drop(held);

        assert_eq!(
            (r.code, r.out.as_str(), r.err.as_str()),
            (
                1,
                "",
                "エラー: edictora の更新を適用している最中です。少し待ってから実行し直してください。\n"
            )
        );
        assert!(fake.recorded().is_empty());
    }

    #[test]
    fn 中断されていればpullもdiffも130で最後まで進まない() {
        let fake = Fake::start(|_| status_of(500, "{}"));
        for action in ["pull", "diff"] {
            let name = format!("amo-flow-cancelled-{action}");
            let dir = work_dir(&name);
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("config.json");
            std::fs::write(&path, name_config("x y").to_string()).unwrap();
            let args = ["amo", action, "--config", path.to_str().unwrap()];
            let cancel = CancelToken::new();
            cancel.cancel();
            let mut out = Vec::new();
            let mut err = Vec::new();
            let opener: &BrowserOpener = &no_browser;
            let setup = setup(fake.port);

            let code = CliApp::new(&mut out, &mut err, test_paths(&dir), opener)
                .with_amo_api(&setup)
                .run(&args, &cancel);

            assert_eq!(code, 130, "{action}: {}", String::from_utf8_lossy(&err));
            assert_eq!(
                String::from_utf8_lossy(&err),
                "アドオン my-addon を読み出しています…\n中断しました。\n",
                "{action}"
            );
        }
        assert!(fake.recorded().is_empty());
    }

    #[test]
    fn 読み取りの失敗は1() {
        let fake = Fake::start(|_| status_of(404, r#"{"detail":"not found"}"#));

        let r = amo("amo-flow-diff-404", &fake, &name_config("x y"), &["diff"]);

        assert_eq!(r.code, 1, "{}", r.err);
        assert!(r.out.contains("404") || r.err.contains("404"));
    }

    #[test]
    fn 読み取りが途中で切断されたら1で何も書かない() {
        // 読み取り（GET）の通信失敗は何も変えていないので確定した失敗（書き込みの切断は 6）
        for (label, rest) in [
            ("diff", vec!["diff"]),
            ("push", vec!["push", "--item", ADDON, "--yes"]),
        ] {
            let shared = store(base_addon());
            let fake = Fake::start(amo_handler(shared.clone(), |r| {
                (r.method == "GET").then_some(Reply::Drop)
            }));

            let r = amo(
                &format!("amo-flow-get-drop-{label}"),
                &fake,
                &name_config("New Name"),
                &rest,
            );

            assert_eq!(r.code, 1, "{label}: {}", r.err);
            assert!(fake.writes().is_empty(), "{label}");
            assert_eq!(current_name(&shared), "Old Name", "{label}");
        }
    }

    #[test]
    fn 設定にないアドオンやロケールは通信の前に2() {
        let fake = Fake::start(|_| status_of(500, "{}"));

        let a = amo(
            "amo-flow-no-item",
            &fake,
            &name_config("x y"),
            &["diff", "--item", "other"],
        );
        let b = amo(
            "amo-flow-no-locale",
            &fake,
            &name_config("x y"),
            &["diff", "--locale", "ja"],
        );

        assert_eq!((a.code, b.code), (2, 2), "{} {}", a.err, b.err);
        assert!(fake.recorded().is_empty());
    }

    #[test]
    fn 環境変数が無ければ名前だけを出して2で通信しない() {
        let fake = Fake::start(|_| status_of(500, "{}"));
        let no_env = AmoApiSetup {
            endpoints: AmoEndpoints::loopback(fake.port),
            env: AmoEnv {
                jwt_issuer: None,
                jwt_secret: Some(SECRET.into()),
            },
        };

        let r = amo_with("amo-flow-no-env", &no_env, &name_config("x y"), &["diff"]);

        assert_eq!(r.code, 2);
        assert!(r.err.contains("AMO_JWT_ISSUER") && !r.err.contains("AMO_JWT_SECRET"));
        assert!(fake.recorded().is_empty());
    }

    #[test]
    fn 注入の無い環境では使えず通信しない() {
        let r = run_with("amo-flow-not-injected", None, &["amo", "diff"]);

        assert_eq!(r.code, 1);
        assert!(!r.err.is_empty());
    }
}

// ───── push の安全策（通信の前） ─────

mod push_guards {
    use super::*;

    #[test]
    fn itemが0件や2件_yesが無いときは2で通信しない() {
        let fake = Fake::start(|_| status_of(500, "{}"));
        let config = name_config("New Name");

        let none = amo("amo-flow-guard-none", &fake, &config, &["push", "--yes"]);
        let two = amo(
            "amo-flow-guard-two",
            &fake,
            &config,
            &["push", "--item", ADDON, "--item", "other", "--yes"],
        );
        let no_yes = amo(
            "amo-flow-guard-noyes",
            &fake,
            &config,
            &["push", "--item", ADDON],
        );

        assert_eq!((none.code, two.code, no_yes.code), (2, 2, 2));
        assert!(fake.recorded().is_empty());
    }

    #[test]
    fn 許可していない種類と状態は4で書かない() {
        for (label, patch) in [
            ("statictheme", json!({ "type": "statictheme" })),
            ("disabled", json!({ "is_disabled": true })),
            ("rejected", json!({ "status": "rejected" })),
        ] {
            let mut addon = base_addon();
            for (k, v) in patch.as_object().unwrap() {
                addon[k] = v.clone();
            }
            let shared = store(addon);
            let fake = Fake::start(amo_handler(shared.clone(), no_inject));

            let r = amo(
                &format!("amo-flow-gate-{label}"),
                &fake,
                &name_config("New Name"),
                &["push", "--item", ADDON, "--yes"],
            );

            assert_eq!(r.code, 4, "{label}: {}", r.err);
            assert!(fake.writes().is_empty(), "{label}");
            assert_eq!(current_name(&shared), "Old Name");
        }
    }

    #[test]
    fn 既定ロケールの名前が空になるなら4で書かない() {
        let mut addon = base_addon();
        addon["default_locale"] = json!("fr");
        let shared = store(addon);
        let fake = Fake::start(amo_handler(shared, no_inject));

        let r = amo(
            "amo-flow-default-locale",
            &fake,
            &name_config("New Name"),
            &["push", "--item", ADDON, "--yes"],
        );

        assert_eq!(r.code, 4, "{}", r.err);
        assert!(fake.writes().is_empty());
    }
}

// ───── push の成功 ─────

mod push_success {
    use super::*;

    #[test]
    fn 差分の欄だけをpatchし_読み直して一致を確かめる() {
        let shared = store(base_addon());
        let fake = Fake::start(amo_handler(shared.clone(), no_inject));

        let r = amo(
            "amo-flow-push-ok",
            &fake,
            &name_config("New Name"),
            &["push", "--item", ADDON, "--yes"],
        );

        assert_eq!(r.code, 0, "{}", r.err);
        let writes = fake.writes();
        assert_eq!(writes.len(), 1, "{:?}", fake.lines());
        assert_eq!(writes[0].method, "PATCH");
        assert_eq!(
            writes[0].json_body(),
            json!({ "name": { "en-US": "New Name" } })
        );
        assert_eq!(
            writes[0].header("content-type").as_deref(),
            Some("application/json")
        );
        assert!(
            writes[0]
                .header("authorization")
                .unwrap()
                .starts_with("JWT ")
        );
        assert_eq!(current_name(&shared), "New Name");
        // 書いた後の読み直し（最後の要求は GET）
        assert_eq!(fake.recorded().last().unwrap().method, "GET");
    }

    #[test]
    fn ロケール名の大文字小文字は応答のキーに寄せて送る() {
        let shared = store(base_addon());
        let fake = Fake::start(amo_handler(shared.clone(), no_inject));
        // 設定は小文字の en-us、AMO の応答は en-US
        let config = json!({ "amoAddons": [{
            "addon": ADDON,
            "locales": { "en-us": { "name": "New Name", "summary": "Does a thing." } }
        }] });

        let r = amo(
            "amo-flow-push-locale-case",
            &fake,
            &config,
            &["push", "--item", ADDON, "--yes"],
        );

        assert_eq!(r.code, 0, "{}", r.err);
        let writes = fake.writes();
        assert_eq!(writes.len(), 1, "{:?}", fake.lines());
        assert_eq!(
            writes[0].json_body(),
            json!({ "name": { "en-US": "New Name" } })
        );
        assert_eq!(current_name(&shared), "New Name");
    }

    #[test]
    fn 差分が無ければ書き込まない() {
        let shared = store(base_addon());
        let fake = Fake::start(amo_handler(shared, no_inject));

        let r = amo(
            "amo-flow-push-noop",
            &fake,
            &name_config("Old Name"),
            &["push", "--item", ADDON, "--yes"],
        );

        assert_eq!(r.code, 0, "{}", r.err);
        assert!(fake.writes().is_empty());
    }

    #[test]
    fn 許可リスト以外の欄は本文に入らない() {
        let shared = store(base_addon());
        let fake = Fake::start(amo_handler(shared, no_inject));
        let config = json!({ "amoAddons": [{
            "addon": ADDON,
            "locales": { "en-US": {
                "name": "New Name", "summary": "New summary",
                "homepage": "https://example.com/", "supportEmail": "me@example.com"
            } },
            "categories": ["tabs"], "tags": ["notes"]
        }] });

        let r = amo(
            "amo-flow-push-allow",
            &fake,
            &config,
            &["push", "--item", ADDON, "--yes"],
        );

        assert_eq!(r.code, 0, "{}", r.err);
        let writes = fake.writes();
        assert_eq!(writes.len(), 1);
        let body = writes[0].json_body();
        let mut keys: Vec<&str> = body
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "categories",
                "homepage",
                "name",
                "summary",
                "support_email",
                "tags"
            ]
        );
        for forbidden in ["is_disabled", "slug", "default_locale", "status", "type"] {
            assert!(body.get(forbidden).is_none(), "{forbidden}");
        }
    }

    #[test]
    fn プライバシーポリシーはeula_policyへ送る() {
        let shared = store(base_addon());
        let fake = Fake::start(amo_handler(shared.clone(), no_inject));
        let dir = work_dir("amo-flow-push-policy");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("PRIVACY.md"), "We collect nothing.\n").unwrap();
        let config = json!({ "amoAddons": [{
            "addon": ADDON,
            "locales": { "en-US": { "name": "Old Name", "privacyPolicy": { "file": "PRIVACY.md" } } }
        }] });

        let r = amo(
            "amo-flow-push-policy",
            &fake,
            &config,
            &["push", "--item", ADDON, "--yes"],
        );

        assert_eq!(r.code, 0, "{}", r.err);
        let writes = fake.writes();
        assert_eq!(writes.len(), 1, "{:?}", fake.lines());
        assert!(writes[0].path.ends_with("/eula_policy/"));
        assert_eq!(
            writes[0].json_body()["privacy_policy"]["en-US"],
            "We collect nothing\\."
        );
    }

    #[test]
    fn 記号とurlを含む本文はエスケープして送り読み戻して一致する() {
        let shared = store(base_addon());
        let fake = Fake::start(amo_handler(shared.clone(), no_inject));
        let dir = work_dir("amo-flow-push-markdown");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("store.md"),
            "# name\nNew Name\n# body\n- <a> & *b* https://example.com/p?x=1\n`https://example.com/`\n# end\n",
        )
        .unwrap();
        let section = |start: &str, end: &str| json!({ "file": "store.md", "sectionStart": start, "sectionEnd": end });
        let config = json!({ "amoAddons": [{
            "addon": ADDON,
            "locales": { "en-US": {
                "name": section("^# name$", "^# body$"),
                "description": section("^# body$", "^# end$")
            } }
        }] });
        let run = |rest: &[&str]| amo("amo-flow-push-markdown", &fake, &config, rest);

        let r = run(&["push", "--item", ADDON, "--yes"]);

        assert_eq!(r.code, 0, "{}", r.err);
        let body = fake.writes()[0].json_body();
        assert_eq!(body["name"]["en-US"], "New Name");
        assert_eq!(
            body["description"]["en-US"],
            "\\- &lt;a\\&gt; &amp; \\*b\\* https://example\\.com/p?x=1\n\
             \\`[https://example\\.com/](https://example.com/)\\`"
        );
        let r = run(&["diff"]);
        assert_eq!(r.code, 0, "{}", r.out);
    }
}

// ───── 書き込みの失敗の分類 ─────

mod write_failures {
    use super::*;

    /// PATCH だけに `reply` を返す偽サーバーで、名前の push を 1 回行う
    fn push_with(name: &str, reply: fn() -> Reply) -> (Run, Fake, Shared) {
        let shared = store(base_addon());
        let fake = Fake::start(amo_handler(shared.clone(), move |r| {
            (r.method == "PATCH").then(reply)
        }));
        let r = amo(
            name,
            &fake,
            &name_config("New Name"),
            &["push", "--item", ADDON, "--yes"],
        );
        (r, fake, shared)
    }

    #[test]
    fn 最初の書き込みの4xxは1_再試行しない() {
        let (r, fake, shared) =
            push_with("amo-flow-w400", || status_of(400, r#"{"name":["bad"]}"#));

        assert_eq!(r.code, 1, "{}", r.err);
        assert_eq!(fake.writes().len(), 1);
        assert_eq!(current_name(&shared), "Old Name");
    }

    #[test]
    fn 認証の失敗や429も1_再試行しない() {
        for (label, code) in [("w401", 401), ("w403", 403), ("w429", 429)] {
            let (r, fake, _) = push_with(
                &format!("amo-flow-{label}"),
                match code {
                    401 => || status_of(401, r#"{"detail":"x"}"#),
                    403 => || status_of(403, r#"{"detail":"x"}"#),
                    _ => || status_of(429, r#"{"detail":"throttled"}"#),
                },
            );

            assert_eq!(r.code, 1, "{label}: {}", r.err);
            assert_eq!(fake.writes().len(), 1, "{label}");
        }
    }

    #[test]
    fn サーバーエラーは6_再試行しない() {
        let (r, fake, _) = push_with("amo-flow-w500", || status_of(500, "oops"));

        assert_eq!(r.code, 6, "{}", r.err);
        assert_eq!(fake.writes().len(), 1);
        assert!(r.err.contains("amo diff"), "{}", r.err);
    }

    #[test]
    fn 送った後の切断は6_再試行しない() {
        let (r, fake, _) = push_with("amo-flow-wdrop", || Reply::Drop);

        assert_eq!(r.code, 6, "{}", r.err);
        assert_eq!(fake.writes().len(), 1);
    }

    #[test]
    fn 時間切れは6_再試行しない() {
        let shared = store(base_addon());
        let fake = Fake::start({
            let inner = amo_handler(shared, no_inject);
            move |r: &Recorded| {
                if r.method == "PATCH" {
                    thread::sleep(Duration::from_millis(2500));
                }
                inner(r)
            }
        });
        let timed = AmoApiSetup {
            endpoints: AmoEndpoints::loopback_with_timeout(fake.port, Duration::from_millis(500)),
            env: env(),
        };

        let r = amo_with(
            "amo-flow-wtimeout",
            &timed,
            &name_config("New Name"),
            &["push", "--item", ADDON, "--yes"],
        );

        assert_eq!(r.code, 6, "{}", r.err);
        assert_eq!(fake.writes().len(), 1);
    }

    #[test]
    fn 二回目以降の書き込みの失敗は4xxでも6で_残りを書かない() {
        let shared = store(base_addon());
        let fake = Fake::start(amo_handler(shared.clone(), |r| {
            r.path
                .contains("/eula_policy/")
                .then(|| r.method == "PATCH")
                .filter(|&patch| patch)
                .map(|_| status_of(400, r#"{"privacy_policy":["bad"]}"#))
        }));
        let dir = work_dir("amo-flow-second-write");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("PRIVACY.md"), "We collect nothing.\n").unwrap();
        let config = json!({ "amoAddons": [{
            "addon": ADDON,
            "locales": { "en-US": { "name": "New Name", "privacyPolicy": { "file": "PRIVACY.md" } } }
        }] });

        let r = amo(
            "amo-flow-second-write",
            &fake,
            &config,
            &["push", "--item", ADDON, "--yes"],
        );

        assert_eq!(r.code, 6, "{}", r.err);
        // 本体は書けている（一部だけ反映）
        assert_eq!(current_name(&shared), "New Name");
        assert_eq!(fake.writes().len(), 2);
    }

    #[test]
    fn 読み直しに失敗したら6() {
        let shared = store(base_addon());
        let patched = Arc::new(AtomicUsize::new(0));
        let flag = patched.clone();
        let fake = Fake::start(amo_handler(shared.clone(), move |r| {
            if r.method == "PATCH" {
                flag.fetch_add(1, Ordering::SeqCst);
                return None;
            }
            (flag.load(Ordering::SeqCst) > 0).then(|| status_of(500, "down"))
        }));

        let r = amo(
            "amo-flow-readback",
            &fake,
            &name_config("New Name"),
            &["push", "--item", ADDON, "--yes"],
        );

        assert_eq!(r.code, 6, "{}", r.err);
        assert_eq!(current_name(&shared), "New Name");
    }

    #[test]
    fn 読み直しが一致しなければ6() {
        // 書いたのに反映されない（偽サーバーが PATCH を無視する）
        let shared = store(base_addon());
        let fake = Fake::start({
            let inner = amo_handler(shared, no_inject);
            move |r: &Recorded| {
                if r.method == "PATCH" {
                    return ok(json!({}));
                }
                inner(r)
            }
        });

        let r = amo(
            "amo-flow-mismatch",
            &fake,
            &name_config("New Name"),
            &["push", "--item", ADDON, "--yes"],
        );

        assert_eq!(r.code, 6, "{}", r.err);
        assert!(r.err.contains("name"), "{}", r.err);
    }

    #[test]
    fn 応答に秘密やjwtが混ざっても出力に出ない() {
        let shared = store(base_addon());
        let fake = Fake::start(amo_handler(shared, |r| {
            (r.method == "PATCH").then(|| {
                let echo = format!(
                    r#"{{"detail":"{} {} {}"}}"#,
                    r.header("authorization").unwrap_or_default(),
                    ISSUER,
                    SECRET
                );
                status_of(400, &echo)
            })
        }));

        let r = amo(
            "amo-flow-echo",
            &fake,
            &name_config("New Name"),
            &["push", "--item", ADDON, "--yes"],
        );

        // assert_clean は run_with の中でも呼ばれている
        assert_eq!(r.code, 1, "{}", r.err);
        assert!(r.err.contains("<secret>"), "{}", r.err);
    }
}

// ───── 画像 ─────

mod images {
    use super::*;

    fn write(dir: &str, name: &str, bytes: &[u8]) {
        let path = work_dir(dir).join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn preview(id: u64, position: i64, image: &str) -> Value {
        json!({
            "id": id, "caption": null, "image_size": [8, 6],
            "image_url": image, "position": position
        })
    }

    #[test]
    fn スクリーンショットは作成_削除の順で_既存の一致分は作り直さない() {
        let dir = "amo-flow-shots";
        let (one, two, stale) = (
            png_bytes(8, 6, 2, 8, 1),
            png_bytes(8, 6, 2, 8, 2),
            png_bytes(8, 6, 2, 8, 9),
        );
        write(dir, "img/1.png", &one);
        write(dir, "img/2.png", &two);
        let mut addon = base_addon();
        addon["previews"] = json!([
            preview(11, 0, "/previews/11.png"),
            preview(22, 1, "/previews/22.png")
        ]);
        let shared = store(addon);
        {
            let mut s = shared.lock().unwrap();
            s.images.insert("/previews/11.png".into(), one.clone());
            s.images.insert("/previews/22.png".into(), stale);
            s.preview_after = two;
        }
        let fake = Fake::start(amo_handler(shared.clone(), no_inject));
        let config = json!({ "amoAddons": [{
            "addon": ADDON,
            "screenshots": [{ "file": "img/1.png" }, { "file": "img/2.png" }]
        }] });

        let r = amo(dir, &fake, &config, &["push", "--item", ADDON, "--yes"]);

        assert_eq!(r.code, 0, "{}", r.err);
        let writes = fake.writes();
        let base = format!("/api/v5/addons/addon/{ADDON}/previews/");
        let lines: Vec<String> = writes
            .iter()
            .map(|w| format!("{} {}", w.method, w.path))
            .collect();
        // 作成（POST）→ 不要な 22 の削除。11 は再利用
        assert_eq!(
            lines,
            [format!("POST {base}"), format!("DELETE {base}22/")],
            "{lines:?}"
        );
        assert!(writes[0].is_multipart());
        let body = String::from_utf8_lossy(&writes[0].body).into_owned();
        assert!(body.contains("name=\"image\""), "{body}");
        let ids: Vec<u64> = shared.lock().unwrap().addon["previews"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_u64().unwrap())
            .collect();
        assert_eq!(ids, [11, 100]);
    }

    #[test]
    fn 作成に失敗したら既存を消さない() {
        let dir = "amo-flow-shots-create-fail";
        let (one, two) = (png_bytes(8, 6, 2, 8, 1), png_bytes(8, 6, 2, 8, 2));
        write(dir, "img/2.png", &two);
        let mut addon = base_addon();
        addon["previews"] = json!([preview(11, 0, "/previews/11.png")]);
        let shared = store(addon);
        shared
            .lock()
            .unwrap()
            .images
            .insert("/previews/11.png".into(), one);
        let fake = Fake::start(amo_handler(shared.clone(), |r| {
            (r.method == "POST").then(|| status_of(500, "oops"))
        }));
        let config = json!({ "amoAddons": [{
            "addon": ADDON, "screenshots": [{ "file": "img/2.png" }]
        }] });

        let r = amo(dir, &fake, &config, &["push", "--item", ADDON, "--yes"]);

        assert_eq!(r.code, 6, "{}", r.err);
        let methods: Vec<String> = fake.writes().iter().map(|w| w.method.clone()).collect();
        assert_eq!(methods, ["POST"], "作成は 1 回だけで、消さない");
        assert_eq!(
            shared.lock().unwrap().addon["previews"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn 削除に失敗したら6() {
        let dir = "amo-flow-shots-delete-fail";
        let (one, stale) = (png_bytes(8, 6, 2, 8, 1), png_bytes(8, 6, 2, 8, 9));
        write(dir, "img/1.png", &one);
        let mut addon = base_addon();
        addon["previews"] = json!([
            preview(11, 0, "/previews/11.png"),
            preview(22, 1, "/previews/22.png")
        ]);
        let shared = store(addon);
        {
            let mut s = shared.lock().unwrap();
            s.images.insert("/previews/11.png".into(), one);
            s.images.insert("/previews/22.png".into(), stale);
        }
        let fake = Fake::start(amo_handler(shared, |r| {
            (r.method == "DELETE").then(|| status_of(403, r#"{"detail":"no"}"#))
        }));
        let config = json!({ "amoAddons": [{
            "addon": ADDON, "screenshots": [{ "file": "img/1.png" }]
        }] });

        let r = amo(dir, &fake, &config, &["push", "--item", ADDON, "--yes"]);

        // 削除が最初の書き込みなので確定した失敗（再試行しない）
        assert_eq!(r.code, 1, "{}", r.err);
        assert_eq!(fake.writes().len(), 1);
    }

    #[test]
    fn アイコンはpatchのmultipartで送る() {
        let dir = "amo-flow-icon";
        let (old, new) = (png_bytes(128, 128, 2, 8, 1), png_bytes(128, 128, 2, 8, 2));
        write(dir, "icon.png", &new);
        let mut addon = base_addon();
        addon["icon_url"] = json!("/icons/64.png");
        addon["icons"] = json!({ "128": "/icons/128.png" });
        let shared = store(addon);
        {
            let mut s = shared.lock().unwrap();
            s.images.insert("/icons/128.png".into(), old);
            s.icon_after = new;
        }
        let fake = Fake::start(amo_handler(shared, no_inject));
        let config = json!({ "amoAddons": [{ "addon": ADDON, "icon": "icon.png" }] });

        let r = amo(dir, &fake, &config, &["push", "--item", ADDON, "--yes"]);

        assert_eq!(r.code, 0, "{}", r.err);
        let writes = fake.writes();
        assert_eq!(writes.len(), 1, "{:?}", fake.lines());
        assert_eq!(writes[0].method, "PATCH");
        assert!(writes[0].is_multipart());
        let body = String::from_utf8_lossy(&writes[0].body).into_owned();
        assert!(body.contains("name=\"icon\""), "{body}");
    }

    #[test]
    fn 寸法の違うアイコンは比較不能で書き込まない() {
        let dir = "amo-flow-icon-size";
        write(dir, "icon.png", &png_bytes(128, 128, 2, 8, 2));
        let mut addon = base_addon();
        addon["icons"] = json!({ "128": "/icons/128.png" });
        addon["icon_url"] = json!("/icons/128.png");
        let shared = store(addon);
        // 128 のはずが 64x64 で配信されている
        shared
            .lock()
            .unwrap()
            .images
            .insert("/icons/128.png".into(), png_bytes(64, 64, 2, 8, 2));
        let fake = Fake::start(amo_handler(shared, no_inject));
        let config = json!({ "amoAddons": [{ "addon": ADDON, "icon": "icon.png" }] });

        let diff = amo(dir, &fake, &config, &["diff"]);
        let push = amo(dir, &fake, &config, &["push", "--item", ADDON, "--yes"]);

        assert_eq!(diff.code, 1, "{}", diff.err);
        assert!(diff.out.contains("icon"), "{}", diff.out);
        // push は、アイコンだけは飛ばして成功する（ほかの書き込みが無ければ何も書かない）
        assert_eq!(push.code, 0, "{}", push.err);
        assert!(fake.writes().is_empty());
        let _ = fake.connections.load(Ordering::SeqCst);
    }
}

// ───── create ─────

mod create {
    use super::*;

    const GUID: &str = "my-addon@example.com";
    /// パスの中の GUID
    const ENCODED: &str = "my-addon%40example.com";

    /// manifest.json だけの無圧縮 ZIP（CRC は読まれないので 0）
    fn package() -> Vec<u8> {
        package_with(None)
    }

    fn package_with(default_locale: Option<&str>) -> Vec<u8> {
        let name = b"manifest.json";
        let mut manifest = json!({
            "manifest_version": 3,
            "name": "New Name",
            "version": "1.0.0",
            "browser_specific_settings": { "gecko": { "id": GUID } }
        });
        if let Some(code) = default_locale {
            manifest["default_locale"] = json!(code);
        }
        let manifest = manifest.to_string().into_bytes();
        let mut common = vec![0u8; 12]; // フラグ・方式・時刻・日付・CRC
        common.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
        common.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
        common.extend_from_slice(&(name.len() as u16).to_le_bytes());

        let local = [
            &b"PK\x03\x04\x14\x00"[..],
            &common,
            &[0; 2],
            name,
            &manifest,
        ]
        .concat();
        let central = [
            &b"PK\x01\x02\x14\x00\x14\x00"[..],
            &common,
            &[0; 16], // extra・comment・disk・属性・ローカルヘッダの位置
            name,
        ]
        .concat();
        let end = [
            &b"PK\x05\x06\x00\x00\x00\x00\x01\x00\x01\x00"[..],
            &(central.len() as u32).to_le_bytes(),
            &(local.len() as u32).to_le_bytes(),
            &[0; 2],
        ]
        .concat();
        [local, central, end].concat()
    }

    /// 作成前は 404。作成の要求には `created` を返し、その後の要求は標準の偽 AMO（`my-addon`）に回す
    fn create_handler(
        shared: Shared,
        created: impl Fn() -> Reply + Send + Sync + 'static,
    ) -> impl Fn(&Recorded) -> Reply + Send + Sync + 'static {
        let standard = amo_handler(shared, no_inject);
        let exists = AtomicUsize::new(0);
        let polls = AtomicUsize::new(0);
        move |r: &Recorded| {
            let path = r.path.split('?').next().unwrap();
            match (r.method.as_str(), path) {
                ("GET", p)
                    if p.ends_with(&format!("/{ENCODED}/"))
                        && exists.load(Ordering::SeqCst) == 0 =>
                {
                    status_of(404, r#"{"detail":"not found"}"#)
                }
                ("POST", "/api/v5/addons/upload/") => status_of(201, r#"{"uuid":"abc123"}"#),
                ("GET", "/api/v5/addons/upload/abc123/") => {
                    // 1 回目は検証中
                    let done = polls.fetch_add(1, Ordering::SeqCst) > 0;
                    ok(json!({ "uuid": "abc123", "processed": done, "valid": done }))
                }
                ("POST", "/api/v5/addons/addon/") => {
                    exists.store(1, Ordering::SeqCst);
                    created()
                }
                ("PATCH", p) if p.contains("/versions/") => ok(json!({})),
                _ => {
                    let mut r = r.clone();
                    r.path = r.path.replace(ENCODED, ADDON);
                    standard(&r)
                }
            }
        }
    }

    fn create(dir: &str, fake: &Fake, extra: &[&str]) -> Run {
        let work = work_dir(dir);
        std::fs::create_dir_all(&work).unwrap();
        let package_path = work.join("addon.xpi");
        std::fs::write(&package_path, package()).unwrap();
        let config = json!({ "amoAddons": [{
            "addon": GUID,
            "categories": ["bookmarks"],
            "locales": { "en-US": { "name": "New Name", "summary": "Does a thing." } }
        }] });
        let mut args = vec![
            "create",
            "--item",
            GUID,
            "--package",
            package_path.to_str().unwrap(),
            "--license",
            "MPL-2.0",
            "--yes",
        ];
        args.extend_from_slice(extra);
        amo(dir, fake, &config, &args)
    }

    /// 要求の JWT のペイロードから `exp - iat` を求める
    fn jwt_lifetime(request: &Recorded) -> u64 {
        let header = request.header("authorization").expect("Authorization");
        let payload = header.split('.').nth(1).expect("JWT のペイロード");
        let mut bytes = Vec::new();
        let (mut buffer, mut bits) = (0u32, 0);
        for c in payload.bytes() {
            let value = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'-' => 62,
                _ => 63,
            };
            buffer = (buffer << 6) | u32::from(value);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                bytes.push((buffer >> bits) as u8);
            }
        }
        let claims: Value = serde_json::from_slice(&bytes).expect("JSON のペイロード");
        claims["exp"].as_u64().unwrap() - claims["iat"].as_u64().unwrap()
    }

    fn new_store() -> Shared {
        let mut addon = base_addon();
        addon["status"] = json!("nominated");
        store(addon)
    }

    fn created_reply() -> Reply {
        status_of(
            201,
            &json!({
                "guid": GUID, "id": 4242, "slug": ADDON, "status": "nominated",
                "version": { "version": "1.0.0" }
            })
            .to_string(),
        )
    }

    #[test]
    fn アップロードから作成とソース添付と掲載情報の書き込みまで進む() {
        let dir = "amo-flow-create";
        let shared = new_store();
        let fake = Fake::start(create_handler(shared.clone(), created_reply));
        let source = work_dir(dir).join("source.tar.gz");
        std::fs::create_dir_all(work_dir(dir)).unwrap();
        std::fs::write(&source, b"source").unwrap();

        let run = create(dir, &fake, &["--source", source.to_str().unwrap()]);

        assert_eq!(run.code, 0, "{}", run.err);
        assert!(run.out.contains("nominated"), "{}", run.out);
        let writes = fake.writes();
        let lines: Vec<String> = writes
            .iter()
            .map(|r| format!("{} {}", r.method, r.path))
            .collect();
        assert_eq!(
            lines,
            [
                "POST /api/v5/addons/upload/".to_string(),
                "POST /api/v5/addons/addon/".to_string(),
                format!("PATCH /api/v5/addons/addon/{ENCODED}/versions/v1.0.0/"),
                format!("PATCH /api/v5/addons/addon/{ENCODED}/"),
            ]
        );
        assert!(writes[0].is_multipart() && writes[2].is_multipart());
        // JWT の有効期間は、ファイルを送る要求（アップロードとソース添付）だけ 300 秒
        for request in fake.recorded() {
            let is_upload = (request.method == "POST" && request.path == "/api/v5/addons/upload/")
                || (request.method == "PATCH" && request.path.contains("/versions/"));
            let expected = if is_upload { 300 } else { 60 };
            assert_eq!(
                jwt_lifetime(&request),
                expected,
                "{} {}",
                request.method,
                request.path
            );
        }
        assert_eq!(
            writes[1].json_body(),
            json!({
                "name": { "en-US": "New Name" },
                "summary": { "en-US": "Does a thing." },
                "categories": ["bookmarks"],
                "version": { "upload": "abc123", "license": "MPL-2.0" }
            })
        );
        assert_eq!(current_name(&shared), "New Name");
    }

    #[test]
    fn 作成の要求が500なら6で後の要求を送らない() {
        let fake = Fake::start(create_handler(new_store(), || status_of(500, "{}")));

        let run = create("amo-flow-create-500", &fake, &[]);

        assert_eq!(run.code, 6, "{}", run.err);
        assert!(run.err.contains("amo pull --item"), "{}", run.err);
        assert_eq!(
            fake.lines().last().map(String::as_str),
            Some("POST /api/v5/addons/addon/")
        );
    }

    #[test]
    fn パッケージのgecko_idがitemと違えば通信せず2() {
        let dir = "amo-flow-create-other-id";
        let fake = Fake::start(create_handler(new_store(), created_reply));
        let work = work_dir(dir);
        std::fs::create_dir_all(&work).unwrap();
        let package_path = work.join("addon.xpi");
        std::fs::write(&package_path, package()).unwrap();
        let other = "other@example.com";
        let config = json!({ "amoAddons": [{
            "addon": other,
            "categories": ["bookmarks"],
            "locales": { "en-US": { "name": "New Name", "summary": "Does a thing." } }
        }] });

        let run = amo(
            dir,
            &fake,
            &config,
            &[
                "create",
                "--item",
                other,
                "--package",
                package_path.to_str().unwrap(),
                "--license",
                "MPL-2.0",
                "--yes",
            ],
        );

        assert_eq!(run.code, 2, "{}", run.err);
        assert!(run.err.contains(GUID), "{}", run.err);
        assert!(fake.lines().is_empty());
    }

    #[test]
    fn 既定ロケールになる言語の名前と要約が設定に無ければ通信せず2() {
        let dir = "amo-flow-create-default-locale";
        let work = work_dir(dir);
        std::fs::create_dir_all(&work).unwrap();
        let package_path = work.join("addon.xpi");
        // en-US は名前も要約もあるが、manifest の言語のほうが既定ロケールになる
        let config = json!({ "amoAddons": [{
            "addon": GUID,
            "categories": ["bookmarks"],
            "locales": { "en-US": { "name": "New Name", "summary": "Does a thing." } }
        }] });

        for (declared, expected) in [("ja", "ja"), ("pt_BR", "pt-BR")] {
            std::fs::write(&package_path, package_with(Some(declared))).unwrap();
            let fake = Fake::start(create_handler(new_store(), created_reply));

            let run = amo(
                dir,
                &fake,
                &config,
                &[
                    "create",
                    "--item",
                    GUID,
                    "--package",
                    package_path.to_str().unwrap(),
                    "--license",
                    "MPL-2.0",
                    "--yes",
                ],
            );

            assert_eq!(run.code, 2, "{}", run.err);
            assert!(run.err.contains(expected), "{}", run.err);
            assert!(fake.lines().is_empty());
        }
    }

    #[test]
    fn 既にあるguidは4で何も送らない() {
        let fake = Fake::start(|_: &Recorded| ok(base_addon()));

        let run = create("amo-flow-create-exists", &fake, &[]);

        assert_eq!(run.code, 4, "{}", run.err);
        assert_eq!(
            fake.lines(),
            [format!("GET /api/v5/addons/addon/{ENCODED}/")]
        );
    }
}

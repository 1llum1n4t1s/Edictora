//! 共用の通信層（`net::winhttp`）の契約のテスト。自動更新が使う GET を、127.0.0.1 の偽 HTTP サーバー
//! （平文）だけを相手に確かめる。本物の配信元には繋がない。
//!
//! 取得・検証・適用までの流れは `update_download.rs` が確かめている（HTTP エラー・リダイレクトを追わない・
//! ファイルへ受ける上限・事前の中断など）。ここでは、それが前提にしている通信層そのものの安全策
//! （全体の期限・通信中の中断・接続失敗・平文の制限・ヘッダーの検査・メモリへ受ける上限・秘密の非表示）を固める。
// テスト名に GET などの英大文字を含めるため
#![allow(non_snake_case)]
#![cfg(windows)]

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

mod common;

use common::Scratch;
use edictora::cancel::CancelToken;
use edictora::net::winhttp::{
    HttpError, HttpRequest, HttpResponse, HttpTarget, ResponseSink, send,
};

/// テスト用の架空の秘密（ヘッダーの値。エラー文に出ないことを確かめる）
const SECRET: &str = "secret-header-value-DO-NOT-LEAK-1234";

/// エラー文に出す相手の名前
const SERVICE: &str = "テスト相手";

/// 偽サーバーが受け取った要求（要求行とヘッダー）
#[derive(Debug)]
struct Received {
    request_line: String,
    headers: Vec<String>,
}

impl Received {
    fn header(&self, name: &str) -> Option<String> {
        let prefix = format!("{}:", name.to_lowercase());
        self.headers
            .iter()
            .find(|h| h.to_lowercase().starts_with(&prefix))
            .map(|h| h[prefix.len()..].trim().to_string())
    }
}

fn read_request(stream: &mut TcpStream) -> Received {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    reader.read_line(&mut request_line).unwrap();
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let line = line.trim_end().to_string();
        if line.is_empty() {
            break;
        }
        headers.push(line);
    }
    Received {
        request_line: request_line.trim_end().to_string(),
        headers,
    }
}

/// 1 回だけ応答する偽サーバー。`response` が None なら応答せずに待ち続ける（タイムアウト・中断の確認用）
fn serve_once(response: Option<Vec<u8>>) -> (u16, mpsc::Receiver<Received>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let received = read_request(&mut stream);
        let _ = tx.send(received);
        match response {
            Some(r) => {
                let _ = stream.write_all(&r);
                let _ = stream.flush();
            }
            None => thread::sleep(Duration::from_secs(10)),
        }
    });
    (port, rx)
}

fn http_response(status: &str, body: &[u8]) -> Vec<u8> {
    let mut r = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    r.extend_from_slice(body);
    r
}

/// GET 要求を作る（`op` は操作ごとのタイムアウト、`total` は全体の期限）
fn request(
    host: &str,
    port: u16,
    headers: Vec<String>,
    op: Duration,
    total: Duration,
) -> HttpRequest {
    HttpRequest {
        target: HttpTarget {
            secure: false,
            host: host.to_string(),
            port,
            path: "/x?channel=win".to_string(),
        },
        headers,
        timeout: op,
        total_timeout: total,
        service: SERVICE,
    }
}

fn secret_header() -> Vec<String> {
    vec![format!("X-Secret: {SECRET}")]
}

fn memory(max_bytes: usize) -> ResponseSink {
    ResponseSink::Memory { max_bytes }
}

fn assert_no_secret(e: &HttpError) {
    let text = format!("{e:?}");
    assert!(!text.contains(SECRET), "ヘッダーの値が出ている: {text}");
}

#[test]
fn GETで追加ヘッダーを送りステータスと本文を返す() {
    let (port, rx) = serve_once(Some(http_response("200 OK", b"hello")));
    let r = send(
        request(
            "127.0.0.1",
            port,
            secret_header(),
            Duration::from_secs(10),
            Duration::from_secs(12),
        ),
        memory(1024),
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(r.body, b"hello");
    assert_eq!(r.received_bytes, 5);

    let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(got.request_line, "GET /x?channel=win HTTP/1.1");
    assert_eq!(got.header("x-secret").as_deref(), Some(SECRET));
}

#[test]
fn メモリへ受ける応答は上限を超えたら失敗する() {
    let (port, _rx) = serve_once(Some(http_response("200 OK", &[b'a'; 100])));
    let e = send(
        request(
            "127.0.0.1",
            port,
            vec![],
            Duration::from_secs(10),
            Duration::from_secs(12),
        ),
        memory(10),
        &CancelToken::new(),
    )
    .unwrap_err();
    assert!(
        matches!(&e, HttpError::Failed(m) if m.contains(SERVICE) && m.contains("大きすぎ")),
        "{e:?}"
    );
}

// 応答が無い待ちは、待つ長さを短い期限にして確かめる（期限そのものが対象で、実装の既定値は変えない）。
// 実測では、操作ごとのタイムアウトより長い全体の期限は、全体の期限で TimedOut になる

#[test]
fn 応答が無ければ操作ごとのタイムアウトか全体の期限で抜け_ヘッダーの値を出さない() {
    // どちらの失敗でも、全体の期限（0.5 秒）までには抜ける
    let (port, _rx) = serve_once(None);
    let started = Instant::now();
    let e = send(
        request(
            "127.0.0.1",
            port,
            secret_header(),
            Duration::from_millis(200),
            Duration::from_millis(500),
        ),
        memory(1024),
        &CancelToken::new(),
    )
    .unwrap_err();
    assert!(
        matches!(e, HttpError::Failed(_) | HttpError::TimedOut),
        "{e:?}"
    );
    assert_no_secret(&e);
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn 操作ごとのタイムアウトが長くても全体の期限でTimedOutにして抜ける() {
    let (port, _rx) = serve_once(None);
    let started = Instant::now();
    let e = send(
        request(
            "127.0.0.1",
            port,
            secret_header(),
            Duration::from_secs(30),
            Duration::from_millis(500),
        ),
        memory(1024),
        &CancelToken::new(),
    )
    .unwrap_err();
    assert_eq!(e, HttpError::TimedOut);
    assert_no_secret(&e);
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn 通信中の中断の合図で待ちを抜けてCancelledを返す() {
    let (port, _rx) = serve_once(None);
    let cancel = CancelToken::new();
    let trigger = cancel.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        trigger.cancel();
    });
    let started = Instant::now();
    let e = send(
        request(
            "127.0.0.1",
            port,
            vec![],
            Duration::from_secs(30),
            Duration::from_secs(30),
        ),
        memory(1024),
        &cancel,
    )
    .unwrap_err();
    assert_eq!(e, HttpError::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn 接続できなければ相手の名前入りの失敗にし_ヘッダーの値を出さない() {
    // 約 2 秒かかるのは、Windows の TCP が拒否された接続を数回やり直してから WinHTTP へ失敗を返すため
    // （実測。操作ごとの期限を短くしても変わらず、全体の期限を短くすると TimedOut になり別の検証になる）。
    // 使われていないポートを得てすぐ閉じる
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let e = send(
        request(
            "127.0.0.1",
            port,
            secret_header(),
            Duration::from_secs(5),
            Duration::from_secs(7),
        ),
        memory(1024),
        &CancelToken::new(),
    )
    .unwrap_err();
    assert!(
        matches!(&e, HttpError::Failed(m) if m.contains(SERVICE) && m.contains("WinHTTP")),
        "{e:?}"
    );
    assert_no_secret(&e);
}

// ───────── 送る前の検査（接続せずに失敗する） ─────────

/// 127.0.0.1:80 への正しい要求を `edit` で 1 点だけ壊して送り、送る前の検査で出た失敗を返す
fn rejected(edit: impl FnOnce(&mut HttpRequest)) -> HttpError {
    let one_sec = Duration::from_secs(1);
    let mut req = request("127.0.0.1", 80, vec![], one_sec, one_sec);
    edit(&mut req);
    send(req, memory(1024), &CancelToken::new()).unwrap_err()
}

fn failed(message: &str) -> HttpError {
    HttpError::Failed(message.to_string())
}

#[test]
fn 平文は127_0_0_1以外へ送らない() {
    let e = rejected(|r| r.target.host = "example.com".to_string());
    assert_eq!(e, failed("平文の HTTP は 127.0.0.1 にしか送れません"));
}

#[test]
fn ホストが空なら送らない() {
    let e = rejected(|r| {
        r.target.secure = true;
        r.target.host = String::new();
    });
    assert_eq!(e, failed("接続先の指定が正しくありません"));
}

#[test]
fn パスがスラッシュで始まらなければ送らない() {
    let e = rejected(|r| r.target.path = "x".to_string());
    assert_eq!(e, failed("接続先の指定が正しくありません"));
}

#[test]
fn パスに空白があれば送らない() {
    let e = rejected(|r| r.target.path = "/a b".to_string());
    assert_eq!(e, failed("接続先のパスに空白や制御文字が含まれています"));
}

#[test]
fn パスに制御文字があれば送らない() {
    let e = rejected(|r| r.target.path = "/a\tb".to_string());
    assert_eq!(e, failed("接続先のパスに空白や制御文字が含まれています"));
}

#[test]
fn 改行入りのヘッダーは送らず_値をエラー文に出さない() {
    // 別のヘッダーを紛れ込ませる注入の防止
    let e = rejected(|r| r.headers = vec![format!("A: {SECRET}\r\nEvil: x")]);
    assert_eq!(e, failed("ヘッダーに改行などの制御文字が含まれています"));
}

#[test]
fn LFだけの改行のヘッダーも送らない() {
    let e = rejected(|r| r.headers = vec![format!("A: {SECRET}\nEvil: x")]);
    assert_eq!(e, failed("ヘッダーに改行などの制御文字が含まれています"));
}

#[test]
fn NULを含むヘッダーも送らない() {
    let e = rejected(|r| r.headers = vec![format!("A: {SECRET}\0")]);
    assert_eq!(e, failed("ヘッダーに改行などの制御文字が含まれています"));
}

#[test]
fn 操作ごとのタイムアウトが0なら送らない() {
    let e = rejected(|r| r.timeout = Duration::ZERO);
    assert_eq!(e, failed("タイムアウトが 0 です"));
}

#[test]
fn 全体の期限が0なら送らない() {
    let e = rejected(|r| r.total_timeout = Duration::ZERO);
    assert_eq!(e, failed("タイムアウトが 0 です"));
}

#[test]
fn 送る前に中断されていればCancelledを返し接続しない() {
    let cancel = CancelToken::new();
    cancel.cancel();
    // 待ち受けのないポート（接続していれば失敗の文になる）
    let e = send(
        request(
            "127.0.0.1",
            1,
            vec![],
            Duration::from_secs(1),
            Duration::from_secs(1),
        ),
        memory(1024),
        &cancel,
    )
    .unwrap_err();
    assert_eq!(e, HttpError::Cancelled);
}

// ───────── 応答の受け方 ─────────

fn get(port: u16, sink: ResponseSink) -> Result<HttpResponse, HttpError> {
    send(
        request(
            "127.0.0.1",
            port,
            vec![],
            Duration::from_secs(10),
            Duration::from_secs(12),
        ),
        sink,
        &CancelToken::new(),
    )
}

#[test]
fn 成功以外のステータスも本文ごとそのまま返す() {
    let (port, _rx) = serve_once(Some(http_response("404 Not Found", b"none")));
    let r = get(port, memory(1024)).unwrap();
    assert_eq!((r.status, r.body), (404, b"none".to_vec()));
}

#[test]
fn リダイレクトは追わずそのステータスを返す() {
    let redirect = b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
    let (port, _rx) = serve_once(Some(redirect));
    let r = get(port, memory(1024)).unwrap();
    assert_eq!((r.status, r.body), (302, Vec::new()));
}

#[test]
fn メモリへ受ける応答は上限ちょうどなら受ける() {
    let (port, _rx) = serve_once(Some(http_response("200 OK", &[b'a'; 10])));
    let r = get(port, memory(10)).unwrap();
    assert_eq!((r.status, r.received_bytes), (200, 10));
}

#[test]
fn 本文が空の応答は空の本文で返す() {
    let (port, _rx) = serve_once(Some(http_response("200 OK", b"")));
    let r = get(port, memory(1024)).unwrap();
    assert_eq!((r.status, r.body, r.received_bytes), (200, Vec::new(), 0));
}

#[test]
fn ファイルへ受ける応答は本文をファイルへ書き_本文は空で返す() {
    let dir = Scratch::new("net_winhttp");
    let path = dir.join("package.bin");
    let (port, _rx) = serve_once(Some(http_response("200 OK", b"package-bytes")));
    let r = get(
        port,
        ResponseSink::File {
            path: path.clone(),
            max_bytes: 13,
        },
    )
    .unwrap();
    assert_eq!((r.status, r.body, r.received_bytes), (200, Vec::new(), 13));
    assert_eq!(std::fs::read(&path).unwrap(), b"package-bytes");
}

#[test]
fn ファイルへ受けるとき200以外はファイルを作らない() {
    let dir = Scratch::new("net_winhttp");
    let path = dir.join("package.bin");
    let (port, _rx) = serve_once(Some(http_response("404 Not Found", b"error page")));
    let r = get(
        port,
        ResponseSink::File {
            path: path.clone(),
            max_bytes: 1024,
        },
    )
    .unwrap();
    assert_eq!((r.status, r.body, r.received_bytes), (404, Vec::new(), 0));
    assert!(!path.exists());
}

#[test]
fn ファイルへ受けるデータが宣言より大きければ失敗する() {
    let dir = Scratch::new("net_winhttp");
    let path = dir.join("package.bin");
    let (port, _rx) = serve_once(Some(http_response("200 OK", &[b'a'; 100])));
    let e = get(
        port,
        ResponseSink::File {
            path,
            max_bytes: 10,
        },
    )
    .unwrap_err();
    assert_eq!(
        e,
        failed("テスト相手 から受け取るデータが宣言より大きくなりました（10 バイトを超えました）")
    );
}

#[test]
fn ファイルを作れなければ失敗する() {
    let dir = Scratch::new("net_winhttp");
    // 親フォルダーが無い
    let path = dir.join("missing").join("package.bin");
    let (port, _rx) = serve_once(Some(http_response("200 OK", b"x")));
    let e = get(
        port,
        ResponseSink::File {
            path,
            max_bytes: 10,
        },
    )
    .unwrap_err();
    assert!(
        matches!(&e, HttpError::Failed(m) if m.starts_with("ダウンロード先のファイルを作れませんでした")),
        "{e:?}"
    );
}

//! DevTools の確認（`/json/version` と DevToolsActivePort の照合）を、127.0.0.1 の偽 HTTP サーバーで確かめる。
//! Rust 版で足したテスト（C# 版は HttpClient を使っていた部分。Chrome は起動しない）。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread::JoinHandle;

use edictora::chrome::probe;

/// 1 回だけ応答する偽サーバー。受け取った要求の先頭行も返す
fn serve_once(status: &str, body: &str, chunked: bool) -> (u16, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let status = status.to_string();
    let body = body.replace("{PORT}", &port.to_string());
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).unwrap();
        let request = String::from_utf8_lossy(&buf[..n]).into_owned();
        let response = if chunked {
            let half = body.len() / 2;
            format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
                half,
                &body[..half],
                body.len() - half,
                &body[half..]
            )
        } else {
            format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };
        stream.write_all(response.as_bytes()).unwrap();
        request.lines().next().unwrap_or_default().to_string()
    });
    (port, handle)
}

const VERSION: &str = r#"{ "Browser": "Chrome/150", "webSocketDebuggerUrl": "ws://127.0.0.1:{PORT}/devtools/browser/abc-123" }"#;

#[test]
fn パスが一致すればブラウザのwebsocket_urlを返す() {
    let (port, server) = serve_once("200 OK", VERSION, false);
    let ws = probe(port, "/devtools/browser/abc-123\n");
    assert_eq!(
        ws,
        Some(format!("ws://127.0.0.1:{port}/devtools/browser/abc-123"))
    );
    assert_eq!(server.join().unwrap(), "GET /json/version HTTP/1.1");
}

#[test]
fn チャンク形式の応答も読める() {
    let (port, server) = serve_once("200 OK", VERSION, true);
    assert!(probe(port, "/devtools/browser/abc-123").is_some());
    server.join().unwrap();
}

#[test]
fn パスが違えば別のchromeとみなして接続しない() {
    let (port, server) = serve_once("200 OK", VERSION, false);
    assert_eq!(probe(port, "/devtools/browser/other"), None);
    server.join().unwrap();
}

#[test]
fn localhost以外やws以外の接続先は使わない() {
    let remote = r#"{ "webSocketDebuggerUrl": "ws://192.0.2.1:9222/devtools/browser/abc-123" }"#;
    let (port, server) = serve_once("200 OK", remote, false);
    assert_eq!(probe(port, "/devtools/browser/abc-123"), None);
    server.join().unwrap();

    let tls = r#"{ "webSocketDebuggerUrl": "wss://127.0.0.1:9222/devtools/browser/abc-123" }"#;
    let (port, server) = serve_once("200 OK", tls, false);
    assert_eq!(probe(port, "/devtools/browser/abc-123"), None);
    server.join().unwrap();
}

#[test]
fn localhostの名前でも同じパスなら使う() {
    let body = r#"{ "webSocketDebuggerUrl": "ws://localhost:9222/devtools/browser/abc-123" }"#;
    let (port, server) = serve_once("200 OK", body, false);
    assert_eq!(
        probe(port, "/devtools/browser/abc-123"),
        Some("ws://localhost:9222/devtools/browser/abc-123".to_string())
    );
    server.join().unwrap();
}

/// 本文が JSON として読めない・必要な項目が無い・URL として読めない応答は使わない
fn assert_unusable_body(body: &str) {
    let (port, server) = serve_once("200 OK", body, false);
    assert_eq!(probe(port, "/devtools/browser/abc-123"), None, "{body}");
    server.join().unwrap();
}

#[test]
fn json以外の本文はnone() {
    assert_unusable_body("<html>not json</html>");
}

#[test]
fn websocket_urlの項目が無ければnone() {
    assert_unusable_body(r#"{ "Browser": "Chrome/150" }"#);
}

#[test]
fn websocket_urlが文字列でなければnone() {
    assert_unusable_body(r#"{ "webSocketDebuggerUrl": 9222 }"#);
}

#[test]
fn websocket_urlがurlとして読めなければnone() {
    assert_unusable_body(r#"{ "webSocketDebuggerUrl": "not a url" }"#);
}

#[test]
fn 成功以外の応答はnone() {
    let (port, server) = serve_once("404 Not Found", VERSION, false);
    assert_eq!(probe(port, "/devtools/browser/abc-123"), None);
    server.join().unwrap();
}

// ───────── 生の応答（HTTP の読み方） ─────────

/// 受け取った要求を読み捨てて、`response` をそのまま 1 回返す偽サーバー。
/// 返した後は `release` に合図が来る（または送り手が落ちる）まで接続を閉じない
fn serve_raw(response: Vec<u8>) -> (u16, std::sync::mpsc::Sender<()>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf).unwrap();
        stream.write_all(&response).unwrap();
        let _ = wait.recv();
    });
    (port, release, handle)
}

fn json_response(extra_headers: &str, body: &[u8]) -> Vec<u8> {
    let mut r = format!("HTTP/1.1 200 OK\r\n{extra_headers}\r\n").into_bytes();
    r.extend_from_slice(body);
    r
}

#[test]
fn 本文の長さが分かれば相手が閉じなくても読み終えて返す() {
    let body = VERSION.replace("{PORT}", "9222");
    let (port, release, server) = serve_raw(json_response(
        &format!("Content-Length: {}\r\n", body.len()),
        body.as_bytes(),
    ));
    let started = std::time::Instant::now();
    let ws = probe(port, "/devtools/browser/abc-123");
    // 読み取りの期限（3 秒）まで待たずに返る
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    drop(release);
    server.join().unwrap();
    assert_eq!(
        ws,
        Some("ws://127.0.0.1:9222/devtools/browser/abc-123".to_string())
    );
}

#[test]
fn 宣言の長さを超えて届いた分は本文に含めない() {
    let body = VERSION.replace("{PORT}", "9222");
    let mut sent = body.clone().into_bytes();
    sent.extend_from_slice(b" trailing garbage");
    let (port, release, server) = serve_raw(json_response(
        &format!("Content-Length: {}\r\n", body.len()),
        &sent,
    ));
    let ws = probe(port, "/devtools/browser/abc-123");
    drop(release);
    server.join().unwrap();
    assert_eq!(
        ws,
        Some("ws://127.0.0.1:9222/devtools/browser/abc-123".to_string())
    );
}

#[test]
fn ヘッダー名と値の大文字小文字は区別しない() {
    let body = VERSION.replace("{PORT}", "9222");
    let chunked = format!("{:x}\r\n{body}\r\n0\r\n\r\n", body.len());
    let (port, release, server) = serve_raw(json_response(
        "transfer-encoding: Chunked\r\n",
        chunked.as_bytes(),
    ));
    drop(release);
    let ws = probe(port, "/devtools/browser/abc-123");
    server.join().unwrap();
    assert_eq!(
        ws,
        Some("ws://127.0.0.1:9222/devtools/browser/abc-123".to_string())
    );

    let (port, release, server) = serve_raw(json_response(
        &format!("CONTENT-LENGTH: {}\r\n", body.len()),
        body.as_bytes(),
    ));
    let started = std::time::Instant::now();
    let ws = probe(port, "/devtools/browser/abc-123");
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    drop(release);
    server.join().unwrap();
    assert_eq!(
        ws,
        Some("ws://127.0.0.1:9222/devtools/browser/abc-123".to_string())
    );
}

#[test]
fn 長さの宣言が無く閉じもしない大きな応答は1mibで読むのをやめる() {
    // 受け取った分はすでに有効な JSON（末尾は空白）。上限が無ければ読み取りの期限（3 秒）まで待つ
    let mut body = VERSION.replace("{PORT}", "9222").into_bytes();
    body.resize(1024 * 1024 + 4096, b' ');
    let (port, release, server) = serve_raw(json_response("", &body));
    let started = std::time::Instant::now();
    let ws = probe(port, "/devtools/browser/abc-123");
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    drop(release);
    server.join().unwrap();
    assert_eq!(
        ws,
        Some("ws://127.0.0.1:9222/devtools/browser/abc-123".to_string())
    );
}

#[test]
fn 壊れたチャンク形式はnone() {
    let (port, release, server) = serve_raw(json_response(
        "Transfer-Encoding: chunked\r\n",
        b"zz\r\nhello\r\n0\r\n\r\n",
    ));
    // 長さの宣言が無いので、相手が閉じるのを終わりとして読む
    drop(release);
    let ws = probe(port, "/devtools/browser/abc-123");
    server.join().unwrap();
    assert_eq!(ws, None);
}

#[test]
fn utf8として読めない本文はnone() {
    let (port, release, server) = serve_raw(json_response("Content-Length: 2\r\n", &[0xFF, 0xFE]));
    let ws = probe(port, "/devtools/browser/abc-123");
    drop(release);
    server.join().unwrap();
    assert_eq!(ws, None);
}

#[test]
fn 何も返さず閉じる相手はnone() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || drop(listener.accept().unwrap()));
    assert_eq!(probe(port, "/devtools/browser/abc-123"), None);
    server.join().unwrap();
}

#[test]
fn 誰も待ち受けていないポートはnone() {
    // 約 1 秒かかるのは、Windows の TCP が拒否された接続を数回やり直してから失敗を返すため（実測。
    // `probe` の期限は変わらない）。接続の失敗だけを確かめられるのはこのテストだけ
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    assert_eq!(probe(port, "/devtools/browser/abc-123"), None);
}

//! CDP クライアントの送受信を、127.0.0.1 に立てた偽の WebSocket サーバーで確かめる（Chrome は使わない）。
//! Rust 版で足したテスト（C# 版には無い）。
//! - 応答待ちの間にもイベントを受け取れる
//! - 分割して遅れて届く大きなメッセージを組み立てられる
//! - 切断時に応答待ちのコマンドが（時間切れを待たずに）失敗する
//! - 遷移中の beforeunload ダイアログは「留まる」を選んで中止する

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use edictora::Error;
use edictora::cancel::CancelToken;
use edictora::cdp::{CdpClient, CdpPage};
use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

/// 偽サーバーを立て、接続 1 本を `serve` に渡す
fn fake_server(
    serve: impl FnOnce(WebSocket<TcpStream>) + Send + 'static,
) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let ws = tungstenite::accept(stream).unwrap();
        serve(ws);
    });
    (
        format!("ws://127.0.0.1:{port}/devtools/browser/test"),
        handle,
    )
}

fn read_command(ws: &mut WebSocket<TcpStream>) -> Option<Value> {
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => return serde_json::from_str(t.as_str()).ok(),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => continue,
        }
    }
}

fn send_json(ws: &mut WebSocket<TcpStream>, v: Value) {
    ws.send(Message::text(v.to_string())).unwrap();
}

/// 相手が閉じるまで読み捨てる
fn drain(mut ws: WebSocket<TcpStream>) {
    while ws.read().is_ok() {}
}

#[test]
fn 応答待ちの間に届いたイベントを受け取れる() {
    let (url, server) = fake_server(|mut ws| {
        let cmd = read_command(&mut ws).unwrap();
        let id = cmd["id"].as_u64().unwrap();
        assert_eq!(cmd["method"], "Test.slow");
        assert_eq!(cmd["sessionId"], "S1");
        // 応答より先にイベントを送り、応答は少し遅らせる
        send_json(
            &mut ws,
            json!({ "method": "Page.loadEventFired", "params": { "timestamp": 1 }, "sessionId": "S1" }),
        );
        std::thread::sleep(Duration::from_millis(30));
        send_json(&mut ws, json!({ "id": id, "result": { "ok": true } }));
        // エラー応答も確かめる
        let cmd = read_command(&mut ws).unwrap();
        send_json(
            &mut ws,
            json!({ "id": cmd["id"], "error": { "code": -32000, "message": "だめです" } }),
        );
        drain(ws);
    });

    let client = CdpClient::connect(&url).unwrap();
    let sub = client.subscribe(|e| e.method == "Page.loadEventFired");
    let result = client
        .send("Test.slow", None, Some("S1"), Duration::from_secs(5))
        .unwrap();
    assert_eq!(result["ok"], true);
    // 応答を待っている間に届いたイベントが、購読に入っている
    let event = sub
        .recv(Duration::from_millis(10), None)
        .unwrap()
        .expect("イベント");
    assert_eq!(event.session_id.as_deref(), Some("S1"));

    let err = client.send("Test.fail", None, None, Duration::from_secs(5));
    assert_eq!(err, Err(Error::Cdp("だめです".to_string())));

    client.close();
    server.join().unwrap();
}

#[test]
fn 分割して遅れて届く大きなメッセージを組み立てられる() {
    let big = "あ".repeat(1_000_000); // 3 MB
    let expected = big.clone();
    let (url, server) = fake_server(move |mut ws| {
        let cmd = read_command(&mut ws).unwrap();
        let payload = json!({ "id": cmd["id"], "result": { "data": big } })
            .to_string()
            .into_bytes();
        // テキストフレーム（FIN・マスクなし・64 bit 長）を手で組み、少しずつ間をあけて書く
        let mut frame = vec![0x81u8, 127];
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        frame.extend_from_slice(&payload);
        let stream = ws.get_mut();
        for chunk in frame.chunks(256 * 1024) {
            stream.write_all(chunk).unwrap();
            stream.flush().unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
        drain(ws);
    });

    let client = CdpClient::connect(&url).unwrap();
    let result = client
        .send("Runtime.evaluate", None, None, Duration::from_secs(10))
        .unwrap();
    assert_eq!(result["data"].as_str().unwrap(), expected);
    client.close();
    server.join().unwrap();
}

#[test]
fn テキスト以外のフレームと壊れたjsonと対象外のメッセージは読み捨てて応答を待ち続ける() {
    let (url, server) = fake_server(|mut ws| {
        let cmd = read_command(&mut ws).unwrap();
        let id = cmd["id"].as_u64().unwrap();
        ws.send(Message::binary(vec![0xff, 0xfe])).unwrap();
        ws.send(Message::Pong(vec![1].into())).unwrap();
        ws.send(Message::text("これはjsonではない")).unwrap();
        // 誰も待っていない id の応答と、id も method も無い JSON
        send_json(&mut ws, json!({ "id": id + 1000, "result": {} }));
        send_json(&mut ws, json!({ "unrelated": true }));
        send_json(&mut ws, json!({ "id": id, "result": { "ok": 1 } }));
        drain(ws);
    });

    let client = CdpClient::connect(&url).unwrap();
    let result = client
        .send("Test.noise", None, None, Duration::from_secs(5))
        .unwrap();

    assert_eq!(result, json!({ "ok": 1 }));
    assert!(client.is_connected());
    client.close();
    server.join().unwrap();
}

#[test]
fn 複数のスレッドから同時に送っても応答は送った側へ返る() {
    let (url, server) = fake_server(|mut ws| {
        // 3 件そろってから、届いた順の逆で返す
        let mut commands = Vec::new();
        for _ in 0..3 {
            commands.push(read_command(&mut ws).unwrap());
        }
        for cmd in commands.iter().rev() {
            send_json(
                &mut ws,
                json!({ "id": cmd["id"], "result": { "echo": cmd["method"] } }),
            );
        }
        drain(ws);
    });

    let client = Arc::new(CdpClient::connect(&url).unwrap());
    let workers: Vec<_> = ["Test.a", "Test.b", "Test.c"]
        .into_iter()
        .map(|method| {
            let client = client.clone();
            std::thread::spawn(move || {
                client
                    .send(method, None, None, Duration::from_secs(5))
                    .unwrap()
            })
        })
        .collect();
    let results: Vec<Value> = workers.into_iter().map(|w| w.join().unwrap()).collect();

    assert_eq!(
        results,
        [
            json!({ "echo": "Test.a" }),
            json!({ "echo": "Test.b" }),
            json!({ "echo": "Test.c" }),
        ]
    );
    client.close();
    server.join().unwrap();
}

#[test]
fn 書き込みが詰まるほど大きなコマンドも欠けずに送る() {
    let big = "x".repeat(4_000_000);
    let expected = big.clone();
    let (url, server) = fake_server(move |mut ws| {
        // 受け手が読み始めるまで少し待ち、送信側の書き込みを詰まらせる
        std::thread::sleep(Duration::from_millis(100));
        let cmd = read_command(&mut ws).unwrap();
        let echoed = cmd["params"]["data"].as_str().unwrap().to_string();
        send_json(
            &mut ws,
            json!({ "id": cmd["id"], "result": { "same": echoed == expected } }),
        );
        drain(ws);
    });

    let client = CdpClient::connect(&url).unwrap();
    let result = client
        .send(
            "Test.big",
            Some(json!({ "data": big })),
            None,
            Duration::from_secs(20),
        )
        .unwrap();

    assert_eq!(result, json!({ "same": true }));
    client.close();
    server.join().unwrap();
}

#[test]
fn 切断された後の購読の受信は接続が閉じたエラー() {
    let (url, server) = fake_server(|ws| {
        let _ = ws.get_ref().shutdown(std::net::Shutdown::Both);
    });

    let client = CdpClient::connect(&url).unwrap();
    server.join().unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while client.is_connected() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let sub = client.subscribe(|_| true);

    let r = sub.recv(Duration::from_secs(1), None);

    assert!(matches!(r, Err(Error::Cdp(_))), "{r:?}");
}

#[test]
fn 切断されたら応答待ちのコマンドはすぐ失敗する() {
    let (url, server) = fake_server(|mut ws| {
        let _ = read_command(&mut ws);
        // Close フレームを送らずに TCP を切る
        let _ = ws.get_mut().shutdown(std::net::Shutdown::Both);
    });

    let client = CdpClient::connect(&url).unwrap();
    let started = Instant::now();
    let r = client.send("Browser.getVersion", None, None, Duration::from_secs(20));
    assert!(matches!(r, Err(Error::Cdp(_))), "{r:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "時間切れまで待ってしまった"
    );
    server.join().unwrap();

    // 切断後は新しいコマンドもすぐ失敗し、接続は切れた扱いになる
    let deadline = Instant::now() + Duration::from_secs(2);
    while client.is_connected() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!client.is_connected());
    assert!(matches!(
        client.send("Browser.getVersion", None, None, Duration::from_secs(1)),
        Err(Error::Cdp(_))
    ));
}

#[test]
fn 遷移中のbeforeunloadは留まるを選んで中止する() {
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let seen_server = seen.clone();
    let (url, server) = fake_server(move |mut ws| {
        while let Some(cmd) = read_command(&mut ws) {
            seen_server.lock().unwrap().push(cmd.clone());
            let id = cmd["id"].clone();
            match cmd["method"].as_str().unwrap() {
                "Page.navigate" => {
                    send_json(&mut ws, json!({ "id": id, "result": { "frameId": "F" } }));
                    send_json(
                        &mut ws,
                        json!({ "method": "Page.javascriptDialogOpening", "params": { "type": "beforeunload", "message": "" }, "sessionId": "S1" }),
                    );
                }
                _ => send_json(&mut ws, json!({ "id": id, "result": {} })),
            }
        }
    });

    let client = CdpClient::connect(&url).unwrap();
    let page = CdpPage::new(client.clone(), "S1".to_string(), "T1".to_string());
    let r = page.navigate("https://example.com/", &CancelToken::new());
    assert_eq!(
        r,
        Err(Error::Cdp(
            "未保存の変更があるため、ページの移動を中止しました".to_string()
        ))
    );
    client.close();
    server.join().unwrap();

    let seen = seen.lock().unwrap();
    let dialog = seen
        .iter()
        .find(|c| c["method"] == "Page.handleJavaScriptDialog")
        .expect("ダイアログへの応答");
    assert_eq!(dialog["params"]["accept"], false);
    assert_eq!(dialog["sessionId"], "S1");
}

#[test]
fn 遷移はload_event_firedを待って終わる() {
    let (url, server) = fake_server(move |mut ws| {
        while let Some(cmd) = read_command(&mut ws) {
            let id = cmd["id"].clone();
            send_json(&mut ws, json!({ "id": id, "result": {} }));
            if cmd["method"] == "Page.reload" {
                // 別セッションのイベントは無視されること
                send_json(
                    &mut ws,
                    json!({ "method": "Page.loadEventFired", "params": {}, "sessionId": "OTHER" }),
                );
                std::thread::sleep(Duration::from_millis(30));
                send_json(
                    &mut ws,
                    json!({ "method": "Page.loadEventFired", "params": {}, "sessionId": "S1" }),
                );
            }
        }
    });

    let client = CdpClient::connect(&url).unwrap();
    let page = CdpPage::new(client.clone(), "S1".to_string(), "T1".to_string());
    page.reload(&CancelToken::new()).unwrap();
    client.close();
    server.join().unwrap();
}

#[test]
fn 中断されたら応答待ちをやめる() {
    let (url, server) = fake_server(|mut ws| {
        // 応答を返さない
        let _ = read_command(&mut ws);
        drain(ws);
    });
    let client = CdpClient::connect(&url).unwrap();
    let cancel = CancelToken::new();
    let c2 = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        c2.cancel();
    });
    let started = Instant::now();
    let r = client.send_with_cancel(
        "Test.never",
        None,
        None,
        Duration::from_secs(20),
        Some(&cancel),
    );
    assert_eq!(r, Err(Error::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(5));
    client.close();
    server.join().unwrap();
}

#[test]
fn ファイル入力へファイルを選ぶ_パスはcdpの引数で渡し解放する() {
    // 式は returnByValue: false で評価して objectId を得て、DOM.setFileInputFiles へ渡し、終わったら解放する。
    // パスはページ内スクリプトに埋め込まれず、CDP の引数だけに入る
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let seen2 = seen.clone();
    let (url, server) = fake_server(move |mut ws| {
        while let Some(cmd) = read_command(&mut ws) {
            let id = cmd["id"].clone();
            let result = match cmd["method"].as_str().unwrap() {
                "Runtime.evaluate" => {
                    json!({ "result": { "type": "object", "objectId": "OBJ-1" } })
                }
                _ => json!({}),
            };
            seen2.lock().unwrap().push(cmd);
            send_json(&mut ws, json!({ "id": id, "result": result }));
        }
    });

    let client = CdpClient::connect(&url).unwrap();
    let page = CdpPage::new(client.clone(), "S1".to_string(), "T1".to_string());
    let path = std::path::PathBuf::from(r"D:\images\screenshot-01.png");
    page.set_file_input_files(
        "window.__edictora.element(\"fileInput\", 2)",
        std::slice::from_ref(&path),
        &CancelToken::new(),
    )
    .unwrap();
    client.close();
    server.join().unwrap();

    let seen = seen.lock().unwrap();
    let methods: Vec<&str> = seen.iter().map(|c| c["method"].as_str().unwrap()).collect();
    assert_eq!(
        methods,
        vec![
            "Runtime.evaluate",
            "DOM.setFileInputFiles",
            "Runtime.releaseObjectGroup"
        ]
    );
    assert_eq!(seen[0]["params"]["returnByValue"], false);
    assert!(
        !seen[0]["params"]["expression"]
            .as_str()
            .unwrap()
            .contains("screenshot-01")
    );
    assert_eq!(seen[1]["params"]["objectId"], "OBJ-1");
    assert_eq!(
        seen[1]["params"]["files"],
        json!([r"D:\images\screenshot-01.png"])
    );
    assert_eq!(seen[1]["sessionId"], "S1");
    assert_eq!(
        seen[2]["params"]["objectGroup"],
        seen[0]["params"]["objectGroup"]
    );
}

#[test]
fn ファイル入力の式が要素を返さなければ選ばずに失敗して解放する() {
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen2 = seen.clone();
    let (url, server) = fake_server(move |mut ws| {
        while let Some(cmd) = read_command(&mut ws) {
            let id = cmd["id"].clone();
            seen2
                .lock()
                .unwrap()
                .push(cmd["method"].as_str().unwrap().to_string());
            // objectId の無い結果（要素でなく値が返った）
            send_json(
                &mut ws,
                json!({ "id": id, "result": { "result": { "type": "undefined" } } }),
            );
        }
    });
    let client = CdpClient::connect(&url).unwrap();
    let page = CdpPage::new(client.clone(), "S1".to_string(), "T1".to_string());
    let r = page.set_file_input_files(
        "1",
        &[std::path::PathBuf::from("a.png")],
        &CancelToken::new(),
    );
    assert!(matches!(r, Err(Error::Cdp(_))), "{r:?}");
    client.close();
    server.join().unwrap();
    // DOM.setFileInputFiles は呼ばない
    assert_eq!(
        *seen.lock().unwrap(),
        vec!["Runtime.evaluate", "Runtime.releaseObjectGroup"]
    );
}

#[test]
fn ページ内で例外が出たらjavascriptエラーで選ばない() {
    let (url, server) = fake_server(|mut ws| {
        while let Some(cmd) = read_command(&mut ws) {
            let id = cmd["id"].clone();
            send_json(
                &mut ws,
                json!({ "id": id, "result": { "exceptionDetails": { "text": "Uncaught", "exception": { "description": "Error: EDICTORA_ELEMENT_GONE:fileInput" } } } }),
            );
        }
    });
    let client = CdpClient::connect(&url).unwrap();
    let page = CdpPage::new(client.clone(), "S1".to_string(), "T1".to_string());
    let r = page.set_file_input_files(
        "x",
        &[std::path::PathBuf::from("a.png")],
        &CancelToken::new(),
    );
    assert!(
        matches!(&r, Err(Error::JavaScript(m)) if m.contains("EDICTORA_ELEMENT_GONE")),
        "{r:?}"
    );
    client.close();
    server.join().unwrap();
}

#[test]
fn ホバーはマウス移動だけでクリックしない() {
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let seen2 = seen.clone();
    let (url, server) = fake_server(move |mut ws| {
        while let Some(cmd) = read_command(&mut ws) {
            let id = cmd["id"].clone();
            seen2.lock().unwrap().push(cmd);
            send_json(&mut ws, json!({ "id": id, "result": {} }));
        }
    });
    let client = CdpClient::connect(&url).unwrap();
    let page = CdpPage::new(client.clone(), "S1".to_string(), "T1".to_string());
    page.hover_at(10.0, 20.0, &CancelToken::new()).unwrap();
    client.close();
    server.join().unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0]["params"]["type"], "mouseMoved");
    assert_eq!(seen[0]["params"]["x"], 10.0);
}

// ───────── CdpClient: 接続 ─────────

#[test]
fn 解釈できないurlには接続しない() {
    let e = CdpClient::connect("not a url").err();
    assert_eq!(
        e,
        Some(Error::Cdp(
            "WebSocket の URL が正しくありません: not a url".to_string()
        ))
    );
}

#[test]
fn ws以外のurlには接続しない() {
    let e = CdpClient::connect("wss://127.0.0.1:1/devtools/browser/x").err();
    assert_eq!(
        e,
        Some(Error::Cdp(
            "ws:// 以外の接続先には接続しません: wss://127.0.0.1:1/devtools/browser/x".to_string()
        ))
    );
}

#[test]
fn websocketの握手に失敗すれば接続できない() {
    // 接続は受けるが、WebSocket の握手をせずに閉じる
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || drop(listener.accept().unwrap()));
    let e = CdpClient::connect(&format!("ws://127.0.0.1:{port}/devtools/browser/x")).err();
    server.join().unwrap();
    assert!(
        matches!(&e, Some(Error::Cdp(m)) if m.starts_with("CDP の WebSocket 接続に失敗しました")),
        "{e:?}"
    );
}

// ───────── CdpClient: コマンドの送受信 ─────────

/// 受け取ったコマンドのすべてに、`result` を返す偽サーバー
fn answer_all(result: Value) -> (String, JoinHandle<()>) {
    fake_server(move |mut ws| {
        while let Some(cmd) = read_command(&mut ws) {
            send_json(&mut ws, json!({ "id": cmd["id"], "result": result }));
        }
    })
}

#[test]
fn コマンドにparamsとsession_idを載せて送る() {
    let (seen_tx, seen_rx) = std::sync::mpsc::channel();
    let (url, server) = fake_server(move |mut ws| {
        let cmd = read_command(&mut ws).unwrap();
        seen_tx.send(cmd.clone()).unwrap();
        send_json(&mut ws, json!({ "id": cmd["id"], "result": {} }));
        drain(ws);
    });
    let client = CdpClient::connect(&url).unwrap();
    client
        .send(
            "Test.params",
            Some(json!({ "a": 1 })),
            Some("S9"),
            Duration::from_secs(5),
        )
        .unwrap();
    client.close();
    server.join().unwrap();
    assert_eq!(
        seen_rx.recv().unwrap(),
        json!({ "id": 1, "method": "Test.params", "params": { "a": 1 }, "sessionId": "S9" })
    );
}

#[test]
fn 応答にresultが無ければnullを返す() {
    let (url, server) = fake_server(|mut ws| {
        let cmd = read_command(&mut ws).unwrap();
        send_json(&mut ws, json!({ "id": cmd["id"] }));
        drain(ws);
    });
    let client = CdpClient::connect(&url).unwrap();
    let r = client.send("Test.empty", None, None, Duration::from_secs(5));
    assert_eq!(r, Ok(Value::Null));
    client.close();
    server.join().unwrap();
}

#[test]
fn エラー応答にmessageが無ければエラー全体を文にする() {
    let (url, server) = fake_server(|mut ws| {
        let cmd = read_command(&mut ws).unwrap();
        send_json(&mut ws, json!({ "id": cmd["id"], "error": { "code": -1 } }));
        drain(ws);
    });
    let client = CdpClient::connect(&url).unwrap();
    let r = client.send("Test.fail", None, None, Duration::from_secs(5));
    assert_eq!(r, Err(Error::Cdp(r#"{"code":-1}"#.to_string())));
    client.close();
    server.join().unwrap();
}

#[test]
fn 応答が時間内に届かなければtimeoutにする() {
    let (url, server) = fake_server(|mut ws| {
        let _ = read_command(&mut ws);
        drain(ws);
    });
    let client = CdpClient::connect(&url).unwrap();
    let r = client.send("Test.never", None, None, Duration::from_millis(100));
    assert_eq!(
        r,
        Err(Error::Timeout(
            "CDP コマンド Test.never の応答待ちがタイムアウトまたはキャンセルされました"
                .to_string()
        ))
    );
    client.close();
    server.join().unwrap();
}

#[test]
fn 解釈できないメッセージと未知のidの応答は無視して続ける() {
    let (url, server) = fake_server(|mut ws| {
        let cmd = read_command(&mut ws).unwrap();
        ws.send(Message::text("not json")).unwrap();
        send_json(&mut ws, json!({ "id": 999, "result": { "stray": true } }));
        send_json(
            &mut ws,
            json!({ "id": cmd["id"], "result": { "ok": true } }),
        );
        drain(ws);
    });
    let client = CdpClient::connect(&url).unwrap();
    let r = client.send("Test.noise", None, None, Duration::from_secs(5));
    assert_eq!(r, Ok(json!({ "ok": true })));
    client.close();
    server.join().unwrap();
}

#[test]
fn バイナリフレームで届いた応答も読める() {
    let (url, server) = fake_server(|mut ws| {
        let cmd = read_command(&mut ws).unwrap();
        let body = json!({ "id": cmd["id"], "result": { "ok": true } }).to_string();
        ws.send(Message::Binary(body.into_bytes().into())).unwrap();
        drain(ws);
    });
    let client = CdpClient::connect(&url).unwrap();
    let r = client.send("Test.binary", None, None, Duration::from_secs(5));
    assert_eq!(r, Ok(json!({ "ok": true })));
    client.close();
    server.join().unwrap();
}

#[test]
fn pingにはpongで返す() {
    let (pong_tx, pong_rx) = std::sync::mpsc::channel();
    let (url, server) = fake_server(move |mut ws| {
        ws.send(Message::Ping(b"x".as_slice().into())).unwrap();
        // コマンドは送られてこない。クライアントが自分で Pong を返すのを待つ
        loop {
            match ws.read() {
                Ok(Message::Pong(p)) => {
                    pong_tx.send(p.to_vec()).unwrap();
                    break;
                }
                Ok(_) => continue,
                Err(_) => return,
            }
        }
        drain(ws);
    });
    let client = CdpClient::connect(&url).unwrap();
    assert_eq!(
        pong_rx.recv_timeout(Duration::from_secs(5)),
        Ok(b"x".to_vec())
    );
    client.close();
    server.join().unwrap();
}

#[test]
fn 相手がcloseを送れば切断として応答待ちを失敗させる() {
    let (url, server) = fake_server(|mut ws| {
        let _ = read_command(&mut ws);
        ws.close(None).unwrap();
        drain(ws);
    });
    let client = CdpClient::connect(&url).unwrap();
    let r = client.send("Test.closing", None, None, Duration::from_secs(20));
    assert_eq!(r, Err(Error::Cdp("CDP 接続が閉じられました".to_string())));
    client.close();
    server.join().unwrap();
}

#[test]
fn closeは何度呼んでもよく_閉じた後のコマンドは失敗する() {
    let (url, server) = answer_all(json!({}));
    let client = CdpClient::connect(&url).unwrap();
    client.close();
    client.close();
    server.join().unwrap();
    let r = client.send("Test.after", None, None, Duration::from_secs(1));
    assert_eq!(r, Err(Error::Cdp("CDP 接続が閉じられました".to_string())));
    assert!(!client.is_connected());
}

// ───────── CdpClient: イベントの購読 ─────────

#[test]
fn 購読は条件に合うイベントだけを受け取り_無ければ時間切れでnone() {
    let (url, server) = fake_server(|mut ws| {
        let cmd = read_command(&mut ws).unwrap();
        send_json(
            &mut ws,
            json!({ "method": "Test.other", "params": {}, "sessionId": "S1" }),
        );
        send_json(
            &mut ws,
            json!({ "method": "Test.wanted", "params": { "n": 1 } }),
        );
        send_json(&mut ws, json!({ "id": cmd["id"], "result": {} }));
        drain(ws);
    });
    let client = CdpClient::connect(&url).unwrap();
    let sub = client.subscribe(|e| e.method == "Test.wanted");
    client
        .send("Test.go", None, None, Duration::from_secs(5))
        .unwrap();
    let first = sub.recv(Duration::from_secs(1), None);
    let second = sub.recv(Duration::from_millis(50), None);
    client.close();
    server.join().unwrap();
    assert_eq!(
        first,
        Ok(Some(edictora::cdp::CdpEvent {
            method: "Test.wanted".to_string(),
            params: json!({ "n": 1 }),
            session_id: None,
        }))
    );
    assert_eq!(second, Ok(None));
}

#[test]
fn 切断されたら購読の待ちは失敗する() {
    let (url, server) = fake_server(|mut ws| {
        let _ = read_command(&mut ws);
        let _ = ws.get_mut().shutdown(std::net::Shutdown::Both);
    });
    let client = CdpClient::connect(&url).unwrap();
    let sub = client.subscribe(|_| true);
    let _ = client.send("Test.drop", None, None, Duration::from_secs(5));
    server.join().unwrap();
    let r = sub.recv(Duration::from_secs(5), None);
    assert_eq!(r, Err(Error::Cdp("CDP 接続が閉じられました".to_string())));
}

#[test]
fn 購読の待ちは中断の合図で抜ける() {
    let (url, server) = answer_all(json!({}));
    let client = CdpClient::connect(&url).unwrap();
    let sub = client.subscribe(|_| true);
    let cancel = CancelToken::new();
    cancel.cancel();
    let r = sub.recv(Duration::from_secs(20), Some(&cancel));
    assert_eq!(r, Err(Error::Cancelled));
    client.close();
    server.join().unwrap();
}

//! MCP サーバー（`edictora mcp`）のテスト。偽の標準入出力で serve を動かす（`exchange`）。
//! `cli::args::parse` のテスト（値の位置のオプションが効かないことを含む）は `src/cli/args.rs` の `mod tests` にある。
//!
//! Chrome は開かない（開く関数は呼ばれたら panic）。設定ファイルは作業フォルダーの下だけを使う。
//! 守りたい契約:
//! - 画面表示・ログイン・プロファイル指定をツールから選べない（今回の --show-browser 騒ぎの再発防止）
//! - 書き込み（push / submit）は confirm: true が無ければ実行しない
//! - 標準出力は 1 行 1 メッセージの JSON-RPC だけ
//! - 検索で見つかるよう、説明に Chrome Web Store・store listing・description などの英語の語が入っている（AI が読む文言は英語に統一）

use edictora::amo_api::{AmoApiSetup, AmoEndpoints, AmoEnv};
use edictora::cancel::CancelToken;
use edictora::cws_api::{CwsApiSetup, CwsEndpoints, CwsEnv};
use edictora::dashboard::browser::{DashboardBrowser, DashboardBrowserOptions};
use edictora::mcp::{self, ArgumentError, build_cli_args, tool_definitions, tool_result_from_cli};
use serde_json::{Value, json};

mod common;
use common::{ITEM_A, test_paths, work_dir, write_png};

/// テスト用の架空のアイテム ID（a〜p の 32 文字）
const ITEM: &str = "abcdefghijklmnopabcdefghijklmnop";

/// Chrome を開いてはいけないテストで渡す関数（呼ばれたら失敗させる）
fn no_browser(_: &DashboardBrowserOptions, _: &CancelToken) -> edictora::Result<DashboardBrowser> {
    panic!("このテストでは Chrome を開いてはいけません");
}

/// 環境変数が 1 つも設定されていない API 設定（`edictora_api_*` は通信の前に誤りになる。接続先は使われない）
fn unconfigured_api() -> CwsApiSetup {
    CwsApiSetup {
        endpoints: CwsEndpoints::loopback(1),
        env: CwsEnv {
            client_id: None,
            client_secret: None,
            refresh_token: None,
            publisher_id: None,
        },
    }
}

/// 環境変数が設定されていない AMO 設定（`edictora_amo_*` は通信の前に誤りになる。接続先は使われない）
fn unconfigured_amo() -> AmoApiSetup {
    AmoApiSetup {
        endpoints: AmoEndpoints::loopback(1),
        env: AmoEnv {
            jwt_issuer: None,
            jwt_secret: None,
        },
    }
}

/// 入力の文字列をそのまま送り、返ってきた出力の各行を JSON として返す
fn exchange_text(dir_name: &str, input: String) -> Vec<Value> {
    let dir = work_dir(dir_name);
    let mut output = Vec::new();
    mcp::serve(
        std::io::Cursor::new(input),
        &mut output,
        test_paths(&dir),
        &no_browser,
        &unconfigured_api(),
        &unconfigured_amo(),
    );
    let text = String::from_utf8(output).expect("UTF-8");
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|_| panic!("JSON でない行: {l}")))
        .collect()
}

/// メッセージを 1 行ずつ送り、返ってきた行を JSON として返す
fn exchange(dir_name: &str, messages: &[Value]) -> Vec<Value> {
    exchange_text(
        dir_name,
        messages.iter().map(|m| format!("{m}\n")).collect(),
    )
}

fn request(id: i64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

fn call(id: i64, name: &str, arguments: Value) -> Value {
    request(
        id,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
}

fn by_id(replies: &[Value], id: i64) -> &Value {
    replies
        .iter()
        .find(|r| r["id"] == json!(id))
        .unwrap_or_else(|| panic!("id {id} の応答がありません: {replies:?}"))
}

fn text_of(result: &Value) -> String {
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// 1 件のツール呼び出しを送り、その結果（`result`）を返す
fn call_once(dir_name: &str, name: &str, arguments: Value) -> Value {
    let replies = exchange(dir_name, &[call(1, name, arguments)]);
    by_id(&replies, 1)["result"].clone()
}

fn tool(name: &str) -> Value {
    tool_definitions()
        .into_iter()
        .find(|t| t["name"] == name)
        .unwrap_or_else(|| panic!("ツール {name} がありません"))
}

/// ツールの入力スキーマの引数名（宣言順ではなく名前順）
fn property_names(name: &str) -> Vec<String> {
    tool(name)["inputSchema"]["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect()
}

mod initialize {
    use super::*;

    fn initialize_with(dir: &str, params: Value) -> Value {
        let replies = exchange(dir, &[request(1, "initialize", params)]);
        by_id(&replies, 1)["result"].clone()
    }

    #[test]
    fn 求められた版に対応していればその版を返す() {
        let result = initialize_with(
            "mcp-initialize-known",
            json!({ "protocolVersion": "2025-03-26", "capabilities": {} }),
        );

        assert_eq!(result["protocolVersion"], "2025-03-26");
    }

    #[test]
    fn 知らない版なら最新の版を返す() {
        let result = initialize_with(
            "mcp-initialize-unknown",
            json!({ "protocolVersion": "1999-01-01" }),
        );

        assert_eq!(
            result["protocolVersion"],
            mcp::SUPPORTED_PROTOCOL_VERSIONS[0]
        );
    }

    #[test]
    fn 版が無ければ最新の版を返す() {
        let result = initialize_with("mcp-initialize-no-version", json!({}));

        assert_eq!(
            result["protocolVersion"],
            mcp::SUPPORTED_PROTOCOL_VERSIONS[0]
        );
    }

    #[test]
    fn サーバー名とツール機能を返す() {
        let result = initialize_with("mcp-initialize-info", json!({}));

        assert_eq!(
            (&result["serverInfo"]["name"], &result["capabilities"]),
            (
                &json!("edictora"),
                &json!({ "tools": { "listChanged": false } })
            )
        );
    }

    #[test]
    fn 使い方の案内にストアの名前とログインの手順を含む() {
        let result = initialize_with("mcp-initialize-instructions", json!({}));

        let instructions = result["instructions"].as_str().unwrap();
        assert!(
            instructions.contains("Chrome Web Store") && instructions.contains("edictora login"),
            "{instructions}"
        );
    }

    #[test]
    fn 通知には応答せずpingには空の結果を返す() {
        let replies = exchange(
            "mcp-initialize-notification",
            &[
                json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
                request(2, "ping", json!({})),
            ],
        );

        assert_eq!(
            replies,
            vec![json!({ "jsonrpc": "2.0", "id": 2, "result": {} })]
        );
    }
}

mod tools_list {
    use super::*;

    fn tools() -> Vec<Value> {
        let replies = exchange("mcp-tools-list", &[request(1, "tools/list", json!({}))]);
        by_id(&replies, 1)["result"]["tools"]
            .as_array()
            .unwrap()
            .clone()
    }

    #[test]
    fn ツールは18個で順序が決まっている() {
        let names: Vec<String> = tools()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();

        // 掲載情報の 5 つの後ろに、Chrome Web Store API の 10 個、Firefox add-ons（AMO）の 3 個が並ぶ
        assert_eq!(
            names,
            [
                "edictora_list_items",
                "edictora_diff",
                "edictora_pull",
                "edictora_push",
                "edictora_submit",
                "edictora_api_status",
                "edictora_api_upload",
                "edictora_api_publish",
                "edictora_api_upload_and_publish",
                "edictora_api_cancel_submission",
                "edictora_api_deploy_percentage",
                "edictora_api_rollback",
                "edictora_api_reviews",
                "edictora_api_rating_summary",
                "edictora_api_metrics",
                "edictora_amo_pull",
                "edictora_amo_diff",
                "edictora_amo_push"
            ]
        );
    }

    #[test]
    fn 応答のツール定義は関数の戻り値と同じ() {
        assert_eq!(tools(), tool_definitions());
    }

    #[test]
    fn 全ツールが未知の引数を許さない() {
        let open: Vec<Value> = tool_definitions()
            .iter()
            .filter(|t| t["inputSchema"]["additionalProperties"] != false)
            .map(|t| t["name"].clone())
            .collect();

        assert_eq!(open, Vec::<Value>::new());
    }

    #[test]
    fn 画面表示やプロファイルを選べる引数を持たない() {
        let forbidden = ["show_browser", "showBrowser", "profile", "chrome", "login"];
        let found: Vec<String> = tool_definitions()
            .iter()
            .flat_map(|t| {
                let name = t["name"].as_str().unwrap().to_string();
                t["inputSchema"]["properties"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .filter(|k| forbidden.contains(&k.as_str()))
                    .map(|k| format!("{name}.{k}"))
                    .collect::<Vec<_>>()
            })
            .collect();

        assert_eq!(found, Vec::<String>::new());
    }

    #[test]
    fn ログインと更新はツールにしない() {
        let names: Vec<String> = tool_definitions()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .filter(|n| n.contains("login") || n.contains("update"))
            .collect();

        assert_eq!(names, Vec::<String>::new());
    }

    #[test]
    fn 書き込みのツールは破壊的と示す() {
        for name in ["edictora_push", "edictora_submit"] {
            let t = tool(name);

            assert_eq!(
                (
                    t["annotations"]["readOnlyHint"].as_bool(),
                    t["annotations"]["destructiveHint"].as_bool()
                ),
                (Some(false), Some(true)),
                "{name}"
            );
        }
    }

    #[test]
    fn 読み出しのツールは読み取り専用と示す() {
        for name in ["edictora_list_items", "edictora_diff", "edictora_pull"] {
            let t = tool(name);

            assert_eq!(
                (
                    t["annotations"]["readOnlyHint"].as_bool(),
                    t["annotations"]["destructiveHint"].as_bool()
                ),
                (Some(true), Some(false)),
                "{name}"
            );
        }
    }

    #[test]
    fn 説明に検索で見つかる語を含める() {
        // 2026-11-15、AI が Edictora に気付かず、期限切れの CWS メタデータ API を探していた。
        // 「chrome web store listing description」などで引っかかるようにする
        // 対象は掲載情報の 5 ツール（edictora_api_* は Chrome Web Store API のツールで、別のテストが見る）
        let missing: Vec<String> = tool_definitions()
            .iter()
            .filter(|t| !t["name"].as_str().unwrap().starts_with("edictora_api_"))
            .filter(|t| !t["name"].as_str().unwrap().starts_with("edictora_amo_"))
            .filter(|t| {
                let d = t["description"].as_str().unwrap();
                !(d.contains("Chrome Web Store")
                    && d.contains("store listing")
                    && d.contains("description"))
            })
            .map(|t| t["name"].to_string())
            .collect();

        assert_eq!(missing, Vec::<String>::new());
    }

    #[test]
    fn 説明は英語だけで日本語を混ぜない() {
        let non_ascii: Vec<String> = tool_definitions()
            .iter()
            .filter(|t| !t["description"].as_str().unwrap().is_ascii())
            .map(|t| t["name"].to_string())
            .collect();

        assert_eq!(non_ascii, Vec::<String>::new());
    }

    #[test]
    fn 比較のツールの説明は掲載情報の比較と分かる() {
        let d = tool("edictora_diff")["description"]
            .as_str()
            .unwrap()
            .to_string();

        assert!(d.contains("listing") && d.contains("description"), "{d}");
    }

    #[test]
    fn 読み出しと比較と書き込みはonlyとimage_scopeを持つ() {
        let missing: Vec<&str> = ["edictora_diff", "edictora_pull", "edictora_push"]
            .into_iter()
            .filter(|name| {
                let p = property_names(name);
                !(p.contains(&"only".to_string()) && p.contains(&"imageScope".to_string()))
            })
            .collect();

        assert_eq!(missing, Vec::<&str>::new());
    }

    #[test]
    fn 審査送信はonlyもimage_scopeも持たない() {
        assert_eq!(property_names("edictora_submit"), ["confirm", "item"]);
    }

    #[test]
    fn onlyの列挙はテキストと画像とプライバシー() {
        let diff = tool("edictora_diff");
        let values: Vec<&str> = diff["inputSchema"]["properties"]["only"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();

        assert_eq!(values, ["text", "images", "privacy"]);
    }
}

mod tools_call {
    use super::*;

    #[test]
    fn スキーマに無い引数はエラーにしてchromeを開かない() {
        let result = call_once(
            "mcp-unknown-arg",
            "edictora_diff",
            json!({ "show_browser": true }),
        );

        assert_eq!(
            (&result["isError"], text_of(&result).as_str()),
            (
                &json!(true),
                "Argument show_browser is not allowed (allowed: items, locales, only, imageScope). Showing the browser, signing in, and choosing a profile are not available from this tool"
            )
        );
    }

    #[test]
    fn 設定が無ければ終了コード2でchromeを開かない() {
        let result = call_once("mcp-no-config", "edictora_diff", json!({ "items": [ITEM] }));

        let text = text_of(&result);
        assert!(
            result["isError"] == true
                && text.starts_with(
                    "Exit code: 2 (invalid arguments, config or environment variables (Chrome was not opened and nothing was sent))"
                )
                && !text.contains("panicked"),
            "{result}"
        );
    }

    #[test]
    fn submitは確認の指定が無ければ実行しない() {
        let result = call_once(
            "mcp-submit-no-confirm",
            "edictora_submit",
            json!({ "item": ITEM }),
        );

        assert_eq!(
            (&result["isError"], text_of(&result).as_str()),
            (
                &json!(true),
                "Submitting for review requires confirm: true (set it only after the user approves)"
            )
        );
    }

    #[test]
    fn submitは確認がfalseなら実行しない() {
        let result = call_once(
            "mcp-submit-confirm-false",
            "edictora_submit",
            json!({ "item": ITEM, "confirm": false }),
        );

        assert_eq!(result["isError"], true);
    }

    #[test]
    fn list_itemsは設定が無ければ場所を案内する() {
        let result = call_once("mcp-list-no-config", "edictora_list_items", json!({}));

        let text = text_of(&result);
        assert!(
            result["isError"] == true
                && text.starts_with("Could not read the config file: ")
                && text.contains("\nConfig file location: ")
                && text.contains("config.json"),
            "{result}"
        );
    }

    #[test]
    fn 想定外のpanicは内部エラーとして返し次の呼び出しを受ける() {
        // 設定は正しいので Chrome を開く関数まで進み、そこで panic する（作業スレッドが止まらないことを、次の呼び出しで確かめる）
        let dir = work_dir("mcp-panic");
        let paths = test_paths(&dir);
        std::fs::create_dir_all(paths.default_config_path().parent().unwrap()).unwrap();
        std::fs::write(
            paths.default_config_path(),
            format!(
                r#"{{ "items": [ {{ "itemId": "{ITEM_A}", "locales": {{ "ja": {{ "homepageUrl": "https://example.com/" }} }} }} ] }}"#
            ),
        )
        .unwrap();

        let replies = exchange(
            "mcp-panic",
            &[
                call(1, "edictora_diff", json!({})),
                call(2, "edictora_list_items", json!({})),
            ],
        );

        assert_eq!(
            (
                by_id(&replies, 1)["result"]["isError"].clone(),
                text_of(&by_id(&replies, 1)["result"]),
                by_id(&replies, 2)["result"]["isError"].clone()
            ),
            (
                json!(true),
                "Could not run because of an internal error (see the logs: %LOCALAPPDATA%\\Edictora.Data\\logs)"
                    .to_string(),
                json!(false)
            )
        );
    }
}

mod json_rpc {
    use super::*;

    #[test]
    fn 未知のツールは引数の誤りとして返す() {
        let replies = exchange("mcp-unknown-tool", &[call(1, "edictora_login", json!({}))]);

        assert_eq!(
            by_id(&replies, 1)["error"],
            json!({ "code": -32602, "message": "Unknown tool: edictora_login" })
        );
    }

    #[test]
    fn 未知のメソッドは見つからないとして返す() {
        let replies = exchange(
            "mcp-unknown-method",
            &[request(2, "resources/list", json!({}))],
        );

        assert_eq!(
            by_id(&replies, 2)["error"],
            json!({ "code": -32601, "message": "Unknown method: resources/list" })
        );
    }

    #[test]
    fn 読めない行は読み取り失敗としてidなしで返す() {
        let replies = exchange_text("mcp-bad-json", "これは JSON ではない\n".to_string());

        assert_eq!(
            replies,
            vec![json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": "Cannot parse as JSON" }
            })]
        );
    }

    #[test]
    fn 名前の無い呼び出しは名前が空の未知のツールとして返す() {
        let replies = exchange(
            "mcp-no-tool-name",
            &[request(1, "tools/call", json!({ "arguments": {} }))],
        );

        assert_eq!(
            by_id(&replies, 1)["error"],
            json!({ "code": -32602, "message": "Unknown tool: " })
        );
    }

    #[test]
    fn 引数の無い呼び出しは引数nullとして扱う() {
        let replies = exchange(
            "mcp-no-arguments",
            &[request(
                1,
                "tools/call",
                json!({ "name": "edictora_list_items" }),
            )],
        );

        assert_eq!(by_id(&replies, 1)["result"]["isError"], json!(true));
    }

    #[test]
    fn 取り消しの通知は何も返さず_知らない呼び出しの取り消しは無視する() {
        let replies = exchange_text(
            "mcp-cancel-unknown",
            format!(
                "{}\n{}\n{}\n",
                json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 99 } }),
                json!({ "jsonrpc": "2.0", "method": "notifications/cancelled" }),
                request(1, "ping", json!({})),
            ),
        );

        assert_eq!(
            replies,
            vec![json!({ "jsonrpc": "2.0", "id": 1, "result": {} })]
        );
    }

    #[test]
    fn 実行中の呼び出しは取り消しで中断し_待っている呼び出しは始めずに返す() {
        // 設定は正しいので Chrome を開く関数まで進む。偽の関数は取り消されるまで待つ（上限つき）
        let dir = work_dir("mcp-cancel-running");
        let paths = test_paths(&dir);
        std::fs::create_dir_all(paths.default_config_path().parent().unwrap()).unwrap();
        std::fs::write(
            paths.default_config_path(),
            format!(
                r#"{{ "items": [ {{ "itemId": "{ITEM_A}", "locales": {{ "ja": {{ "homepageUrl": "https://example.com/" }} }} }} ] }}"#
            ),
        )
        .unwrap();
        let waiting_opener =
            |_: &edictora::dashboard::browser::DashboardBrowserOptions,
             cancel: &CancelToken|
             -> edictora::Result<edictora::dashboard::browser::DashboardBrowser> {
                for _ in 0..2000 {
                    if cancel.is_cancelled() {
                        return Err(edictora::Error::Cancelled);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(edictora::Error::Dashboard(
                    "取り消しが届きませんでした".to_string(),
                ))
            };
        // 1 番を実行中に、2 番（待ち）と 1 番を順に取り消す
        let input = format!(
            "{}\n{}\n{}\n{}\n",
            call(1, "edictora_diff", json!({})),
            call(2, "edictora_pull", json!({})),
            json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 2 } }),
            json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 1 } }),
        );
        let mut output = Vec::new();

        mcp::serve(
            std::io::Cursor::new(input),
            &mut output,
            paths,
            &waiting_opener,
            &unconfigured_api(),
            &unconfigured_amo(),
        );

        let replies: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            (
                text_of(&by_id(&replies, 1)["result"]).starts_with("Exit code: 130 (cancelled)"),
                text_of(&by_id(&replies, 2)["result"]),
                by_id(&replies, 2)["result"]["isError"].clone(),
            ),
            (
                true,
                "Exit code: 130 (cancelled)\n\n--- Progress and errors ---\nCancelled before it started.\n"
                    .to_string(),
                json!(true)
            )
        );
    }

    #[test]
    fn 配列は1件ずつ送るよう求めて返す() {
        let replies = exchange_text("mcp-batch", "[]\n".to_string());

        assert_eq!(
            replies,
            vec![json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32600, "message": "Send one request object at a time" }
            })]
        );
    }

    #[test]
    fn 空行は読み飛ばす() {
        let replies = exchange_text(
            "mcp-blank-line",
            format!("\n   \n{}\n", request(7, "ping", json!({}))),
        );

        assert_eq!(
            replies,
            vec![json!({ "jsonrpc": "2.0", "id": 7, "result": {} })]
        );
    }

    #[test]
    fn メソッドの無いメッセージは応答として捨てる() {
        let replies = exchange_text(
            "mcp-response-ignored",
            format!("{}\n", json!({ "jsonrpc": "2.0", "id": 1, "result": {} })),
        );

        assert_eq!(replies, Vec::<Value>::new());
    }

    #[test]
    fn idは文字列でもそのまま返す() {
        let replies = exchange_text(
            "mcp-string-id",
            format!(
                "{}\n",
                json!({ "jsonrpc": "2.0", "id": "abc", "method": "ping" })
            ),
        );

        assert_eq!(
            replies,
            vec![json!({ "jsonrpc": "2.0", "id": "abc", "result": {} })]
        );
    }
}

mod build_cli_args {
    use super::*;

    fn args(name: &str, v: Value) -> Option<Vec<String>> {
        build_cli_args(name, &v).unwrap()
    }

    fn error(name: &str, v: Value) -> String {
        build_cli_args(name, &v).unwrap_err().0
    }

    // ───── CLI の引数になるもの ─────

    #[test]
    fn list_itemsはcliを通さない() {
        assert_eq!(args("edictora_list_items", Value::Null), None);
    }

    #[test]
    fn 引数がnullでも読める() {
        assert_eq!(args("edictora_diff", Value::Null).unwrap(), ["diff"]);
    }

    #[test]
    fn pullは引数なしでそのまま() {
        assert_eq!(args("edictora_pull", json!({})).unwrap(), ["pull"]);
    }

    #[test]
    fn diffはアイテムとロケールを並べロケールの下線をハイフンに直す() {
        assert_eq!(
            args(
                "edictora_diff",
                json!({ "items": [ITEM], "locales": ["ja", "pt_BR"] })
            )
            .unwrap(),
            [
                "diff", "--item", ITEM, "--locale", "ja", "--locale", "pt-BR"
            ]
        );
    }

    #[test]
    fn アイテムは前後の空白を除く() {
        assert_eq!(
            args("edictora_diff", json!({ "items": [format!(" {ITEM} ")] })).unwrap(),
            ["diff", "--item", ITEM]
        );
    }

    #[test]
    fn pushは確認が無ければyesを付けない() {
        assert_eq!(
            args("edictora_push", json!({ "items": [ITEM] })).unwrap(),
            ["push", "--item", ITEM]
        );
    }

    #[test]
    fn pushは確認がnullなら確認なしとして扱う() {
        assert_eq!(
            args("edictora_push", json!({ "confirm": null })).unwrap(),
            ["push"]
        );
    }

    #[test]
    fn pushは確認がtrueならyesを付ける() {
        assert_eq!(
            args("edictora_push", json!({ "items": [ITEM], "confirm": true })).unwrap(),
            ["push", "--item", ITEM, "--yes"]
        );
    }

    #[test]
    fn pushの引数の並びはアイテム_ロケール_対象_画像の範囲_yes() {
        assert_eq!(
            args(
                "edictora_push",
                json!({ "confirm": true, "imageScope": "localized", "only": "images", "locales": ["ja"], "items": [ITEM] })
            )
            .unwrap(),
            [
                "push",
                "--item",
                ITEM,
                "--locale",
                "ja",
                "--only",
                "images",
                "--image-scope",
                "localized",
                "--yes"
            ]
        );
    }

    #[test]
    fn submitはアイテムと確認がそろえばyesつきにする() {
        assert_eq!(
            args("edictora_submit", json!({ "item": ITEM, "confirm": true })).unwrap(),
            ["submit", "--item", ITEM, "--yes"]
        );
    }

    #[test]
    fn onlyとimage_scopeを渡す() {
        assert_eq!(
            args(
                "edictora_diff",
                json!({ "only": "images", "imageScope": "global" })
            )
            .unwrap(),
            ["diff", "--only", "images", "--image-scope", "global"]
        );
    }

    #[test]
    fn only_text() {
        assert_eq!(
            args("edictora_pull", json!({ "only": "text" })).unwrap(),
            ["pull", "--only", "text"]
        );
    }

    #[test]
    fn only_privacy() {
        assert_eq!(
            args("edictora_diff", json!({ "only": "privacy" })).unwrap(),
            ["diff", "--only", "privacy"]
        );
    }

    #[test]
    fn onlyは前後の空白を除いて渡す() {
        assert_eq!(
            args("edictora_diff", json!({ "only": " images " })).unwrap(),
            ["diff", "--only", "images"]
        );
    }

    #[test]
    fn onlyがnullなら渡さない() {
        assert_eq!(
            args("edictora_diff", json!({ "only": null })).unwrap(),
            ["diff"]
        );
    }

    #[test]
    fn 各引数がnullなら渡さない() {
        assert_eq!(
            args(
                "edictora_push",
                json!({ "items": null, "locales": null, "only": null, "imageScope": null, "confirm": null })
            )
            .unwrap(),
            ["push"]
        );
    }

    #[test]
    fn image_scopeは前後の空白を除いて渡す() {
        assert_eq!(
            args("edictora_pull", json!({ "imageScope": " all " })).unwrap(),
            ["pull", "--image-scope", "all"]
        );
    }

    #[test]
    fn submitのアイテムは前後の空白を除く() {
        assert_eq!(
            args(
                "edictora_submit",
                json!({ "item": format!(" {ITEM} "), "confirm": true })
            )
            .unwrap(),
            ["submit", "--item", ITEM, "--yes"]
        );
    }

    #[test]
    fn submitの確認が真偽値でない() {
        assert_eq!(
            error("edictora_submit", json!({ "item": ITEM, "confirm": "yes" })),
            "confirm must be true or false"
        );
    }

    #[test]
    fn ロケールの要素が文字列でない() {
        assert_eq!(
            error("edictora_pull", json!({ "locales": [1] })),
            "locales must be an array of strings"
        );
    }

    #[test]
    fn image_scopeが文字列でない() {
        assert_eq!(
            error("edictora_diff", json!({ "imageScope": true })),
            "imageScope must be one of: all, global, localized"
        );
    }

    // ───── 誤り ─────

    #[test]
    fn 引数がオブジェクトでない() {
        assert_eq!(
            error("edictora_diff", json!([])),
            "arguments must be an object"
        );
    }

    #[test]
    fn 未知のツール() {
        assert_eq!(
            error("edictora_login", json!({})),
            "Unknown tool: edictora_login"
        );
    }

    #[test]
    fn list_itemsは引数を取らない() {
        assert!(
            error("edictora_list_items", json!({ "items": [] }))
                .starts_with("Argument items is not allowed (allowed: none). "),
        );
    }

    #[test]
    fn 比較に確認は渡せない() {
        assert!(
            error("edictora_diff", json!({ "confirm": true })).starts_with(
                "Argument confirm is not allowed (allowed: items, locales, only, imageScope). "
            ),
        );
    }

    #[test]
    fn アイテムが配列でない() {
        assert_eq!(
            error("edictora_diff", json!({ "items": ITEM })),
            "items must be an array of strings"
        );
    }

    #[test]
    fn アイテムの要素が文字列でない() {
        assert_eq!(
            error("edictora_diff", json!({ "items": [1] })),
            "items must be an array of strings"
        );
    }

    #[test]
    fn ロケールが配列でない() {
        assert_eq!(
            error("edictora_diff", json!({ "locales": "ja" })),
            "locales must be an array of strings"
        );
    }

    #[test]
    fn 確認が真偽値でない() {
        assert_eq!(
            error("edictora_push", json!({ "confirm": "yes" })),
            "confirm must be true or false"
        );
    }

    #[test]
    fn アイテムにオプションを紛れ込ませられない() {
        assert_eq!(
            error("edictora_diff", json!({ "items": ["--show-browser"] })),
            "Item IDs must be 32-character CWS item IDs (lowercase a-p): --show-browser"
        );
    }

    #[test]
    fn 短いアイテム() {
        assert_eq!(
            error("edictora_push", json!({ "items": ["abc"] })),
            "Item IDs must be 32-character CWS item IDs (lowercase a-p): abc"
        );
    }

    #[test]
    fn ロケールにオプションを紛れ込ませられない() {
        assert_eq!(
            error(
                "edictora_push",
                json!({ "items": [ITEM], "locales": ["--yes"] })
            ),
            "Locales must look like ja, en, or pt-BR: --yes"
        );
    }

    #[test]
    fn submitのアイテムにオプションを紛れ込ませられない() {
        assert_eq!(
            error(
                "edictora_submit",
                json!({ "item": "--show-browser", "confirm": true })
            ),
            "Item IDs must be 32-character CWS item IDs (lowercase a-p): --show-browser"
        );
    }

    #[test]
    fn submitにアイテムが無い() {
        assert_eq!(
            error("edictora_submit", json!({ "confirm": true })),
            "Specify exactly one item ID to submit for review in item"
        );
    }

    #[test]
    fn submitのアイテムが空白だけ() {
        assert_eq!(
            error("edictora_submit", json!({ "item": "  ", "confirm": true })),
            "Specify exactly one item ID to submit for review in item"
        );
    }

    #[test]
    fn submitのアイテムが文字列でない() {
        assert_eq!(
            error(
                "edictora_submit",
                json!({ "item": [ITEM], "confirm": true })
            ),
            "Specify exactly one item ID to submit for review in item"
        );
    }

    #[test]
    fn submitに確認が無い() {
        assert_eq!(
            error("edictora_submit", json!({ "item": ITEM })),
            "Submitting for review requires confirm: true (set it only after the user approves)"
        );
    }

    #[test]
    fn submitにonlyは渡せない() {
        assert!(
            error(
                "edictora_submit",
                json!({ "item": ITEM, "confirm": true, "only": "images" })
            )
            .starts_with("Argument only is not allowed (allowed: item, confirm). "),
        );
    }

    #[test]
    fn onlyにオプションを紛れ込ませられない() {
        assert_eq!(
            error("edictora_diff", json!({ "only": "--yes" })),
            "only must be one of: text, images, privacy"
        );
    }

    #[test]
    fn onlyに列挙の外の値() {
        assert_eq!(
            error("edictora_diff", json!({ "only": "permissions" })),
            "only must be one of: text, images, privacy"
        );
    }

    #[test]
    fn onlyが文字列でない() {
        assert_eq!(
            error("edictora_push", json!({ "only": 1 })),
            "only must be one of: text, images, privacy"
        );
    }

    #[test]
    fn image_scopeにオプションを紛れ込ませられない() {
        assert_eq!(
            error("edictora_push", json!({ "imageScope": "all --yes" })),
            "imageScope must be one of: all, global, localized"
        );
    }

    #[test]
    fn 引数の誤りはargument_error型で返る() {
        assert_eq!(
            build_cli_args("edictora_diff", &json!([])),
            Err(ArgumentError("arguments must be an object".to_string()))
        );
    }
}

mod tool_result_from_cli {
    use super::*;

    #[test]
    fn 成功は出力だけを結果の節に入れる() {
        let result = tool_result_from_cli(0, "ok\n", "");

        assert_eq!(
            (&result["isError"], text_of(&result).as_str()),
            (
                &json!(false),
                "Exit code: 0 (success)\n\n--- Result ---\nok\n"
            )
        );
    }

    #[test]
    fn 差分ありは失敗にしない() {
        let result = tool_result_from_cli(3, "[ja] 差分あり\n", "読み出しています…\n");

        assert_eq!(
            (&result["isError"], text_of(&result).as_str()),
            (
                &json!(false),
                "Exit code: 3 (differences found (not a failure))\n\n--- Result ---\n[ja] 差分あり\n\n--- Progress and errors ---\n読み出しています…\n"
            )
        );
    }

    #[test]
    fn 出力が空なら節を作らない() {
        let result = tool_result_from_cli(0, "", "");

        assert_eq!(text_of(&result), "Exit code: 0 (success)\n");
    }

    #[test]
    fn 標準エラーだけなら進捗の節だけを作る() {
        let result = tool_result_from_cli(1, "", "失敗\n\n");

        assert_eq!(
            text_of(&result),
            "Exit code: 1 (failure)\n\n--- Progress and errors ---\n失敗\n"
        );
    }

    #[test]
    fn 終了コード1は失敗() {
        assert_eq!(tool_result_from_cli(1, "", "")["isError"], true);
    }

    #[test]
    fn 引数と設定の誤りは失敗でchromeを開いていないと示す() {
        let result = tool_result_from_cli(2, "", "");

        assert_eq!(
            (&result["isError"], text_of(&result).as_str()),
            (
                &json!(true),
                "Exit code: 2 (invalid arguments, config or environment variables (Chrome was not opened and nothing was sent))\n"
            )
        );
    }

    #[test]
    fn 書き込みの中止は失敗として途中の保存を確認させる() {
        let result = tool_result_from_cli(4, "", "");

        assert_eq!(result["isError"], true);
        assert!(
            text_of(&result).starts_with("Exit code: 4 (write aborted (pending review, "),
            "{result}"
        );
    }

    #[test]
    fn ログインが必要なら案内を足す() {
        let result = tool_result_from_cli(5, "", "エラー: ログインが必要です");

        let text = text_of(&result);
        assert!(
            result["isError"] == true
                && text.starts_with(
                    "Exit code: 5 (sign-in required)\nEither the automatic sign-in did not finish"
                )
                && text.contains("`edictora login`")
                && text.ends_with("\n--- Progress and errors ---\nエラー: ログインが必要です\n"),
            "{text}"
        );
    }

    #[test]
    fn 取り消しは失敗() {
        let result = tool_result_from_cli(130, "", "");

        assert_eq!(
            (&result["isError"], text_of(&result).as_str()),
            (&json!(true), "Exit code: 130 (cancelled)\n")
        );
    }

    #[test]
    fn 未知の終了コードは失敗として扱う() {
        let result = tool_result_from_cli(7, "", "");

        assert_eq!(
            (&result["isError"], text_of(&result).as_str()),
            (&json!(true), "Exit code: 7 (failure)\n")
        );
    }
}

/// 本物の exe を `mcp` で起動し、表示言語を固定してメッセージを送る（入力を閉じると受け付け済みを返して終わる）。
/// MCP は AI が読む出力なので、表示言語の環境変数に関わらず英語になることを exe の起動で確かめる
fn exchange_exe(dir_name: &str, lang: &str, messages: &[Value]) -> Vec<Value> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let dir = work_dir(dir_name);
    let mut child = Command::new(env!("CARGO_BIN_EXE_edictora"))
        .arg("mcp")
        .env(edictora::i18n::LANGUAGE_ENV, lang)
        .env(edictora::app_paths::LOCAL_ROOT_ENV, dir.join("local"))
        .env(edictora::app_paths::ROAMING_ROOT_ENV, dir.join("roaming"))
        .env_remove("VELOPACK_FIRSTRUN")
        .env_remove("VELOPACK_RESTART")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("edictora mcp を起動できません");
    {
        let mut stdin = child.stdin.take().expect("標準入力");
        for m in messages {
            writeln!(stdin, "{m}").expect("書き込み");
        }
        // drop で入力を閉じる（クライアントの通常の止め方）
    }
    let output = child.wait_with_output().expect("終了の待機");
    assert_eq!(output.status.code(), Some(0));
    String::from_utf8(output.stdout)
        .expect("UTF-8")
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|_| panic!("JSON でない行: {l}")))
        .collect()
}

/// Firefox add-ons（AMO）の 3 ツール（`edictora_amo_*`）。CLI の `edictora amo <action>` の薄い皮で、Chrome は開かない
mod amo_tools {
    use super::*;

    fn args(name: &str, v: Value) -> Vec<String> {
        build_cli_args(name, &v).unwrap().unwrap()
    }

    fn error(name: &str, v: Value) -> String {
        build_cli_args(name, &v).unwrap_err().0
    }

    #[test]
    fn 読み取りは読み取り専用で書き込みは破壊的と示す() {
        for name in ["edictora_amo_pull", "edictora_amo_diff"] {
            let a = &tool(name)["annotations"];
            assert_eq!(
                (a["readOnlyHint"].as_bool(), a["destructiveHint"].as_bool()),
                (Some(true), Some(false)),
                "{name}"
            );
        }
        let a = &tool("edictora_amo_push")["annotations"];
        assert_eq!(
            (a["readOnlyHint"].as_bool(), a["destructiveHint"].as_bool()),
            (Some(false), Some(true))
        );
    }

    #[test]
    fn 説明は英語だけで検索語を含む() {
        for name in [
            "edictora_amo_pull",
            "edictora_amo_diff",
            "edictora_amo_push",
        ] {
            let d = tool(name)["description"].as_str().unwrap().to_string();
            assert!(d.is_ascii(), "{name}: {d}");
            assert!(
                d.contains("Firefox add-ons") && d.contains("AMO") && d.contains("listing"),
                "{name}: {d}"
            );
        }
    }

    #[test]
    fn pushはitemとconfirmが必須でwindowsのブラウザ系の引数は無い() {
        let required: Vec<String> = tool("edictora_amo_push")["inputSchema"]["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(required, ["item", "confirm"]);
        assert!(!property_names("edictora_amo_diff").contains(&"confirm".to_string()));
    }

    #[test]
    fn 読み取りは項目の指定を値つきの1引数にする() {
        assert_eq!(args("edictora_amo_diff", json!({})), ["amo", "diff"]);
        assert_eq!(
            args(
                "edictora_amo_pull",
                json!({ "items": ["my-addon", "{0f0f0f0f-0000-0000-0000-000000000000}"], "locales": ["ja", "pt_br"] })
            ),
            [
                "amo",
                "pull",
                "--item=my-addon",
                "--item={0f0f0f0f-0000-0000-0000-000000000000}",
                "--locale=ja",
                "--locale=pt-br"
            ]
        );
    }

    #[test]
    fn pushは1件とconfirmがあるときだけ_yesを付ける() {
        assert_eq!(
            args(
                "edictora_amo_push",
                json!({ "item": "my-addon", "confirm": true })
            ),
            ["amo", "push", "--item=my-addon", "--yes"]
        );
        assert!(error("edictora_amo_push", json!({ "item": "my-addon" })).contains("confirm"));
        assert!(
            error(
                "edictora_amo_push",
                json!({ "item": "my-addon", "confirm": false })
            )
            .contains("confirm")
        );
        assert!(error("edictora_amo_push", json!({ "confirm": true })).contains("item"));
        // 複数件・配列は受け付けない
        assert!(
            error(
                "edictora_amo_push",
                json!({ "items": ["a", "b"], "confirm": true })
            )
            .contains("not allowed")
        );
    }

    #[test]
    fn 読み取りの各引数がnullなら渡さない() {
        assert_eq!(
            args(
                "edictora_amo_pull",
                json!({ "items": null, "locales": null })
            ),
            ["amo", "pull"]
        );
    }

    #[test]
    fn pushのロケールはitemの後で_yesの前に並ぶ() {
        assert_eq!(
            args(
                "edictora_amo_push",
                json!({ "item": " my-addon ", "locales": ["ja", "pt_br"], "confirm": true })
            ),
            [
                "amo",
                "push",
                "--item=my-addon",
                "--locale=ja",
                "--locale=pt-br",
                "--yes"
            ]
        );
    }

    #[test]
    fn pushのitemが無い_空白だけ_文字列でないは1件の指定を求める() {
        for item in [json!(null), json!("  "), json!(["my-addon"]), json!(1)] {
            assert_eq!(
                error(
                    "edictora_amo_push",
                    json!({ "item": item, "confirm": true })
                ),
                "Specify exactly one add-on to update in item"
            );
        }
        assert_eq!(
            error("edictora_amo_push", json!({ "confirm": true })),
            "Specify exactly one add-on to update in item"
        );
    }

    #[test]
    fn pushの確認が無い_null_falseは承認を求める() {
        for confirm in [None, Some(json!(null)), Some(json!(false))] {
            let mut v = json!({ "item": "my-addon" });
            if let Some(c) = confirm {
                v["confirm"] = c;
            }

            assert_eq!(
                error("edictora_amo_push", v),
                "Writing to AMO requires confirm: true (set it only after the user approves)"
            );
        }
    }

    #[test]
    fn pushの確認が真偽値でない() {
        assert_eq!(
            error(
                "edictora_amo_push",
                json!({ "item": "my-addon", "confirm": "true" })
            ),
            "confirm must be true or false"
        );
    }

    #[test]
    fn pushのアドオンの形式の誤りは確認より先に示す() {
        assert_eq!(
            error(
                "edictora_amo_push",
                json!({ "item": "--yes now", "confirm": true })
            ),
            "Add-ons must be given as a slug, a GUID such as {...} or a numeric ID: --yes now"
        );
    }

    #[test]
    fn 配列でない指定と文字列でない要素は誤り() {
        assert_eq!(
            error("edictora_amo_diff", json!({ "items": "my-addon" })),
            "items must be an array of strings"
        );
        assert_eq!(
            error("edictora_amo_diff", json!({ "locales": "ja" })),
            "locales must be an array of strings"
        );
        assert_eq!(
            error("edictora_amo_pull", json!({ "locales": [1] })),
            "locales must be an array of strings"
        );
    }

    #[test]
    fn 読み取りのitemsの要素は前後の空白を除く() {
        assert_eq!(
            args("edictora_amo_diff", json!({ "items": ["  my-addon  "] })),
            ["amo", "diff", "--item=my-addon"]
        );
    }

    #[test]
    fn pushに許す引数の一覧を誤りに示す() {
        assert!(
            error(
                "edictora_amo_push",
                json!({ "item": "a", "confirm": true, "only": "x" })
            )
            .starts_with("Argument only is not allowed (allowed: item, locales, confirm). ")
        );
        assert!(
            error("edictora_amo_diff", json!({ "item": "a" }))
                .starts_with("Argument item is not allowed (allowed: items, locales). ")
        );
    }

    #[test]
    fn 不正な指定とスキーマ外の引数は通信の前に誤りにする() {
        assert!(error("edictora_amo_diff", json!({ "items": ["a b"] })).contains("Add-ons"));
        assert!(error("edictora_amo_diff", json!({ "items": [1] })).contains("strings"));
        assert!(error("edictora_amo_diff", json!({ "confirm": true })).contains("not allowed"));
        assert!(
            error("edictora_amo_diff", json!({ "show_browser": true })).contains("not allowed")
        );
        assert!(error("edictora_amo_pull", json!({ "locales": ["!!"] })).contains("Locales"));
    }

    #[test]
    fn 環境変数が無ければ通信の前に誤りの結果を返す() {
        let replies = exchange("mcp-amo-no-env", &[call(1, "edictora_amo_diff", json!({}))]);
        let text = by_id(&replies, 1)["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(text.contains("Exit code:"), "{text}");
        assert!(
            by_id(&replies, 1)["result"]["isError"] == json!(true),
            "{text}"
        );
    }
}

/// Chrome Web Store API の 10 ツール（`edictora_api_*`）。CLI の `edictora api <action>` の薄い皮で、Chrome は開かない
mod api_tools {
    use super::*;

    const API_TOOLS: [&str; 10] = [
        "edictora_api_status",
        "edictora_api_upload",
        "edictora_api_publish",
        "edictora_api_upload_and_publish",
        "edictora_api_cancel_submission",
        "edictora_api_deploy_percentage",
        "edictora_api_rollback",
        "edictora_api_reviews",
        "edictora_api_rating_summary",
        "edictora_api_metrics",
    ];
    const READ_TOOLS: [&str; 4] = [
        "edictora_api_status",
        "edictora_api_reviews",
        "edictora_api_rating_summary",
        "edictora_api_metrics",
    ];
    const WRITE_TOOLS: [&str; 6] = [
        "edictora_api_upload",
        "edictora_api_publish",
        "edictora_api_upload_and_publish",
        "edictora_api_cancel_submission",
        "edictora_api_deploy_percentage",
        "edictora_api_rollback",
    ];

    fn args(name: &str, v: Value) -> Vec<String> {
        build_cli_args(name, &v).unwrap().unwrap()
    }

    fn error(name: &str, v: Value) -> String {
        build_cli_args(name, &v).unwrap_err().0
    }

    fn required(name: &str) -> Vec<String> {
        tool(name)["inputSchema"]["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn 読み取りの4つは読み取り専用で冪等と示す() {
        for name in READ_TOOLS {
            let a = &tool(name)["annotations"];

            assert_eq!(
                (
                    a["readOnlyHint"].as_bool(),
                    a["destructiveHint"].as_bool(),
                    a["idempotentHint"].as_bool(),
                    a["openWorldHint"].as_bool()
                ),
                (Some(true), Some(false), Some(true), Some(true)),
                "{name}"
            );
        }
    }

    #[test]
    fn 書き込みの6つは破壊的で冪等でないと示す() {
        for name in WRITE_TOOLS {
            let a = &tool(name)["annotations"];

            assert_eq!(
                (
                    a["readOnlyHint"].as_bool(),
                    a["destructiveHint"].as_bool(),
                    a["idempotentHint"].as_bool(),
                    a["openWorldHint"].as_bool()
                ),
                (Some(false), Some(true), Some(false), Some(true)),
                "{name}"
            );
        }
    }

    #[test]
    fn 引数は宣言した名前だけでitemが必須() {
        for name in API_TOOLS {
            let schema = &tool(name)["inputSchema"];

            assert_eq!(schema["additionalProperties"], json!(false), "{name}");
            assert!(required(name).contains(&"item".to_string()), "{name}");
        }
    }

    #[test]
    fn 書き込みはconfirmが必須でrollbackだけ除く() {
        for name in WRITE_TOOLS {
            let has = required(name).contains(&"confirm".to_string());

            assert_eq!(has, name != "edictora_api_rollback", "{name}");
        }
        for name in READ_TOOLS {
            assert!(
                !property_names(name).contains(&"confirm".to_string()),
                "{name}"
            );
        }
    }

    #[test]
    fn 説明は英語だけで検索語を含む() {
        for name in API_TOOLS {
            let d = tool(name)["description"].as_str().unwrap().to_string();

            assert!(d.is_ascii(), "{name}: {d}");
            assert!(d.contains("Chrome Web Store API"), "{name}: {d}");
        }
        let publish = tool("edictora_api_publish")["description"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(
            publish.contains("publish") && publish.contains("review"),
            "{publish}"
        );
        let upload = tool("edictora_api_upload")["description"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(upload.contains("package"), "{upload}");
    }

    #[test]
    fn ロールバックの警告と検証のみの案内を説明に書く() {
        let d = tool("edictora_api_rollback")["description"]
            .as_str()
            .unwrap()
            .to_string();

        assert!(d.contains("WARNING") && d.contains("without review"), "{d}");
        assert!(d.contains("validateOnly"), "{d}");
    }

    #[test]
    fn 割合配信の条件を説明に書く() {
        let d = tool("edictora_api_deploy_percentage")["description"]
            .as_str()
            .unwrap()
            .to_string();

        assert!(
            d.contains("larger than the current") && d.contains("10,000"),
            "{d}"
        );
    }

    #[test]
    fn 状態の確認は項目だけを渡す() {
        assert_eq!(
            args("edictora_api_status", json!({ "item": ITEM })),
            ["api", "status", &format!("--item={ITEM}")]
        );
    }

    #[test]
    fn 項目idは既存のツールと同じ形式だけを受け付ける() {
        assert!(
            error(
                "edictora_api_status",
                json!({ "item": ITEM.to_uppercase() })
            )
            .contains("32-character")
        );
        assert!(error("edictora_api_status", json!({ "item": "short" })).contains("item"));
        assert!(error("edictora_api_status", json!({})).contains("item"));
    }

    #[test]
    fn 書き込みはconfirmがtrueでなければcliを呼ぶ前に誤りにする() {
        let cases = [
            (
                "edictora_api_upload",
                json!({ "item": ITEM, "zipPath": "C:\\x\\a.zip" }),
            ),
            ("edictora_api_publish", json!({ "item": ITEM })),
            (
                "edictora_api_upload_and_publish",
                json!({ "item": ITEM, "zipPath": "C:\\x\\a.zip" }),
            ),
            ("edictora_api_cancel_submission", json!({ "item": ITEM })),
            (
                "edictora_api_deploy_percentage",
                json!({ "item": ITEM, "percent": 50 }),
            ),
            (
                "edictora_api_rollback",
                json!({ "item": ITEM, "newVersion": "1.2.3", "reason": "bad build" }),
            ),
        ];
        for (name, base) in cases {
            for confirm in [None, Some(json!(false)), Some(json!("true"))] {
                let mut v = base.clone();
                if let Some(c) = confirm {
                    v["confirm"] = c;
                }

                let message = error(name, v);

                assert!(message.contains("confirm"), "{name}: {message}");
            }
        }
    }

    #[test]
    fn confirmがあれば_yesを付ける() {
        assert_eq!(
            args(
                "edictora_api_cancel_submission",
                json!({ "item": ITEM, "confirm": true })
            ),
            [
                "api",
                "cancel-submission",
                &format!("--item={ITEM}"),
                "--yes"
            ]
        );
        assert_eq!(
            args(
                "edictora_api_deploy_percentage",
                json!({ "item": ITEM, "percent": 25, "confirm": true })
            ),
            [
                "api",
                "deploy-percentage",
                &format!("--item={ITEM}"),
                "--percent=25",
                "--yes"
            ]
        );
    }

    #[test]
    fn 検証のみのロールバックはconfirmが要らず_yesを付けない() {
        let cli = args(
            "edictora_api_rollback",
            json!({ "item": ITEM, "newVersion": "1.2.3", "reason": "bad build", "validateOnly": true }),
        );

        assert_eq!(
            cli,
            [
                "api",
                "rollback",
                &format!("--item={ITEM}"),
                "--new-version=1.2.3",
                "--reason=bad build",
                "--validate-only"
            ]
        );
    }

    #[test]
    fn 本当のロールバックはconfirmがあれば_yesを付ける() {
        let cli = args(
            "edictora_api_rollback",
            json!({
                "item": ITEM, "newVersion": "1.2.3", "reason": "bad build",
                "targetVersion": "1.0.0", "confirm": true
            }),
        );

        assert_eq!(cli.last().unwrap(), "--yes");
        assert!(
            cli.contains(&"--target-version=1.0.0".to_string()),
            "{cli:?}"
        );
        assert!(!cli.contains(&"--validate-only".to_string()), "{cli:?}");
    }

    #[test]
    fn 値は必ず_opt_value_の1引数にしてオプションの注入を防ぐ() {
        let cli = args(
            "edictora_api_rollback",
            json!({
                "item": ITEM, "newVersion": "1.2.3",
                "reason": "--yes --item=zzz", "validateOnly": true
            }),
        );

        // 値の `--yes` は 1 つの引数 `--reason=...` の中に閉じ込められ、別の引数にならない
        assert!(
            cli.contains(&"--reason=--yes --item=zzz".to_string()),
            "{cli:?}"
        );
        assert!(!cli.contains(&"--yes".to_string()), "{cli:?}");
        assert_eq!(
            cli.iter().filter(|a| a.starts_with("--item")).count(),
            1,
            "{cli:?}"
        );
    }

    #[test]
    fn zipの場所は絶対パスだけ() {
        let message = error(
            "edictora_api_upload",
            json!({ "item": ITEM, "zipPath": "dist\\a.zip", "confirm": true }),
        );

        assert!(
            message.contains("zipPath") && message.contains("absolute"),
            "{message}"
        );
        assert!(
            error(
                "edictora_api_upload",
                json!({ "item": ITEM, "confirm": true })
            )
            .contains("zipPath")
        );
    }

    #[test]
    fn アップロードと公開は公開のオプションを順に並べる() {
        let cli = args(
            "edictora_api_upload_and_publish",
            json!({
                "item": ITEM, "zipPath": "C:\\x\\a.zip", "staged": true, "deployPercentage": 10,
                "skipReview": true, "blockOnWarnings": true, "preflight": false, "confirm": true
            }),
        );

        assert_eq!(
            cli,
            [
                "api",
                "upload-and-publish",
                &format!("--item={ITEM}"),
                "--zip=C:\\x\\a.zip",
                "--staged",
                "--deploy-percentage=10",
                "--skip-review",
                "--block-on-warnings",
                "--no-preflight",
                "--yes"
            ]
        );
    }

    #[test]
    fn 指標は複数を繰り返しの引数にする() {
        let cli = args(
            "edictora_api_metrics",
            json!({
                "item": ITEM, "metrics": ["installs", "users"], "dimension": "country",
                "firstDate": "2026-01-01", "lastDate": "2026-01-31", "pageSize": 100, "pageToken": "t"
            }),
        );

        assert_eq!(
            cli,
            [
                "api",
                "metrics",
                &format!("--item={ITEM}"),
                "--metric=installs",
                "--metric=users",
                "--dimension=country",
                "--first-date=2026-01-01",
                "--last-date=2026-01-31",
                "--page-size=100",
                "--page-token=t"
            ]
        );
        assert!(
            error(
                "edictora_api_metrics",
                json!({ "item": ITEM, "metrics": [] })
            )
            .contains("metrics")
        );
    }

    #[test]
    fn 型の誤りと未知の引数は誤りにする() {
        assert!(
            error(
                "edictora_api_reviews",
                json!({ "item": ITEM, "pageSize": "10" })
            )
            .contains("pageSize")
        );
        assert!(
            error(
                "edictora_api_reviews",
                json!({ "item": ITEM, "pageSize": -1 })
            )
            .contains("pageSize")
        );
        assert!(
            error(
                "edictora_api_status",
                json!({ "item": ITEM, "confirm": true })
            )
            .contains("confirm")
        );
        assert!(
            error(
                "edictora_api_status",
                json!({ "item": ITEM, "profile": "x" })
            )
            .contains("profile")
        );
        assert!(
            error(
                "edictora_api_publish",
                json!({ "item": ITEM, "confirm": true, "staged": "yes" })
            )
            .contains("staged")
        );
    }

    fn api_args(name: &str, extra: Value) -> Vec<String> {
        let mut v = json!({ "item": ITEM });
        for (k, val) in extra.as_object().unwrap() {
            v[k] = val.clone();
        }
        args(name, v)
    }

    fn api_error(name: &str, extra: Value) -> String {
        let mut v = json!({ "item": ITEM });
        for (k, val) in extra.as_object().unwrap() {
            v[k] = val.clone();
        }
        error(name, v)
    }

    #[test]
    fn 読み取りの2つは項目だけを渡す() {
        assert_eq!(
            api_args("edictora_api_rating_summary", json!({})),
            ["api", "rating-summary", &format!("--item={ITEM}")]
        );
    }

    #[test]
    fn 項目idが文字列でないか空白だけなら1件の指定を求める() {
        for item in [json!(null), json!("  "), json!(1)] {
            assert_eq!(
                error("edictora_api_status", json!({ "item": item })),
                "Specify exactly one item ID in item"
            );
        }
    }

    #[test]
    fn 項目idは前後の空白を除く() {
        assert_eq!(
            args(
                "edictora_api_status",
                json!({ "item": format!(" {ITEM} ") })
            ),
            ["api", "status", &format!("--item={ITEM}")]
        );
    }

    #[test]
    fn 確認が真偽値でない() {
        assert_eq!(
            api_error(
                "edictora_api_cancel_submission",
                json!({ "confirm": "true" })
            ),
            "confirm must be true or false"
        );
    }

    #[test]
    fn rollbackの確認が無いときの案内() {
        assert_eq!(
            api_error(
                "edictora_api_rollback",
                json!({ "newVersion": "1.2.3", "reason": "r", "validateOnly": false })
            ),
            "A real rollback requires confirm: true (set it only after the user approves). Use validateOnly: true for a dry run, which needs no confirm"
        );
    }

    #[test]
    fn 書き込みの確認が無いときの案内() {
        assert_eq!(
            api_error("edictora_api_cancel_submission", json!({})),
            "This tool changes Chrome Web Store data and requires confirm: true (set it only after the user approves)"
        );
    }

    #[test]
    fn rollbackは検証のみなら確認があっても_yesを付けない() {
        assert_eq!(
            api_args(
                "edictora_api_rollback",
                json!({ "newVersion": "1.2.3", "reason": "r", "validateOnly": true, "confirm": true })
            ),
            [
                "api",
                "rollback",
                &format!("--item={ITEM}"),
                "--new-version=1.2.3",
                "--reason=r",
                "--validate-only"
            ]
        );
    }

    #[test]
    fn rollbackの値は渡した順ではなく固定の順に並ぶ() {
        assert_eq!(
            api_args(
                "edictora_api_rollback",
                json!({ "confirm": true, "targetVersion": "1.0", "reason": "r", "newVersion": "1.1" })
            ),
            [
                "api",
                "rollback",
                &format!("--item={ITEM}"),
                "--new-version=1.1",
                "--reason=r",
                "--target-version=1.0",
                "--yes"
            ]
        );
    }

    #[test]
    fn rollbackの値が文字列でない() {
        assert_eq!(
            api_error(
                "edictora_api_rollback",
                json!({ "newVersion": 1, "reason": "r", "validateOnly": true })
            ),
            "newVersion must be a string"
        );
        assert_eq!(
            api_error(
                "edictora_api_rollback",
                json!({ "newVersion": "1", "reason": ["r"], "validateOnly": true })
            ),
            "reason must be a string"
        );
    }

    #[test]
    fn validate_onlyが真偽値でない() {
        assert_eq!(
            api_error(
                "edictora_api_rollback",
                json!({ "newVersion": "1", "reason": "r", "validateOnly": "yes" })
            ),
            "validateOnly must be true or false"
        );
    }

    #[test]
    fn validate_onlyはrollback以外では受け付けない() {
        assert!(
            api_error(
                "edictora_api_publish",
                json!({ "validateOnly": true, "confirm": true })
            )
            .starts_with("Argument validateOnly is not allowed (allowed: item, staged, ")
        );
    }

    #[test]
    fn 公開のオプションが無ければ確認の_yesだけを付ける() {
        assert_eq!(
            api_args("edictora_api_publish", json!({ "confirm": true })),
            ["api", "publish", &format!("--item={ITEM}"), "--yes"]
        );
    }

    #[test]
    fn 公開のfalseと割合0の扱い() {
        assert_eq!(
            api_args(
                "edictora_api_publish",
                json!({ "staged": false, "skipReview": false, "blockOnWarnings": false, "deployPercentage": 0, "confirm": true })
            ),
            [
                "api",
                "publish",
                &format!("--item={ITEM}"),
                "--deploy-percentage=0",
                "--yes"
            ]
        );
    }

    #[test]
    fn 割合は負数_小数_文字列を受け付けない() {
        for value in [json!(-1), json!(1.5), json!("10")] {
            assert_eq!(
                api_error(
                    "edictora_api_publish",
                    json!({ "deployPercentage": value, "confirm": true })
                ),
                "deployPercentage must be a non-negative integer"
            );
        }
    }

    #[test]
    fn 割合の変更で割合が無ければ渡さない() {
        assert_eq!(
            api_args("edictora_api_deploy_percentage", json!({ "confirm": true })),
            [
                "api",
                "deploy-percentage",
                &format!("--item={ITEM}"),
                "--yes"
            ]
        );
        assert_eq!(
            api_error(
                "edictora_api_deploy_percentage",
                json!({ "percent": 1.0e1, "confirm": true })
            ),
            "percent must be a non-negative integer"
        );
    }

    #[test]
    fn アップロードのzipは絶対パスで必須() {
        assert_eq!(
            api_args(
                "edictora_api_upload",
                json!({ "zipPath": "C:\\x\\a.zip", "confirm": true })
            ),
            [
                "api",
                "upload",
                &format!("--item={ITEM}"),
                "--zip=C:\\x\\a.zip",
                "--yes"
            ]
        );
        assert_eq!(
            api_error("edictora_api_upload", json!({ "confirm": true })),
            "zipPath is required (an absolute path)"
        );
        assert_eq!(
            api_error(
                "edictora_api_upload",
                json!({ "zipPath": "dist\\a.zip", "confirm": true })
            ),
            "zipPath must be an absolute path"
        );
        assert_eq!(
            api_error(
                "edictora_api_upload",
                json!({ "zipPath": 1, "confirm": true })
            ),
            "zipPath must be a string"
        );
    }

    #[test]
    fn アップロードと公開のpreflightはfalseのときだけ省く() {
        let base = json!({ "zipPath": "C:\\x\\a.zip", "confirm": true });
        let with = |preflight: Value| {
            let mut v = base.clone();
            v["preflight"] = preflight;
            v
        };
        let plain = [
            "api",
            "upload-and-publish",
            &format!("--item={ITEM}"),
            "--zip=C:\\x\\a.zip",
            "--yes",
        ];

        assert_eq!(
            api_args("edictora_api_upload_and_publish", with(json!(true))),
            plain
        );
        assert_eq!(
            api_args("edictora_api_upload_and_publish", with(json!(null))),
            plain
        );
        assert_eq!(
            api_error("edictora_api_upload_and_publish", with(json!("no"))),
            "preflight must be true or false"
        );
    }

    #[test]
    fn 公開のオプションはpublishには無いpreflightを受け付けない() {
        assert!(
            api_error(
                "edictora_api_publish",
                json!({ "preflight": false, "confirm": true })
            )
            .starts_with("Argument preflight is not allowed (allowed: item, staged, ")
        );
    }

    #[test]
    fn 口コミの引数は固定の順に並ぶ() {
        assert_eq!(
            api_args(
                "edictora_api_reviews",
                json!({ "filter": "f", "orderBy": "o", "pageToken": "t", "pageSize": 20 })
            ),
            [
                "api",
                "reviews",
                &format!("--item={ITEM}"),
                "--page-size=20",
                "--page-token=t",
                "--order-by=o",
                "--filter=f"
            ]
        );
        assert_eq!(
            api_error("edictora_api_reviews", json!({ "orderBy": 1 })),
            "orderBy must be a string"
        );
        assert_eq!(
            api_error("edictora_api_reviews", json!({ "pageSize": 1.5 })),
            "pageSize must be a non-negative integer"
        );
    }

    #[test]
    fn 指標の誤り() {
        assert_eq!(
            api_error("edictora_api_metrics", json!({})),
            "metrics must be a non-empty array of metric names"
        );
        assert_eq!(
            api_error("edictora_api_metrics", json!({ "metrics": "users" })),
            "metrics must be a non-empty array of metric names"
        );
        assert_eq!(
            api_error("edictora_api_metrics", json!({ "metrics": ["users", 1] })),
            "metrics must be an array of strings"
        );
        assert_eq!(
            api_error(
                "edictora_api_metrics",
                json!({ "metrics": ["users"], "dimension": 1 })
            ),
            "dimension must be a string"
        );
    }

    #[test]
    fn 指標は指標だけでも渡せる() {
        assert_eq!(
            api_args("edictora_api_metrics", json!({ "metrics": ["users"] })),
            [
                "api",
                "metrics",
                &format!("--item={ITEM}"),
                "--metric=users"
            ]
        );
    }

    #[test]
    fn 結果の不明は終了コード6で失敗として示す() {
        let result = tool_result_from_cli(6, "", "x\n");
        let text = text_of(&result);

        assert_eq!(result["isError"], json!(true));
        assert!(text.contains("Exit code: 6"), "{text}");
        assert!(
            text.contains("edictora_api_status") && text.contains("do not re-upload"),
            "{text}"
        );
    }

    #[test]
    fn 環境変数が無ければ通信せず終了コード2で環境変数名だけを示す() {
        let replies = exchange(
            "mcp-api-no-env",
            &[call(1, "edictora_api_status", json!({ "item": ITEM }))],
        );

        let result = &by_id(&replies, 1)["result"];
        let text = text_of(result);
        assert_eq!(result["isError"], json!(true), "{text}");
        assert!(text.contains("Exit code: 2"), "{text}");
        assert!(text.contains("CWS_REFRESH_TOKEN"), "{text}");
    }

    #[test]
    fn 書き込みツールはconfirmが無ければ誤りで返す() {
        let replies = exchange(
            "mcp-api-no-confirm",
            &[call(
                1,
                "edictora_api_cancel_submission",
                json!({ "item": ITEM }),
            )],
        );

        let result = &by_id(&replies, 1)["result"];
        assert_eq!(result["isError"], json!(true), "{result}");
        assert!(text_of(result).contains("confirm"), "{result}");
    }
}

mod exe {
    use super::*;

    /// 表示言語を `lang` にした exe に initialize と tools/list を送り、(案内, ツール定義) を返す
    fn instructions_and_tools(dir: &str, lang: &str) -> (String, Value) {
        let replies = exchange_exe(
            dir,
            lang,
            &[
                request(
                    1,
                    "initialize",
                    json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "0" } }),
                ),
                request(2, "tools/list", json!({})),
            ],
        );
        (
            by_id(&replies, 1)["result"]["instructions"]
                .as_str()
                .unwrap()
                .to_string(),
            by_id(&replies, 2)["result"]["tools"].clone(),
        )
    }

    // 人向けの表示言語を ja にしても、AI が読むツール定義・案内は英語のまま（9 言語化の対象外）

    #[test]
    fn 表示言語が日本語でもmcpの説明は英語でライブラリと同じ() {
        let (instructions, tools) = instructions_and_tools("mcp-exe-ja", "ja");

        assert!(instructions.is_ascii(), "{instructions}");
        assert_eq!(tools, Value::Array(tool_definitions()));
    }

    #[test]
    fn 表示言語がドイツ語でもmcpの説明は英語でライブラリと同じ() {
        let (instructions, tools) = instructions_and_tools("mcp-exe-de", "de");

        assert!(instructions.is_ascii(), "{instructions}");
        assert_eq!(tools, Value::Array(tool_definitions()));
    }
}

mod list_items {
    use super::*;

    /// 設定ファイルを既定の場所に書く
    fn write_config(dir_name: &str, config: &str) {
        let paths = test_paths(&work_dir(dir_name));
        std::fs::create_dir_all(paths.default_config_path().parent().unwrap()).unwrap();
        std::fs::write(paths.default_config_path(), config).unwrap();
    }

    #[test]
    fn カテゴリだけのアイテムは見出しとカテゴリだけを出す() {
        write_config(
            "mcp-list-category-only",
            &format!(
                r#"{{ "items": [ {{ "itemId": "{ITEM_A}", "name": "テスト", "baseDir": "repo", "category": "developer_tools" }} ] }}"#
            ),
        );
        let dir = work_dir("mcp-list-category-only");
        let paths = test_paths(&dir);
        std::fs::create_dir_all(dir.join("roaming").join("repo")).unwrap();

        let result = call_once("mcp-list-category-only", "edictora_list_items", json!({}));

        assert_eq!(
            text_of(&result),
            format!(
                "Config file: {}\nItems: 1\n\n- テスト ({ITEM_A})\n  Repository: {}\n  - category: developer_tools\n",
                paths.default_config_path().display(),
                dir.join("roaming").join("repo").display()
            )
        );
    }

    /// images・privacy・category・locale をすべて含む設定で、`edictora_list_items` の本文を 1 字単位で固定する
    /// （要約を節ごとの関数へ分けても出力が変わらないことの特性テスト。AI が読む文言なので英語のまま固定）
    #[test]
    fn 設定の各節の要約を固定した文面で返す() {
        let dir = work_dir("mcp-list-full");
        // baseDir は設定ファイルのあるフォルダー（既定は roaming）からの相対
        let repo = dir.join("roaming").join("repo");
        let web = repo.join("webstore");
        std::fs::create_dir_all(&web).unwrap();
        std::fs::write(
            web.join("listing.txt"),
            "■ 説明\n本文です\n■ カテゴリ\n\n■ 単一の目的の説明\n目的です\n■ 次\n\n  activeTab:\n  タブ用\n\n  storage:\n  保存用\n■ 終わり\n",
        )
        .unwrap();
        let images = web.join("images");
        write_png(&images, "icon.png", 128, 128, 2, 8, 1);
        write_png(&images, "tile-small.png", 440, 280, 2, 8, 2);
        write_png(&images, "tile-marquee.png", 1400, 560, 2, 8, 3);
        for (i, locale) in ["en", "ja"].iter().enumerate() {
            for number in 1..=2u8 {
                write_png(
                    &images.join(locale),
                    &format!("screenshot-{number:02}.png"),
                    640,
                    400,
                    2,
                    8,
                    (i as u8) * 10 + number,
                );
            }
        }
        let config = format!(
            r#"{{ "items": [ {{
  "itemId": "{ITEM_A}", "name": "テスト", "baseDir": "repo",
  "category": "developer_tools",
  "locales": {{
    "ja": {{ "description": {{ "file": "webstore/listing.txt" }}, "homepageUrl": "https://example.com/" }},
    "en": {{ "supportUrl": "" }}
  }},
  "images": {{
    "icon": "webstore/images/icon.png",
    "smallTile": "webstore/images/tile-small.png",
    "marquee": "webstore/images/tile-marquee.png",
    "globalScreenshots": {{ "dir": "webstore/images/en" }},
    "localizedScreenshots": {{ "ja": {{ "dir": "webstore/images/ja" }} }}
  }},
  "privacy": {{
    "singlePurpose": {{ "file": "webstore/listing.txt", "sectionStart": "^■ 単一の目的の説明$", "sectionEnd": "^■ 次$" }},
    "permissions": {{
      "activeTab": {{ "file": "webstore/listing.txt", "sectionStart": "^  activeTab:$", "sectionEnd": "^  storage:$" }},
      "storage": {{ "file": "webstore/listing.txt", "sectionStart": "^  storage:$", "sectionEnd": "^■ 終わり$" }}
    }},
    "remoteCode": {{ "uses": false }},
    "dataUsage": {{ "collected": ["authentication"], "certify": true }},
    "policyUrl": ""
  }}
}} ] }}"#
        );
        let paths = test_paths(&dir);
        std::fs::create_dir_all(paths.default_config_path().parent().unwrap()).unwrap();
        std::fs::write(paths.default_config_path(), config).unwrap();

        let replies = exchange(
            "mcp-list-full",
            &[call(1, "edictora_list_items", json!({}))],
        );

        let result = &by_id(&replies, 1)["result"];
        assert_eq!(result["isError"], false, "{result}");
        let listing = repo.join("webstore").join("listing.txt");
        let expected = format!(
            "Config file: {}\nItems: 1\n\n- テスト ({ITEM_A})\n  Repository: {}\n  - category: developer_tools\n  - images: icon, smallTile, marquee, globalScreenshots (2 files), localizedScreenshots[ja] (2 files)\n  - privacy: singlePurpose <- {}; permissions (activeTab, storage); remoteCode (uses: false); dataUsage (1 kinds); policyUrl (empty)\n  - ja: Description <- {}, HomepageUrl\n  - en: SupportUrl\n",
            paths.default_config_path().display(),
            repo.display(),
            listing.display(),
            listing.display(),
        );
        assert_eq!(text_of(result), expected);
    }
}

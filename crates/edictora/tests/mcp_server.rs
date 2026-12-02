//! MCP サーバー（`edictora mcp`）のテスト。偽の標準入出力で serve を動かす（`exchange`）。
//! `cli::args::parse` のテスト（値の位置のオプションが効かないことを含む）は `src/cli/args.rs` の `mod tests` にある。
//!
//! Chrome は開かない（開く関数は呼ばれたら panic）。設定ファイルは作業フォルダーの下だけを使う。
//! 守りたい契約:
//! - 画面表示・ログイン・プロファイル指定をツールから選べない（今回の --show-browser 騒ぎの再発防止）
//! - 書き込み（push / submit）は confirm: true が無ければ実行しない
//! - 標準出力は 1 行 1 メッセージの JSON-RPC だけ
//! - 検索で見つかるよう、説明に Chrome Web Store・store listing・description などの英語の語が入っている（AI が読む文言は英語に統一）

use edictora::cancel::CancelToken;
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

/// 入力の文字列をそのまま送り、返ってきた出力の各行を JSON として返す
fn exchange_text(dir_name: &str, input: String) -> Vec<Value> {
    let dir = work_dir(dir_name);
    let mut output = Vec::new();
    mcp::serve(
        std::io::Cursor::new(input),
        &mut output,
        test_paths(&dir),
        &no_browser,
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
    fn ツールは5つで順序が決まっている() {
        let names: Vec<String> = tools()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();

        assert_eq!(
            names,
            [
                "edictora_list_items",
                "edictora_diff",
                "edictora_pull",
                "edictora_push",
                "edictora_submit"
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
        let missing: Vec<String> = tool_definitions()
            .iter()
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
                    "Exit code: 2 (invalid arguments or config (Chrome was not opened))"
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
                "Exit code: 2 (invalid arguments or config (Chrome was not opened))\n"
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

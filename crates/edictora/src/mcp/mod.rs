//! MCP サーバー（`edictora mcp`）。標準入出力で改行区切りの JSON-RPC 2.0 を話す。
//!
//! 目的: AI エージェント（Claude Code・Codex など）が、Chrome Web Store と Firefox アドオン（AMO）の掲載情報（説明文・URL）を
//! 直したいときに Edictora の存在に気付き、正しい使い方で呼べるようにする。
//! 2026-11-15、別の作業の AI が Edictora を知らずに、期限切れの CWS メタデータ API を探していた。
//! さらに CLI を使ったときは `--show-browser` を付けて、利用者の画面にウィンドウを出してしまった。
//!
//! 設計:
//! - ツールの中身は [`CliApp::run`] をそのまま呼ぶ（引数の配列を組み立て、出力をメモリで受ける）。
//!   設定の検証・終了コード・publisherId の伏せ字・書き込みの安全策・実行中ロック・失敗時のページのスナップショット保存を、
//!   CLI と同じ実装で使うため。手順を二重に持たない。
//! - **画面表示・ログイン・プロファイルや chrome.exe の指定は、ツールに持たせない。** `--show-browser` を
//!   選べないようにし、通常は利用者の画面に Chrome が出ない形でしか呼べなくする。**唯一の例外**として、入口の
//!   確認で再ログインが要ると分かったときだけ、CLI 側（`open_logged_in`）が表示つきの Chrome を自動で開いて
//!   ログインを待つ（最大 10 分。済めば閉じて続ける。失敗は終了コード 5）。ツールの引数では制御できない。
//!   スキーマに無い引数は、黙って無視せずエラーにする。
//! - 書き込み（push / submit）は `confirm: true` が無ければ実行しない（CLI の `--yes` と同じ）。
//!   ツールには `destructiveHint` を付け、クライアントに利用者の承認を求めさせる。
//! - ツールの実行は 1 本の作業スレッドで 1 件ずつ行う（同じプロファイルの Chrome を同時に開かないため）。
//!   受信はその間も続け、`notifications/cancelled` で実行中の呼び出しを中断できる（Chrome は正常終了させる）。
//! - 標準出力には JSON-RPC のメッセージ以外を書かない（ログはファイル、Chrome の出力は捨てている）。
//! - `edictora_amo_*`（Firefox アドオン = AMO の掲載情報）の 3 ツールも同じ薄い皮で、`amo <action>` の引数を渡す。
//!   `push` は `item` と `confirm: true` が必須。認証は環境変数 `AMO_JWT_*` を `main` が読んで [`AmoApiSetup`] で渡す。
//! - `edictora_api_*`（Chrome Web Store API）の 10 ツールも、同じく `CliApp::run` に `api <action>` の引数を渡す薄い皮。
//!   Chrome は開かず、認証は環境変数 `CWS_*`（クライアント側が MCP サーバーの env に設定する）。環境変数は `main` が読んで
//!   `serve` へ [`CwsApiSetup`] で渡す。書き込み系 6 つは `confirm: true` が無ければ CLI を呼ぶ前に誤りにする
//!   （rollback の `validateOnly: true` だけは検証のみなので `confirm` が要らない）。
//!   値は必ず `--opt=value` の 1 引数で渡し、`reason` に `--yes` が入っていてもオプションとして解釈されないようにする。
//! - 実行中ロック（`edictora-running.lock`）は、`main` がサーバーの生存期間中ずっと共有で持つ（呼び出しの中の
//!   `CliApp::run` も同じファイルを共有で開き直すが、共有同士なので両立する）。Velopack の `Update.exe apply` は
//!   インストール先から動いている他のプロセスを強制終了するので、待機中でも止められるとクライアントの
//!   セッションから Edictora が消える。サーバーが動いている間、更新は適用を見送り（`AppInUse`）、
//!   ログオン時の更新用 exe が間を空けて試し直し、それでも動いていれば次のログオンへ回る。

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};

use crate::amo_api::AmoApiSetup;
use crate::app_paths::AppPaths;
use crate::cancel::CancelToken;
use crate::cli::{BrowserOpener, CliApp, exit_codes};
use crate::config;
use crate::cws_api::CwsApiSetup;
use crate::logging::{LogLevel, log, log_error_detail, redact, redact_account};

/// 対応するプロトコルの版（新しい順）。クライアントの要求が含まれていればそれを、無ければ先頭を返す
pub const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// `edictora mcp` で起動されたか（`mcp` だけ。ほかの引数があれば CLI の誤りとして扱う）
pub fn is_mcp_command<S: AsRef<str>>(args: &[S]) -> bool {
    args.len() == 1 && args[0].as_ref().eq_ignore_ascii_case("mcp")
}

/// initialize で返す、サーバーの使い方の案内（クライアントが AI に渡す文言なので英語に統一する）
const INSTRUCTIONS: &str = "Edictora compares Chrome Web Store (CWS) store listings (the store description, official URL, homepage URL, support URL, and category) \
with the source files in each extension repository and fixes them in bulk. Store images (store icon, screenshots, small promo tile, marquee) are handled too: narrow with only (text|images|privacy|distribution) and imageScope (all|global|localized); image updates never submit for review. The Privacy practices tab (single purpose description, permission justifications, data usage disclosure, privacy policy URL) is handled too: only=privacy narrows to it; it is written as a draft and never submitted for review. The language field of items without _locales (items[].language) and the visibility on the Distribution tab (items[].visibility: public or unlisted; only=distribution) are handled the same way. Creating a new item is not available here: the user runs `edictora create --package <zip> --yes` in a terminal (a created draft cannot be deleted). The CWS API cannot read or write store listings, \
so Edictora drives the Developer Dashboard with a dedicated Chrome profile running without a window (headless) in normal operation (only the sign-in window described below is visible). \
To view or fix store listings, first call edictora_list_items to check the items and languages, review the differences with edictora_diff, \
then use edictora_push (confirm: true saves as draft) and edictora_submit (confirm: true submits for review, one item at a time). \
Ask the user before writing or submitting for review. If the dashboard sign-in has expired, Edictora opens a visible Chrome window for the user to sign in and waits for it (up to 10 minutes) before continuing, so tell the user to expect that window; if the wait fails, ask the user to run `edictora login` in a terminal. \
When something fails, investigate with the error message in the result (it includes the covering element and the viewport size) \
and the failure page snapshots (text files listing roles, names, values, states and rectangles of the visible elements; %LOCALAPPDATA%\\Edictora.Data\\diagnostics). \
The edictora_api_* tools use the Chrome Web Store API (v2) instead of the dashboard: they never open Chrome, never read the config file, and authenticate with the environment variables CWS_CLIENT_ID, CWS_CLIENT_SECRET, CWS_REFRESH_TOKEN and CWS_PUBLISHER_ID (set them in the env of this MCP server on the client side, for example in Toolport; a missing variable is reported by name only). \
They upload extension packages (ZIP), publish a draft for review (edictora_api_publish submits the uploaded draft for review), check status, cancel a pending submission, set the staged rollout percentage, roll back, and read reviews, the rating summary and metrics. They cannot read or write store listings (use edictora_diff and edictora_push). \
Write tools need confirm: true; ask the user first. If a write tool returns exit code 6 (outcome unknown), the request may still be in flight, so wait a while, then run edictora_api_status before retrying and do not re-upload. \
The edictora_amo_* tools manage Firefox add-ons (AMO, addons.mozilla.org) listings from the amoAddons section of the config file: edictora_amo_pull shows the current values, edictora_amo_diff compares them with the source files, and edictora_amo_push (exactly one add-on and confirm: true) rewrites only what differs. They use the AMO API v5 instead of Chrome and authenticate with the environment variables AMO_JWT_ISSUER and AMO_JWT_SECRET (set them in the env of this MCP server on the client side; a missing variable is reported by name only). \
AMO may publish a write immediately without a review, so ask the user before edictora_amo_push. A write is refused (exit code 4) unless the add-on is an enabled extension whose status is public, nominated (awaiting review) or incomplete. Writes are never retried: after exit code 6 run edictora_amo_diff to see what was applied, and do not push again blindly.";

/// 案内（英語のみ）
fn instructions() -> &'static str {
    INSTRUCTIONS
}

/// 対象の指定（アイテムとロケール）の共通スキーマ
fn target_properties() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert(
        "items".into(),
        json!({
            "type": "array",
            "items": { "type": "string" },
            "description": "Target item IDs (32 lowercase letters). Omit for all items in the config file"
        }),
    );
    m.insert(
        "locales".into(),
        json!({
            "type": "array",
            "items": { "type": "string" },
            "description": "Target locales (e.g. ja, en, pt-BR). Omit for all locales in the config file. Also selects the languages of localized screenshots"
        }),
    );
    m.insert(
        "only".into(),
        json!({
            "type": "string",
            "enum": ["text", "images", "privacy", "distribution"],
            "description": "What to process: text (description, URLs, category, and language), images (store images: store icon, screenshots, small tile, marquee), privacy (the Privacy practices tab: single purpose, permission justifications, data usage), or distribution (the Distribution tab: visibility public/unlisted). Omit for all"
        }),
    );
    m.insert(
        "imageScope".into(),
        json!({
            "type": "string",
            "enum": ["all", "global", "localized"],
            "description": "Which images: all (default), global (store icon, small tile, marquee, global screenshots), or localized (localized screenshots only). Use global for items with a single language"
        }),
    );
    m
}

/// ツール 1 件の定義
fn tool(
    name: &str,
    title: &str,
    description: &str,
    properties: Map<String, Value>,
    required: &[&str],
    read_only: bool,
) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false
        },
        "annotations": {
            "title": title,
            "readOnlyHint": read_only,
            "destructiveHint": !read_only,
            "idempotentHint": read_only,
            // 外部サービス（Chrome Web Store のダッシュボード）を操作する
            "openWorldHint": true
        }
    })
}

/// 公開するツールの一覧（`tools/list` の結果）。
/// 説明は表示言語によらず英語に固定する（ASCII だけ。AI が読む文言は英語に統一する方針）。
/// 検索で見つかる語（Chrome Web Store・store listing・description）を入れる。
/// ツール名・引数名・スキーマも言語によらず同じ
pub fn tool_definitions() -> Vec<Value> {
    let mut push_props = target_properties();
    push_props.insert(
        "confirm".into(),
        json!({
            "type": "boolean",
            "description": "Only when true, updates the fields and saves as draft. If false or omitted, shows the differences and stops (the CLI's --yes). Set it to true only after the user approves"
        }),
    );
    let mut submit_props = Map::new();
    submit_props.insert(
        "item".into(),
        json!({
            "type": "string",
            "description": "The item ID to submit for review (exactly one)"
        }),
    );
    submit_props.insert(
        "confirm".into(),
        json!({
            "type": "boolean",
            "description": "Confirmation to submit for review. Must be true (set it to true only after the user approves)"
        }),
    );

    let mut tools = vec![
        tool(
            "edictora_list_items",
            "Edictora: list target items",
            "Chrome Web Store (CWS) store listing description and URLs: shows the extensions registered in the Edictora config file (item ID and name) \
                 and, for each locale, the source files and target fields. Does not open a browser. Call this first before working with store listings.",
            Map::new(),
            &[],
            true,
        ),
        tool(
            "edictora_diff",
            "Edictora: store listing differences",
            "Chrome Web Store (CWS) store listing description, URLs, and images (store icon, screenshots, small tile, marquee): reads the current values from the Developer Dashboard \
                 and shows the differences from the source files in each repository (the Privacy practices tab and the Distribution tab too; read-only. Chrome runs without a window and does not appear on screen, except that if the dashboard sign-in has expired a visible Chrome window for signing in opens). \
                 Differences are not a failure (exit code 3).",
            target_properties(),
            &[],
            true,
        ),
        tool(
            "edictora_pull",
            "Edictora: current store listing",
            "Chrome Web Store (CWS) store listing description and URLs (and the Privacy practices tab fields, language, and visibility written in the config): shows the current values on the dashboard as they are (read-only. Chrome does not appear on screen, except that if the dashboard sign-in has expired a visible Chrome window for signing in opens).",
            target_properties(),
            &[],
            true,
        ),
        tool(
            "edictora_push",
            "Edictora: save store listing to match source files",
            "Chrome Web Store (CWS) store listing description, image, and Privacy practices tab update: updates only the fields and images that differ from the source files, saves as draft, \
                 then reloads and verifies (images are replaced whole slot by slot; only=images / imageScope narrow it; only=privacy limits it to the Privacy practices tab; only=distribution to the visibility). Without confirm: true it shows the differences and stops. If the item cannot be written (for example, pending review) \
                 it stops without writing to that item (exit code 4); items or image slots processed earlier in the same run may already be saved, so check Result and Progress. Does not submit for review (use edictora_submit).",
            push_props,
            &[],
            false,
        ),
        tool(
            "edictora_submit",
            "Edictora: submit for review",
            "Chrome Web Store (CWS) store listing submit for review: submits one item for review (cannot be undone) after its description and URLs are saved. \
                 item and confirm: true are required. Does not change the publish-automatically setting.",
            submit_props,
            &["item", "confirm"],
            false,
        ),
    ];
    // 掲載情報（ダッシュボード）の 5 ツールの後ろに、Chrome Web Store API の 10 ツール、AMO の 3 ツールを並べる
    tools.extend(api_tool_definitions());
    tools.extend(amo_tool_definitions());
    tools
}

/// AMO ツールに共通の `locales`
fn amo_locales_property(map: &mut Map<String, Value>) {
    map.insert(
        "locales".into(),
        json!({
            "type": "array",
            "items": { "type": "string" },
            "description": "Target locales (e.g. en-US, ja). Omit for all locales written in the config file. Only the per-locale text fields are narrowed (categories, tags, screenshots and the icon are shared by all locales)"
        }),
    );
}

/// Firefox add-ons (AMO) の 3 ツール（読み取り 2・書き込み 1）。CLI の `edictora amo <action>` の薄い皮で、Chrome は開かない。
/// 説明は ASCII の英語で、「Firefox add-ons」「AMO」などの検索語を入れる
fn amo_tool_definitions() -> Vec<Value> {
    let mut read_props = Map::new();
    read_props.insert(
        "items".into(),
        json!({
            "type": "array",
            "items": { "type": "string" },
            "description": "Target add-ons (slug, GUID or numeric ID as written in the amoAddons config). Omit for all add-ons in the config file"
        }),
    );
    amo_locales_property(&mut read_props);

    let mut push_props = Map::new();
    push_props.insert(
        "item".into(),
        json!({
            "type": "string",
            "description": "The add-on to update (slug, GUID or numeric ID as written in the amoAddons config). Exactly one add-on"
        }),
    );
    amo_locales_property(&mut push_props);
    push_props.insert(
        "confirm".into(),
        json!({
            "type": "boolean",
            "description": "Required to write. Must be true (set it only after the user approves). AMO may publish the changes immediately without a review"
        }),
    );

    vec![
        tool(
            "edictora_amo_pull",
            "Edictora: show Firefox add-on listing (AMO)",
            "Firefox add-ons (AMO, addons.mozilla.org) listing: shows the current store values (name, summary, description, URLs, privacy policy, categories, tags, screenshots, icon) of the add-ons \
             written in the amoAddons config. Uses the AMO API v5 with the environment variables AMO_JWT_ISSUER and AMO_JWT_SECRET; never opens Chrome. Read-only.",
            read_props.clone(),
            &[],
            true,
        ),
        tool(
            "edictora_amo_diff",
            "Edictora: compare Firefox add-on listing (AMO)",
            "Firefox add-ons (AMO, addons.mozilla.org) listing: compares the current store values with the source files in the config (amoAddons) and shows the differences (exit code 3 means differences found). \
             Never opens Chrome and writes nothing. Run it before edictora_amo_push and after an unknown outcome (exit code 6).",
            read_props,
            &[],
            true,
        ),
        tool(
            "edictora_amo_push",
            "Edictora: update Firefox add-on listing (AMO)",
            "Firefox add-ons (AMO, addons.mozilla.org) listing update: rewrites only the fields, privacy policy, screenshots and icon that differ from the source files, for exactly one add-on. \
             item and confirm: true are required. It reads and compares first, and refuses unless the add-on is an enabled extension whose status is public, nominated (awaiting review) or incomplete (exit code 4). \
             AMO may publish the changes immediately without a review. Writes are never retried: on exit code 6 (outcome unknown) run edictora_amo_diff and do not push again blindly.",
            push_props,
            &["item", "confirm"],
            false,
        ),
    ]
}

/// AMO ツールの名前から CLI の action 名にする（AMO ツールでなければ None）
fn amo_action_of(tool_name: &str) -> Option<&'static str> {
    Some(match tool_name {
        "edictora_amo_pull" => "pull",
        "edictora_amo_diff" => "diff",
        "edictora_amo_push" => "push",
        _ => return None,
    })
}

/// AMO ツールの呼び出しを CLI の引数（`amo <action> --item=... ...`）にする。
/// 値は必ず `--opt=value` の 1 引数にする（アドオンの指定は slug なので `--yes` のような文字列も形式だけは通る。
/// 別のオプションとして解釈させない）。push は 1 件と `confirm: true` が必須
fn build_amo_cli_args(
    action: &str,
    args: &Map<String, Value>,
) -> std::result::Result<Vec<String>, ArgumentError> {
    let allowed: &[&str] = if action == "push" {
        &["item", "locales", "confirm"]
    } else {
        &["items", "locales"]
    };
    reject_unknown_arguments(args, allowed)?;
    let mut cli: Vec<String> = vec!["amo".into(), action.into()];
    if action == "push" {
        let item = match args.get("item") {
            Some(Value::String(s)) if !s.trim().is_empty() => valid_addon(s)?,
            _ => {
                return Err(ArgumentError(
                    "Specify exactly one add-on to update in item".to_string(),
                ));
            }
        };
        match args.get("confirm") {
            Some(Value::Bool(true)) => {}
            None | Some(Value::Null) | Some(Value::Bool(false)) => {
                return Err(ArgumentError(
                    "Writing to AMO requires confirm: true (set it only after the user approves)"
                        .to_string(),
                ));
            }
            Some(_) => {
                return Err(ArgumentError("confirm must be true or false".to_string()));
            }
        }
        cli.push(format!("--item={item}"));
    } else {
        for item in string_array(args, "items")? {
            cli.push(format!("--item={}", valid_addon(&item)?));
        }
    }
    for locale in string_array(args, "locales")? {
        cli.push(format!("--locale={}", valid_locale(&locale)?));
    }
    if action == "push" {
        cli.push("--yes".into());
    }
    Ok(cli)
}

/// アドオンの指定（slug・GUID・数値 id）の形式を CLI に渡す前に確かめる
fn valid_addon(value: &str) -> std::result::Result<String, ArgumentError> {
    let v = value.trim();
    if config::amo::is_valid_addon_ref(v) {
        Ok(v.to_string())
    } else {
        Err(ArgumentError(format!(
            "Add-ons must be given as a slug, a GUID such as {{...}} or a numeric ID: {v}"
        )))
    }
}

/// API ツールの引数 1 つのスキーマ
fn api_property(map: &mut Map<String, Value>, name: &str, schema: Value) {
    map.insert(name.to_string(), schema);
}

/// API ツールに共通の `item`
fn api_item_property(map: &mut Map<String, Value>) {
    api_property(
        map,
        "item",
        json!({
            "type": "string",
            "description": "The extension item ID (32 lowercase letters a-p). Exactly one item"
        }),
    );
}

/// 書き込みの API ツールに共通の `confirm`
fn api_confirm_property(map: &mut Map<String, Value>, what: &str) {
    api_property(
        map,
        "confirm",
        json!({
            "type": "boolean",
            "description": format!("Must be true to {what} (the CLI's --yes). Set it to true only after the user approves")
        }),
    );
}

/// publish と upload_and_publish に共通の、公開の指定
fn api_publish_properties(map: &mut Map<String, Value>) {
    api_property(
        map,
        "staged",
        json!({
            "type": "boolean",
            "description": "If true, stage the item for manual publishing after approval (STAGED_PUBLISH) instead of publishing right after approval. Default false"
        }),
    );
    api_property(
        map,
        "deployPercentage",
        json!({
            "type": "integer", "minimum": 0, "maximum": 100,
            "description": "Initial deploy percentage for a staged rollout (0-100)"
        }),
    );
    api_property(
        map,
        "skipReview",
        json!({
            "type": "boolean",
            "description": "Attempt to skip review if the extension qualifies. Default false"
        }),
    );
    api_property(
        map,
        "blockOnWarnings",
        json!({
            "type": "boolean",
            "description": "If true, the publish is blocked when the submission has warnings. Default false"
        }),
    );
}

/// ZIP のパス（絶対パスだけ）
fn api_zip_property(map: &mut Map<String, Value>) {
    api_property(
        map,
        "zipPath",
        json!({
            "type": "string",
            "description": "Absolute path to the extension package (ZIP file, at most 2 GiB, starting with PK)"
        }),
    );
}

/// Chrome Web Store API の 10 ツール（読み取り 4・書き込み 6）。
/// 説明は ASCII の英語で、「Chrome Web Store API」「package」「publish」などの検索語を入れる
fn api_tool_definitions() -> Vec<Value> {
    let mut status = Map::new();
    api_item_property(&mut status);

    let mut upload = Map::new();
    api_item_property(&mut upload);
    api_zip_property(&mut upload);
    api_confirm_property(&mut upload, "upload the package");

    let mut publish = Map::new();
    api_item_property(&mut publish);
    api_publish_properties(&mut publish);
    api_confirm_property(&mut publish, "submit the draft for review");

    let mut upload_and_publish = Map::new();
    api_item_property(&mut upload_and_publish);
    api_zip_property(&mut upload_and_publish);
    api_publish_properties(&mut upload_and_publish);
    api_property(
        &mut upload_and_publish,
        "preflight",
        json!({
            "type": "boolean",
            "description": "Check that the item exists before uploading (default true). Set false to skip the check"
        }),
    );
    api_confirm_property(
        &mut upload_and_publish,
        "upload the package and submit it for review",
    );

    let mut cancel = Map::new();
    api_item_property(&mut cancel);
    api_confirm_property(&mut cancel, "cancel the pending submission");

    let mut percent = Map::new();
    api_item_property(&mut percent);
    api_property(
        &mut percent,
        "percent",
        json!({
            "type": "integer", "minimum": 0, "maximum": 100,
            "description": "The new deploy percentage (0-100). Must be larger than the current target percentage"
        }),
    );
    api_confirm_property(&mut percent, "change the deploy percentage");

    let mut rollback = Map::new();
    api_item_property(&mut rollback);
    api_property(
        &mut rollback,
        "newVersion",
        json!({
            "type": "string",
            "description": "New version number for the re-published package (1 to 4 dot-separated integers). Must be higher than the currently published version"
        }),
    );
    api_property(
        &mut rollback,
        "reason",
        json!({
            "type": "string",
            "description": "Reason for the rollback (recorded for auditing and shown in the Developer Dashboard)"
        }),
    );
    api_property(
        &mut rollback,
        "targetVersion",
        json!({
            "type": "string",
            "description": "Previously published version to roll back to. Defaults to the last published version"
        }),
    );
    api_property(
        &mut rollback,
        "validateOnly",
        json!({
            "type": "boolean",
            "description": "If true, only validate (dry run) without rolling back; confirm is not needed. Run this first"
        }),
    );
    api_confirm_property(
        &mut rollback,
        "perform a real rollback (not needed with validateOnly: true)",
    );

    let mut reviews = Map::new();
    api_item_property(&mut reviews);
    api_property(
        &mut reviews,
        "pageSize",
        json!({ "type": "integer", "minimum": 1, "maximum": 200, "description": "Maximum reviews to return (1-200)" }),
    );
    api_property(
        &mut reviews,
        "pageToken",
        json!({ "type": "string", "description": "nextPageToken from a previous call. Keep all other parameters identical when paginating" }),
    );
    api_property(
        &mut reviews,
        "orderBy",
        json!({ "type": "string", "description": "Comma-separated sort fields: 'rating' (asc by default, or 'rating desc') and 'create_time desc'. Example: 'create_time desc'" }),
    );
    api_property(
        &mut reviews,
        "filter",
        json!({ "type": "string", "description": "Filter expression. Only rating equality is supported, e.g. 'rating = 1'" }),
    );

    let mut rating = Map::new();
    api_item_property(&mut rating);

    let mut metrics = Map::new();
    api_item_property(&mut metrics);
    api_property(
        &mut metrics,
        "metrics",
        json!({
            "type": "array", "minItems": 1,
            "items": { "type": "string", "enum": crate::cws_api::query::METRICS },
            "description": "Metrics to query: installs, installs-7d, uninstalls, users (daily active), users-7d, impressions, page-views"
        }),
    );
    api_property(
        &mut metrics,
        "dimension",
        json!({
            "type": "string", "enum": crate::cws_api::query::DIMENSIONS,
            "description": "Optional single dimension to slice by (the API allows at most one)"
        }),
    );
    api_property(
        &mut metrics,
        "firstDate",
        json!({ "type": "string", "description": "First date (inclusive), YYYY-MM-DD. Omit for no lower bound" }),
    );
    api_property(
        &mut metrics,
        "lastDate",
        json!({ "type": "string", "description": "Last date (inclusive), YYYY-MM-DD. Omit for no upper bound" }),
    );
    api_property(
        &mut metrics,
        "pageSize",
        json!({ "type": "integer", "minimum": 1, "maximum": 1000, "description": "Maximum rows to return (1-1000)" }),
    );
    api_property(
        &mut metrics,
        "pageToken",
        json!({ "type": "string", "description": "nextPageToken from a previous call. Keep all other parameters identical when paginating" }),
    );

    vec![
        tool(
            "edictora_api_status",
            "Edictora API: item status",
            "Chrome Web Store API: fetches the current status of an extension item (published and submitted revision state, deploy percentage, version, takedown and warning flags, last upload state) with a short summary. \
             Read-only; does not open Chrome. Needs the CWS_* environment variables. Use it to check the result before retrying after exit code 6.",
            status,
            &["item"],
            true,
        ),
        tool(
            "edictora_api_upload",
            "Edictora API: upload a package",
            "Chrome Web Store API: uploads an extension package (ZIP) as the draft of an existing item. Success is reported only when the upload completion is confirmed; a package still processing or an unknown outcome returns exit code 6 \
             (do not re-upload; the request may still be in flight, so wait a while and then check edictora_api_status). A server error (5xx) is also treated as an unknown outcome. New items cannot be created through the API. Does not publish (use edictora_api_publish). item, zipPath and confirm: true are required.",
            upload,
            &["item", "zipPath", "confirm"],
            false,
        ),
        tool(
            "edictora_api_publish",
            "Edictora API: publish the draft",
            "Chrome Web Store API: publish the uploaded draft of an item, which submits it for review (immediate publish after approval, or staged publish with staged: true; optional initial deployPercentage, skipReview, blockOnWarnings). \
             item and confirm: true are required. Ask the user first.",
            publish,
            &["item", "confirm"],
            false,
        ),
        tool(
            "edictora_api_upload_and_publish",
            "Edictora API: upload a package and publish",
            "Chrome Web Store API: one-shot release: optional preflight check that the item exists, upload the package (ZIP), verify the upload completed, publish the draft for review, then read the status once (no polling). \
             Stops without publishing if the upload failed or its completion is unconfirmed. If publish fails after the upload, the draft is already uploaded: do not re-upload; run edictora_api_publish alone (check edictora_api_status first if the outcome is unknown). \
             item, zipPath and confirm: true are required. Ask the user first.",
            upload_and_publish,
            &["item", "zipPath", "confirm"],
            false,
        ),
        tool(
            "edictora_api_cancel_submission",
            "Edictora API: cancel the pending submission",
            "Chrome Web Store API: cancels the submission that is pending review. Use it only when the user wants it; otherwise wait for the review to finish. item and confirm: true are required.",
            cancel,
            &["item", "confirm"],
            false,
        ),
        tool(
            "edictora_api_deploy_percentage",
            "Edictora API: set the rollout percentage",
            "Chrome Web Store API: sets the deploy percentage of the published version for a staged rollout. The new value must be larger than the current target percentage, and the item needs 10,000 or more seven-day active users. \
             item, percent and confirm: true are required.",
            percent,
            &["item", "percent", "confirm"],
            false,
        ),
        tool(
            "edictora_api_rollback",
            "Edictora API: roll back the published version",
            "Chrome Web Store API: rolls back the published package to a previously published version, re-published under a new higher version number. \
             WARNING: a real rollback goes live to all users within about a minute without review, discards pending and staged submissions, and aborts a percentage rollout. \
             Run it with validateOnly: true first (a dry run that needs no confirm), and do a real rollback only after the user approves with confirm: true. item, newVersion and reason are required.",
            rollback,
            &["item", "newVersion", "reason"],
            false,
        ),
        tool(
            "edictora_api_reviews",
            "Edictora API: user reviews",
            "Chrome Web Store API: fetches user reviews of an item (rating, comment, author, time) with pagination, sorting and a rating filter. Read-only.",
            reviews,
            &["item"],
            true,
        ),
        tool(
            "edictora_api_rating_summary",
            "Edictora API: rating summary",
            "Chrome Web Store API: fetches the rating summary of an item (average rating, rating counts per star, number of reviews with text). Read-only.",
            rating,
            &["item"],
            true,
        ),
        tool(
            "edictora_api_metrics",
            "Edictora API: store metrics",
            "Chrome Web Store API: queries store metrics of an item (installs, uninstalls, daily and 7-day users, impressions, page views) over an optional date range, optionally sliced by one dimension (os, country, language, app-version, install-source, UTM, and so on). Read-only. metrics (at least one) is required.",
            metrics,
            &["item", "metrics"],
            true,
        ),
    ]
}

/// ツールの引数の誤り（JSON-RPC のエラーではなく、ツールの結果 isError: true で返す）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgumentError(pub String);

/// スキーマに無い引数は黙って無視しない（show_browser などを渡されても効かないことを、はっきり返す）。
/// 許可する引数が無いツールは「none」と示す
fn reject_unknown_arguments(
    args: &Map<String, Value>,
    allowed: &[&str],
) -> std::result::Result<(), ArgumentError> {
    if let Some(unknown) = args.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(ArgumentError(format!(
            "Argument {unknown} is not allowed (allowed: {}). Showing the browser, signing in, and choosing a profile are not available from this tool",
            if allowed.is_empty() {
                "none".to_string()
            } else {
                allowed.join(", ")
            }
        )));
    }
    Ok(())
}

/// 引数 `key` を文字列の配列として読む（無い・null は空）。配列でない・文字列以外を含むときは誤り
fn string_array(
    args: &Map<String, Value>,
    key: &str,
) -> std::result::Result<Vec<String>, ArgumentError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| ArgumentError(format!("{key} must be an array of strings")))
            })
            .collect(),
        Some(_) => Err(ArgumentError(format!("{key} must be an array of strings"))),
    }
}

/// ツールの呼び出しを CLI の引数の配列に変換する。`edictora_list_items` は `Ok(None)`（CLI を通さない）
pub fn build_cli_args(
    name: &str,
    arguments: &Value,
) -> std::result::Result<Option<Vec<String>>, ArgumentError> {
    let empty = Map::new();
    let args = match arguments {
        Value::Null => &empty,
        Value::Object(m) => m,
        _ => {
            return Err(ArgumentError("arguments must be an object".to_string()));
        }
    };
    if let Some(action) = api_action_of(name) {
        return build_api_cli_args(action, args).map(Some);
    }
    if let Some(action) = amo_action_of(name) {
        return build_amo_cli_args(action, args).map(Some);
    }
    let allowed: &[&str] = match name {
        "edictora_list_items" => &[],
        "edictora_diff" | "edictora_pull" => &["items", "locales", "only", "imageScope"],
        "edictora_push" => &["items", "locales", "only", "imageScope", "confirm"],
        "edictora_submit" => &["item", "confirm"],
        _ => {
            return Err(ArgumentError(format!("Unknown tool: {name}")));
        }
    };
    reject_unknown_arguments(args, allowed)?;

    let confirm = match args.get("confirm") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(ArgumentError("confirm must be true or false".to_string()));
        }
    };

    let mut cli: Vec<String> = match name {
        "edictora_list_items" => return Ok(None),
        "edictora_diff" => vec!["diff".into()],
        "edictora_pull" => vec!["pull".into()],
        "edictora_push" => vec!["push".into()],
        _ => {
            // edictora_submit: 1 件と確認が必須（CLI の検査より前に、分かりやすい文で止める）
            let item = match args.get("item") {
                Some(Value::String(s)) if !s.trim().is_empty() => valid_item(s)?,
                _ => {
                    return Err(ArgumentError(
                        "Specify exactly one item ID to submit for review in item".to_string(),
                    ));
                }
            };
            if !confirm {
                return Err(ArgumentError(
                    "Submitting for review requires confirm: true (set it only after the user approves)"
                    .to_string(),
                ));
            }
            return Ok(Some(vec![
                "submit".into(),
                "--item".into(),
                item,
                "--yes".into(),
            ]));
        }
    };
    for item in string_array(args, "items")? {
        cli.push("--item".into());
        cli.push(valid_item(&item)?);
    }
    for locale in string_array(args, "locales")? {
        cli.push("--locale".into());
        cli.push(valid_locale(&locale)?);
    }
    // 対象の種類と画像の範囲（CLI の --only / --image-scope）。値は列挙に限る（他の値は CLI のオプションと解釈させない）
    for (key, flag, allowed) in [
        (
            "only",
            "--only",
            &["text", "images", "privacy", "distribution"][..],
        ),
        (
            "imageScope",
            "--image-scope",
            &["all", "global", "localized"][..],
        ),
    ] {
        match args.get(key) {
            None | Some(Value::Null) => {}
            Some(Value::String(v)) if allowed.contains(&v.trim()) => {
                cli.push(flag.into());
                cli.push(v.trim().to_string());
            }
            Some(_) => {
                return Err(ArgumentError(format!(
                    "{key} must be one of: {}",
                    allowed.join(", ")
                )));
            }
        }
    }
    if name == "edictora_push" && confirm {
        cli.push("--yes".into());
    }
    Ok(Some(cli))
}

/// API ツールの名前から CLI の action 名にする（API ツールでなければ None）
fn api_action_of(tool_name: &str) -> Option<&'static str> {
    Some(match tool_name {
        "edictora_api_status" => "status",
        "edictora_api_upload" => "upload",
        "edictora_api_publish" => "publish",
        "edictora_api_upload_and_publish" => "upload-and-publish",
        "edictora_api_cancel_submission" => "cancel-submission",
        "edictora_api_deploy_percentage" => "deploy-percentage",
        "edictora_api_rollback" => "rollback",
        "edictora_api_reviews" => "reviews",
        "edictora_api_rating_summary" => "rating-summary",
        "edictora_api_metrics" => "metrics",
        _ => return None,
    })
}

/// API ツールが受け付ける引数（`item` を含む。書き込み系は `confirm` も）
fn api_allowed_arguments(action: &str) -> &'static [&'static str] {
    match action {
        "status" | "rating-summary" => &["item"],
        "upload" => &["item", "zipPath", "confirm"],
        "publish" => &[
            "item",
            "staged",
            "deployPercentage",
            "skipReview",
            "blockOnWarnings",
            "confirm",
        ],
        "upload-and-publish" => &[
            "item",
            "zipPath",
            "staged",
            "deployPercentage",
            "skipReview",
            "blockOnWarnings",
            "preflight",
            "confirm",
        ],
        "cancel-submission" => &["item", "confirm"],
        "deploy-percentage" => &["item", "percent", "confirm"],
        "rollback" => &[
            "item",
            "newVersion",
            "reason",
            "targetVersion",
            "validateOnly",
            "confirm",
        ],
        "reviews" => &["item", "pageSize", "pageToken", "orderBy", "filter"],
        "metrics" => &[
            "item",
            "metrics",
            "dimension",
            "firstDate",
            "lastDate",
            "pageSize",
            "pageToken",
        ],
        // `api_action_of` が返す action は上の 10 個だけなので、ここには来ない（来ても引数は何も許さない）
        _ => &[],
    }
}

/// API ツールの呼び出しを CLI の引数（`api <action> --item=... ...`）にする。
/// 値は必ず `--opt=value` の 1 引数にする（値が `--yes` のような文字列でも、別のオプションとして解釈させない）。
/// 値そのものの検査（範囲・形式・列挙）は CLI の引数の解釈が通信の前に行う。ここでは型と、
/// 確認（`confirm`）・絶対パスのように MCP の入口で止めるものだけを検査する
fn build_api_cli_args(
    action: &str,
    args: &Map<String, Value>,
) -> std::result::Result<Vec<String>, ArgumentError> {
    reject_unknown_arguments(args, api_allowed_arguments(action))?;

    let text = |key: &str| -> std::result::Result<Option<String>, ArgumentError> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(ArgumentError(format!("{key} must be a string"))),
        }
    };
    let flag = |key: &str| -> std::result::Result<bool, ArgumentError> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(false),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(ArgumentError(format!("{key} must be true or false"))),
        }
    };
    let integer = |key: &str| -> std::result::Result<Option<String>, ArgumentError> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Number(n)) if n.is_u64() => Ok(Some(n.to_string())),
            Some(_) => Err(ArgumentError(format!(
                "{key} must be a non-negative integer"
            ))),
        }
    };

    let item = match args.get("item") {
        Some(Value::String(s)) if !s.trim().is_empty() => valid_item(s)?,
        _ => {
            return Err(ArgumentError(
                "Specify exactly one item ID in item".to_string(),
            ));
        }
    };

    // 確認: 書き込みは confirm: true が要る。rollback だけ validateOnly: true（検証のみ）なら要らない
    let confirm = flag("confirm")?;
    let validate_only = action == "rollback" && flag("validateOnly")?;
    let writes = matches!(
        action,
        "upload"
            | "publish"
            | "upload-and-publish"
            | "cancel-submission"
            | "deploy-percentage"
            | "rollback"
    );
    if writes && !confirm && !validate_only {
        return Err(ArgumentError(if action == "rollback" {
            "A real rollback requires confirm: true (set it only after the user approves). Use validateOnly: true for a dry run, which needs no confirm".to_string()
        } else {
            "This tool changes Chrome Web Store data and requires confirm: true (set it only after the user approves)".to_string()
        }));
    }

    let mut cli: Vec<String> = vec!["api".into(), action.into(), format!("--item={item}")];
    // 値のあるオプションを足す（未指定は足さない）
    let push_value = |cli: &mut Vec<String>, option: &str, value: Option<String>| {
        if let Some(v) = value {
            cli.push(format!("{option}={v}"));
        }
    };

    if matches!(action, "upload" | "upload-and-publish") {
        let Some(zip) = text("zipPath")? else {
            return Err(ArgumentError(
                "zipPath is required (an absolute path)".to_string(),
            ));
        };
        if !std::path::Path::new(&zip).is_absolute() {
            return Err(ArgumentError(
                "zipPath must be an absolute path".to_string(),
            ));
        }
        push_value(&mut cli, "--zip", Some(zip));
    }
    if matches!(action, "publish" | "upload-and-publish") {
        if flag("staged")? {
            cli.push("--staged".into());
        }
        push_value(
            &mut cli,
            "--deploy-percentage",
            integer("deployPercentage")?,
        );
        if flag("skipReview")? {
            cli.push("--skip-review".into());
        }
        if flag("blockOnWarnings")? {
            cli.push("--block-on-warnings".into());
        }
    }
    if action == "upload-and-publish" && matches!(args.get("preflight"), Some(Value::Bool(false))) {
        cli.push("--no-preflight".into());
    } else if action == "upload-and-publish" {
        // preflight は真偽値だけ（型の誤りは黙って通さない）
        flag("preflight")?;
    }
    if action == "deploy-percentage" {
        push_value(&mut cli, "--percent", integer("percent")?);
    }
    if action == "rollback" {
        push_value(&mut cli, "--new-version", text("newVersion")?);
        push_value(&mut cli, "--reason", text("reason")?);
        push_value(&mut cli, "--target-version", text("targetVersion")?);
        if validate_only {
            cli.push("--validate-only".into());
        }
    }
    if action == "reviews" {
        push_value(&mut cli, "--page-size", integer("pageSize")?);
        push_value(&mut cli, "--page-token", text("pageToken")?);
        push_value(&mut cli, "--order-by", text("orderBy")?);
        push_value(&mut cli, "--filter", text("filter")?);
    }
    if action == "metrics" {
        match args.get("metrics") {
            Some(Value::Array(list)) if !list.is_empty() => {
                for m in list {
                    let Some(m) = m.as_str() else {
                        return Err(ArgumentError(
                            "metrics must be an array of strings".to_string(),
                        ));
                    };
                    cli.push(format!("--metric={m}"));
                }
            }
            _ => {
                return Err(ArgumentError(
                    "metrics must be a non-empty array of metric names".to_string(),
                ));
            }
        }
        push_value(&mut cli, "--dimension", text("dimension")?);
        push_value(&mut cli, "--first-date", text("firstDate")?);
        push_value(&mut cli, "--last-date", text("lastDate")?);
        push_value(&mut cli, "--page-size", integer("pageSize")?);
        push_value(&mut cli, "--page-token", text("pageToken")?);
    }
    // 確認済みの書き込み（検証のみの rollback には付けない）
    if writes && confirm && !validate_only {
        cli.push("--yes".into());
    }
    Ok(cli)
}

/// アイテム ID の形式を CLI に渡す前に確かめる。
/// 値として `--yes` や `--show-browser` を渡されても、CLI のオプションとして解釈される余地を残さないため
/// （CLI 側も形式を検査するが、ここでは MCP の入口で先に止め、理由をはっきり返す）
fn valid_item(value: &str) -> std::result::Result<String, ArgumentError> {
    let v = value.trim();
    if config::is_valid_item_id(v) {
        Ok(v.to_string())
    } else {
        Err(ArgumentError(format!(
            "Item IDs must be 32-character CWS item IDs (lowercase a-p): {v}"
        )))
    }
}

/// ロケールの形式を CLI に渡す前に確かめる（理由は [`valid_item`] と同じ）
fn valid_locale(value: &str) -> std::result::Result<String, ArgumentError> {
    let v = config::normalize_locale_code(value);
    if config::is_valid_locale_code(&v) {
        Ok(v)
    } else {
        Err(ArgumentError(format!(
            "Locales must look like ja, en, or pt-BR: {}",
            value.trim()
        )))
    }
}

/// 終了コードの意味（結果の先頭に書く）
fn exit_code_meaning(code: i32) -> &'static str {
    match code {
        exit_codes::SUCCESS => "success",
        exit_codes::DIFFERENCES => "differences found (not a failure)",
        exit_codes::USAGE => {
            "invalid arguments, config or environment variables (Chrome was not opened and nothing was sent)"
        }
        exit_codes::BLOCKED => {
            "write aborted (pending review, state could not be determined, etc. The stopped target was not written; items processed earlier in this run may already be saved, so check Result and Progress)"
        }
        exit_codes::LOGIN_REQUIRED => "sign-in required",
        exit_codes::OUTCOME_UNKNOWN => {
            "Outcome unknown or partially applied: the request may still be in flight (after a cancel, a timeout or a server error), so wait a while, then check the current state before retrying (edictora_api_status for the CWS API tools, edictora_amo_diff for the AMO tools); do not re-upload or push again blindly"
        }
        exit_codes::CANCELLED => "cancelled",
        _ => "failure",
    }
}

/// CLI の実行結果を MCP のツールの結果にする（純粋関数）
pub fn tool_result_from_cli(code: i32, stdout: &str, stderr: &str) -> Value {
    let is_error = !matches!(code, exit_codes::SUCCESS | exit_codes::DIFFERENCES);
    let mut text = format!("Exit code: {code} ({})\n", exit_code_meaning(code));
    if code == exit_codes::LOGIN_REQUIRED {
        text.push_str("Either the automatic sign-in did not finish (a visible Chrome window was opened and waited for up to 10 minutes; it may have timed out, been closed, or been blocked by a windowless Chrome on the same profile) \
             or the sign-in expired in the middle of the work (no window is opened in that case). Calling this tool again opens a sign-in window if one is needed; if it keeps failing, \
             ask the user to run `edictora login` in a terminal and sign in with Chrome.\n");
    }
    let stdout = stdout.trim_end();
    let stderr = stderr.trim_end();
    if !stdout.is_empty() {
        text.push_str("\n--- Result ---\n");
        text.push_str(stdout);
        text.push('\n');
    }
    if !stderr.is_empty() {
        text.push_str("\n--- Progress and errors ---\n");
        text.push_str(stderr);
        text.push('\n');
    }
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error
    })
}

/// 誤りを伝えるツールの結果
fn tool_error(message: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}

/// `edictora_list_items`: 設定ファイルの対象を表示する（ブラウザを開かない）
fn list_items(paths: &AppPaths) -> Value {
    let config = match config::load(None, None, None, true, paths) {
        Ok(c) => c,
        Err(e) => {
            return tool_error(&format!(
                "Could not read the config file: {}\nConfig file location: {}",
                redact(&e.message()),
                paths.default_config_path().display()
            ));
        }
    };
    let mut text = format!(
        "Config file: {}\nItems: {}\n",
        config.source_path.display(),
        config.items.len()
    );
    // 設定がアプリ専用領域（MSIX パッケージ内の仮想化先）から読まれていれば知らせる
    // （この経路は CliApp を通らないので、ここでも確かめる。標準出力は JSON-RPC 専用なので結果の文面に含める）
    if let Some(warning) = crate::redirect::config_warning(&config.source_path) {
        text.push('\n');
        text.push_str(&warning);
        text.push('\n');
    }
    for item in &config.items {
        text.push_str(&format!(
            "\n- {} ({})\n  Repository: {}\n",
            item.display_name,
            item.item_id,
            item.base_directory.display()
        ));
        if let Some(category) = &item.category {
            text.push_str(&format!("  - category: {category}\n"));
        }
        if let Some(language) = &item.language {
            text.push_str(&format!("  - language: {language}\n"));
        }
        if let Some(visibility) = item.visibility {
            text.push_str(&format!("  - visibility: {}\n", visibility.key()));
        }
        if let Some(images) = &item.images {
            text.push_str(&format!("  - images: {}\n", summarize_images(images)));
        }
        if let Some(privacy) = &item.privacy {
            text.push_str(&format!("  - privacy: {}\n", summarize_privacy(privacy)));
        }
        for locale in &item.locales {
            text.push_str(&format!(
                "  - {}: {}\n",
                locale.code,
                summarize_locale(locale)
            ));
        }
    }
    json!({ "content": [{ "type": "text", "text": text }], "isError": false })
}

/// `images` 節の要約（設定に書かれたスロットを書いた順に「, 」で並べる）
fn summarize_images(images: &config::ImagesConfig) -> String {
    let mut slots = Vec::new();
    if images.icon.is_some() {
        slots.push("icon".to_string());
    }
    if images.small_tile.is_some() {
        slots.push("smallTile".to_string());
    }
    if images.marquee.is_some() {
        slots.push("marquee".to_string());
    }
    if let Some(g) = &images.global_screenshots {
        slots.push(format!("globalScreenshots ({} files)", g.len()));
    }
    for (code, files) in &images.localized_screenshots {
        slots.push(format!(
            "localizedScreenshots[{code}] ({} files)",
            files.len()
        ));
    }
    slots.join(", ")
}

/// `privacy` 節の要約（設定に書かれた欄を「; 」で並べる）
fn summarize_privacy(privacy: &config::PrivacyConfig) -> String {
    let mut parts = Vec::new();
    if let Some(s) = &privacy.single_purpose {
        parts.push(format!("singlePurpose <- {}", s.file_path.display()));
    }
    if let Some(list) = &privacy.permissions {
        let keys: Vec<&str> = list.iter().map(|(k, _)| k.as_str()).collect();
        parts.push(format!("permissions ({})", keys.join(", ")));
    }
    if let Some(remote) = &privacy.remote_code {
        parts.push(format!("remoteCode (uses: {})", remote.uses));
    }
    if let Some(usage) = &privacy.data_usage {
        parts.push(format!("dataUsage ({} kinds)", usage.collected.len()));
    }
    if let Some(url) = &privacy.policy_url {
        parts.push(format!(
            "policyUrl ({})",
            if url.is_empty() { "empty" } else { url }
        ));
    }
    parts.join("; ")
}

/// ロケール 1 つの要約（対象の欄。1 つも無ければ「(no target fields)」）
fn summarize_locale(locale: &config::LocaleConfig) -> String {
    let mut fields = Vec::new();
    if let Some(d) = &locale.description {
        fields.push(format!("Description <- {}", d.file_path.display()));
    }
    for field in locale.urls.keys() {
        fields.push(field.name().to_string());
    }
    if fields.is_empty() {
        "(no target fields)".to_string()
    } else {
        fields.join(", ")
    }
}

/// ツールを 1 件実行する（作業スレッドから呼ぶ）
fn run_tool(
    paths: &AppPaths,
    opener: &BrowserOpener<'_>,
    cws_api: &CwsApiSetup,
    amo_api: &AmoApiSetup,
    name: &str,
    cli_args: Option<Vec<String>>,
    cancel: &CancelToken,
) -> Value {
    let Some(cli_args) = cli_args else {
        return list_items(paths);
    };
    log(
        &format!("MCP: {name} を実行します（{}）", cli_args.join(" ")),
        LogLevel::Info,
    );
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = CliApp::new(&mut out, &mut err, paths.clone(), opener)
        .with_cws_api(cws_api)
        .with_amo_api(amo_api)
        .run(&cli_args, cancel);
    tool_result_from_cli(
        code,
        &String::from_utf8_lossy(&out),
        &String::from_utf8_lossy(&err),
    )
}

/// 作業スレッドへ渡す 1 件
struct Job {
    id: Value,
    name: String,
    cli_args: Option<Vec<String>>,
    cancel: CancelToken,
}

/// 呼び出しを 1 件実行して結果の JSON を返す（作業スレッドから呼ぶ）。
/// 開始前に取り消されていれば実行しない（この判定は panic の捕捉の外）
fn execute_job(
    paths: &AppPaths,
    opener: &BrowserOpener<'_>,
    cws_api: &CwsApiSetup,
    amo_api: &AmoApiSetup,
    name: &str,
    cli_args: Option<Vec<String>>,
    cancel: &CancelToken,
) -> Value {
    if cancel.is_cancelled() {
        return tool_result_from_cli(exit_codes::CANCELLED, "", "Cancelled before it started.");
    }
    // 想定外の panic で作業スレッドが止まると、以後の呼び出しに応答が返らず、
    // クライアントが上限まで待ち続ける。panic はその呼び出しの失敗として返し、次の呼び出しを受ける
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_tool(paths, opener, cws_api, amo_api, name, cli_args, cancel)
    }))
    .unwrap_or_else(|payload| {
        // 案内先のログに原因が残るよう、panic の内容も書く（アカウント情報は伏せる。write_line が publisherId も伏せる）
        let detail = redact_account(&panic_detail(&*payload));
        log_error_detail(&format!("MCP: {name} の実行中に内部エラー"), &detail);
        tool_error("Could not run because of an internal error (see the logs: %LOCALAPPDATA%\\Edictora.Data\\logs)")
    })
}

/// panic のペイロードから文字列を取り出す（`&str`、次に `String`）。
/// `Box<dyn Any + Send>` 自体を渡すと Box が Any として扱われ常に取得できなくなるため、呼び出し側は `&*payload` を渡す
fn panic_detail(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "（panic の内容を取得できません）".to_owned())
}

/// `initialize` の応答。クライアントが求めた版に対応していればその版、なければ最新の版を返す
fn initialize_result(params: &Value) -> Value {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let version = SUPPORTED_PROTOCOL_VERSIONS
        .iter()
        .find(|v| **v == requested)
        .copied()
        .unwrap_or(SUPPORTED_PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": "edictora",
            "title": "Edictora (Chrome Web Store and Firefox add-ons listings)",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": instructions()
    })
}

/// 書き出し（1 メッセージ = 1 行。受信と作業の両スレッドから使う）
fn send<W: Write>(writer: &Mutex<W>, message: &Value) {
    let mut w = writer.lock().unwrap_or_else(|p| p.into_inner());
    // serde_json の出力は改行を含まない（文字列中の改行は \n にエスケープされる）
    let _ = writeln!(w, "{message}");
    let _ = w.flush();
}

fn response(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error_response(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// JSON-RPC の id を表の鍵にする（数値と文字列を区別する）
fn id_key(id: &Value) -> String {
    id.to_string()
}

/// MCP サーバーを動かす。`input` が終わる（クライアントが閉じる）まで戻らない。
///
/// 入力が終わっても、受け付け済みの呼び出しは最後まで実行してから戻る（`echo … | edictora mcp` の
/// ように 1 件送ってすぐ閉じる使い方でも結果を返すため。途中で止めると書き込みが半端に終わることもある）。
/// 止めたい呼び出しは `notifications/cancelled` で中断する。各呼び出しには CLI と同じ上限つきの待ちがあるので、
/// いつまでも残ることはない。
pub fn serve<R: BufRead, W: Write + Send>(
    input: R,
    output: W,
    paths: AppPaths,
    opener: &(
         dyn Fn(
        &crate::dashboard::browser::DashboardBrowserOptions,
        &CancelToken,
    ) -> crate::Result<crate::dashboard::browser::DashboardBrowser>
             + Sync
     ),
    cws_api: &CwsApiSetup,
    amo_api: &AmoApiSetup,
) {
    let writer = Mutex::new(output);
    // 実行待ち・実行中の呼び出しの中断の合図（id → 合図）。完了したら作業スレッドが消す
    let running: Arc<Mutex<HashMap<String, CancelToken>>> = Arc::new(Mutex::new(HashMap::new()));
    let (tx, rx) = mpsc::channel::<Job>();

    std::thread::scope(|scope| {
        // ── 作業スレッド: 1 件ずつ実行する ──
        let worker_running = Arc::clone(&running);
        let writer_ref = &writer;
        let paths_ref = &paths;
        scope.spawn(move || {
            for Job {
                id,
                name,
                cli_args,
                cancel,
            } in rx
            {
                // 順序は契約: 結果の計算 → 実行中の表から削除 → 応答の送信
                let result = execute_job(
                    paths_ref, opener, cws_api, amo_api, &name, cli_args, &cancel,
                );
                worker_running
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&id_key(&id));
                send(writer_ref, &response(&id, result));
            }
        });

        // ── 受信（このスレッド）──
        for line in input.lines() {
            let Ok(line) = line else { break };
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let message: Value = match serde_json::from_str(line) {
                Ok(v) => v,
                Err(_) => {
                    send(
                        &writer,
                        &error_response(&Value::Null, -32700, "Cannot parse as JSON"),
                    );
                    continue;
                }
            };
            let Some(obj) = message.as_object() else {
                // 2025-06-18 で一括送信（配列）は廃止。古いクライアントにも 1 件ずつ送ってもらう
                send(
                    &writer,
                    &error_response(&Value::Null, -32600, "Send one request object at a time"),
                );
                continue;
            };
            let Some(method) = obj.get("method").and_then(Value::as_str) else {
                // こちらから要求は送らないので、応答が来ても捨てる
                continue;
            };
            let id = obj.get("id").cloned();
            let params = obj.get("params").cloned().unwrap_or(Value::Null);

            let Some(id) = id else {
                // 通知（応答しない）
                if method == "notifications/cancelled"
                    && let Some(request_id) = params.get("requestId")
                    && let Some(token) = running
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .get(&id_key(request_id))
                {
                    log("MCP: 呼び出しの取り消しを受けました", LogLevel::Info);
                    token.cancel();
                }
                continue;
            };

            match method {
                "initialize" => send(&writer, &response(&id, initialize_result(&params))),
                "ping" => send(&writer, &response(&id, json!({}))),
                "tools/list" => send(
                    &writer,
                    &response(&id, json!({ "tools": tool_definitions() })),
                ),
                "tools/call" => {
                    let name = params
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if !tool_definitions()
                        .iter()
                        .any(|t| t["name"].as_str() == Some(name.as_str()))
                    {
                        send(
                            &writer,
                            &error_response(&id, -32602, &format!("Unknown tool: {name}")),
                        );
                        continue;
                    }
                    let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
                    match build_cli_args(&name, &arguments) {
                        Err(ArgumentError(m)) => send(&writer, &response(&id, tool_error(&m))),
                        Ok(cli_args) => {
                            let cancel = CancelToken::new();
                            running
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .insert(id_key(&id), cancel.clone());
                            let _ = tx.send(Job {
                                id,
                                name,
                                cli_args,
                                cancel,
                            });
                        }
                    }
                }
                _ => send(
                    &writer,
                    &error_response(&id, -32601, &format!("Unknown method: {method}")),
                ),
            }
        }

        // ── 入力の終わり: 新しい呼び出しは来ない。受け付け済みのものを実行し終えたら作業スレッドが抜ける ──
        drop(tx);
    });
}

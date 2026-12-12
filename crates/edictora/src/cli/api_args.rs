//! `edictora api <action> --item <id> [オプション]` の引数の解釈。
//!
//! Chrome を開かない Chrome Web Store API 用のコマンド。形式の誤りは**すべて通信の前に** `Usage`（終了コード 2）で止める。
//! `args.rs` の `parse` は、先頭が `api` ならここへ委譲する。
//!
//! 守ること:
//! - `--item` は全 action で必須・ちょうど 1 回（複数アイテムの一括や `CWS_ITEM_ID` の既定は持たない）。
//!   `--config` / `--profile` / `--chrome` / `--show-browser` / `--locale` / `--only` は使えない（設定も Chrome も使わない）。
//! - 書き込み系は `--yes` が要り、読み取り系は `--yes` を受け付けない。rollback だけ `--validate-only`
//!   （検証だけ）のときは `--yes` が要らない。
//! - 値は範囲・形式・列挙を検査する。値に制御文字を含めない。`--name=value` 形式も受ける。
//! - `help` / `--help` / `-h` / `/?` と `version` / `--version` / `-v` は、ほかの誤りより先に処理する。
//!   ただしオプションの値（例: `--reason help`）は対象にしない。

use std::path::PathBuf;

use crate::config::is_valid_item_id;
use crate::cws_api::actions::{ApiAction, MAX_ZIP_BYTES};
use crate::cws_api::query::{
    DIMENSIONS, METRICS, MetricsQuery, PublishOptions, ReviewsQuery, RollbackOptions, parse_date,
};
use crate::error::{Error, Result};
use crate::{tr, trs};

/// action 名の一覧（案内の表示用）
pub const ACTION_NAMES: [&str; 10] = [
    "status",
    "upload",
    "publish",
    "upload-and-publish",
    "cancel-submission",
    "deploy-percentage",
    "rollback",
    "reviews",
    "rating-summary",
    "metrics",
];

/// 解釈済みの `api` コマンド
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiCommand {
    /// 対象のアイテム ID（小文字）
    pub item_id: String,
    /// 実行する操作
    pub action: ApiAction,
    /// `--yes` が付いていたか
    pub yes: bool,
}

/// `api` の後ろの解釈結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiParse {
    Help,
    Version,
    Command(ApiCommand),
}

/// 値を取るオプション
const VALUE_OPTIONS: [&str; 15] = [
    "--item",
    "--zip",
    "--deploy-percentage",
    "--percent",
    "--new-version",
    "--reason",
    "--target-version",
    "--page-size",
    "--page-token",
    "--order-by",
    "--filter",
    "--metric",
    "--dimension",
    "--first-date",
    "--last-date",
];

/// 値を取らないオプション
const FLAG_OPTIONS: [&str; 6] = [
    "--staged",
    "--skip-review",
    "--block-on-warnings",
    "--no-preflight",
    "--validate-only",
    "--yes",
];

/// action ごとに使えるオプション（`--item` は全 action）
fn allowed_options(action: &str) -> &'static [&'static str] {
    match action {
        "status" | "rating-summary" => &["--item"],
        "cancel-submission" => &["--item", "--yes"],
        "upload" => &["--item", "--zip", "--yes"],
        "publish" => &[
            "--item",
            "--staged",
            "--deploy-percentage",
            "--skip-review",
            "--block-on-warnings",
            "--yes",
        ],
        "upload-and-publish" => &[
            "--item",
            "--zip",
            "--staged",
            "--deploy-percentage",
            "--skip-review",
            "--block-on-warnings",
            "--no-preflight",
            "--yes",
        ],
        "deploy-percentage" => &["--item", "--percent", "--yes"],
        "rollback" => &[
            "--item",
            "--new-version",
            "--reason",
            "--target-version",
            "--validate-only",
            "--yes",
        ],
        "reviews" => &[
            "--item",
            "--page-size",
            "--page-token",
            "--order-by",
            "--filter",
        ],
        "metrics" => &[
            "--item",
            "--metric",
            "--dimension",
            "--first-date",
            "--last-date",
            "--page-size",
            "--page-token",
        ],
        _ => &[],
    }
}

/// 読み取りだけの action か（`--yes` を受け付けない）
fn is_read_only(action: &str) -> bool {
    matches!(action, "status" | "rating-summary" | "reviews" | "metrics")
}

fn actions_list() -> String {
    ACTION_NAMES.join(", ")
}

/// 値の位置を飛ばしながら、`--help` / `--version` 系のオプションを探す
fn find_help_or_version(args: &[&str]) -> Option<ApiParse> {
    let mut i = 0;
    while i < args.len() {
        let arg = args[i];
        let lower = arg.to_lowercase();
        if matches!(lower.as_str(), "--help" | "-h" | "/?") {
            return Some(ApiParse::Help);
        }
        if matches!(lower.as_str(), "--version" | "-v") {
            return Some(ApiParse::Version);
        }
        // 値を取るオプション（`--name value` 形式）の値は、help・version の判定に使わない
        if VALUE_OPTIONS.contains(&lower.as_str()) {
            i += 1;
        }
        i += 1;
    }
    None
}

/// `api` の後ろの引数（`args[0]` が action）を解釈する
pub fn parse(args: &[&str]) -> Result<ApiParse> {
    if let Some(first) = args.first()
        && !first.starts_with('-')
    {
        match first.to_lowercase().as_str() {
            "help" => return Ok(ApiParse::Help),
            "version" => return Ok(ApiParse::Version),
            _ => {}
        }
    }
    if let Some(found) = find_help_or_version(args) {
        return Ok(found);
    }

    let Some(first) = args.first().filter(|a| !a.starts_with('-')) else {
        return Err(Error::Usage(tr!(
            "api.action_is_required",
            actions = actions_list()
        )));
    };
    let name = first.to_lowercase();
    if !ACTION_NAMES.contains(&name.as_str()) {
        return Err(Error::Usage(tr!(
            "api.unknown_action",
            action = first,
            actions = actions_list()
        )));
    }

    let command_label = format!("api {name}");
    let mut raw = RawOptions::default();
    let mut index = 1;
    while index < args.len() {
        let arg = args[index];
        if !arg.starts_with("--") {
            return Err(Error::Usage(tr!("cli.unexpected_argument", arg = arg)));
        }
        // --name=value 形式にも対応する
        let (option, mut value) = match arg.find('=') {
            Some(eq) if eq > 0 => (arg[..eq].to_lowercase(), Some(arg[eq + 1..].to_string())),
            _ => (arg.to_lowercase(), None),
        };
        if option == "--yes" && is_read_only(&name) {
            return Err(Error::Usage(tr!("api.yes_not_allowed", action = name)));
        }
        let known =
            VALUE_OPTIONS.contains(&option.as_str()) || FLAG_OPTIONS.contains(&option.as_str());
        if !known || !allowed_options(&name).contains(&option.as_str()) {
            return Err(Error::Usage(tr!(
                "cli.cannot_be_used_with_run_help_for",
                name = option,
                command_name = command_label
            )));
        }
        if VALUE_OPTIONS.contains(&option.as_str()) {
            if value.is_none() {
                match args.get(index + 1) {
                    Some(next) if !next.starts_with("--") => {
                        value = Some((*next).to_string());
                        index += 1;
                    }
                    _ => return Err(Error::Usage(tr!("cli.requires_a_value", name = option))),
                }
            }
            let value = value.unwrap_or_default();
            if value.trim().is_empty() {
                return Err(Error::Usage(tr!(
                    "cli.the_value_of_is_empty",
                    name = option
                )));
            }
            if value.chars().any(char::is_control) {
                return Err(Error::Usage(tr!(
                    "api.value_has_control_characters",
                    name = option
                )));
            }
            raw.set_value(&option, value)?;
        } else {
            if value.is_some() {
                return Err(Error::Usage(tr!(
                    "cli.does_not_take_a_value",
                    name = option
                )));
            }
            raw.set_flag(&option);
        }
        index += 1;
    }

    build(&name, raw)
}

/// 読み取った生の値（形式の検査前）
#[derive(Default)]
struct RawOptions {
    item: Option<String>,
    zip: Option<String>,
    deploy_percentage: Option<String>,
    percent: Option<String>,
    new_version: Option<String>,
    reason: Option<String>,
    target_version: Option<String>,
    page_size: Option<String>,
    page_token: Option<String>,
    order_by: Option<String>,
    filter: Option<String>,
    metrics: Vec<String>,
    dimension: Option<String>,
    first_date: Option<String>,
    last_date: Option<String>,
    staged: bool,
    skip_review: bool,
    block_on_warnings: bool,
    no_preflight: bool,
    validate_only: bool,
    yes: bool,
}

impl RawOptions {
    fn set_value(&mut self, option: &str, value: String) -> Result<()> {
        let slot = match option {
            "--item" => &mut self.item,
            "--zip" => &mut self.zip,
            "--deploy-percentage" => &mut self.deploy_percentage,
            "--percent" => &mut self.percent,
            "--new-version" => &mut self.new_version,
            "--reason" => &mut self.reason,
            "--target-version" => &mut self.target_version,
            "--page-size" => &mut self.page_size,
            "--page-token" => &mut self.page_token,
            "--order-by" => &mut self.order_by,
            "--filter" => &mut self.filter,
            "--dimension" => &mut self.dimension,
            "--first-date" => &mut self.first_date,
            "--last-date" => &mut self.last_date,
            "--metric" => {
                self.metrics.push(value);
                return Ok(());
            }
            _ => return Ok(()),
        };
        if slot.is_some() {
            return Err(Error::Usage(tr!(
                "cli.is_specified_more_than_once",
                name = option
            )));
        }
        *slot = Some(value);
        Ok(())
    }

    fn set_flag(&mut self, option: &str) {
        match option {
            "--staged" => self.staged = true,
            "--skip-review" => self.skip_review = true,
            "--block-on-warnings" => self.block_on_warnings = true,
            "--no-preflight" => self.no_preflight = true,
            "--validate-only" => self.validate_only = true,
            "--yes" => self.yes = true,
            _ => {}
        }
    }
}

/// 整数（符号なし・数字だけ）を範囲つきで読む
fn number(name: &str, value: &str, min: u32, max: u32) -> Result<u32> {
    let v = value.trim();
    v.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| v.parse::<u32>().ok())
        .flatten()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| {
            Error::Usage(tr!(
                "api.number_out_of_range",
                name = name,
                min = min,
                max = max
            ))
        })
}

/// 版（1〜4 個のドット区切りの整数。各 0〜65535）
fn version(name: &str, value: &str) -> Result<String> {
    let v = value.trim();
    let parts: Vec<&str> = v.split('.').collect();
    let valid = (1..=4).contains(&parts.len())
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.bytes().all(|b| b.is_ascii_digit())
                && p.parse::<u32>().is_ok_and(|n| n <= 65535)
        });
    if valid {
        Ok(v.to_string())
    } else {
        Err(Error::Usage(tr!("api.version_is_invalid", name = name)))
    }
}

/// 日付（実在する `YYYY-MM-DD`）
fn date(name: &str, value: &str) -> Result<(String, (i32, u32, u32))> {
    let v = value.trim();
    parse_date(v)
        .map(|d| (v.to_string(), d))
        .ok_or_else(|| Error::Usage(tr!("api.date_is_invalid", name = name)))
}

/// 列挙の値（前後の空白と大文字小文字を許す）
fn choice(name: &str, value: &str, allowed: &[&str]) -> Result<String> {
    let v = value.trim().to_lowercase();
    if allowed.contains(&v.as_str()) {
        Ok(v)
    } else {
        Err(Error::Usage(tr!(
            "api.value_must_be_one_of",
            name = name,
            choices = allowed.join(", ")
        )))
    }
}

/// ZIP を検査する（存在するファイル・0 バイト超 2 GiB 以下・先頭が `PK\x03\x04`）
pub fn check_zip(value: &str) -> Result<PathBuf> {
    use std::io::Read;
    let path = PathBuf::from(value.trim());
    let shown = path.display().to_string();
    let meta = std::fs::metadata(&path)
        .map_err(|e| Error::Usage(tr!("api.zip_could_not_be_read", path = shown, error = e)))?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_ZIP_BYTES {
        return Err(Error::Usage(tr!("api.zip_size_is_not_valid", path = shown)));
    }
    let mut head = [0u8; 4];
    std::fs::File::open(&path)
        .and_then(|mut f| f.read_exact(&mut head))
        .map_err(|e| Error::Usage(tr!("api.zip_could_not_be_read", path = shown, error = e)))?;
    if &head != b"PK\x03\x04" {
        return Err(Error::Usage(tr!(
            "api.zip_signature_is_not_valid",
            path = shown
        )));
    }
    Ok(path)
}

fn required<'a>(action: &str, name: &str, value: &'a Option<String>) -> Result<&'a str> {
    value
        .as_deref()
        .ok_or_else(|| Error::Usage(tr!("api.option_is_required", action = action, name = name)))
}

/// 形式を検査して [`ApiCommand`] にする
fn build(action: &str, raw: RawOptions) -> Result<ApiParse> {
    // アイテム ID は全 action で必須
    let item = required(action, "--item", &raw.item)?;
    let item_id = item.trim().to_lowercase();
    if !is_valid_item_id(&item_id) {
        return Err(Error::Usage(tr!(
            "cli.item_must_be_a_32_character_cws",
            value = item
        )));
    }

    let publish_options = |raw: &RawOptions| -> Result<PublishOptions> {
        Ok(PublishOptions {
            staged: raw.staged,
            deploy_percentage: raw
                .deploy_percentage
                .as_deref()
                .map(|v| number("--deploy-percentage", v, 0, 100).map(|n| n as u8))
                .transpose()?,
            skip_review: raw.skip_review,
            block_on_warnings: raw.block_on_warnings,
        })
    };
    let page_size = |raw: &RawOptions, max: u32| -> Result<Option<u32>> {
        raw.page_size
            .as_deref()
            .map(|v| number("--page-size", v, 1, max))
            .transpose()
    };

    let parsed = match action {
        "status" => ApiAction::Status,
        "rating-summary" => ApiAction::RatingSummary,
        "cancel-submission" => ApiAction::CancelSubmission,
        "upload" => ApiAction::Upload {
            zip: check_zip(required(action, "--zip", &raw.zip)?)?,
        },
        "publish" => ApiAction::Publish(publish_options(&raw)?),
        "upload-and-publish" => ApiAction::UploadAndPublish {
            zip: check_zip(required(action, "--zip", &raw.zip)?)?,
            publish: publish_options(&raw)?,
            preflight: !raw.no_preflight,
        },
        "deploy-percentage" => ApiAction::DeployPercentage {
            percent: number(
                "--percent",
                required(action, "--percent", &raw.percent)?,
                0,
                100,
            )? as u8,
        },
        "rollback" => ApiAction::Rollback(RollbackOptions {
            new_version: version(
                "--new-version",
                required(action, "--new-version", &raw.new_version)?,
            )?,
            reason: required(action, "--reason", &raw.reason)?
                .trim()
                .to_string(),
            target_version: raw
                .target_version
                .as_deref()
                .map(|v| version("--target-version", v))
                .transpose()?,
            validate_only: raw.validate_only,
        }),
        "reviews" => ApiAction::Reviews(ReviewsQuery {
            page_size: page_size(&raw, 200)?,
            page_token: raw.page_token.clone(),
            order_by: raw.order_by.clone(),
            filter: raw.filter.clone(),
        }),
        "metrics" => {
            if raw.metrics.is_empty() {
                return Err(Error::Usage(tr!(
                    "api.option_is_required",
                    action = action,
                    name = "--metric"
                )));
            }
            let mut metrics: Vec<String> = Vec::new();
            for m in &raw.metrics {
                let m = choice("--metric", m, &METRICS)?;
                if !metrics.contains(&m) {
                    metrics.push(m);
                }
            }
            let dimension = raw
                .dimension
                .as_deref()
                .map(|v| choice("--dimension", v, &DIMENSIONS))
                .transpose()?;
            let first = raw
                .first_date
                .as_deref()
                .map(|v| date("--first-date", v))
                .transpose()?;
            let last = raw
                .last_date
                .as_deref()
                .map(|v| date("--last-date", v))
                .transpose()?;
            if let (Some((_, a)), Some((_, b))) = (&first, &last)
                && a > b
            {
                return Err(Error::Usage(
                    trs!("api.first_date_is_after_last_date").to_string(),
                ));
            }
            ApiAction::Metrics(MetricsQuery {
                metrics,
                dimension,
                first_date: first.map(|(text, _)| text),
                last_date: last.map(|(text, _)| text),
                page_size: page_size(&raw, 1000)?,
                page_token: raw.page_token.clone(),
            })
        }
        _ => unreachable!("action 名は検査済み"),
    };

    // 書き込みは --yes が要る（rollback の --validate-only は検証だけなので要らない）
    if parsed.requires_confirmation() && !raw.yes {
        return Err(Error::Usage(tr!("api.yes_is_required", action = action)));
    }
    Ok(ApiParse::Command(ApiCommand {
        item_id,
        action: parsed,
        yes: raw.yes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テスト用の架空のアイテム ID（a〜p の 32 文字）
    const ITEM: &str = "abcdefghijklmnopabcdefghijklmnop";

    fn command(args: &[&str]) -> ApiCommand {
        match parse(args) {
            Ok(ApiParse::Command(c)) => c,
            other => panic!("コマンドになるはず: {args:?} → {other:?}"),
        }
    }

    /// 使い方の誤りのメッセージ（表示言語は ja 固定）
    fn message(args: &[&str]) -> String {
        match parse(args) {
            Err(Error::Usage(m)) => m,
            other => panic!("使い方の誤りになるはず: {args:?} → {other:?}"),
        }
    }

    fn rollback(extra: &[&str]) -> Vec<String> {
        let mut args = vec!["rollback", "--item", ITEM];
        args.extend_from_slice(extra);
        args.into_iter().map(str::to_string).collect()
    }

    fn rollback_command(extra: &[&str]) -> ApiCommand {
        let args = rollback(extra);
        command(&args.iter().map(String::as_str).collect::<Vec<_>>())
    }

    fn rollback_message(extra: &[&str]) -> String {
        let args = rollback(extra);
        message(&args.iter().map(String::as_str).collect::<Vec<_>>())
    }

    const ACTIONS: &str = "status, upload, publish, upload-and-publish, cancel-submission, deploy-percentage, rollback, reviews, rating-summary, metrics";

    mod parse_help_and_version {
        use super::*;

        #[test]
        fn help_in_any_spelling() {
            for word in ["help", "HELP", "--help", "-H", "/?"] {
                assert_eq!(parse(&[word]).unwrap(), ApiParse::Help, "{word}");
            }
        }

        #[test]
        fn version_in_any_spelling() {
            for word in ["version", "Version", "--version", "-V"] {
                assert_eq!(parse(&[word]).unwrap(), ApiParse::Version, "{word}");
            }
        }

        #[test]
        fn help_after_an_action() {
            assert_eq!(parse(&["status", "--help"]).unwrap(), ApiParse::Help);
        }

        #[test]
        fn help_before_the_other_errors() {
            assert_eq!(
                parse(&["bogus", "--item", "x", "--yes=1", "--help"]).unwrap(),
                ApiParse::Help
            );
        }

        #[test]
        fn whichever_of_help_and_version_comes_first_wins() {
            assert_eq!(
                parse(&["status", "--version", "--help"]).unwrap(),
                ApiParse::Version
            );
            assert_eq!(
                parse(&["status", "--help", "--version"]).unwrap(),
                ApiParse::Help
            );
        }

        #[test]
        fn help_as_the_value_of_an_equals_form_option() {
            let parsed =
                rollback_command(&["--new-version=1.0.1", "--reason=--help", "--validate-only"]);

            assert_eq!(parsed.item_id, ITEM);
        }

        #[test]
        fn help_in_the_value_position_of_a_spaced_option_is_not_help() {
            assert_eq!(
                message(&["status", "--item", "--help"]),
                "--item の値がありません"
            );
        }

        #[test]
        fn a_value_option_at_the_end_skips_past_the_end() {
            assert_eq!(message(&["status", "--item"]), "--item の値がありません");
        }

        #[test]
        fn the_word_help_after_the_action_is_an_extra_argument() {
            assert_eq!(
                message(&["status", "--item", ITEM, "help"]),
                "余分な引数です: help"
            );
        }
    }

    mod parse_action {
        use super::*;

        #[test]
        fn no_arguments() {
            assert_eq!(
                message(&[]),
                format!(
                    "操作を指定してください: edictora api <操作> --item <ID>（操作: {ACTIONS}）"
                )
            );
        }

        #[test]
        fn an_option_in_place_of_the_action() {
            assert_eq!(
                message(&["--item", ITEM]),
                format!(
                    "操作を指定してください: edictora api <操作> --item <ID>（操作: {ACTIONS}）"
                )
            );
        }

        #[test]
        fn an_unknown_action() {
            assert_eq!(
                message(&["get", "--item", ITEM]),
                format!("api の操作が不明です: get（操作: {ACTIONS}）")
            );
        }

        #[test]
        fn an_action_in_other_case() {
            let parsed = command(&["Rating-Summary", "--item", ITEM]);

            assert_eq!(parsed.action, ApiAction::RatingSummary);
        }

        #[test]
        fn a_word_that_is_not_an_option() {
            assert_eq!(
                message(&["status", "--item", ITEM, "extra"]),
                "余分な引数です: extra"
            );
        }

        #[test]
        fn a_single_hyphen_word() {
            assert_eq!(
                message(&["status", "--item", ITEM, "-x"]),
                "余分な引数です: -x"
            );
        }
    }

    mod parse_options {
        use super::*;

        #[test]
        fn status() {
            assert_eq!(
                command(&["status", "--item", ITEM]),
                ApiCommand {
                    item_id: ITEM.to_string(),
                    action: ApiAction::Status,
                    yes: false,
                }
            );
        }

        #[test]
        fn an_item_with_spaces_and_capitals_is_trimmed_and_lowercased() {
            let parsed = command(&["status", "--item", &format!("  {}  ", ITEM.to_uppercase())]);

            assert_eq!(parsed.item_id, ITEM);
        }

        #[test]
        fn an_equals_form_value() {
            let parsed = command(&["status", &format!("--item={ITEM}")]);

            assert_eq!(parsed.item_id, ITEM);
        }

        #[test]
        fn an_option_name_in_other_case() {
            let parsed = command(&["status", "--ITEM", ITEM]);

            assert_eq!(parsed.item_id, ITEM);
        }

        #[test]
        fn a_missing_item() {
            assert_eq!(message(&["status"]), "api status には --item が必要です");
        }

        #[test]
        fn a_malformed_item() {
            assert_eq!(
                message(&["status", "--item", "abc"]),
                "--item は 32 文字の CWS アイテム ID で指定してください: abc"
            );
        }

        #[test]
        fn the_item_given_twice() {
            assert_eq!(
                message(&["status", "--item", ITEM, "--item", ITEM]),
                "--item が 2 回指定されています"
            );
        }

        #[test]
        fn an_empty_value() {
            assert_eq!(message(&["status", "--item="]), "--item の値が空です");
        }

        #[test]
        fn a_blank_value() {
            assert_eq!(message(&["status", "--item", "  "]), "--item の値が空です");
        }

        #[test]
        fn a_value_with_a_control_character() {
            assert_eq!(
                rollback_message(&["--new-version", "1.0", "--reason=a\u{7}b"]),
                "--reason の値に制御文字が含まれています"
            );
        }

        #[test]
        fn a_value_with_a_line_break() {
            assert_eq!(
                rollback_message(&["--new-version", "1.0", "--reason=a\nb"]),
                "--reason の値に制御文字が含まれています"
            );
        }

        #[test]
        fn an_option_the_action_does_not_have() {
            assert_eq!(
                message(&["status", "--item", ITEM, "--zip", "a.zip"]),
                "api status では --zip は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn an_option_nobody_has() {
            assert_eq!(
                message(&["status", "--item", ITEM, "--Bogus"]),
                "api status では --bogus は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn a_common_option_of_the_chrome_commands() {
            assert_eq!(
                message(&["status", "--item", ITEM, "--show-browser"]),
                "api status では --show-browser は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn yes_for_a_read_action() {
            assert_eq!(
                message(&["reviews", "--item", ITEM, "--yes"]),
                "api reviews は読み取りだけなので --yes は使えません"
            );
        }

        #[test]
        fn a_flag_with_a_value() {
            assert_eq!(
                message(&["publish", "--item", ITEM, "--staged=true"]),
                "--staged は値を取りません"
            );
        }

        #[test]
        fn a_write_without_yes() {
            assert_eq!(
                message(&["cancel-submission", "--item", ITEM]),
                "api cancel-submission は Chrome ウェブストアのデータを変更します。実行するには --yes を付けてください"
            );
        }

        #[test]
        fn cancel_submission_with_yes() {
            assert_eq!(
                command(&["cancel-submission", "--item", ITEM, "--yes"]),
                ApiCommand {
                    item_id: ITEM.to_string(),
                    action: ApiAction::CancelSubmission,
                    yes: true,
                }
            );
        }
    }

    mod parse_publish {
        use super::*;

        fn publish(extra: &[&str]) -> Vec<String> {
            let mut args = vec!["publish", "--item", ITEM, "--yes"];
            args.extend_from_slice(extra);
            args.into_iter().map(str::to_string).collect()
        }

        fn options_of(extra: &[&str]) -> PublishOptions {
            let args = publish(extra);
            match command(&args.iter().map(String::as_str).collect::<Vec<_>>()).action {
                ApiAction::Publish(options) => options,
                other => panic!("publish になるはず: {other:?}"),
            }
        }

        fn message_of(extra: &[&str]) -> String {
            let args = publish(extra);
            message(&args.iter().map(String::as_str).collect::<Vec<_>>())
        }

        #[test]
        fn no_options() {
            assert_eq!(
                options_of(&[]),
                PublishOptions {
                    staged: false,
                    deploy_percentage: None,
                    skip_review: false,
                    block_on_warnings: false,
                }
            );
        }

        #[test]
        fn every_option() {
            assert_eq!(
                options_of(&[
                    "--staged",
                    "--deploy-percentage",
                    "50",
                    "--skip-review",
                    "--block-on-warnings"
                ]),
                PublishOptions {
                    staged: true,
                    deploy_percentage: Some(50),
                    skip_review: true,
                    block_on_warnings: true,
                }
            );
        }

        #[test]
        fn a_publish_without_yes() {
            assert_eq!(
                message(&["publish", "--item", ITEM]),
                "api publish は Chrome ウェブストアのデータを変更します。実行するには --yes を付けてください"
            );
        }

        #[test]
        fn the_lowest_percentage() {
            assert_eq!(
                options_of(&["--deploy-percentage=0"]).deploy_percentage,
                Some(0)
            );
        }

        #[test]
        fn the_highest_percentage() {
            assert_eq!(
                options_of(&["--deploy-percentage=100"]).deploy_percentage,
                Some(100)
            );
        }

        #[test]
        fn a_percentage_with_surrounding_spaces() {
            assert_eq!(
                options_of(&["--deploy-percentage", " 7 "]).deploy_percentage,
                Some(7)
            );
        }

        #[test]
        fn a_percentage_over_the_range() {
            assert_eq!(
                message_of(&["--deploy-percentage=101"]),
                "--deploy-percentage は 0 から 100 の整数で指定してください"
            );
        }

        #[test]
        fn a_percentage_that_is_not_an_unsigned_integer() {
            for value in ["-1", "+5", "5.0", "five", "٣"] {
                assert_eq!(
                    message_of(&[&format!("--deploy-percentage={value}")]),
                    "--deploy-percentage は 0 から 100 の整数で指定してください",
                    "{value}"
                );
            }
        }

        #[test]
        fn a_percentage_given_twice() {
            assert_eq!(
                message_of(&["--deploy-percentage=1", "--deploy-percentage=2"]),
                "--deploy-percentage が 2 回指定されています"
            );
        }

        #[test]
        fn an_upload_and_publish_without_a_zip() {
            assert_eq!(
                message(&["upload-and-publish", "--item", ITEM, "--yes"]),
                "api upload-and-publish には --zip が必要です"
            );
        }

        #[test]
        fn an_upload_without_a_zip() {
            assert_eq!(
                message(&["upload", "--item", ITEM, "--yes"]),
                "api upload には --zip が必要です"
            );
        }

        #[test]
        fn an_upload_with_a_zip_that_does_not_exist_is_checked_before_yes() {
            let error = message(&["upload", "--item", ITEM, "--zip", "C:/no/such/dir/a.zip"]);

            assert!(
                error.starts_with("ZIP ファイル C:/no/such/dir/a.zip を読めません: "),
                "{error}"
            );
        }
    }

    mod parse_deploy_percentage {
        use super::*;

        #[test]
        fn a_percent() {
            assert_eq!(
                command(&[
                    "deploy-percentage",
                    "--item",
                    ITEM,
                    "--percent",
                    "100",
                    "--yes"
                ]),
                ApiCommand {
                    item_id: ITEM.to_string(),
                    action: ApiAction::DeployPercentage { percent: 100 },
                    yes: true,
                }
            );
        }

        #[test]
        fn a_missing_percent() {
            assert_eq!(
                message(&["deploy-percentage", "--item", ITEM, "--yes"]),
                "api deploy-percentage には --percent が必要です"
            );
        }

        #[test]
        fn a_percent_over_the_range() {
            assert_eq!(
                message(&[
                    "deploy-percentage",
                    "--item",
                    ITEM,
                    "--percent",
                    "101",
                    "--yes"
                ]),
                "--percent は 0 から 100 の整数で指定してください"
            );
        }

        #[test]
        fn a_percent_without_yes() {
            assert_eq!(
                message(&["deploy-percentage", "--item", ITEM, "--percent", "5"]),
                "api deploy-percentage は Chrome ウェブストアのデータを変更します。実行するには --yes を付けてください"
            );
        }
    }

    mod parse_rollback {
        use super::*;

        fn options_of(extra: &[&str]) -> RollbackOptions {
            match rollback_command(extra).action {
                ApiAction::Rollback(options) => options,
                other => panic!("rollback になるはず: {other:?}"),
            }
        }

        #[test]
        fn a_real_rollback() {
            assert_eq!(
                rollback_command(&[
                    "--new-version",
                    "2.0.1",
                    "--reason",
                    "  broke login  ",
                    "--target-version",
                    "1.9",
                    "--yes"
                ]),
                ApiCommand {
                    item_id: ITEM.to_string(),
                    action: ApiAction::Rollback(RollbackOptions {
                        new_version: "2.0.1".to_string(),
                        reason: "broke login".to_string(),
                        target_version: Some("1.9".to_string()),
                        validate_only: false,
                    }),
                    yes: true,
                }
            );
        }

        #[test]
        fn a_validate_only_rollback_needs_no_yes() {
            assert_eq!(
                rollback_command(&["--new-version", "2.0.1", "--reason", "r", "--validate-only"]),
                ApiCommand {
                    item_id: ITEM.to_string(),
                    action: ApiAction::Rollback(RollbackOptions {
                        new_version: "2.0.1".to_string(),
                        reason: "r".to_string(),
                        target_version: None,
                        validate_only: true,
                    }),
                    yes: false,
                }
            );
        }

        #[test]
        fn a_real_rollback_without_yes() {
            assert_eq!(
                rollback_message(&["--new-version", "2.0.1", "--reason", "r"]),
                "api rollback は Chrome ウェブストアのデータを変更します。実行するには --yes を付けてください"
            );
        }

        #[test]
        fn a_missing_new_version() {
            assert_eq!(
                rollback_message(&["--reason", "r", "--yes"]),
                "api rollback には --new-version が必要です"
            );
        }

        #[test]
        fn a_missing_reason() {
            assert_eq!(
                rollback_message(&["--new-version", "2.0.1", "--yes"]),
                "api rollback には --reason が必要です"
            );
        }

        #[test]
        fn versions_of_one_to_four_numbers() {
            for version in [
                "1",
                "1.2",
                "1.2.3",
                "1.2.3.4",
                "0.0.0.0",
                "65535.65535.65535.65535",
            ] {
                assert_eq!(
                    options_of(&["--new-version", version, "--reason", "r", "--validate-only"])
                        .new_version,
                    version
                );
            }
        }

        #[test]
        fn a_version_with_surrounding_spaces_is_trimmed() {
            assert_eq!(
                options_of(&["--new-version", " 1.2 ", "--reason", "r", "--validate-only"])
                    .new_version,
                "1.2"
            );
        }

        #[test]
        fn versions_that_are_not_one_to_four_numbers() {
            for version in [
                "1.2.3.4.5",
                "1..2",
                ".1",
                "1.",
                "65536",
                "1.a",
                "-1",
                "+1",
                "1.2 3",
            ] {
                assert_eq!(
                    rollback_message(&[
                        "--new-version",
                        version,
                        "--reason",
                        "r",
                        "--validate-only"
                    ]),
                    "--new-version は、ドットで区切った 1〜4 個の整数（各 0〜65535。例: 1.2.3）で指定してください",
                    "{version}"
                );
            }
        }

        #[test]
        fn an_invalid_target_version() {
            assert_eq!(
                rollback_message(&[
                    "--new-version",
                    "2",
                    "--reason",
                    "r",
                    "--target-version",
                    "x",
                    "--validate-only"
                ]),
                "--target-version は、ドットで区切った 1〜4 個の整数（各 0〜65535。例: 1.2.3）で指定してください"
            );
        }
    }

    mod parse_reviews {
        use super::*;

        fn query_of(extra: &[&str]) -> ReviewsQuery {
            let mut args = vec!["reviews", "--item", ITEM];
            args.extend_from_slice(extra);
            match command(&args).action {
                ApiAction::Reviews(query) => query,
                other => panic!("reviews になるはず: {other:?}"),
            }
        }

        fn message_of(extra: &[&str]) -> String {
            let mut args = vec!["reviews", "--item", ITEM];
            args.extend_from_slice(extra);
            message(&args)
        }

        #[test]
        fn no_options() {
            assert_eq!(
                query_of(&[]),
                ReviewsQuery {
                    page_size: None,
                    page_token: None,
                    order_by: None,
                    filter: None,
                }
            );
        }

        #[test]
        fn every_option() {
            assert_eq!(
                query_of(&[
                    "--page-size",
                    "50",
                    "--page-token",
                    "tok",
                    "--order-by",
                    "time desc",
                    "--filter",
                    "rating=5"
                ]),
                ReviewsQuery {
                    page_size: Some(50),
                    page_token: Some("tok".to_string()),
                    order_by: Some("time desc".to_string()),
                    filter: Some("rating=5".to_string()),
                }
            );
        }

        #[test]
        fn the_page_size_edges() {
            assert_eq!(query_of(&["--page-size=1"]).page_size, Some(1));
            assert_eq!(query_of(&["--page-size=200"]).page_size, Some(200));
        }

        #[test]
        fn a_page_size_below_the_range() {
            assert_eq!(
                message_of(&["--page-size=0"]),
                "--page-size は 1 から 200 の整数で指定してください"
            );
        }

        #[test]
        fn a_page_size_above_the_range() {
            assert_eq!(
                message_of(&["--page-size=201"]),
                "--page-size は 1 から 200 の整数で指定してください"
            );
        }

        #[test]
        fn a_page_size_wider_than_u32_is_out_of_range() {
            assert_eq!(
                message_of(&["--page-size=99999999999"]),
                "--page-size は 1 から 200 の整数で指定してください"
            );
        }
    }

    mod parse_metrics {
        use super::*;

        fn query_of(extra: &[&str]) -> MetricsQuery {
            let mut args = vec!["metrics", "--item", ITEM];
            args.extend_from_slice(extra);
            match command(&args).action {
                ApiAction::Metrics(query) => query,
                other => panic!("metrics になるはず: {other:?}"),
            }
        }

        fn message_of(extra: &[&str]) -> String {
            let mut args = vec!["metrics", "--item", ITEM];
            args.extend_from_slice(extra);
            message(&args)
        }

        #[test]
        fn one_metric() {
            assert_eq!(
                query_of(&["--metric", "installs"]),
                MetricsQuery {
                    metrics: vec!["installs".to_string()],
                    dimension: None,
                    first_date: None,
                    last_date: None,
                    page_size: None,
                    page_token: None,
                }
            );
        }

        #[test]
        fn every_option() {
            assert_eq!(
                query_of(&[
                    "--metric",
                    "users",
                    "--dimension",
                    "country",
                    "--first-date",
                    "2026-01-01",
                    "--last-date",
                    "2026-01-31",
                    "--page-size",
                    "1000",
                    "--page-token",
                    "tok"
                ]),
                MetricsQuery {
                    metrics: vec!["users".to_string()],
                    dimension: Some("country".to_string()),
                    first_date: Some("2026-01-01".to_string()),
                    last_date: Some("2026-01-31".to_string()),
                    page_size: Some(1000),
                    page_token: Some("tok".to_string()),
                }
            );
        }

        #[test]
        fn metrics_are_repeated_deduplicated_and_lowercased_in_the_order_given() {
            assert_eq!(
                query_of(&[
                    "--metric",
                    "Users",
                    "--metric",
                    "installs",
                    "--metric= USERS "
                ])
                .metrics,
                ["users", "installs"]
            );
        }

        #[test]
        fn a_missing_metric() {
            assert_eq!(
                message_of(&["--dimension", "os"]),
                "api metrics には --metric が必要です"
            );
        }

        #[test]
        fn an_unknown_metric() {
            assert_eq!(
                message_of(&["--metric", "clicks"]),
                "--metric は次のいずれかで指定してください: installs, installs-7d, uninstalls, users, users-7d, impressions, page-views"
            );
        }

        #[test]
        fn an_unknown_dimension() {
            assert_eq!(
                message_of(&["--metric", "users", "--dimension", "city"]),
                "--dimension は次のいずれかで指定してください: os, app-version, country, install-source, install-type, language, enabled, utm-campaign, utm-content, utm-medium, utm-source, utm-term"
            );
        }

        #[test]
        fn a_dimension_in_other_case() {
            assert_eq!(
                query_of(&["--metric", "users", "--dimension", " UTM-Source "]).dimension,
                Some("utm-source".to_string())
            );
        }

        #[test]
        fn the_same_day_for_both_dates() {
            let query = query_of(&[
                "--metric",
                "users",
                "--first-date",
                "2026-02-28",
                "--last-date",
                "2026-02-28",
            ]);

            assert_eq!(
                (query.first_date, query.last_date),
                (
                    Some("2026-02-28".to_string()),
                    Some("2026-02-28".to_string())
                )
            );
        }

        #[test]
        fn a_first_date_after_the_last_date() {
            assert_eq!(
                message_of(&[
                    "--metric",
                    "users",
                    "--first-date",
                    "2026-02-02",
                    "--last-date",
                    "2026-02-01"
                ]),
                "--first-date は --last-date より後の日付にできません"
            );
        }

        #[test]
        fn one_date_alone_is_not_compared() {
            let query = query_of(&["--metric", "users", "--first-date", "2999-12-31"]);

            assert_eq!(query.first_date, Some("2999-12-31".to_string()));
        }

        #[test]
        fn a_date_that_does_not_exist() {
            assert_eq!(
                message_of(&["--metric", "users", "--first-date", "2026-02-30"]),
                "--first-date は実在する日付を YYYY-MM-DD 形式で指定してください"
            );
        }

        #[test]
        fn a_last_date_that_is_malformed() {
            assert_eq!(
                message_of(&["--metric", "users", "--last-date", "2026/02/01"]),
                "--last-date は実在する日付を YYYY-MM-DD 形式で指定してください"
            );
        }

        #[test]
        fn a_page_size_over_one_thousand() {
            assert_eq!(
                message_of(&["--metric", "users", "--page-size", "1001"]),
                "--page-size は 1 から 1000 の整数で指定してください"
            );
        }

        #[test]
        fn the_first_invalid_value_is_reported_in_the_order_metric_dimension_date() {
            assert_eq!(
                message_of(&[
                    "--metric",
                    "users",
                    "--dimension",
                    "city",
                    "--first-date",
                    "x",
                    "--page-size",
                    "0"
                ]),
                "--dimension は次のいずれかで指定してください: os, app-version, country, install-source, install-type, language, enabled, utm-campaign, utm-content, utm-medium, utm-source, utm-term"
            );
        }
    }

    mod check_zip {
        use super::*;

        #[test]
        fn a_path_that_does_not_exist() {
            let error = check_zip("C:/no/such/dir/a.zip").unwrap_err();

            assert!(
                matches!(&error, Error::Usage(m) if m.starts_with("ZIP ファイル C:/no/such/dir/a.zip を読めません: ")),
                "{error:?}"
            );
        }
    }
}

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

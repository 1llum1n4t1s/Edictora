//! `edictora amo <pull|diff|push>`（Firefox アドオン、AMO の API v5）の実行。対象の選択・入出力の整形と終了コードへの
//! 対応づけだけを受け持つ（手順は [`crate::amo::services`]、認証・通信は [`crate::amo_api`]）。
//!
//! 守ること:
//! - 設定（config.json の `amoAddons`）は読むが、Chrome・プロファイル・ログインは使わない。実行中ロックは
//!   通信の前に共有で取る（`api` と同じ）。
//! - 引数・設定・正本ファイル・環境変数の誤りは、通信の前に終了コード 2（不足した変数は名前だけを出す）。
//! - **標準出力・標準エラー・ログへ書く文字列は、例外なく [`Redactor`] を通す**（issuer・secret・JWT を伏せる）。
//!   ログに書くのは操作名・アドオン・段階だけで、URL・ヘッダー・本文は書かない。
//! - 書き込みで結果不明（6）になったら、`amo diff` で現状を確かめるまで書き直さないよう案内する。

use std::sync::OnceLock;

use regex::Regex;

use crate::amo::compare::{AmoField, lookup};
use crate::amo::expected::{ExpectedAddon, build_expected};
use crate::amo::services::{self, DiffResult, PullResult, PushReport, PushStep};
use crate::amo::snapshot::LocalizedText;
use crate::amo_api::{AmoClient, AmoCredentials};
use crate::cancel::CancelToken;
use crate::config::{self, EdictoraConfig};
use crate::cws_api::redact::SecretRedactor;
use crate::error::{Error, Result};
use crate::logging::{LogLevel, log, log_error_detail};
use crate::redirect;
use crate::update::lock::{LockFile, is_held_by_another};
use crate::util::{eq_ic, format_n0, utf16_len};
use crate::{tr, trs};

use super::amo_args::{AmoAction, AmoCommand};
use super::args::CliCommand;
use super::{CliApp, error_line, exit_codes};

/// 出力の伏字。秘密値（issuer・secret）に加えて、要求のたびに作る JWT は事前に分からないので形で伏せる
struct Redactor {
    secrets: SecretRedactor,
}

impl Redactor {
    fn new(credentials: &AmoCredentials) -> Redactor {
        let mut secrets = SecretRedactor::new();
        credentials.register_secrets(&mut secrets);
        Redactor { secrets }
    }

    fn apply(&self, text: &str) -> String {
        static JWT: OnceLock<Regex> = OnceLock::new();
        let jwt = JWT.get_or_init(|| {
            Regex::new(r"eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+")
                .expect("固定の正規表現")
        });
        jwt.replace_all(&self.secrets.apply(text), "<secret>")
            .into_owned()
    }
}

/// diff の集計
#[derive(Default)]
struct Tally {
    different: bool,
    failed: bool,
}

impl CliApp<'_> {
    /// `amo <action>` を実行して終了コードを返す
    pub(super) fn run_amo(&self, command: &CliCommand, cancel: &CancelToken) -> i32 {
        let Some(amo) = &command.amo else {
            return exit_codes::USAGE;
        };
        let Some(setup) = self.amo_api else {
            self.errln(&error_line(trs!("amo.not_available_in_this_environment")));
            return exit_codes::FAILURE;
        };

        // 設定と正本ファイル（通信しない）
        let prepared = config::load(amo.config_path.as_deref(), None, None, true, &self.paths)
            .and_then(|config| Ok((select_addons(&config, amo)?, config)));
        let (targets, config) = match prepared {
            Ok(v) => v,
            Err(e @ (Error::Config(_) | Error::Usage(_))) => {
                self.errln(&error_line(&e.message()));
                return exit_codes::USAGE;
            }
            Err(e) => {
                self.errln(&error_line(&e.message()));
                return exit_codes::FAILURE;
            }
        };
        if amo.config_path.is_none()
            && let Some(warning) = redirect::config_warning(&config.source_path)
        {
            self.errln(&warning);
        }

        // 環境変数の検査（通信しない。エラー文には変数の名前だけを出す）
        let credentials = match setup.env.credentials() {
            Ok(c) => c,
            Err(e) => {
                self.errln(&error_line(&e.message()));
                return exit_codes::USAGE;
            }
        };
        let redactor = Redactor::new(&credentials);

        let _running = match LockFile::try_acquire_shared(&self.paths.running_lock_path()) {
            Ok(lock) => Some(lock),
            Err(e) if is_held_by_another(&e) => {
                self.errln(trs!("cli.error_an_edictora_update_is_being_applied"));
                return exit_codes::FAILURE;
            }
            Err(e) => {
                log(
                    &format!("実行中を知らせるロックファイルを開けませんでした（続行します）: {e}"),
                    LogLevel::Warning,
                );
                None
            }
        };

        let name = amo.action.name();
        log(&format!("amo {name} を実行します"), LogLevel::Info);
        let client = AmoClient::new(&setup.endpoints, &credentials, cancel);
        let result = match amo.action {
            AmoAction::Pull => self.amo_pull(&client, &targets, &redactor),
            AmoAction::Diff => self.amo_diff(&client, &targets, &redactor),
            // 引数の検査で 1 件に限っている
            AmoAction::Push => self.amo_push(&client, &targets[0], &redactor),
        };
        match result {
            Ok(code) => code,
            Err(e) => self.amo_error(name, &e, &redactor),
        }
    }

    /// 失敗の出力と終了コード
    fn amo_error(&self, name: &str, error: &Error, redactor: &Redactor) -> i32 {
        let message = redactor.apply(&error.message());
        if !matches!(error, Error::Cancelled) {
            log_error_detail(
                &format!("amo {name} の実行に失敗"),
                &format!("{}: {message}", error.kind_name()),
            );
        }
        match error {
            Error::Cancelled => {
                self.errln(&message);
                exit_codes::CANCELLED
            }
            Error::Config(_) | Error::Usage(_) => {
                self.errln(&error_line(&message));
                exit_codes::USAGE
            }
            Error::WriteBlocked(_) => {
                self.errln(&tr!("cli.aborted", detail = message));
                exit_codes::BLOCKED
            }
            Error::OutcomeUnknown(_) => {
                self.errln(&error_line(&message));
                self.errln(trs!("amo.outcome_unknown_check_with_diff"));
                exit_codes::OUTCOME_UNKNOWN
            }
            _ => {
                self.errln(&error_line(&message));
                exit_codes::FAILURE
            }
        }
    }

    fn amo_progress<'r>(&'r self, redactor: &'r Redactor) -> impl Fn(&str) + 'r {
        move |m: &str| self.errln(&redactor.apply(m))
    }

    /// 1 件の失敗で全体を止めるのは、中断のときだけ（読み取りは残りのアドオンも読む）
    fn amo_pull(
        &self,
        client: &AmoClient<'_>,
        targets: &[ExpectedAddon],
        redactor: &Redactor,
    ) -> Result<i32> {
        let progress = self.amo_progress(redactor);
        let mut failed = false;
        for expected in targets {
            match services::pull(client, expected, &progress) {
                Ok(result) => {
                    let (text, ok) = format_pull(expected, &result);
                    self.outln(&redactor.apply(&text));
                    failed |= !ok;
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(e) => {
                    failed = true;
                    self.outln(&format!("== {}", expected.addon));
                    self.outln(&redactor.apply(&error_line(&e.message())));
                }
            }
        }
        Ok(if failed {
            exit_codes::FAILURE
        } else {
            exit_codes::SUCCESS
        })
    }

    fn amo_diff(
        &self,
        client: &AmoClient<'_>,
        targets: &[ExpectedAddon],
        redactor: &Redactor,
    ) -> Result<i32> {
        let progress = self.amo_progress(redactor);
        let mut tally = Tally::default();
        for expected in targets {
            self.outln(&format!("== {}", expected.addon));
            match services::diff(client, expected, &progress) {
                Ok(result) => {
                    let text = format_diff(&result);
                    self.outln(&redactor.apply(&text));
                    tally.different |= !result.comparison.differences.is_empty();
                    tally.failed |= !result.comparison.incomparable.is_empty();
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(e) => {
                    tally.failed = true;
                    self.outln(&redactor.apply(&error_line(&e.message())));
                }
            }
        }
        Ok(if tally.failed {
            exit_codes::FAILURE
        } else if tally.different {
            exit_codes::DIFFERENCES
        } else {
            exit_codes::SUCCESS
        })
    }

    fn amo_push(
        &self,
        client: &AmoClient<'_>,
        expected: &ExpectedAddon,
        redactor: &Redactor,
    ) -> Result<i32> {
        let progress = self.amo_progress(redactor);
        let report = services::push(client, expected, &progress)?;
        self.outln(&format!("== {}", expected.addon));
        self.outln(&redactor.apply(&format_push(&report)));
        Ok(exit_codes::SUCCESS)
    }
}

/// 対象のアドオンを選んで期待値を作る。`--item` はすべて設定に存在する必要がある（打ち間違いで別のアドオンに
/// 触らないため）。`--locale` はロケール別の欄だけを絞る（カテゴリ・タグ・画像は全言語共通なので絞らない）
fn select_addons(config: &EdictoraConfig, command: &AmoCommand) -> Result<Vec<ExpectedAddon>> {
    if config.amo_addons.is_empty() {
        return Err(Error::Config(tr!(
            "amo.the_config_file_has_no_addons",
            source_path = config.source_path.display()
        )));
    }
    let selected: Vec<_> = if command.addons.is_empty() {
        config.amo_addons.iter().collect()
    } else {
        command
            .addons
            .iter()
            .map(|addon| {
                config
                    .amo_addons
                    .iter()
                    .find(|a| eq_ic(&a.addon, addon))
                    .ok_or_else(|| {
                        Error::Config(tr!("amo.item_is_not_in_the_config_file", addon = addon))
                    })
            })
            .collect::<Result<_>>()?
    };

    let explicit = !command.addons.is_empty();
    let codes = &command.locales;
    let mut result = Vec::new();
    for addon in selected {
        let has = |code: &str| addon.locales.iter().any(|l| eq_ic(&l.code, code));
        if !codes.is_empty() {
            if explicit {
                if let Some(missing) = codes.iter().find(|c| !has(c)) {
                    return Err(Error::Config(tr!(
                        "amo.addon_has_no_locale",
                        addon = addon.addon,
                        code = missing
                    )));
                }
            } else if !codes.iter().any(|c| has(c)) {
                continue;
            }
        }
        let mut addon = addon.clone();
        if !codes.is_empty() {
            addon
                .locales
                .retain(|l| codes.iter().any(|c| eq_ic(c, &l.code)));
        }
        result.push(build_expected(&addon)?);
    }
    if result.is_empty() {
        return Err(Error::Config(tr!(
            "amo.no_addon_has_the_locale",
            locale_codes = codes.join(", ")
        )));
    }
    Ok(result)
}

/// 差分の表示（現在値は `-`、正本は `+`）
fn format_diff(result: &DiffResult) -> String {
    let mut lines = Vec::new();
    for difference in &result.comparison.differences {
        lines.push(tr!("amo.different", target = difference.target.label()));
        for line in difference.actual.lines() {
            lines.push(format!("- {line}"));
        }
        for line in difference.expected.lines() {
            lines.push(format!("+ {line}"));
        }
    }
    for item in &result.comparison.incomparable {
        lines.push(tr!(
            "amo.cannot_compare",
            target = item.target.label(),
            reason = item.reason
        ));
    }
    if lines.is_empty() {
        lines.push(trs!("amo.no_differences").to_string());
    }
    lines.join("\n")
}

/// 現在値の表示。第 2 値は、すべて読めたか
fn format_pull(expected: &ExpectedAddon, result: &PullResult) -> (String, bool) {
    let snapshot = &result.reading.snapshot;
    let mut lines = vec![tr!(
        "amo.pull_header",
        slug = snapshot.slug,
        status = snapshot.status,
        locale = snapshot.default_locale
    )];
    let mut ok = true;
    let value_of = |map: &LocalizedText, code: &str| lookup(map, code).unwrap_or("").to_string();

    for locale in &expected.locales {
        let code = locale.code.as_str();
        let empty = LocalizedText::new();
        let policy = result
            .reading
            .policy
            .as_ref()
            .map_or(&empty, |p| &p.privacy_policy);
        for (field, managed, map) in [
            (AmoField::Name, locale.name.is_some(), &snapshot.name),
            (
                AmoField::Summary,
                locale.summary.is_some(),
                &snapshot.summary,
            ),
            (
                AmoField::Description,
                locale.description.is_some(),
                &snapshot.description,
            ),
            (
                AmoField::Homepage,
                locale.homepage.is_some(),
                &snapshot.homepage,
            ),
            (
                AmoField::SupportUrl,
                locale.support_url.is_some(),
                &snapshot.support_url,
            ),
            (
                AmoField::SupportEmail,
                locale.support_email.is_some(),
                &snapshot.support_email,
            ),
            (
                AmoField::PrivacyPolicy,
                locale.privacy_policy.is_some(),
                policy,
            ),
        ] {
            if !managed {
                continue;
            }
            let value = value_of(map, code);
            let key = field.config_key();
            if matches!(field, AmoField::Description | AmoField::PrivacyPolicy) {
                lines.push(tr!(
                    "amo.characters",
                    locale = code,
                    field = key,
                    length = format_n0(utf16_len(&value))
                ));
            } else {
                lines.push(format!("-- [{code}] {key}"));
            }
            lines.push(value);
        }
    }
    if expected.categories.is_some() {
        lines.push("-- categories".to_string());
        lines.push(snapshot.categories.join(", "));
    }
    if expected.tags.is_some() {
        lines.push("-- tags".to_string());
        lines.push(snapshot.tags.join(", "));
    }

    // 原本の画素ダイジェストの先頭 12 文字（取れなければ理由）
    let mut image = |url: &str| match result.images.get(url) {
        Some(Ok(i)) => format!(
            "{}x{}  {}",
            i.width,
            i.height,
            i.digest.chars().take(12).collect::<String>()
        ),
        Some(Err(m)) => {
            ok = false;
            error_line(m)
        }
        None => String::new(),
    };
    if expected.screenshots.is_some() {
        lines.push(tr!(
            "amo.screenshot_header",
            count = snapshot.previews.len()
        ));
        for (i, preview) in snapshot.previews.iter().enumerate() {
            let captions = preview
                .caption
                .iter()
                .map(|(code, text)| format!("[{code}] {text}"))
                .collect::<Vec<_>>()
                .join(" / ");
            lines.push(format!(
                "  {}. {}  {captions}",
                i + 1,
                image(&preview.image_url)
            ));
        }
    }
    if expected.icon.is_some() {
        lines.push("-- icon".to_string());
        lines.push(
            snapshot
                .icon_url
                .as_deref()
                .map(&mut image)
                .unwrap_or_default(),
        );
    }
    lines.push(String::new());
    (lines.join("\n"), ok)
}

/// push の結果の表示
fn format_push(report: &PushReport) -> String {
    let mut lines: Vec<String> = report
        .steps
        .iter()
        .map(|step| match step {
            PushStep::Metadata(fields) => {
                tr!("amo.saved_fields", fields = fields.join(", "))
            }
            PushStep::PrivacyPolicy(locales) => {
                tr!("amo.saved_privacy_policy", locales = locales.join(", "))
            }
            PushStep::Screenshots {
                created,
                patched,
                deleted,
            } => tr!(
                "amo.saved_screenshots",
                created = created,
                patched = patched,
                deleted = deleted
            ),
            PushStep::Icon => trs!("amo.saved_icon").to_string(),
        })
        .collect();
    if let Some(reason) = &report.icon_skipped {
        lines.push(tr!("amo.icon_was_not_written", reason = reason));
    }
    if report.steps.is_empty() {
        lines.push(trs!("amo.nothing_to_write").to_string());
    } else {
        lines.push(trs!("amo.done_and_verified").to_string());
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::amo_api::AmoEnv;

    #[test]
    fn 秘密値とjwtの形を伏せる() {
        let credentials = AmoEnv {
            jwt_issuer: Some("user:12345:678".to_string()),
            jwt_secret: Some("0123456789abcdef0123456789abcdef".to_string()),
        }
        .credentials()
        .unwrap();
        let jwt = credentials.new_jwt().unwrap();
        let redactor = Redactor::new(&credentials);
        let text = format!(
            "user:12345:678 0123456789abcdef0123456789abcdef {}",
            jwt.expose()
        );
        assert_eq!(redactor.apply(&text), "<secret> <secret> <secret>");
    }
}

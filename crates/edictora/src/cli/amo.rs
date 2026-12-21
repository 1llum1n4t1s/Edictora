//! `edictora amo <pull|diff|push|create>`（Firefox アドオン、AMO の API v5）の実行。対象の選択・入出力の整形と終了コードへの
//! 対応づけだけを受け持つ（手順は [`crate::amo::services`]・[`crate::amo::create`]、認証・通信は [`crate::amo_api`]）。
//!
//! 守ること:
//! - 設定（config.json の `amoAddons`）は読むが、Chrome・プロファイル・ログインは使わない。実行中ロックは
//!   通信の前に共有で取る（`api` と同じ）。
//! - 引数・設定・正本ファイル・環境変数の誤りは、通信の前に終了コード 2（不足した変数は名前だけを出す）。
//! - **標準出力・標準エラー・ログへ書く文字列は、例外なく [`Redactor`] を通す**（issuer・secret・JWT を伏せる）。
//!   ログに書くのは操作名・アドオン・段階だけで、URL・ヘッダーは書かない。失敗の文は伏せ字を通し、応答本文の抜粋を含みうる。
//! - 書き込みで結果不明（6）になったら、`amo diff` で現状を確かめるまで書き直さないよう案内する
//!   （create は `amo pull` でアドオンの有無を確かめる案内）。作成できた後の失敗は、すべて 6（一部だけ反映）にする。

use std::path::PathBuf;
use std::sync::OnceLock;

use regex::Regex;

use crate::amo::compare::{AmoField, expected_field, lookup, snapshot_field};
use crate::amo::create::{self, CreatePlan};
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
use crate::util::{eq_ic, format_n0, utf16_len};
use crate::{tr, trs};

use super::amo_args::{AmoAction, AmoCommand, AmoCreateOptions};
use super::api_args::check_zip;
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

        // 設定と正本ファイル（通信しない）。新規作成は、パッケージ・ソースの検査と読み込みもここで済ませる
        let prepared = config::load(amo.config_path.as_deref(), None, None, true, &self.paths)
            .and_then(|config| {
                let targets = select_addons(&config, amo)?;
                let plan = amo
                    .create
                    .as_ref()
                    .map(|options| prepare_create(&targets[0], &amo.addons[0], options))
                    .transpose()?;
                Ok((targets, plan, config))
            });
        let (targets, plan, config) = match prepared {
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

        let _running = match self.acquire_running_lock() {
            Ok(lock) => lock,
            Err(code) => return code,
        };

        let name = amo.action.name();
        log(&format!("amo {name} を実行します"), LogLevel::Info);
        let client = AmoClient::new(&setup.endpoints, &credentials, cancel);
        let result = match (amo.action, plan) {
            (AmoAction::Pull, _) => self.amo_pull(&client, &targets, &redactor),
            (AmoAction::Diff, _) => self.amo_diff(&client, &targets, &redactor),
            // push と create は、引数の検査で 1 件に限っている
            (AmoAction::Push, _) => self.amo_push(&client, &targets[0], &redactor),
            (AmoAction::Create, Some(plan)) => {
                self.amo_create(&client, &targets[0], &amo.addons[0], plan, &redactor)
            }
            // 引数の解釈で、create には必ず指定がそろう
            (AmoAction::Create, None) => Ok(exit_codes::USAGE),
        };
        match result {
            Ok(code) => code,
            Err(e) => self.amo_error(amo, &e, &redactor),
        }
    }

    /// 失敗の出力と終了コード
    fn amo_error(&self, command: &AmoCommand, error: &Error, redactor: &Redactor) -> i32 {
        let name = command.action.name();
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
                match command.addons.first() {
                    Some(guid) if command.action == AmoAction::Create => self.errln(
                        &redactor.apply(&tr!("amo.create_outcome_unknown_next_steps", guid = guid)),
                    ),
                    _ => self.errln(trs!("amo.outcome_unknown_check_with_diff")),
                }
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

    /// 新規作成 → 作成結果の表示 → ソースの添付 → 掲載情報の書き込み
    fn amo_create(
        &self,
        client: &AmoClient<'_>,
        expected: &ExpectedAddon,
        guid: &str,
        plan: CreatePlan,
        redactor: &Redactor,
    ) -> Result<i32> {
        let progress = self.amo_progress(redactor);
        let (created, source) = create::create(client, plan, &progress)?;
        self.outln(&format!("== {guid}"));
        self.outln(&redactor.apply(&tr!(
            "amo.create_created",
            guid = created.guid,
            id = created.id,
            slug = created.slug,
            status = created.status,
            version = created.version
        )));

        // ここから先の失敗は、アドオンが作成済みなので、何であっても「一部だけ反映」（6）
        let rest = || -> Result<()> {
            match source {
                Some(source) => {
                    progress(trs!("amo.create_attaching_the_source"));
                    create::attach_source(client, &created, source)?;
                    self.outln(trs!("amo.create_source_attached"));
                }
                None => self.errln(trs!("amo.create_source_reminder")),
            }
            // 設定の addon は大文字小文字が違いうるので、作成した GUID で読み書きする
            let mut expected = expected.clone();
            expected.addon = guid.to_string();
            let report = services::push(client, &expected, &progress)?;
            self.outln(&redactor.apply(&format_push(&report)));
            Ok(())
        };
        rest().map_err(|e| {
            Error::OutcomeUnknown(tr!("amo.create_partly_done", error = e.message()))
        })?;
        Ok(exit_codes::SUCCESS)
    }
}

/// `create` の通信前の検査（ZIP の形式・manifest・ソース）と、送る本文の用意
fn prepare_create(
    expected: &ExpectedAddon,
    guid: &str,
    options: &AmoCreateOptions,
) -> Result<CreatePlan> {
    let package = check_zip(&options.package)?;
    let source = options.source.as_deref().map(|s| PathBuf::from(s.trim()));
    create::prepare(
        expected,
        guid,
        &package,
        &options.license,
        source.as_deref(),
    )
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
        // 表示の順は `AmoField::ALL`（設定に書いた欄だけ）。privacyPolicy は別のエンドポイントの読み出し
        for field in AmoField::ALL {
            if expected_field(locale, field).is_none() {
                continue;
            }
            let map = snapshot_field(snapshot, field).unwrap_or(policy);
            let value = value_of(map, code);
            let key = field.config_key();
            if field.is_markdown() {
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
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use super::*;
    use crate::amo::compare::test_support::{addon, locale};
    use crate::amo::compare::{Comparison, Difference, NotComparable, ScreenshotPart, Target};
    use crate::amo::services::{FetchedImage, Reading};
    use crate::amo::snapshot::{fixtures, normalize_addon, normalize_policy};
    use crate::amo_api::AmoEnv;
    use crate::config::TextSource;
    use crate::config::amo::{AmoAddonConfig, AmoLocaleConfig, AmoText};

    /// 名前だけを持つロケールの設定
    fn locale_config(code: &str) -> AmoLocaleConfig {
        AmoLocaleConfig {
            code: code.to_string(),
            name: Some(AmoText::Literal(format!("name {code}"))),
            summary: None,
            description: None,
            homepage: None,
            support_url: None,
            support_email: None,
            privacy_policy: None,
        }
    }

    fn addon_config(name: &str, locales: &[&str]) -> AmoAddonConfig {
        AmoAddonConfig {
            addon: name.to_string(),
            base_directory: PathBuf::from("C:/repo"),
            locales: locales.iter().map(|c| locale_config(c)).collect(),
            categories: None,
            tags: None,
            screenshots: None,
            icon: None,
        }
    }

    fn config_of(addons: Vec<AmoAddonConfig>) -> EdictoraConfig {
        EdictoraConfig {
            source_path: PathBuf::from("C:/repo/config.json"),
            profile_directory: PathBuf::from("C:/profile"),
            chrome_path: None,
            google_account: None,
            items: Vec::new(),
            amo_addons: addons,
        }
    }

    fn command(addons: &[&str], locales: &[&str]) -> AmoCommand {
        AmoCommand {
            action: AmoAction::Diff,
            addons: addons.iter().map(|a| a.to_string()).collect(),
            locales: locales.iter().map(|l| l.to_string()).collect(),
            config_path: None,
            yes: false,
            create: None,
        }
    }

    /// 選ばれたアドオンと、そのロケールのコードだけを取り出す
    fn chosen(result: Result<Vec<ExpectedAddon>>) -> Vec<(String, Vec<String>)> {
        result
            .unwrap()
            .into_iter()
            .map(|a| (a.addon, a.locales.into_iter().map(|l| l.code).collect()))
            .collect()
    }

    fn config_message(result: Result<Vec<ExpectedAddon>>) -> String {
        match result {
            Err(Error::Config(message)) => message,
            other => panic!("設定の誤りになるはず: {other:?}"),
        }
    }

    fn pair(addon: &str, locales: &[&str]) -> (String, Vec<String>) {
        (
            addon.to_string(),
            locales.iter().map(|l| l.to_string()).collect(),
        )
    }

    mod select_addons {
        use super::*;

        fn two_addons() -> EdictoraConfig {
            config_of(vec![
                addon_config("first-addon", &["en-US", "ja"]),
                addon_config("second-addon", &["en-US"]),
            ])
        }

        #[test]
        fn a_config_without_addons() {
            let result = select_addons(&config_of(Vec::new()), &command(&[], &[]));

            assert_eq!(
                config_message(result),
                "設定ファイルに amoAddons がありません: C:/repo/config.json"
            );
        }

        #[test]
        fn no_options_selects_every_addon_in_config_order() {
            let result = select_addons(&two_addons(), &command(&[], &[]));

            assert_eq!(
                chosen(result),
                vec![
                    pair("first-addon", &["en-US", "ja"]),
                    pair("second-addon", &["en-US"])
                ]
            );
        }

        #[test]
        fn an_item_written_in_other_case() {
            let result = select_addons(&two_addons(), &command(&["SECOND-Addon"], &[]));

            assert_eq!(chosen(result), vec![pair("second-addon", &["en-US"])]);
        }

        #[test]
        fn items_are_selected_in_the_order_of_the_option() {
            let result = select_addons(
                &two_addons(),
                &command(&["second-addon", "first-addon"], &[]),
            );

            assert_eq!(
                chosen(result),
                vec![
                    pair("second-addon", &["en-US"]),
                    pair("first-addon", &["en-US", "ja"])
                ]
            );
        }

        #[test]
        fn an_item_that_is_not_in_the_config() {
            let result = select_addons(&two_addons(), &command(&["first-addon", "other"], &[]));

            assert_eq!(
                config_message(result),
                "設定ファイルにないアドオンです: other"
            );
        }

        #[test]
        fn a_locale_keeps_only_that_locale_of_each_addon_that_has_it() {
            let result = select_addons(&two_addons(), &command(&[], &["JA"]));

            assert_eq!(chosen(result), vec![pair("first-addon", &["ja"])]);
        }

        #[test]
        fn several_locales_keep_the_config_order() {
            let result = select_addons(&two_addons(), &command(&[], &["ja", "en-us"]));

            assert_eq!(
                chosen(result),
                vec![
                    pair("first-addon", &["en-US", "ja"]),
                    pair("second-addon", &["en-US"])
                ]
            );
        }

        #[test]
        fn a_locale_of_an_explicit_item_that_it_lacks() {
            let result = select_addons(&two_addons(), &command(&["second-addon"], &["ja"]));

            assert_eq!(
                config_message(result),
                "アドオン second-addon には、設定ファイルにロケール ja がありません"
            );
        }

        #[test]
        fn the_first_missing_locale_of_an_explicit_item_is_reported() {
            let result = select_addons(
                &two_addons(),
                &command(&["second-addon"], &["en-US", "fr", "de"]),
            );

            assert_eq!(
                config_message(result),
                "アドオン second-addon には、設定ファイルにロケール fr がありません"
            );
        }

        #[test]
        fn a_locale_of_an_explicit_item_that_it_has() {
            let result = select_addons(&two_addons(), &command(&["first-addon"], &["ja"]));

            assert_eq!(chosen(result), vec![pair("first-addon", &["ja"])]);
        }

        #[test]
        fn a_locale_that_no_addon_has() {
            let result = select_addons(&two_addons(), &command(&[], &["fr", "de"]));

            assert_eq!(
                config_message(result),
                "指定したロケールを持つアドオンが設定ファイルにありません: fr, de"
            );
        }

        #[test]
        fn a_locale_that_only_some_codes_of_the_option_match() {
            let result = select_addons(&two_addons(), &command(&[], &["ja", "fr"]));

            assert_eq!(chosen(result), vec![pair("first-addon", &["ja"])]);
        }

        #[test]
        fn a_description_file_that_cannot_be_read() {
            let mut broken = addon_config("first-addon", &["en-US"]);
            broken.locales[0].description = Some(TextSource {
                file_path: PathBuf::from("C:/no/such/dir/description.txt"),
                section_start: None,
                section_end: None,
            });

            let result = select_addons(&config_of(vec![broken]), &command(&[], &[]));

            assert!(matches!(result, Err(Error::Config(_))), "{result:?}");
        }
    }

    fn reading() -> Reading {
        Reading {
            snapshot: normalize_addon(&fixtures::addon_json()).unwrap(),
            policy: None,
        }
    }

    fn diff_result(comparison: Comparison) -> DiffResult {
        DiffResult {
            reading: reading(),
            comparison,
        }
    }

    fn name_target(code: &str) -> Target {
        Target::Field {
            locale: code.to_string(),
            field: AmoField::Name,
        }
    }

    mod format_diff {
        use super::*;

        #[test]
        fn no_differences() {
            let text = format_diff(&diff_result(Comparison::default()));

            assert_eq!(text, "差分はありません");
        }

        #[test]
        fn a_one_line_difference() {
            let comparison = Comparison {
                differences: vec![Difference {
                    target: name_target("en-US"),
                    expected: "New Name".to_string(),
                    actual: "Old Name".to_string(),
                }],
                incomparable: Vec::new(),
            };

            let text = format_diff(&diff_result(comparison));

            assert_eq!(text, "差分あり: [en-US] name\n- Old Name\n+ New Name");
        }

        #[test]
        fn a_multi_line_difference_prefixes_every_line() {
            let comparison = Comparison {
                differences: vec![Difference {
                    target: Target::Field {
                        locale: "ja".to_string(),
                        field: AmoField::Description,
                    },
                    expected: "c\nd\ne".to_string(),
                    actual: "a\nb".to_string(),
                }],
                incomparable: Vec::new(),
            };

            let text = format_diff(&diff_result(comparison));

            assert_eq!(text, "差分あり: [ja] description\n- a\n- b\n+ c\n+ d\n+ e");
        }

        #[test]
        fn an_empty_current_value_has_no_minus_lines() {
            let comparison = Comparison {
                differences: vec![Difference {
                    target: Target::Tags,
                    expected: "notes, sync".to_string(),
                    actual: String::new(),
                }],
                incomparable: Vec::new(),
            };

            let text = format_diff(&diff_result(comparison));

            assert_eq!(text, "差分あり: tags\n+ notes, sync");
        }

        #[test]
        fn an_incomparable_target() {
            let comparison = Comparison {
                differences: Vec::new(),
                incomparable: vec![NotComparable {
                    target: Target::Screenshot {
                        index: 1,
                        part: ScreenshotPart::Pixels,
                    },
                    reason: "remote image was not fetched".to_string(),
                }],
            };

            let text = format_diff(&diff_result(comparison));

            assert_eq!(
                text,
                "比較できません: screenshots[2].pixels: remote image was not fetched"
            );
        }

        #[test]
        fn differences_come_before_incomparable_targets() {
            let comparison = Comparison {
                differences: vec![
                    Difference {
                        target: name_target("en-US"),
                        expected: "B".to_string(),
                        actual: "A".to_string(),
                    },
                    Difference {
                        target: Target::Categories,
                        expected: "tabs".to_string(),
                        actual: "bookmarks".to_string(),
                    },
                ],
                incomparable: vec![NotComparable {
                    target: Target::Icon,
                    reason: "not a PNG".to_string(),
                }],
            };

            let text = format_diff(&diff_result(comparison));

            assert_eq!(
                text,
                "差分あり: [en-US] name\n- A\n+ B\n差分あり: categories\n- bookmarks\n+ tabs\n比較できません: icon: not a PNG"
            );
        }
    }

    fn image(width: u32, height: u32, digest: &str) -> std::result::Result<FetchedImage, String> {
        Ok(FetchedImage {
            width,
            height,
            digest: digest.to_string(),
        })
    }

    fn pull_of(
        reading: Reading,
        images: Vec<(&str, std::result::Result<FetchedImage, String>)>,
    ) -> PullResult {
        PullResult {
            reading,
            images: images
                .into_iter()
                .map(|(url, image)| (url.to_string(), image))
                .collect::<BTreeMap<_, _>>(),
        }
    }

    const HEADER: &str = "sample-addon（状態: public、既定のロケール: en-US）";
    const FIRST_PREVIEW: &str = "https://addons.example.test/user-media/previews/full/11.png";
    const SECOND_PREVIEW: &str = "https://addons.example.test/user-media/previews/full/22.png";
    const ICON: &str = "https://addons.example.test/user-media/addon_icons/123/123456-64.png";

    mod format_pull {
        use super::*;

        #[test]
        fn nothing_managed_shows_only_the_header() {
            let expected = addon(vec![locale("en-US")]);

            let (text, ok) = format_pull(&expected, &pull_of(reading(), Vec::new()));

            assert_eq!(
                (text.as_str(), ok),
                (
                    "sample-addon（状態: public、既定のロケール: en-US）\n",
                    true
                )
            );
        }

        #[test]
        fn short_fields_have_a_plain_heading_and_the_description_has_a_length() {
            let mut en = locale("en-US");
            en.name = Some("x".to_string());
            en.summary = Some("x".to_string());
            en.description = Some("x".to_string());
            let expected = addon(vec![en]);

            let (text, ok) = format_pull(&expected, &pull_of(reading(), Vec::new()));

            assert_eq!(
                text,
                format!(
                    "{HEADER}\n-- [en-US] name\nSample Addon\n-- [en-US] summary\nDoes a thing.\n-- [en-US] description（23 文字）\nLong text.\nSecond line.\n"
                )
            );
            assert!(ok);
        }

        #[test]
        fn fields_follow_the_fixed_order_for_each_locale() {
            let mut en = locale("en-US");
            en.homepage = Some("x".to_string());
            en.support_url = Some("x".to_string());
            en.support_email = Some("x".to_string());
            en.name = Some("x".to_string());
            let mut ja = locale("ja");
            ja.summary = Some("x".to_string());
            let expected = addon(vec![en, ja]);

            let (text, _) = format_pull(&expected, &pull_of(reading(), Vec::new()));

            assert_eq!(
                text,
                format!(
                    "{HEADER}\n-- [en-US] name\nSample Addon\n-- [en-US] homepage\nhttps://example.com/\n-- [en-US] supportUrl\n\n-- [en-US] supportEmail\n\n-- [ja] summary\n何かをします。\n"
                )
            );
        }

        #[test]
        fn a_locale_the_store_does_not_have_reads_as_empty() {
            let mut fr = locale("fr");
            fr.name = Some("x".to_string());
            fr.description = Some("x".to_string());
            let expected = addon(vec![fr]);

            let (text, _) = format_pull(&expected, &pull_of(reading(), Vec::new()));

            assert_eq!(
                text,
                format!("{HEADER}\n-- [fr] name\n\n-- [fr] description（0 文字）\n\n")
            );
        }

        #[test]
        fn a_locale_code_written_in_other_case_finds_the_value() {
            let mut en = locale("en-us");
            en.name = Some("x".to_string());
            let expected = addon(vec![en]);

            let (text, _) = format_pull(&expected, &pull_of(reading(), Vec::new()));

            assert_eq!(text, format!("{HEADER}\n-- [en-us] name\nSample Addon\n"));
        }

        #[test]
        fn the_length_is_counted_in_utf16_units_with_thousands_separators() {
            let mut reading = reading();
            reading
                .snapshot
                .description
                .insert("en-US".to_string(), format!("{}😀", "a".repeat(1_233)));
            let mut en = locale("en-US");
            en.description = Some("x".to_string());
            let expected = addon(vec![en]);

            let (text, _) = format_pull(&expected, &pull_of(reading, Vec::new()));

            assert!(
                text.contains("-- [en-US] description（1,235 文字）\n"),
                "{text}"
            );
        }

        #[test]
        fn the_privacy_policy_comes_from_the_policy_response() {
            let mut reading = reading();
            reading.policy = Some(normalize_policy(&fixtures::policy_json()).unwrap());
            let mut ja = locale("ja");
            ja.privacy_policy = Some("x".to_string());
            let expected = addon(vec![ja]);

            let (text, _) = format_pull(&expected, &pull_of(reading, Vec::new()));

            assert_eq!(
                text,
                format!("{HEADER}\n-- [ja] privacyPolicy（8 文字）\n何も集めません。\n")
            );
        }

        #[test]
        fn a_privacy_policy_that_was_not_read_is_empty() {
            let mut ja = locale("ja");
            ja.privacy_policy = Some("x".to_string());
            let expected = addon(vec![ja]);

            let (text, _) = format_pull(&expected, &pull_of(reading(), Vec::new()));

            assert_eq!(
                text,
                format!("{HEADER}\n-- [ja] privacyPolicy（0 文字）\n\n")
            );
        }

        #[test]
        fn categories_and_tags_are_joined_with_commas() {
            let mut expected = addon(Vec::new());
            expected.categories = Some(vec!["x".to_string()]);
            expected.tags = Some(vec!["x".to_string()]);

            let (text, _) = format_pull(&expected, &pull_of(reading(), Vec::new()));

            assert_eq!(
                text,
                format!("{HEADER}\n-- categories\nbookmarks, tabs\n-- tags\nnotes, sync\n")
            );
        }

        #[test]
        fn screenshots_show_a_count_the_size_and_the_start_of_the_digest() {
            let mut expected = addon(Vec::new());
            expected.screenshots = Some(Vec::new());
            let images = vec![
                (FIRST_PREVIEW, image(1280, 800, "0123456789abcdef")),
                (SECOND_PREVIEW, image(640, 400, "fedcba9876543210")),
            ];

            let (text, ok) = format_pull(&expected, &pull_of(reading(), images));

            assert_eq!(
                text,
                format!(
                    "{HEADER}\n-- スクリーンショット（2 枚）\n  1. 1280x800  0123456789ab  \n  2. 640x400  fedcba987654  [en-US] Second\n"
                )
            );
            assert!(ok);
        }

        #[test]
        fn a_digest_shorter_than_12_characters_is_shown_whole() {
            let mut expected = addon(Vec::new());
            expected.screenshots = Some(Vec::new());
            let images = vec![
                (FIRST_PREVIEW, image(1, 1, "abc")),
                (SECOND_PREVIEW, image(1, 1, "")),
            ];

            let (text, _) = format_pull(&expected, &pull_of(reading(), images));

            assert!(
                text.contains("  1. 1x1  abc  \n  2. 1x1    [en-US] Second\n"),
                "{text}"
            );
        }

        #[test]
        fn captions_are_listed_with_their_locales_separated_by_slashes() {
            let mut reading = reading();
            reading.snapshot.previews[0]
                .caption
                .insert("ja".to_string(), "日本語".to_string());
            reading.snapshot.previews[0]
                .caption
                .insert("en-US".to_string(), "English".to_string());
            let mut expected = addon(Vec::new());
            expected.screenshots = Some(Vec::new());

            let (text, _) = format_pull(&expected, &pull_of(reading, Vec::new()));

            assert!(
                text.contains("  1.   [en-US] English / [ja] 日本語\n"),
                "{text}"
            );
        }

        #[test]
        fn a_screenshot_that_could_not_be_fetched_shows_the_reason_and_fails() {
            let mut expected = addon(Vec::new());
            expected.screenshots = Some(Vec::new());
            let images = vec![
                (FIRST_PREVIEW, Err("HTTP 404".to_string())),
                (SECOND_PREVIEW, image(640, 400, "fedcba9876543210")),
            ];

            let (text, ok) = format_pull(&expected, &pull_of(reading(), images));

            assert_eq!(
                text,
                format!(
                    "{HEADER}\n-- スクリーンショット（2 枚）\n  1. エラー: HTTP 404  \n  2. 640x400  fedcba987654  [en-US] Second\n"
                )
            );
            assert!(!ok);
        }

        #[test]
        fn the_icon_shows_the_size_and_the_start_of_the_digest() {
            let mut expected = addon(Vec::new());
            expected.icon = Some(crate::amo::expected::ExpectedImage {
                path: PathBuf::from("C:/repo/icon.png"),
                width: 128,
                height: 128,
                digest: "x".to_string(),
            });

            let (text, ok) = format_pull(
                &expected,
                &pull_of(reading(), vec![(ICON, image(128, 128, "0123456789abcdef"))]),
            );

            assert_eq!(text, format!("{HEADER}\n-- icon\n128x128  0123456789ab\n"));
            assert!(ok);
        }

        #[test]
        fn an_icon_that_could_not_be_fetched_fails() {
            let mut expected = addon(Vec::new());
            expected.icon = Some(crate::amo::expected::ExpectedImage {
                path: PathBuf::from("C:/repo/icon.png"),
                width: 128,
                height: 128,
                digest: "x".to_string(),
            });

            let (text, ok) = format_pull(
                &expected,
                &pull_of(reading(), vec![(ICON, Err("not a PNG".to_string()))]),
            );

            assert_eq!(text, format!("{HEADER}\n-- icon\nエラー: not a PNG\n"));
            assert!(!ok);
        }

        #[test]
        fn an_icon_the_store_does_not_have_is_empty() {
            let mut reading = reading();
            reading.snapshot.icon_url = None;
            let mut expected = addon(Vec::new());
            expected.icon = Some(crate::amo::expected::ExpectedImage {
                path: PathBuf::from("C:/repo/icon.png"),
                width: 128,
                height: 128,
                digest: "x".to_string(),
            });

            let (text, ok) = format_pull(&expected, &pull_of(reading, Vec::new()));

            assert_eq!(text, format!("{HEADER}\n-- icon\n\n"));
            assert!(ok);
        }

        #[test]
        fn images_are_not_shown_when_the_config_does_not_manage_them() {
            let expected = addon(Vec::new());
            let images = vec![(ICON, image(128, 128, "0123456789abcdef"))];

            let (text, _) = format_pull(&expected, &pull_of(reading(), images));

            assert_eq!(text, format!("{HEADER}\n"));
        }
    }

    mod amo_error {
        use super::*;
        use crate::cli::BrowserOpener;
        use crate::dashboard::browser::{DashboardBrowser, DashboardBrowserOptions};

        const SECRET: &str = "0123456789abcdef0123456789abcdef";

        fn no_browser(_: &DashboardBrowserOptions, _: &CancelToken) -> Result<DashboardBrowser> {
            panic!("このテストでは Chrome を開いてはいけません");
        }

        /// (終了コード, 標準エラー)
        fn report(error: Error) -> (i32, String) {
            let credentials = AmoEnv {
                jwt_issuer: Some("user:12345:678".to_string()),
                jwt_secret: Some(SECRET.to_string()),
            }
            .credentials()
            .unwrap();
            let redactor = Redactor::new(&credentials);
            let mut out = Vec::new();
            let mut err = Vec::new();
            let opener: &BrowserOpener = &no_browser;
            let code = {
                let app = CliApp::new(
                    &mut out,
                    &mut err,
                    crate::app_paths::AppPaths::new("unused", "unused"),
                    opener,
                );
                app.amo_error(&command(&[], &[]), &error, &redactor)
            };
            (code, String::from_utf8(err).unwrap())
        }

        #[test]
        fn 中断は130() {
            assert_eq!(
                report(Error::Cancelled),
                (130, "中断しました。\n".to_string())
            );
        }

        #[test]
        fn 設定と使い方の誤りは2() {
            assert_eq!(
                report(Error::Config("設定が変".to_string())),
                (2, "エラー: 設定が変\n".to_string())
            );
            assert_eq!(
                report(Error::Usage("使い方が変".to_string())),
                (2, "エラー: 使い方が変\n".to_string())
            );
        }

        #[test]
        fn 書き込みの中止は4() {
            assert_eq!(
                report(Error::WriteBlocked("公開中ではありません".to_string())),
                (4, "中止: 公開中ではありません\n".to_string())
            );
        }

        #[test]
        fn 結果不明は6で_diffでの確認を案内する() {
            assert_eq!(
                report(Error::OutcomeUnknown("応答がありません".to_string())),
                (
                    6,
                    "エラー: 応答がありません\n結果が不明、または一部だけ反映された可能性があります。書き込みは再試行しません。もう一度 push する前に amo diff で反映の状況を確認してください\n"
                        .to_string()
                )
            );
        }

        #[test]
        fn その他は1で秘密値を伏せる() {
            assert_eq!(
                report(Error::Api(format!("拒否されました {SECRET}"))),
                (1, "エラー: 拒否されました <secret>\n".to_string())
            );
        }
    }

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

//! `edictora amo <pull|diff|push|create> [オプション]` の引数の解釈。
//!
//! Chrome を開かない AMO（Firefox アドオン）の API 用のコマンド。形式の誤りは**すべて通信の前に** `Usage`（終了コード 2）で
//! 止める。`args.rs` の `parse` は、先頭が `amo` ならここへ委譲する。
//!
//! 守ること:
//! - `--item` は slug・GUID・数値 id（設定の `amoAddons[].addon` と大文字小文字を無視して照合する。CWS の ID の形式は
//!   使わない）。pull・diff は繰り返し指定でき、省略すると全件。**push はちょうど 1 件と `--yes` が必須**
//!   （一括の書き込みはさせない）。
//! - create（新規作成）は `--item`（manifest の gecko id と同じ GUID）1 件・`--package`・`--license`・`--yes` が必須で、
//!   `--source` は任意。`--locale` は使えない（設定の全ロケールを使う）。
//! - `--yes` は push と create だけ。`--profile` / `--chrome` / `--show-browser` / `--only` は使えない（Chrome を使わない）。
//! - `help` / `--help` / `-h` / `/?` と `version` / `--version` / `-v` は、ほかの誤りより先に処理する。
//!   ただしオプションの値は対象にしない。`--name=value` 形式も受ける。

use crate::amo::create::{is_addon_guid, source_kind};
use crate::config::amo::is_valid_addon_ref;
use crate::config::{is_valid_locale_code, normalize_locale_code};
use crate::error::{Error, Result};
use crate::util::eq_ic;
use crate::{tr, trs};

/// 実行する操作
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmoAction {
    Pull,
    Diff,
    Push,
    Create,
}

impl AmoAction {
    /// コマンド名
    pub fn name(self) -> &'static str {
        match self {
            AmoAction::Pull => "pull",
            AmoAction::Diff => "diff",
            AmoAction::Push => "push",
            AmoAction::Create => "create",
        }
    }
}

/// `create` だけのオプション
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmoCreateOptions {
    /// `--package`（拡張機能の ZIP・XPI）
    pub package: String,
    /// `--license`（AMO のライセンスの slug）
    pub license: String,
    /// `--source`（ソースのアーカイブ）
    pub source: Option<String>,
}

/// 解釈済みの `amo` コマンド
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmoCommand {
    pub action: AmoAction,
    /// 対象のアドオン（`--item`。未指定なら空 = 全件。大文字小文字を無視して重複なし）
    pub addons: Vec<String>,
    /// 対象のロケール（`--locale`。未指定なら空。「-」区切りに正規化・重複なし）
    pub locales: Vec<String>,
    pub config_path: Option<String>,
    /// `--yes` が付いていたか
    pub yes: bool,
    /// `create` のときだけ Some
    pub create: Option<AmoCreateOptions>,
}

/// `amo` の後ろの解釈結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AmoParse {
    Help,
    Version,
    Command(AmoCommand),
}

/// 値を取るオプション
const VALUE_OPTIONS: [&str; 6] = [
    "--item",
    "--locale",
    "--config",
    "--package",
    "--license",
    "--source",
];

/// `--license` の slug の最大の長さ
const MAX_LICENSE_CHARS: usize = 64;

fn is_license_slug(value: &str) -> bool {
    (1..=MAX_LICENSE_CHARS).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
}

/// `amo` の後ろの引数を解釈する
pub fn parse(args: &[&str]) -> Result<AmoParse> {
    // help・version はオプションの値の位置を飛ばして探す
    let mut i = 0;
    let (mut help, mut version) = (false, false);
    while i < args.len() {
        let a = args[i];
        if VALUE_OPTIONS.contains(&a.to_lowercase().as_str()) {
            i += 2;
            continue;
        }
        help |= matches!(a, "help" | "--help" | "-h" | "/?");
        version |= matches!(a, "version" | "--version" | "-v");
        i += 1;
    }
    if help {
        return Ok(AmoParse::Help);
    }
    if version {
        return Ok(AmoParse::Version);
    }

    let action = match args.first().map(|a| a.to_lowercase()).as_deref() {
        Some("pull") => AmoAction::Pull,
        Some("diff") => AmoAction::Diff,
        Some("push") => AmoAction::Push,
        Some("create") => AmoAction::Create,
        _ => return Err(Error::Usage(trs!("amo.specify_an_action").to_string())),
    };
    let (mut package, mut license, mut source) = (None, None, None);

    let mut command = AmoCommand {
        action,
        addons: Vec::new(),
        locales: Vec::new(),
        config_path: None,
        yes: false,
        create: None,
    };
    let mut index = 1;
    while index < args.len() {
        let arg = args[index];
        if !arg.starts_with("--") {
            return Err(Error::Usage(tr!("cli.unexpected_argument", arg = arg)));
        }
        let (name, mut value) = match arg.find('=') {
            Some(eq) if eq > 0 => (arg[..eq].to_lowercase(), Some(arg[eq + 1..].to_string())),
            _ => (arg.to_lowercase(), None),
        };
        let allowed = match name.as_str() {
            "--item" | "--config" => true,
            "--locale" => action != AmoAction::Create,
            "--package" | "--license" | "--source" => action == AmoAction::Create,
            "--yes" => matches!(action, AmoAction::Push | AmoAction::Create),
            _ => false,
        };
        if !allowed {
            return Err(Error::Usage(tr!(
                "cli.cannot_be_used_with_run_help_for",
                name = name,
                command_name = format!("amo {}", action.name())
            )));
        }
        if name == "--yes" {
            if value.is_some() {
                return Err(Error::Usage(tr!("cli.does_not_take_a_value", name = name)));
            }
            command.yes = true;
            index += 1;
            continue;
        }
        if value.is_none() {
            match args.get(index + 1) {
                Some(next) if !next.starts_with("--") => {
                    value = Some(next.to_string());
                    index += 1;
                }
                _ => return Err(Error::Usage(tr!("cli.requires_a_value", name = name))),
            }
        }
        let value = value.unwrap_or_default();
        if value.trim().is_empty() {
            return Err(Error::Usage(tr!("cli.the_value_of_is_empty", name = name)));
        }
        match name.as_str() {
            "--item" => {
                let addon = value.trim();
                if !is_valid_addon_ref(addon) {
                    return Err(Error::Usage(tr!("amo.item_is_not_an_addon", value = value)));
                }
                if !command.addons.iter().any(|a| eq_ic(a, addon)) {
                    command.addons.push(addon.to_string());
                }
            }
            "--locale" => {
                let code = normalize_locale_code(&value);
                if !is_valid_locale_code(&code) {
                    return Err(Error::Usage(tr!(
                        "cli.invalid_locale_code_for_locale",
                        value = value
                    )));
                }
                if !command.locales.iter().any(|c| eq_ic(c, &code)) {
                    command.locales.push(code);
                }
            }
            _ => {
                let slot = match name.as_str() {
                    "--package" => &mut package,
                    "--license" => &mut license,
                    "--source" => &mut source,
                    _ => &mut command.config_path,
                };
                if slot.is_some() {
                    return Err(Error::Usage(tr!(
                        "cli.is_specified_more_than_once",
                        name = name
                    )));
                }
                *slot = Some(value);
            }
        }
        index += 1;
    }

    if action == AmoAction::Create {
        command.create = Some(create_options(&command, package, license, source)?);
        return Ok(AmoParse::Command(command));
    }

    // 書き込みは 1 件ずつ明示する（一括の書き込みはさせない）
    if action == AmoAction::Push {
        if command.addons.len() != 1 {
            return Err(Error::Usage(
                trs!("amo.push_requires_exactly_one_item").to_string(),
            ));
        }
        if !command.yes {
            return Err(Error::Usage(trs!("amo.push_requires_yes").to_string()));
        }
    }
    Ok(AmoParse::Command(command))
}

/// `create` の必須の指定と形式の検査
fn create_options(
    command: &AmoCommand,
    package: Option<String>,
    license: Option<String>,
    source: Option<String>,
) -> Result<AmoCreateOptions> {
    let usage = |message: String| Error::Usage(message);
    let [guid] = command.addons.as_slice() else {
        return Err(usage(
            trs!("amo.create_requires_exactly_one_item").to_string(),
        ));
    };
    if !command.yes {
        return Err(usage(trs!("amo.create_requires_yes").to_string()));
    }
    if !is_addon_guid(guid) {
        return Err(usage(tr!("amo.create_item_is_not_a_guid", value = guid)));
    }
    let required = |value: Option<String>, name: &str| {
        value.ok_or_else(|| usage(tr!("amo.create_requires_option", name = name)))
    };
    let package = required(package, "--package")?;
    let license = required(license, "--license")?;
    if !is_license_slug(&license) {
        return Err(usage(tr!("amo.create_license_is_invalid", value = license)));
    }
    if let Some(source) = &source
        && source_kind(source.trim()).is_none()
    {
        return Err(usage(tr!(
            "amo.create_source_extension_is_not_supported",
            value = source
        )));
    }
    Ok(AmoCreateOptions {
        package,
        license,
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(args: &[&str]) -> AmoCommand {
        match parse(args) {
            Ok(AmoParse::Command(c)) => c,
            other => panic!("コマンドになるはず: {args:?} → {other:?}"),
        }
    }

    fn usage(args: &[&str]) {
        assert!(
            matches!(parse(args), Err(Error::Usage(_))),
            "使い方の誤りになるはず: {args:?}"
        );
    }

    #[test]
    fn 波括弧のguidと等号形式と大小文字違いの重複を集める() {
        let c = command(&[
            "diff",
            "--item",
            "Abc",
            "--item=abc",
            "--item",
            "{guid}",
            "--locale",
            "pt_br",
        ]);
        assert_eq!(c.addons, ["Abc", "{guid}"]);
        assert_eq!(c.locales, ["pt-br"].map(normalize_locale_code));
    }

    #[test]
    fn 読み取りはyesを受け付けず_chromeの指定も使えない() {
        usage(&["pull", "--yes"]);
        usage(&["diff", "--yes"]);
        for option in [
            "--profile",
            "--chrome",
            "--show-browser",
            "--only",
            "--wait",
        ] {
            usage(&["diff", option, "x"]);
        }
    }

    /// 使い方の誤りのメッセージ（表示言語は ja 固定）
    fn message(args: &[&str]) -> String {
        match parse(args) {
            Err(Error::Usage(m)) => m,
            other => panic!("使い方の誤りになるはず: {args:?} → {other:?}"),
        }
    }

    mod parse {
        use super::*;

        #[test]
        fn a_bare_diff() {
            assert_eq!(
                parse(&["diff"]).unwrap(),
                AmoParse::Command(AmoCommand {
                    action: AmoAction::Diff,
                    addons: Vec::new(),
                    locales: Vec::new(),
                    config_path: None,
                    yes: false,
                    create: None,
                })
            );
        }

        #[test]
        fn a_push_with_every_option() {
            let parsed = parse(&[
                "push",
                "--item",
                "my-addon",
                "--locale=ja",
                "--config",
                "C:/repo/config.json",
                "--yes",
            ])
            .unwrap();

            assert_eq!(
                parsed,
                AmoParse::Command(AmoCommand {
                    action: AmoAction::Push,
                    addons: vec!["my-addon".to_string()],
                    locales: vec!["ja".to_string()],
                    config_path: Some("C:/repo/config.json".to_string()),
                    yes: true,
                    create: None,
                })
            );
        }

        #[test]
        fn the_action_and_option_names_ignore_case() {
            let parsed = parse(&[
                "PULL",
                "--ITEM",
                "My-Addon",
                "--LOCALE=JA",
                "--Config=c.json",
            ]);

            assert_eq!(
                parsed.unwrap(),
                AmoParse::Command(AmoCommand {
                    action: AmoAction::Pull,
                    addons: vec!["My-Addon".to_string()],
                    locales: vec!["JA".to_string()],
                    config_path: Some("c.json".to_string()),
                    yes: false,
                    create: None,
                })
            );
        }

        #[test]
        fn a_value_is_trimmed_for_an_item_and_a_locale() {
            let parsed = command(&["diff", "--item", " my-addon ", "--locale", " pt_BR "]);

            assert_eq!(
                (parsed.addons, parsed.locales),
                (vec!["my-addon".to_string()], vec!["pt-BR".to_string()])
            );
        }

        #[test]
        fn repeated_items_and_locales_keep_the_first_spelling() {
            let parsed = command(&[
                "diff", "--item", "Abc", "--item", "ABC", "--locale", "pt_BR", "--locale", "PT-br",
            ]);

            assert_eq!(
                (parsed.addons, parsed.locales),
                (vec!["Abc".to_string()], vec!["pt-BR".to_string()])
            );
        }

        #[test]
        fn a_value_with_an_equals_sign_is_split_at_the_first_one() {
            let parsed = command(&["diff", "--config=a=b.json"]);

            assert_eq!(parsed.config_path, Some("a=b.json".to_string()));
        }

        #[test]
        fn a_value_may_follow_in_the_next_argument_or_after_an_equals_sign() {
            let parsed = command(&["diff", "--item", "a", "--item=b"]);

            assert_eq!(parsed.addons, ["a", "b"]);
        }

        #[test]
        fn help_in_any_spelling() {
            for word in ["help", "--help", "-h", "/?"] {
                assert_eq!(parse(&["diff", word]).unwrap(), AmoParse::Help, "{word}");
            }
        }

        #[test]
        fn version_in_any_spelling() {
            for word in ["version", "--version", "-v"] {
                assert_eq!(parse(&["diff", word]).unwrap(), AmoParse::Version, "{word}");
            }
        }

        #[test]
        fn help_wins_over_version() {
            assert_eq!(parse(&["--version", "--help"]).unwrap(), AmoParse::Help);
        }

        #[test]
        fn help_is_found_before_the_action_is_checked() {
            assert_eq!(parse(&["upload", "--help"]).unwrap(), AmoParse::Help);
            assert_eq!(parse(&["--help"]).unwrap(), AmoParse::Help);
        }

        #[test]
        fn help_is_found_before_the_other_errors() {
            assert_eq!(
                parse(&["push", "--item", "a b", "--help"]).unwrap(),
                AmoParse::Help
            );
        }

        #[test]
        fn help_in_the_value_of_an_option_is_not_help() {
            assert_eq!(
                message(&["diff", "--item", "--help"]),
                "--item の値がありません"
            );
        }

        #[test]
        fn no_action() {
            assert_eq!(
                message(&[]),
                "操作を指定してください: pull・diff・push・create（使い方は --help）"
            );
        }

        #[test]
        fn an_unknown_action() {
            assert_eq!(
                message(&["upload"]),
                "操作を指定してください: pull・diff・push・create（使い方は --help）"
            );
        }

        #[test]
        fn an_extra_word() {
            assert_eq!(message(&["diff", "extra"]), "余分な引数です: extra");
        }

        #[test]
        fn a_single_hyphen_word() {
            assert_eq!(message(&["diff", "-x"]), "余分な引数です: -x");
        }

        #[test]
        fn an_option_the_action_does_not_have() {
            assert_eq!(
                message(&["diff", "--only", "text"]),
                "amo diff では --only は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn yes_for_a_read_action() {
            assert_eq!(
                message(&["pull", "--yes"]),
                "amo pull では --yes は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn the_name_in_an_unusable_option_is_lowercase() {
            assert_eq!(
                message(&["diff", "--Show-Browser"]),
                "amo diff では --show-browser は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn yes_with_a_value() {
            assert_eq!(
                message(&["push", "--item", "a", "--yes=1"]),
                "--yes は値を取りません"
            );
        }

        #[test]
        fn an_option_without_a_value_at_the_end() {
            assert_eq!(message(&["diff", "--item"]), "--item の値がありません");
        }

        #[test]
        fn an_option_followed_by_another_option() {
            assert_eq!(
                message(&["diff", "--item", "--locale", "ja"]),
                "--item の値がありません"
            );
        }

        #[test]
        fn an_empty_value() {
            assert_eq!(message(&["diff", "--item="]), "--item の値が空です");
        }

        #[test]
        fn a_blank_value() {
            assert_eq!(
                message(&["diff", "--config", "  "]),
                "--config の値が空です"
            );
        }

        #[test]
        fn an_item_that_is_not_an_addon() {
            assert_eq!(
                message(&["diff", "--item", "a b"]),
                "--item にはアドオンの slug・GUID・数値 ID を指定してください: a b"
            );
        }

        #[test]
        fn an_invalid_locale() {
            assert_eq!(
                message(&["diff", "--locale", "!!"]),
                "--locale のロケールコードが正しくありません: !!"
            );
        }

        #[test]
        fn a_config_given_twice() {
            assert_eq!(
                message(&["diff", "--config", "a", "--config=b"]),
                "--config が 2 回指定されています"
            );
        }

        #[test]
        fn a_push_without_an_item() {
            assert_eq!(
                message(&["push", "--yes"]),
                "amo push には --item をちょうど 1 つ指定してください"
            );
        }

        #[test]
        fn a_push_with_two_items() {
            assert_eq!(
                message(&["push", "--item", "a", "--item", "b", "--yes"]),
                "amo push には --item をちょうど 1 つ指定してください"
            );
        }

        #[test]
        fn a_bare_push() {
            assert_eq!(
                message(&["push"]),
                "amo push には --item をちょうど 1 つ指定してください"
            );
        }

        #[test]
        fn an_option_shaped_value_does_not_become_an_option() {
            // `--item=--yes` の値 `--yes` は、アドオンの指定として受け取り、確認の --yes にはならない
            assert_eq!(
                message(&["push", "--item=--yes"]),
                "amo push は AMO へ書き込むため --yes が必要です"
            );
        }

        #[test]
        fn the_word_help_as_the_value_of_an_option_is_not_help() {
            assert_eq!(
                command(&["diff", "--config", "help"]).config_path,
                Some("help".to_string())
            );
        }

        #[test]
        fn a_push_with_the_same_item_twice_counts_once() {
            let parsed = command(&["push", "--item", "a", "--item", "A", "--yes"]);

            assert_eq!(parsed.addons, ["a"]);
        }

        #[test]
        fn a_push_without_yes() {
            assert_eq!(
                message(&["push", "--item", "a"]),
                "amo push は AMO へ書き込むため --yes が必要です"
            );
        }
    }
}

//! `edictora amo <pull|diff|push> [オプション]` の引数の解釈。
//!
//! Chrome を開かない AMO（Firefox アドオン）の API 用のコマンド。形式の誤りは**すべて通信の前に** `Usage`（終了コード 2）で
//! 止める。`args.rs` の `parse` は、先頭が `amo` ならここへ委譲する。
//!
//! 守ること:
//! - `--item` は slug・GUID・数値 id（設定の `amoAddons[].addon` と大文字小文字を無視して照合する。CWS の ID の形式は
//!   使わない）。pull・diff は繰り返し指定でき、省略すると全件。**push はちょうど 1 件と `--yes` が必須**
//!   （一括の書き込みはさせない）。
//! - `--yes` は push だけ。`--profile` / `--chrome` / `--show-browser` / `--only` は使えない（Chrome を使わない）。
//! - `help` / `--help` / `-h` / `/?` と `version` / `--version` / `-v` は、ほかの誤りより先に処理する。
//!   ただしオプションの値は対象にしない。`--name=value` 形式も受ける。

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
}

impl AmoAction {
    /// コマンド名
    pub fn name(self) -> &'static str {
        match self {
            AmoAction::Pull => "pull",
            AmoAction::Diff => "diff",
            AmoAction::Push => "push",
        }
    }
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
}

/// `amo` の後ろの解釈結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AmoParse {
    Help,
    Version,
    Command(AmoCommand),
}

/// 値を取るオプション
const VALUE_OPTIONS: [&str; 3] = ["--item", "--locale", "--config"];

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
        _ => return Err(Error::Usage(trs!("amo.specify_an_action").to_string())),
    };

    let mut command = AmoCommand {
        action,
        addons: Vec::new(),
        locales: Vec::new(),
        config_path: None,
        yes: false,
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
        let allowed = VALUE_OPTIONS.contains(&name.as_str())
            || (name == "--yes" && action == AmoAction::Push);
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
                if command.config_path.is_some() {
                    return Err(Error::Usage(tr!(
                        "cli.is_specified_more_than_once",
                        name = name
                    )));
                }
                command.config_path = Some(value);
            }
        }
        index += 1;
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
    fn diffは全件を既定にして_itemとlocaleを集める() {
        let c = command(&["diff"]);
        assert!(c.addons.is_empty() && c.locales.is_empty() && !c.yes);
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
    fn pushは1件とyesが必須() {
        usage(&["push"]);
        usage(&["push", "--yes"]);
        usage(&["push", "--item", "a"]);
        usage(&["push", "--item", "a", "--item", "b", "--yes"]);
        let c = command(&["push", "--item", "a", "--yes"]);
        assert_eq!((c.action, c.yes), (AmoAction::Push, true));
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

    #[test]
    fn 誤った値と欠けた値() {
        usage(&[]);
        usage(&["upload"]);
        usage(&["diff", "--item"]);
        usage(&["diff", "--item", "a b"]);
        usage(&["diff", "--item", "--locale"]);
        usage(&["diff", "--item="]);
        usage(&["diff", "--locale", "!!"]);
        usage(&["diff", "--config", "a", "--config", "b"]);
        usage(&["diff", "extra"]);
        // 値として渡したオプションの形の文字列は、別のオプションにならない
        usage(&["push", "--item=--yes"]);
    }

    #[test]
    fn helpとversionは値の位置では効かない() {
        assert_eq!(parse(&["push", "--help"]).unwrap(), AmoParse::Help);
        assert_eq!(parse(&["diff", "-v"]).unwrap(), AmoParse::Version);
        assert!(matches!(
            parse(&["diff", "--config", "help"]).unwrap(),
            AmoParse::Command(_)
        ));
    }
}

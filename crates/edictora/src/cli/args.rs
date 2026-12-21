//! コマンドライン引数の解釈（C# の `CliArguments`）。外部パーサを使わない小さな実装。
//!
//! ここではブラウザも設定ファイルも触らず、形式の検証だけを行う。誤りはブラウザを開く前に `Usage` エラーで止める。

use std::time::Duration;

use super::amo_args::{self, AmoCommand, AmoParse};
use super::api_args::{self, ApiCommand, ApiParse};
use crate::config::{is_valid_item_id, is_valid_locale_code, normalize_locale_code};
use crate::error::{Error, Result};
use crate::images::ImageScope;
use crate::util::eq_ic;
use crate::{tr, trs};

/// 対象の種類（`--only`）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Only {
    /// テキスト・画像・「プライバシー」タブ・「配布」タブのすべて（既定。設定に書いたものだけが対象になる）
    #[default]
    All,
    /// テキスト（説明・URL・カテゴリ・言語）だけ
    Text,
    /// 掲載画像だけ
    Images,
    /// 「プライバシー」タブ（単一用途・権限の正当性・データ使用）だけ
    Privacy,
    /// 「配布」タブ（公開設定）だけ
    Distribution,
}

impl Only {
    /// `--only` の値を解釈する（前後の空白と大文字小文字を許す）。`all` は指定できない（None）
    fn parse(value: &str) -> Option<Only> {
        match value.trim().to_ascii_lowercase().as_str() {
            "text" => Some(Only::Text),
            "images" => Some(Only::Images),
            "privacy" => Some(Only::Privacy),
            "distribution" => Some(Only::Distribution),
            _ => None,
        }
    }

    /// テキストを対象にするか
    pub fn text(self) -> bool {
        matches!(self, Only::All | Only::Text)
    }

    /// 画像を対象にするか
    pub fn images(self) -> bool {
        matches!(self, Only::All | Only::Images)
    }

    /// 「プライバシー」タブを対象にするか
    pub fn privacy(self) -> bool {
        matches!(self, Only::All | Only::Privacy)
    }

    /// 「配布」タブを対象にするか
    pub fn distribution(self) -> bool {
        matches!(self, Only::All | Only::Distribution)
    }
}

/// サブコマンド
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliCommandKind {
    /// 使い方を表示
    Help,
    /// バージョンを表示
    Version,
    /// Chrome を開いて手動ログインを待つ
    Login,
    /// 現在値を表示（読み取りのみ）
    Pull,
    /// 正本との差分を表示（読み取りのみ・既定）
    Diff,
    /// 差分のある欄を書き換えて下書き保存（--yes 必須）
    Push,
    /// 審査に送信（--item 1 件と --yes 必須）
    Submit,
    /// パッケージから新しいアイテム（下書き）を作る（--package と --yes 必須。取り消せない）
    Create,
    /// 自動更新を手動で行う（Velopack でインストールされたときだけ。Chrome も設定も使わない）
    Update,
    /// Chrome Web Store API（Chrome を開かない。`api <action> --item <id>`）
    Api,
    /// Firefox アドオン（AMO）の掲載情報（Chrome を開かない。`amo <pull|diff|push>`）
    Amo,
}

impl CliCommandKind {
    /// コマンド名（小文字）
    pub fn name(self) -> &'static str {
        match self {
            CliCommandKind::Help => "help",
            CliCommandKind::Version => "version",
            CliCommandKind::Login => "login",
            CliCommandKind::Pull => "pull",
            CliCommandKind::Diff => "diff",
            CliCommandKind::Push => "push",
            CliCommandKind::Submit => "submit",
            CliCommandKind::Create => "create",
            CliCommandKind::Update => "update",
            CliCommandKind::Api => "api",
            CliCommandKind::Amo => "amo",
        }
    }

    /// コマンドごとに使えるオプション
    fn allowed_options(self) -> &'static [&'static str] {
        match self {
            CliCommandKind::Login => &["--config", "--profile", "--chrome", "--wait"],
            CliCommandKind::Pull | CliCommandKind::Diff => &[
                "--config",
                "--profile",
                "--chrome",
                "--item",
                "--locale",
                "--only",
                "--image-scope",
                "--show-browser",
            ],
            CliCommandKind::Push => &[
                "--config",
                "--profile",
                "--chrome",
                "--item",
                "--locale",
                "--only",
                "--image-scope",
                "--yes",
                "--show-browser",
            ],
            CliCommandKind::Submit => &[
                "--config",
                "--profile",
                "--chrome",
                "--item",
                "--yes",
                "--show-browser",
            ],
            CliCommandKind::Create => &[
                "--config",
                "--profile",
                "--chrome",
                "--package",
                "--yes",
                "--show-browser",
            ],
            // update はオプションを取らない（配信元の差し替えは検証用の環境変数だけ）
            CliCommandKind::Help
            | CliCommandKind::Version
            | CliCommandKind::Update
            | CliCommandKind::Api
            | CliCommandKind::Amo => &[],
        }
    }
}

/// 値を取るオプション
const VALUE_OPTIONS: [&str; 9] = [
    "--config",
    "--profile",
    "--chrome",
    "--item",
    "--locale",
    "--wait",
    "--only",
    "--image-scope",
    "--package",
];

/// 解釈済みのコマンドライン
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliCommand {
    pub kind: CliCommandKind,
    pub config_path: Option<String>,
    pub profile_dir: Option<String>,
    pub chrome_path: Option<String>,
    /// 指定されたアイテム（未指定なら空。小文字・重複なし）
    pub item_ids: Vec<String>,
    /// 指定されたロケール（未指定なら空。「-」区切りに正規化・重複なし）
    pub locale_codes: Vec<String>,
    /// 対象の種類（未指定ならテキスト・画像・プライバシー タブのすべて）
    pub only: Only,
    /// 画像の対象範囲（未指定なら全言語向けとローカライズ版の両方）
    pub image_scope: ImageScope,
    pub yes: bool,
    pub login_wait: Option<Duration>,
    pub show_browser: bool,
    /// `create` のパッケージ（kind が Create のときだけ Some）
    pub package_path: Option<String>,
    /// `api` の解釈結果（kind が Api のときだけ Some）
    pub api: Option<ApiCommand>,
    /// `amo` の解釈結果（kind が Amo のときだけ Some）
    pub amo: Option<AmoCommand>,
}

impl CliCommand {
    fn of(kind: CliCommandKind) -> CliCommand {
        CliCommand {
            kind,
            config_path: None,
            profile_dir: None,
            chrome_path: None,
            item_ids: Vec::new(),
            locale_codes: Vec::new(),
            only: Only::All,
            image_scope: ImageScope::All,
            yes: false,
            login_wait: None,
            show_browser: false,
            package_path: None,
            api: None,
            amo: None,
        }
    }
}

/// 引数を解釈する。誤りは `Usage` エラー
///
/// 検査の順序は契約（エラー文言が変わる）: help / version の走査 → コマンドの種類 →
/// （使えないオプション → 値の有無・空 → 重複 → 値の妥当性）→ submit の組み合わせ
pub fn parse<S: AsRef<str>>(args: &[S]) -> Result<CliCommand> {
    let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
    // `api` は Chrome も設定も使わない別の文法。help・version の探し方も独自（値の位置を飛ばす）なので、先に委譲する
    if args.first().is_some_and(|a| a.eq_ignore_ascii_case("api")) {
        return match api_args::parse(&args[1..])? {
            ApiParse::Help => Ok(CliCommand::of(CliCommandKind::Help)),
            ApiParse::Version => Ok(CliCommand::of(CliCommandKind::Version)),
            ApiParse::Command(api) => {
                let mut cmd = CliCommand::of(CliCommandKind::Api);
                cmd.yes = api.yes;
                cmd.api = Some(api);
                Ok(cmd)
            }
        };
    }
    // `amo` も Chrome を使わない別の文法
    if args.first().is_some_and(|a| a.eq_ignore_ascii_case("amo")) {
        return match amo_args::parse(&args[1..])? {
            AmoParse::Help => Ok(CliCommand::of(CliCommandKind::Help)),
            AmoParse::Version => Ok(CliCommand::of(CliCommandKind::Version)),
            AmoParse::Command(amo) => {
                let mut cmd = CliCommand::of(CliCommandKind::Amo);
                cmd.yes = amo.yes;
                cmd.config_path = amo.config_path.clone();
                cmd.amo = Some(amo);
                Ok(cmd)
            }
        };
    }
    if args
        .iter()
        .any(|a| matches!(*a, "--help" | "-h" | "/?" | "help"))
    {
        return Ok(CliCommand::of(CliCommandKind::Help));
    }
    if args
        .iter()
        .any(|a| matches!(*a, "--version" | "-v" | "version"))
    {
        return Ok(CliCommand::of(CliCommandKind::Version));
    }

    let mut index = 0;
    let mut kind = CliCommandKind::Diff; // 既定は差分表示（読み取りのみ）
    if let Some(first) = args.first()
        && !first.starts_with('-')
    {
        kind = parse_kind(first)?;
        index = 1;
    }

    let mut cmd = CliCommand::of(kind);
    // 重複を検出するため、--only と --image-scope は最後まで Option で持つ
    let mut only: Option<Only> = None;
    let mut image_scope: Option<ImageScope> = None;

    while index < args.len() {
        let (name, v) = next_option(&args, &mut index, kind)?;
        match name.as_str() {
            "--only" => set_once(&mut only, &name, || {
                Only::parse(&v)
                    .ok_or_else(|| Error::Usage(tr!("cli.invalid_value_for_only", value = v)))
            })?,
            "--image-scope" => set_once(&mut image_scope, &name, || {
                ImageScope::parse(&v).ok_or_else(|| {
                    Error::Usage(tr!("cli.invalid_value_for_image_scope", value = v))
                })
            })?,
            "--config" => set_once(&mut cmd.config_path, &name, || Ok(v))?,
            "--package" => set_once(&mut cmd.package_path, &name, || Ok(v))?,
            "--profile" => set_once(&mut cmd.profile_dir, &name, || Ok(v))?,
            "--chrome" => set_once(&mut cmd.chrome_path, &name, || Ok(v))?,
            "--item" => {
                let id = v.trim().to_lowercase();
                if !is_valid_item_id(&id) {
                    return Err(Error::Usage(tr!(
                        "cli.item_must_be_a_32_character_cws",
                        value = v
                    )));
                }
                if !cmd.item_ids.contains(&id) {
                    cmd.item_ids.push(id);
                }
            }
            "--locale" => {
                let code = normalize_locale_code(&v);
                if !is_valid_locale_code(&code) {
                    return Err(Error::Usage(tr!(
                        "cli.invalid_locale_code_for_locale",
                        value = v
                    )));
                }
                if !cmd.locale_codes.iter().any(|c| eq_ic(c, &code)) {
                    cmd.locale_codes.push(code);
                }
            }
            "--wait" => {
                // C# の int.TryParse と同じく前後の空白と符号を許す
                let minutes = v
                    .trim_matches(|c: char| {
                        matches!(c, ' ' | '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r')
                    })
                    .parse::<i32>()
                    .ok()
                    .filter(|m| (1..=120).contains(m))
                    .ok_or_else(|| {
                        Error::Usage(trs!("cli.wait_must_be_a_number_of_minutes").to_string())
                    })?;
                cmd.login_wait = Some(Duration::from_secs(minutes as u64 * 60));
            }
            "--yes" => cmd.yes = true,
            "--show-browser" => cmd.show_browser = true,
            _ => {}
        }
    }
    cmd.only = only.unwrap_or_default();
    cmd.image_scope = image_scope.unwrap_or_default();

    if kind == CliCommandKind::Submit {
        check_submit(&cmd)?;
    }
    if kind == CliCommandKind::Create {
        check_create(&cmd)?;
    }

    Ok(cmd)
}

/// create の組み合わせ検査。下書きは削除できないので、`--yes` の無い実行はさせない
fn check_create(cmd: &CliCommand) -> Result<()> {
    if cmd.package_path.is_none() {
        return Err(Error::Usage(
            trs!("cli.create_requires_package").to_string(),
        ));
    }
    if !cmd.yes {
        return Err(Error::Usage(
            trs!("cli.create_cannot_be_undone_add").to_string(),
        ));
    }
    Ok(())
}

/// 先頭の語からサブコマンドを決める（先頭が `-` で始まらないときだけ呼ぶ）
fn parse_kind(first: &str) -> Result<CliCommandKind> {
    match first.to_lowercase().as_str() {
        "login" => Ok(CliCommandKind::Login),
        "pull" => Ok(CliCommandKind::Pull),
        "diff" => Ok(CliCommandKind::Diff),
        "push" => Ok(CliCommandKind::Push),
        "submit" => Ok(CliCommandKind::Submit),
        "create" => Ok(CliCommandKind::Create),
        "update" => Ok(CliCommandKind::Update),
        _ => Err(Error::Usage(tr!(
            "cli.unknown_command_run_help_for_usage",
            first = first
        ))),
    }
}

/// `args[*index]` のオプションを 1 つ読み、（小文字の名前, 値）を返す。`*index` は次の要素へ進める。
/// 値を取らないオプションの値は空文字列
fn next_option(args: &[&str], index: &mut usize, kind: CliCommandKind) -> Result<(String, String)> {
    let arg = args[*index];
    if !arg.starts_with("--") {
        return Err(Error::Usage(tr!("cli.unexpected_argument", arg = arg)));
    }

    // --name=value 形式にも対応する
    let (name, mut value) = match arg.find('=') {
        Some(eq) if eq > 0 => (arg[..eq].to_lowercase(), Some(arg[eq + 1..].to_string())),
        _ => (arg.to_lowercase(), None),
    };

    if !kind.allowed_options().contains(&name.as_str()) {
        return Err(Error::Usage(tr!(
            "cli.cannot_be_used_with_run_help_for",
            name = name,
            command_name = kind.name()
        )));
    }

    if VALUE_OPTIONS.contains(&name.as_str()) {
        if value.is_none() {
            match args.get(*index + 1) {
                Some(next) if !next.starts_with("--") => {
                    value = Some(next.to_string());
                    *index += 1;
                }
                _ => {
                    return Err(Error::Usage(tr!("cli.requires_a_value", name = name)));
                }
            }
        }
        if value.as_deref().is_none_or(|v| v.trim().is_empty()) {
            return Err(Error::Usage(tr!("cli.the_value_of_is_empty", name = name)));
        }
    } else if value.is_some() {
        return Err(Error::Usage(tr!("cli.does_not_take_a_value", name = name)));
    }

    *index += 1;
    Ok((name, value.unwrap_or_default()))
}

/// submit の組み合わせ検査。審査送信は取り返しがつかないので、複数アイテムの一括送信はさせない
fn check_submit(cmd: &CliCommand) -> Result<()> {
    if cmd.item_ids.is_empty() {
        return Err(Error::Usage(
            trs!("cli.submit_requires_exactly_one_item_item_id").to_string(),
        ));
    }
    if cmd.item_ids.len() > 1 {
        return Err(Error::Usage(
            trs!("cli.run_submit_for_one_item_at_a").to_string(),
        ));
    }
    if !cmd.yes {
        return Err(Error::Usage(
            trs!("cli.submit_sends_the_item_for_review_add").to_string(),
        ));
    }
    Ok(())
}

/// 一度だけ指定できるオプションの値を入れる。重複は値の妥当性（`make`）より先に検査する
fn set_once<T>(slot: &mut Option<T>, name: &str, make: impl FnOnce() -> Result<T>) -> Result<()> {
    if slot.is_some() {
        return Err(Error::Usage(tr!(
            "cli.is_specified_more_than_once",
            name = name
        )));
    }
    *slot = Some(make()?);
    Ok(())
}

/// 表示言語に合わせた使い方
pub fn help_text() -> &'static str {
    trs!("cli.help")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テスト用の架空のアイテム ID（a〜p の 32 文字）
    const ITEM: &str = "abcdefghijklmnopabcdefghijklmnop";
    const ITEM2: &str = "ponmlkjihgfedcbaponmlkjihgfedcba";

    fn ok(args: &[&str]) -> CliCommand {
        parse(args).unwrap_or_else(|e| panic!("通るはず: {args:?} → {e:?}"))
    }

    /// 使い方の誤りのメッセージ本文を返す（誤りでなければ panic。表示言語は ja 固定）
    fn message(args: &[&str]) -> String {
        match parse(args) {
            Err(Error::Usage(m)) => m,
            other => panic!("使い方の誤りになるはず: {args:?} → {other:?}"),
        }
    }

    mod parse {
        use super::*;

        // ───── ヘルプ・バージョン ─────

        #[test]
        fn help_オプション() {
            assert_eq!(ok(&["--help"]).kind, CliCommandKind::Help);
        }

        #[test]
        fn h_オプション() {
            assert_eq!(ok(&["-h"]).kind, CliCommandKind::Help);
        }

        #[test]
        fn スラッシュ疑問符() {
            assert_eq!(ok(&["/?"]).kind, CliCommandKind::Help);
        }

        #[test]
        fn help_という語() {
            assert_eq!(ok(&["help"]).kind, CliCommandKind::Help);
        }

        #[test]
        fn サブコマンドの後ろの短いヘルプ() {
            assert_eq!(ok(&["push", "-h"]).kind, CliCommandKind::Help);
        }

        #[test]
        fn ヘルプはほかの誤りより先に見つける() {
            assert_eq!(ok(&["bogus", "--help"]).kind, CliCommandKind::Help);
        }

        #[test]
        fn version_オプション() {
            assert_eq!(ok(&["--version"]).kind, CliCommandKind::Version);
        }

        #[test]
        fn v_オプション() {
            assert_eq!(ok(&["-v"]).kind, CliCommandKind::Version);
        }

        #[test]
        fn version_という語() {
            assert_eq!(ok(&["version"]).kind, CliCommandKind::Version);
        }

        #[test]
        fn バージョンはほかの誤りより先に見つける() {
            assert_eq!(
                ok(&["diff", "--only", "bogus", "-v"]).kind,
                CliCommandKind::Version
            );
        }

        #[test]
        fn ヘルプとバージョンが両方あればヘルプ() {
            assert_eq!(ok(&["-v", "-h"]).kind, CliCommandKind::Help);
        }

        // ───── コマンドの種類 ─────

        #[test]
        fn 引数なしは差分表示() {
            assert_eq!(ok(&[]).kind, CliCommandKind::Diff);
        }

        #[test]
        fn 先頭がオプションならコマンドは差分表示() {
            assert_eq!(ok(&["--item", ITEM]).kind, CliCommandKind::Diff);
        }

        #[test]
        fn コマンド名は大文字小文字を区別しない() {
            assert_eq!(ok(&["PUSH"]).kind, CliCommandKind::Push);
        }

        #[test]
        fn login() {
            assert_eq!(ok(&["login"]).kind, CliCommandKind::Login);
        }

        #[test]
        fn pull() {
            assert_eq!(ok(&["pull"]).kind, CliCommandKind::Pull);
        }

        #[test]
        fn update() {
            assert_eq!(ok(&["update"]).kind, CliCommandKind::Update);
        }

        #[test]
        fn 不明なコマンド() {
            assert_eq!(
                message(&["publish"]),
                "不明なコマンドです: publish（--help で使い方を表示）"
            );
        }

        // ───── 余分な引数 ─────

        #[test]
        fn コマンドの後ろの余分な語() {
            assert_eq!(message(&["pull", "extra"]), "余分な引数です: extra");
        }

        #[test]
        fn 先頭の単独のハイフン付きの語() {
            assert_eq!(message(&["-x"]), "余分な引数です: -x");
        }

        // ───── 使えないオプション ─────

        #[test]
        fn コマンドに無いオプション() {
            assert_eq!(
                message(&["diff", "--yes"]),
                "diff では --yes は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn 未知のオプション() {
            assert_eq!(
                message(&["diff", "--unknown-option"]),
                "diff では --unknown-option は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn 値つきの未知のオプションは名前だけを報告する() {
            assert_eq!(
                message(&["diff", "--unknown-option=value"]),
                "diff では --unknown-option は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn オプション名は大文字小文字を区別しない() {
            assert!(ok(&["push", "--YES"]).yes);
        }

        #[test]
        fn loginでは対象を絞るオプションを使えない() {
            assert_eq!(
                message(&["login", "--only", "images"]),
                "login では --only は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn loginでは画面表示を選べない() {
            assert_eq!(
                message(&["login", "--show-browser"]),
                "login では --show-browser は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn updateはオプションを取らない() {
            assert_eq!(
                message(&["update", "--config=x"]),
                "update では --config は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn submitでは対象の種類を絞れない() {
            assert_eq!(
                message(&["submit", "--item", ITEM, "--yes", "--only", "images"]),
                "submit では --only は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn submitではロケールを絞れない() {
            assert_eq!(
                message(&["submit", "--item", ITEM, "--locale", "ja", "--yes"]),
                "submit では --locale は使えません（--help で使い方を表示）"
            );
        }

        #[test]
        fn 使えないオプションは値が無くても値の規則より先に報告する() {
            assert_eq!(
                message(&["login", "--only"]),
                "login では --only は使えません（--help で使い方を表示）"
            );
        }

        // ───── 値の有無・空 ─────

        #[test]
        fn 値を取るオプションの値が無い() {
            assert_eq!(message(&["pull", "--item"]), "--item の値がありません");
        }

        #[test]
        fn 値の位置にオプションがあれば値が無いとみなす() {
            assert_eq!(
                message(&["diff", "--only", "--yes"]),
                "--only の値がありません"
            );
        }

        #[test]
        fn 値の位置のオプション名をアイテムとして受け取らない() {
            assert_eq!(
                message(&["diff", "--item", "--show-browser"]),
                "--item の値がありません"
            );
        }

        #[test]
        fn 値の位置のオプション名をロケールとして受け取らない() {
            assert_eq!(
                message(&["push", "--locale", "--yes"]),
                "--locale の値がありません"
            );
        }

        #[test]
        fn イコール形式の空の値() {
            assert_eq!(message(&["diff", "--only="]), "--only の値が空です");
        }

        #[test]
        fn 空白だけの値() {
            assert_eq!(
                message(&["diff", "--config", "  "]),
                "--config の値が空です"
            );
        }

        #[test]
        fn 値を取らないオプションに値を付ける() {
            assert_eq!(message(&["push", "--yes=1"]), "--yes は値を取りません");
        }

        #[test]
        fn 画面表示のオプションに値を付ける() {
            assert_eq!(
                message(&["diff", "--show-browser=true"]),
                "--show-browser は値を取りません"
            );
        }

        // ───── 重複 ─────

        #[test]
        fn 設定ファイルの重複() {
            assert_eq!(
                message(&["pull", "--config", "a", "--config", "b"]),
                "--config が 2 回指定されています"
            );
        }

        #[test]
        fn プロファイルの重複() {
            assert_eq!(
                message(&["pull", "--profile", "a", "--profile", "b"]),
                "--profile が 2 回指定されています"
            );
        }

        #[test]
        fn chromeの重複() {
            assert_eq!(
                message(&["pull", "--chrome", "a", "--chrome", "b"]),
                "--chrome が 2 回指定されています"
            );
        }

        #[test]
        fn onlyの重複は値が正しくても誤り() {
            assert_eq!(
                message(&["diff", "--only", "text", "--only", "images"]),
                "--only が 2 回指定されています"
            );
        }

        #[test]
        fn onlyの重複は2つ目が不正値でも重複として報告する() {
            assert_eq!(
                message(&["diff", "--only", "text", "--only", "bogus"]),
                "--only が 2 回指定されています"
            );
        }

        #[test]
        fn image_scopeの重複は2つ目が不正値でも重複として報告する() {
            assert_eq!(
                message(&["diff", "--image-scope", "all", "--image-scope", "bogus"]),
                "--image-scope が 2 回指定されています"
            );
        }

        #[test]
        fn waitの重複は許し後の値を採る() {
            let cmd = ok(&["login", "--wait", "3", "--wait", "5"]);

            assert_eq!(cmd.login_wait, Some(Duration::from_secs(300)));
        }

        #[test]
        fn アイテムの重複は1件にまとめる() {
            let cmd = ok(&["diff", "--item", ITEM, "--item", &ITEM.to_uppercase()]);

            assert_eq!(cmd.item_ids, vec![ITEM.to_string()]);
        }

        #[test]
        fn ロケールの重複は大文字小文字を区別せず先に書いた方を残す() {
            let cmd = ok(&["diff", "--locale", "pt-BR", "--locale", "PT_br"]);

            assert_eq!(cmd.locale_codes, vec!["pt-BR".to_string()]);
        }

        // ───── 値 ─────

        #[test]
        fn オプションの値はイコール形式でも空白区切りでも読める() {
            let cmd = ok(&["pull", "--config=a.json", "--profile", "p"]);

            assert_eq!(
                (cmd.config_path.as_deref(), cmd.profile_dir.as_deref()),
                (Some("a.json"), Some("p"))
            );
        }

        #[test]
        fn イコールを含む値は最初のイコールで分ける() {
            let cmd = ok(&["pull", "--config=a=b"]);

            assert_eq!(cmd.config_path.as_deref(), Some("a=b"));
        }

        #[test]
        fn chromeのパス() {
            let cmd = ok(&["pull", "--chrome", "C:/chrome.exe"]);

            assert_eq!(cmd.chrome_path.as_deref(), Some("C:/chrome.exe"));
        }

        #[test]
        fn アイテムは前後の空白を除き小文字にする() {
            let cmd = ok(&["pull", "--item", &format!(" {} ", ITEM.to_uppercase())]);

            assert_eq!(cmd.item_ids, vec![ITEM.to_string()]);
        }

        #[test]
        fn 複数のアイテムは書いた順() {
            let cmd = ok(&["pull", "--item", ITEM2, "--item", ITEM]);

            assert_eq!(cmd.item_ids, vec![ITEM2.to_string(), ITEM.to_string()]);
        }

        #[test]
        fn 短すぎるアイテム() {
            assert_eq!(
                message(&["pull", "--item", "short"]),
                "--item は 32 文字の CWS アイテム ID で指定してください: short"
            );
        }

        #[test]
        fn 範囲外の文字を含むアイテム() {
            let id = format!("{}q", &ITEM[..31]);

            assert_eq!(
                message(&["pull", "--item", &id]),
                format!("--item は 32 文字の CWS アイテム ID で指定してください: {id}")
            );
        }

        #[test]
        fn ロケールの下線はハイフンに直す() {
            let cmd = ok(&["pull", "--locale", "pt_BR"]);

            assert_eq!(cmd.locale_codes, vec!["pt-BR".to_string()]);
        }

        #[test]
        fn ロケールはイコール形式と空白区切りを混ぜて複数指定できる() {
            let cmd = ok(&["push", "--locale=ja", "--locale", "en"]);

            assert_eq!(cmd.locale_codes, vec!["ja".to_string(), "en".to_string()]);
        }

        #[test]
        fn 非ascii文字のロケール() {
            assert_eq!(
                message(&["pull", "--locale", "日本語"]),
                "--locale のロケールコードが正しくありません: 日本語"
            );
        }

        #[test]
        fn 一文字だけのロケール() {
            assert_eq!(
                message(&["pull", "--locale", "j"]),
                "--locale のロケールコードが正しくありません: j"
            );
        }

        #[test]
        fn yesは立てた時だけオン() {
            assert!(!ok(&["push"]).yes);
            assert!(ok(&["push", "--yes"]).yes);
        }

        #[test]
        fn show_browserは既定でオフ() {
            assert!(!ok(&["diff"]).show_browser);
        }

        #[test]
        fn show_browserは指定した時だけオン() {
            assert!(ok(&["diff", "--show-browser"]).show_browser);
        }

        // ───── --wait ─────

        #[test]
        fn waitは分を秒にする() {
            let cmd = ok(&["login", "--wait", "3"]);

            assert_eq!(cmd.login_wait, Some(Duration::from_secs(180)));
        }

        #[test]
        fn waitの下限() {
            let cmd = ok(&["login", "--wait", "1"]);

            assert_eq!(cmd.login_wait, Some(Duration::from_secs(60)));
        }

        #[test]
        fn waitの上限() {
            let cmd = ok(&["login", "--wait=120"]);

            assert_eq!(cmd.login_wait, Some(Duration::from_secs(7200)));
        }

        #[test]
        fn waitは前後の空白と符号を許す() {
            let cmd = ok(&["login", "--wait", " +5 "]);

            assert_eq!(cmd.login_wait, Some(Duration::from_secs(300)));
        }

        #[test]
        fn waitの下限の外() {
            assert_eq!(
                message(&["login", "--wait", "0"]),
                "--wait は 1〜120 の分数で指定してください"
            );
        }

        #[test]
        fn waitの上限の外() {
            assert_eq!(
                message(&["login", "--wait", "121"]),
                "--wait は 1〜120 の分数で指定してください"
            );
        }

        #[test]
        fn waitの数値でない値() {
            assert_eq!(
                message(&["login", "--wait", "5m"]),
                "--wait は 1〜120 の分数で指定してください"
            );
        }

        #[test]
        fn waitの小数() {
            assert_eq!(
                message(&["login", "--wait", "1.5"]),
                "--wait は 1〜120 の分数で指定してください"
            );
        }

        #[test]
        fn waitを指定しなければ既定に任せる() {
            assert_eq!(ok(&["login"]).login_wait, None);
        }

        // ───── --only / --image-scope ─────

        #[test]
        fn onlyの既定はすべて() {
            assert_eq!(ok(&["diff"]).only, Only::All);
        }

        #[test]
        fn only_text() {
            assert_eq!(ok(&["pull", "--only=TEXT"]).only, Only::Text);
        }

        #[test]
        fn only_images() {
            assert_eq!(ok(&["push", "--only", "images"]).only, Only::Images);
        }

        #[test]
        fn only_privacy() {
            assert_eq!(ok(&["diff", "--only", "privacy"]).only, Only::Privacy);
        }

        #[test]
        fn onlyは前後の空白と大文字を許す() {
            assert_eq!(ok(&["diff", "--only", " Images "]).only, Only::Images);
        }

        #[test]
        fn onlyに不正値() {
            assert_eq!(
                message(&["diff", "--only", "image"]),
                "--only には text・images・privacy・distribution のどれかを指定してください: image"
            );
        }

        #[test]
        fn onlyの不正値は空白を除く前の値のまま報告する() {
            assert_eq!(
                message(&["diff", "--only", " bogus "]),
                "--only には text・images・privacy・distribution のどれかを指定してください:  bogus "
            );
        }

        #[test]
        fn onlyにallは指定できない() {
            assert_eq!(
                message(&["diff", "--only", "all"]),
                "--only には text・images・privacy・distribution のどれかを指定してください: all"
            );
        }

        #[test]
        fn image_scopeの既定はすべて() {
            assert_eq!(ok(&["diff"]).image_scope, ImageScope::All);
        }

        #[test]
        fn image_scope_global() {
            assert_eq!(
                ok(&["push", "--image-scope=global"]).image_scope,
                ImageScope::Global
            );
        }

        #[test]
        fn image_scope_localized() {
            assert_eq!(
                ok(&["pull", "--image-scope", "Localized"]).image_scope,
                ImageScope::Localized
            );
        }

        #[test]
        fn image_scopeに不正値() {
            assert_eq!(
                message(&["diff", "--image-scope", " nope "]),
                "--image-scope には all・global・localized のいずれかを指定してください:  nope "
            );
        }

        // ───── submit の組み合わせ ─────

        #[test]
        fn submitはアイテム1件と確認があれば通る() {
            let cmd = ok(&["submit", "--item", ITEM, "--yes"]);

            assert_eq!(
                (cmd.kind, cmd.item_ids, cmd.yes),
                (CliCommandKind::Submit, vec![ITEM.to_string()], true)
            );
        }

        #[test]
        fn submitにアイテムが無い() {
            assert_eq!(
                message(&["submit", "--yes"]),
                "submit には --item <アイテム ID> を 1 件指定してください"
            );
        }

        #[test]
        fn submitに複数のアイテム() {
            assert_eq!(
                message(&["submit", "--item", ITEM, "--item", ITEM2, "--yes"]),
                "submit は 1 件ずつ実行してください（--item は 1 つだけ指定できます）"
            );
        }

        #[test]
        fn submitに確認が無い() {
            assert_eq!(
                message(&["submit", "--item", ITEM]),
                "submit は審査に送信します。実行するには --yes を付けてください"
            );
        }
    }

    /// `api` と `amo` は別の文法の解釈（`api_args`・`amo_args`）へ委譲し、結果を `CliCommand` に写す
    mod delegation {
        use super::*;
        use crate::cws_api::actions::ApiAction;

        fn api_status() -> CliCommand {
            let mut expected = CliCommand::of(CliCommandKind::Api);
            expected.api = Some(ApiCommand {
                item_id: ITEM.to_string(),
                action: ApiAction::Status,
                yes: false,
            });
            expected
        }

        #[test]
        fn apiの読み取りはapiコマンドになる() {
            assert_eq!(ok(&["api", "status", "--item", ITEM]), api_status());
        }

        #[test]
        fn apiは大文字小文字を区別しない() {
            assert_eq!(ok(&["API", "status", "--item", ITEM]), api_status());
        }

        #[test]
        fn apiの書き込みは_yesを写す() {
            let mut expected = CliCommand::of(CliCommandKind::Api);
            expected.yes = true;
            expected.api = Some(ApiCommand {
                item_id: ITEM.to_string(),
                action: ApiAction::CancelSubmission,
                yes: true,
            });

            assert_eq!(
                ok(&["api", "cancel-submission", "--item", ITEM, "--yes"]),
                expected
            );
        }

        #[test]
        fn apiのヘルプはヘルプのコマンドになる() {
            assert_eq!(ok(&["api", "--help"]), CliCommand::of(CliCommandKind::Help));
        }

        #[test]
        fn apiのバージョンはバージョンのコマンドになる() {
            assert_eq!(
                ok(&["api", "version"]),
                CliCommand::of(CliCommandKind::Version)
            );
        }

        #[test]
        fn apiの誤りはそのまま使い方の誤り() {
            assert_eq!(
                message(&["api", "status"]),
                "api status には --item が必要です"
            );
        }

        #[test]
        fn amoの読み取りはamoコマンドになり設定ファイルの指定を写す() {
            let mut expected = CliCommand::of(CliCommandKind::Amo);
            expected.config_path = Some("c.json".to_string());
            expected.amo = Some(AmoCommand {
                action: amo_args::AmoAction::Diff,
                addons: vec!["my-addon".to_string()],
                locales: vec!["ja".to_string()],
                config_path: Some("c.json".to_string()),
                yes: false,
                create: None,
            });

            assert_eq!(
                ok(&[
                    "amo", "diff", "--item", "my-addon", "--locale", "ja", "--config", "c.json"
                ]),
                expected
            );
        }

        #[test]
        fn amoは大文字小文字を区別しない() {
            assert_eq!(
                ok(&["AMO", "pull"]).amo.map(|a| a.action),
                Some(amo_args::AmoAction::Pull)
            );
        }

        #[test]
        fn amoの書き込みは_yesを写す() {
            let parsed = ok(&["amo", "push", "--item", "my-addon", "--yes"]);

            assert_eq!((parsed.kind, parsed.yes), (CliCommandKind::Amo, true));
        }

        #[test]
        fn amoのヘルプとバージョンは対応するコマンドになる() {
            assert_eq!(ok(&["amo", "-h"]), CliCommand::of(CliCommandKind::Help));
            assert_eq!(
                ok(&["amo", "version"]),
                CliCommand::of(CliCommandKind::Version)
            );
        }

        #[test]
        fn amoの誤りはそのまま使い方の誤り() {
            assert_eq!(
                message(&["amo", "push", "--item", "a"]),
                "amo push は AMO へ書き込むため --yes が必要です"
            );
        }

        #[test]
        fn 先頭がapiやamoに一致しない語は委譲しない() {
            assert_eq!(
                message(&["apis"]),
                "不明なコマンドです: apis（--help で使い方を表示）"
            );
        }

        #[test]
        fn 先頭以外のapiは委譲しない() {
            assert_eq!(message(&["diff", "api"]), "余分な引数です: api");
        }
    }

    mod only {
        use super::*;

        #[test]
        fn すべてはテキストと画像とプライバシーを含む() {
            assert_eq!(
                (Only::All.text(), Only::All.images(), Only::All.privacy()),
                (true, true, true)
            );
        }

        #[test]
        fn テキストだけ() {
            assert_eq!(
                (Only::Text.text(), Only::Text.images(), Only::Text.privacy()),
                (true, false, false)
            );
        }

        #[test]
        fn 画像だけ() {
            assert_eq!(
                (
                    Only::Images.text(),
                    Only::Images.images(),
                    Only::Images.privacy()
                ),
                (false, true, false)
            );
        }

        #[test]
        fn プライバシーだけ() {
            assert_eq!(
                (
                    Only::Privacy.text(),
                    Only::Privacy.images(),
                    Only::Privacy.privacy()
                ),
                (false, false, true)
            );
        }
    }
}
